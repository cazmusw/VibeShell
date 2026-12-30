use serde_json::Value;
use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Output};

fn backend() -> &'static str {
    for p in [
        "/nix/var/nix/profiles/system/sw/bin/mosaic-windows-service-v1",
        "/run/current-system/sw/bin/mosaic-windows-service-v1",
    ] {
        if Path::new(p).is_file() {
            return p;
        }
    }
    "mosaic-windows-service-v1"
}
fn output<T: AsRef<OsStr>>(args: &[T]) -> Result<Output, String> {
    Command::new(backend())
        .args(args)
        .output()
        .map_err(|e| format!("mosaic-umu-run: {e}"))
}
fn error(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr)
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .rev()
        .take(1200)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}
pub fn get<T: AsRef<OsStr>>(args: &[T]) -> Result<Value, String> {
    let o = output(args)?;
    if !o.status.success() {
        return Err(error(&o));
    }
    serde_json::from_slice(&o.stdout).map_err(|e| e.to_string())
}
pub fn run<T: AsRef<OsStr>>(args: &[T], ui: crate::ui::Ui) -> Result<(), String> {
    let result = run_once(args, false)?;
    if result.0.success() {
        return Ok(());
    }
    if result.0.code() == Some(75)
        && result
            .1
            .lines()
            .any(|l| l == "mosaic-umu-run: This Windows application is already running")
    {
        if !ui.ask(ui.t(
            "Приложение уже запущено. Перезапустить только его?",
            "Already running. Restart only this application?",
        ))? {
            return Ok(());
        }
        let (s, detail) = run_once(args, true)?;
        if s.success() {
            return Ok(());
        }
        return Err(format!("{s}\n{detail}"));
    }
    Err(format!("{}\n{}", result.0, result.1))
}

fn run_once<T: AsRef<OsStr>>(
    args: &[T],
    restart: bool,
) -> Result<(std::process::ExitStatus, String), String> {
    use std::io::Read;
    use std::process::Stdio;
    let mut cmd = Command::new(backend());
    if restart {
        cmd.arg("--restart");
    }
    let mut child = cmd
        .args(args)
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stream = child.stderr.take().ok_or("Missing launcher stderr")?;
    let mut buf = [0u8; 4096];
    let mut tail = Vec::new();
    loop {
        let n = stream.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        tail.extend_from_slice(&buf[..n]);
        if tail.len() > 4096 {
            tail.drain(..tail.len() - 4096);
        }
    }
    let s = child.wait().map_err(|e| e.to_string())?;
    let t = String::from_utf8_lossy(&tail)
        .chars()
        .filter(|c| *c == '\n' || !c.is_control())
        .collect();
    Ok((s, t))
}
