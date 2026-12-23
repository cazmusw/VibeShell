use super::*;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
pub(super) fn invoke(
    mut cmd: Command,
    limit: u64,
    timeout: Duration,
    c: &AtomicBool,
) -> io::Result<Vec<u8>> {
    check(c)?;
    let stdout = NamedTempFile::new()?;
    let stderr = NamedTempFile::new()?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(stdout.reopen()?)
        .stderr(stderr.reopen()?)
        .spawn()?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        let cancelled = c.load(Ordering::Relaxed);
        let large = stdout.as_file().metadata()?.len() > limit
            || stderr.as_file().metadata()?.len() > 1024 * 1024;
        if cancelled || Instant::now() > deadline || large {
            // SIGTERM lets a helper finish its own cleanup. Kill only the process we started.
            if let Some(pid) = rustix::process::Pid::from_raw(child.id() as i32) {
                let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
            }
            for _ in 0..10 {
                if child.try_wait()?.is_some() {
                    break;
                }
                thread::sleep(Duration::from_millis(20))
            }
            let _ = child.kill();
            let _ = child.wait();
            check(c)?;
            return Err(err("Helper exceeded output or time budget"));
        }
        thread::sleep(Duration::from_millis(15));
    };
    check(c)?;
    if !status.success() {
        let mut message = Vec::new();
        stderr.reopen()?.take(4096).read_to_end(&mut message)?;
        return Err(err(&format!(
            "Helper failed: {}",
            String::from_utf8_lossy(&message).trim()
        )));
    }
    let mut out = Vec::new();
    stdout.reopen()?.take(limit + 1).read_to_end(&mut out)?;
    if out.len() as u64 > limit {
        return Err(err("Helper output exceeds limit"));
    }
    Ok(out)
}
pub fn pdf_first_page(bytes: &[u8], c: &AtomicBool) -> io::Result<Vec<u8>> {
    if bytes.len() > MEDIA_LIMIT || !bytes.starts_with(b"%PDF-") {
        return Err(err("Expected a PDF no larger than 8 MiB"));
    }
    let mut input = NamedTempFile::new()?;
    input.write_all(bytes)?;
    input.flush()?;
    let mut cmd = Command::new(crate::security::worker_path()?);
    cmd.args(["--action", "pdf-preview", "--input"])
        .arg(input.path());
    let png = invoke(cmd, 4 * 1024 * 1024, Duration::from_secs(12), c)?;
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(err("PDF backend returned no image"));
    }
    Ok(png)
}
pub fn benchmark(c: &AtomicBool) -> io::Result<String> {
    let exe = option_env!("MOSAIC_ARCHIVE_BENCHMARK")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && p.is_file())
        .ok_or_else(|| err("Packaged benchmark is unavailable"))?;
    let mut cmd = Command::new(exe);
    cmd.current_dir(std::env::temp_dir());
    let bytes = invoke(cmd, 256 * 1024, Duration::from_secs(75), c)?;
    let data: serde_json::Value = serde_json::from_slice(&bytes)?;
    let rows = data["results"]
        .as_array()
        .ok_or_else(|| err("Invalid benchmark report"))?;
    let mut s = String::new();
    for row in rows {
        s.push_str(&format!("{} · {} files · {} B → {} B · {} threads · {:.1}%\n   pack: {:.3} s · {:.1} MiB/s · {} KiB RSS · {:.0}% CPU\n   unpack: {:.3} s · {:.1} MiB/s · {} KiB RSS · {:.0}% CPU\n   SHA-256 manifest: {}\n",
 row["backend"].as_str().unwrap_or("?"),row["files"],row["input_bytes"],row["output_bytes"],row["threads"].as_str().unwrap_or("?"),
 row["ratio"].as_f64().unwrap_or_default()*100.,row["encoded"]["seconds"].as_f64().unwrap_or_default(),row["encoded"]["mib_per_s"].as_f64().unwrap_or_default(),row["encoded"]["peak_rss_kib"],row["encoded"]["cpu_percent"].as_f64().unwrap_or_default(),row["decoded"]["seconds"].as_f64().unwrap_or_default(),row["decoded"]["mib_per_s"].as_f64().unwrap_or_default(),row["decoded"]["peak_rss_kib"],row["decoded"]["cpu_percent"].as_f64().unwrap_or_default(),row["sha256_manifest"].as_str().unwrap_or("?")));
    }
    Ok(s)
}
