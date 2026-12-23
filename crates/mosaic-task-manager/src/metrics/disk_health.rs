//! Cached SMART only: no drive commands, no service activation and no self-test.
use super::{command, require_user};
use std::{
    collections::HashSet,
    fs, io,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
const BUS: &str = "org.freedesktop.UDisks2";
const ATA: &str = "org.freedesktop.UDisks2.Drive.Ata";
const NVME: &str = "org.freedesktop.UDisks2.NVMe.Controller";
fn value<'a>(s: &'a str, signature: &str) -> Option<&'a str> {
    let s = s.trim().strip_prefix("v ")?;
    let (t, v) = s.split_once(' ')?;
    (t == signature).then_some(v.trim())
}
fn object(s: &str) -> Option<&str> {
    let s = value(s, "o")?.strip_prefix('"')?.strip_suffix('"')?;
    let id = s.strip_prefix("/org/freedesktop/UDisks2/drives/")?;
    (!id.is_empty()
        && id.len() <= 1024
        && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'))
    .then_some(s)
}
fn warnings(s: &str) -> Option<String> {
    let mut arr = value(s, "as")?.split_whitespace();
    let n = arr.next()?.parse::<usize>().ok()?;
    if n > 64 {
        return None;
    }
    let words: Option<Vec<_>> = arr
        .map(|s| {
            let v = s.strip_prefix('"')?.strip_suffix('"')?;
            (!v.is_empty()
                && v.len() <= 80
                && v.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c)))
            .then_some(v)
        })
        .collect();
    let words = words?;
    if words.len() != n {
        return None;
    }
    Some(if n == 0 {
        "No critical warning".into()
    } else {
        format!("Critical warning: {}", words.join(", "))
    })
}
fn assessment(
    drive: &str,
    mut get: impl FnMut(&str, &str, &str) -> io::Result<String>,
) -> Option<(u64, String)> {
    for (iface, label) in [(ATA, "ATA"), (NVME, "NVMe")] {
        let Some(updated) = get(drive, iface, "SmartUpdated")
            .ok()
            .and_then(|s| value(&s, "t")?.parse::<u64>().ok())
            .filter(|v| *v > 0)
        else {
            continue;
        };
        let result = if iface == ATA {
            get(drive, iface, "SmartFailing")
                .ok()
                .and_then(|v| match value(&v, "b")? {
                    "false" => Some("No failure reported".into()),
                    "true" => Some("Drive reports failure".into()),
                    _ => None,
                })
        } else {
            get(drive, iface, "SmartCriticalWarning")
                .ok()
                .and_then(|v| warnings(&v))
        };
        if let Some(result) = result {
            return Some((updated, format!("{label}: {result}")));
        }
    }
    None
}
fn block_component(id: &str) -> Option<String> {
    if id.is_empty()
        || id.len() > 160
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
    {
        return None;
    }
    let mut out = String::new();
    for b in id.bytes() {
        if b.is_ascii_alphanumeric() {
            out.push(b as char)
        } else {
            out.push_str(&format!("_{b:02x}"));
        }
    }
    Some(out)
}
pub fn disk_health() -> io::Result<String> {
    require_user()?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let get = |obj: &str, iface: &str, prop: &str| {
        let timeout = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(1));
        if timeout.is_zero() {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        // A D-Bus Properties.Get returns a variant. Never call a drive method (including SmartUpdate).
        command(
            "busctl",
            &[
                "--system",
                "--auto-start=no",
                "call",
                BUS,
                obj,
                "org.freedesktop.DBus.Properties",
                "Get",
                "ss",
                iface,
                prop,
            ],
            timeout,
        )
    };
    let mut devs: Vec<_> = fs::read_dir("/sys/block")?
        .flatten()
        .filter(|e| e.path().join("device").exists())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    devs.sort();
    let mut drives = HashSet::new();
    let mut report = Vec::new();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs());
    for id in devs.into_iter().take(64) {
        if Instant::now() >= deadline {
            report.push("Remaining devices not queried: time limit".into());
            break;
        }
        let Some(comp) = block_component(&id) else {
            continue;
        };
        let block = format!("/org/freedesktop/UDisks2/block_devices/{comp}");
        let drive = get(&block, "org.freedesktop.UDisks2.Block", "Drive")
            .ok()
            .and_then(|v| object(&v).map(str::to_owned));
        let Some(drive) = drive else {
            report.push(format!("{id}: no accessible cached UDisks2 assessment"));
            continue;
        };
        if !drives.insert(drive.clone()) {
            continue;
        }
        let message = assessment(&drive, get)
            .map(|(stamp, v)| {
                let age = now
                    .and_then(|n| n.checked_sub(stamp))
                    .map(|s| format!("{s} s ago"))
                    .unwrap_or_else(|| format!("Unix time {stamp}"));
                format!("{v} (sample: {age})")
            })
            .unwrap_or_else(|| "No cached SMART sample".into());
        report.push(format!("{id}: {message}"));
    }
    if report.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "No visible drives with cached SMART assessment",
        ));
    }
    Ok(report.join("\n"))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cached_health_requires_nonzero_timestamp_and_well_typed_properties() {
        let get = |_: &str, i: &str, k: &str| {
            Ok(match (i, k) {
                (ATA, "SmartUpdated") => "v t 0",
                (NVME, "SmartUpdated") => "v t 123",
                (NVME, "SmartCriticalWarning") => "v as 2 \"spare\" \"degraded\"",
                _ => panic!("unexpected property"),
            }
            .to_owned())
        };
        assert_eq!(
            assessment("fixture", get),
            Some((123, "NVMe: Critical warning: spare, degraded".into()))
        );
        assert!(assessment("fixture", |_, _, _| Ok("v t 0".into())).is_none());
        assert_eq!(warnings("v as 0").as_deref(), Some("No critical warning"));
        assert!(warnings("v as 1").is_none());
        assert!(object("v o \"/org/freedesktop/UDisks2/drives/a/../b\"").is_none());
        assert_eq!(block_component("a_b-2").as_deref(), Some("a_5fb_2d2"));
        assert!(block_component("a/b").is_none());
    }
}
