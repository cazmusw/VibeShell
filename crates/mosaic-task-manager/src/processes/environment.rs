//! Explicit opt-in local inspector: keep secrets out of ordinary properties and history.
use super::{Identity, ProcessFiles, status_field};
use std::io;

fn safe_value(key: &str, value: &[u8]) -> Option<String> {
    let s = std::str::from_utf8(value).ok()?;
    match key {
        "XDG_SESSION_TYPE" if ["wayland", "x11", "tty", "mir", "unspecified"].contains(&s) => {
            Some(s.into())
        }
        "GDK_BACKEND"
            if !s.is_empty()
                && s.len() <= 40
                && s.split(',')
                    .all(|v| ["wayland", "x11", "broadway", "headless", "*"].contains(&v)) =>
        {
            Some(s.into())
        }
        "LANG" | "LC_ALL" if ["C", "POSIX", "C.UTF-8", "C.UTF8", "C.utf8"].contains(&s) => {
            Some(s.into())
        }
        "LANG" | "LC_ALL" if s.len() <= 24 => {
            let locale = s.split_once('.').map_or((s, None), |(a, b)| (a, Some(b)));
            let (code, reg) = locale
                .0
                .split_once('_')
                .map_or((locale.0, None), |(a, b)| (a, Some(b)));
            ((2..=3).contains(&code.len())
                && code.bytes().all(|c| c.is_ascii_lowercase())
                && reg.is_none_or(|v| v.len() == 2 && v.bytes().all(|c| c.is_ascii_uppercase()))
                && locale.1.is_none_or(|v| {
                    ["utf-8", "utf8", "us-ascii", "iso8859-1"]
                        .iter()
                        .any(|e| v.eq_ignore_ascii_case(e))
                }))
            .then(|| s.to_owned())
        }
        _ => None,
    }
}
fn summarize(bytes: &[u8]) -> Vec<String> {
    let mut rows = Vec::new();
    for entry in bytes.split(|b| *b == 0) {
        let Some(sep) = entry.iter().position(|b| *b == b'=') else {
            continue;
        };
        let name = &entry[..sep];
        if name.is_empty()
            || name.len() > 128
            || name[0].is_ascii_digit()
            || !name.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_')
        {
            continue;
        }
        let Ok(name) = std::str::from_utf8(name) else {
            continue;
        };
        let visible = safe_value(name, &entry[sep + 1..]).unwrap_or_else(|| "•••".into());
        rows.push(format!("{name} = {visible}"));
    }
    rows.sort_unstable();
    rows
}
pub fn environment_summary(id: Identity) -> io::Result<Vec<String>> {
    let f = ProcessFiles::open(id.pid)?;
    let owner = rustix::process::getuid().as_raw();
    if owner == 0 || rustix::process::geteuid().as_raw() != owner {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
    }
    let check = || -> io::Result<()> {
        if Identity::from(&f.stat()?) != id {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        let b = f.read("status")?;
        let st = String::from_utf8_lossy(&b);
        let ids: Vec<_> = status_field(&st, "Uid:")
            .unwrap_or("")
            .split_whitespace()
            .map(str::parse::<u32>)
            .collect();
        if ids.len() != 4
            || !ids
                .iter()
                .all(|uid| uid.as_ref().is_ok_and(|v| *v == owner))
        {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        Ok(())
    };
    check()?;
    let mut b = f.read("environ")?;
    // A clipped final field must not be interpreted as a complete displayable value.
    if b.len() == 64 * 1024 && b.last() != Some(&0) {
        let end = b.iter().rposition(|v| *v == 0).map(|p| p + 1).unwrap_or(0);
        b.truncate(end);
    }
    let result = summarize(&b);
    check()?;
    Ok(result)
}
#[cfg(test)]
mod tests {
    #[test]
    fn does_not_reveal_tokens_arbitrary_values_or_control_characters() {
        let r=super::summarize(b"LANG=ru_RU.UTF-8\0TOKEN=very-private\0PATH=/home/secret\0XDG_SESSION_TYPE=wayland\0bad\nname=unsafe\0LC_ALL=secret12345\0");
        assert!(r.contains(&"TOKEN = •••".into()));
        assert!(r.contains(&"PATH = •••".into()));
        assert!(r.contains(&"LANG = ru_RU.UTF-8".into()));
        assert!(r.contains(&"XDG_SESSION_TYPE = wayland".into()));
        let r = r.join("\n");
        assert!(!r.contains("very-private"));
        assert!(!r.contains("secret"));
        assert!(!r.contains("bad"));
    }
}
