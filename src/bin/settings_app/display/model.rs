use serde_json::Value;
use std::{
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
pub const ROT: &[&str] = &[
    "normal",
    "90",
    "180",
    "270",
    "flipped",
    "flipped-90",
    "flipped-180",
    "flipped-270",
];
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub mode: String,
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub transform: String,
    pub vrr: Option<bool>,
}
#[derive(Clone, Debug)]
pub struct Output {
    pub name: String,
    pub modes: Vec<String>,
    pub now: State,
    pub vrr_editable: bool,
    pub hdr: Option<&'static str>,
}
pub fn path() -> Option<PathBuf> {
    option_env!("MOSAIC_WLR_RANDR")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .or_else(|| super::super::system::exe("wlr-randr"))
}
pub fn parse(json: &str) -> Result<Vec<Output>, String> {
    let all: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let mut result = Vec::new();
    for h in all.as_array().ok_or("Unexpected output list")? {
        if h["enabled"].as_bool() != Some(true) {
            continue;
        }
        let Some(name) = h["name"].as_str().filter(|s| {
            !s.is_empty()
                && s.len() < 256
                && !s.starts_with('-')
                && !s.chars().any(char::is_control)
        }) else {
            continue;
        };
        let mut modes = Vec::new();
        let mut current = None;
        for m in h["modes"].as_array().into_iter().flatten() {
            let (Some(w), Some(height), Some(hz)) = (
                m["width"].as_u64(),
                m["height"].as_u64(),
                m["refresh"].as_f64(),
            ) else {
                continue;
            };
            if w == 0
                || height == 0
                || w > 65536
                || height > 65536
                || !hz.is_finite()
                || !(0.0..=5000.0).contains(&hz)
            {
                continue;
            }
            let n = if hz > 0. {
                format!("{w}x{height}@{hz:.3}Hz")
            } else {
                format!("{w}x{height}")
            };
            if m["current"].as_bool() == Some(true) {
                current = Some(n.clone())
            }
            if !modes.contains(&n) {
                modes.push(n)
            }
        }
        let (Some(mode), Some(x), Some(y), Some(scale), Some(rot)) = (
            current,
            h["position"]["x"]
                .as_i64()
                .and_then(|i| i32::try_from(i).ok()),
            h["position"]["y"]
                .as_i64()
                .and_then(|i| i32::try_from(i).ok()),
            h["scale"].as_f64(),
            h["transform"].as_str(),
        ) else {
            continue;
        };
        if !ROT.contains(&rot) || !(0.1..=16.).contains(&scale) {
            continue;
        }
        result.push(Output {
            name: name.into(),
            modes,
            now: State {
                mode,
                x,
                y,
                scale,
                transform: rot.into(),
                vrr: h["adaptive_sync"].as_bool(),
            },
            vrr_editable: false,
            hdr: None,
        });
    }
    Ok(result)
}
impl State {
    pub fn wire(&self) -> Vec<String> {
        vec![
            self.mode.clone(),
            self.x.to_string(),
            self.y.to_string(),
            self.scale.to_string(),
            self.transform.clone(),
            match self.vrr {
                Some(true) => "on",
                Some(false) => "off",
                None => "na",
            }
            .into(),
        ]
    }
    pub fn from_wire(s: &[String]) -> Option<Self> {
        if s.len() != 6 {
            return None;
        }
        let v = Self {
            mode: s[0].clone(),
            x: s[1].parse().ok()?,
            y: s[2].parse().ok()?,
            scale: s[3].parse().ok()?,
            transform: s[4].clone(),
            vrr: match s[5].as_str() {
                "on" => Some(true),
                "off" => Some(false),
                "na" => None,
                _ => return None,
            },
        };
        if !v.scale.is_finite()
            || !(0.1..=16.).contains(&v.scale)
            || !ROT.contains(&v.transform.as_str())
            || v.mode.len() > 80
        {
            return None;
        }
        Some(v)
    }
    pub fn same(&self, other: &Self) -> bool {
        self.mode == other.mode
            && self.transform == other.transform
            && self.vrr == other.vrr
            && self.x == other.x
            && self.y == other.y
            && (self.scale - other.scale).abs() < 0.0041
    }
}
fn command(bin: &std::path::Path, args: &[&str]) -> Result<String, String> {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    fn drain(pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = pipe.take(65537).read_to_end(&mut b);
            b
        })
    }
    let out = drain(child.stdout.take().ok_or("stdout")?);
    let err = drain(child.stderr.take().ok_or("stderr")?);
    let start = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
        if start.elapsed() > Duration::from_secs(5) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Compositor timed out".into());
        }
        std::thread::sleep(Duration::from_millis(15));
    };
    let o = out.join().unwrap_or_default();
    let e = err.join().unwrap_or_default();
    if !status.success() {
        return Err(String::from_utf8_lossy(&e).chars().take(500).collect());
    }
    if o.len() > 65536 {
        return Err("Output list too large".into());
    }
    Ok(String::from_utf8_lossy(&o).into_owned())
}
pub fn snapshots() -> Result<Vec<Output>, String> {
    let bin = path().ok_or("wlr-randr unavailable")?;
    parse(&command(&bin, &["--json"])?)
}
/// A reported *state* is not a hardware capability. Ask the compositor to test the
/// opposite value without applying it; the guard separately checks effective readback.
pub fn editable() -> Result<Vec<Output>, String> {
    let bin = path().ok_or("wlr-randr unavailable")?;
    let mut heads = snapshots()?;
    let start = Instant::now();
    for head in heads.iter_mut().take(32) {
        if start.elapsed() > Duration::from_secs(5) {
            break;
        }
        head.hdr = super::capabilities::hdr(&head.name);
        if let Some(active) = head.now.vrr {
            let option = if active { "disabled" } else { "enabled" };
            head.vrr_editable = command(
                &bin,
                &[
                    "--dryrun",
                    "--output",
                    &head.name,
                    "--adaptive-sync",
                    option,
                ],
            )
            .is_ok();
        }
    }
    Ok(heads)
}
fn set(
    bin: &std::path::Path,
    name: &str,
    s: &State,
    vrr_change: bool,
    test: bool,
) -> Result<(), String> {
    let xy = format!("{},{}", s.x, s.y);
    let scale = s.scale.to_string();
    let mut args = vec![
        "--output",
        name,
        "--mode",
        &s.mode,
        "--pos",
        &xy,
        "--scale",
        &scale,
        "--transform",
        &s.transform,
    ];
    if vrr_change {
        args.extend([
            "--adaptive-sync",
            match s.vrr {
                Some(true) => "enabled",
                Some(false) => "disabled",
                None => return Err("Adaptive sync unavailable".into()),
            },
        ]);
    }
    if test {
        args.insert(0, "--dryrun");
    }
    command(bin, &args).map(drop)
}
pub fn guard(args: &[String]) -> Result<i32, String> {
    if args.len() != 13 {
        return Err("Invalid preview request".into());
    }
    let name = &args[0];
    let old = State::from_wire(&args[1..7]).ok_or("Invalid baseline")?;
    let new = State::from_wire(&args[7..13]).ok_or("Invalid change")?;
    let bin = path().ok_or("wlr-randr unavailable")?;
    let snapshot = snapshots()?
        .into_iter()
        .find(|h| h.name == *name)
        .ok_or("Output disconnected")?;
    if !old.same(&snapshot.now) || !snapshot.modes.contains(&new.mode) {
        return Err("Display configuration changed; reload the page".into());
    }
    let change_vrr = old.vrr != new.vrr;
    set(&bin, name, &new, change_vrr, true)?;
    set(&bin, name, &new, change_vrr, false)?;
    // Some compositors accept a request yet keep an unsupported VRR state.
    let actual = snapshots()?
        .into_iter()
        .find(|h| h.name == *name)
        .ok_or("Output disconnected")?
        .now;
    if !actual.same(&new) {
        let mut fallback = new.clone();
        fallback.vrr = old.vrr;
        if !actual.same(&old) && actual.same(&fallback) {
            set(&bin, name, &old, false, false)?;
        }
        return Err("The compositor did not apply the requested display state".into());
    }
    // The independent child owns the rollback deadline. A closed application pipe also reverts.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::stdin().read_line(&mut s);
        let _ = tx.send(s.trim() == "KEEP");
    });
    let mut output = std::io::stdout().lock();
    let delivered = writeln!(output, "APPLIED")
        .and_then(|_| output.flush())
        .is_ok();
    drop(output);
    if delivered && rx.recv_timeout(Duration::from_secs(15)) == Ok(true) {
        return Ok(0);
    }
    match snapshots()?.into_iter().find(|h| h.name == *name) {
        Some(h) if h.now.same(&new) => {
            set(&bin, name, &old, change_vrr, false)?;
            Ok(10)
        }
        _ => Err("Output changed externally; a newer configuration was left untouched".into()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    const SAMPLE: &str = r#"[{"name":"HEADLESS-1","enabled":true,"modes":[{"width":1280,"height":720,"refresh":0.0,"current":true},{"width":1920,"height":1080,"refresh":59.951,"current":false}],"position":{"x":-1280,"y":0},"scale":1.25,"transform":"normal","adaptive_sync":false}]"#;
    #[test]
    fn no_fabricated_modes() {
        let o = parse(SAMPLE).unwrap().remove(0);
        assert_eq!(o.now.x, -1280);
        assert_eq!(o.modes[1], "1920x1080@59.951Hz");
        assert!(o.now.same(&State::from_wire(&o.now.wire()).unwrap()));
        assert!(parse("[]").unwrap().is_empty());
    }
    #[test]
    fn invalid_scale_refused() {
        let mut v = parse(SAMPLE).unwrap().remove(0).now.wire();
        v[3] = "NaN".into();
        assert!(State::from_wire(&v).is_none());
    }
}
