//! One bounded JSON request per invocation; no filesystem, network or process APIs.
use std::io::{self, Read, Write};
use std::process::ExitCode;
const MAX_INPUT: u64 = 32 * 1024 * 1024;
fn main() -> ExitCode {
    if std::env::args_os().len() != 1 {
        eprintln!("usage: mosaic-updater-core < request.json");
        return ExitCode::from(2);
    }
    let mut raw = Vec::new();
    if io::stdin()
        .lock()
        .take(MAX_INPUT + 1)
        .read_to_end(&mut raw)
        .is_err()
        || raw.len() as u64 > MAX_INPUT
    {
        eprintln!("input exceeds the limit or is unreadable");
        return ExitCode::FAILURE;
    }
    let result = serde_json::from_slice(&raw)
        .map_err(|_| String::from("invalid JSON"))
        .and_then(mosaic_updater_core::evaluate);
    match result {
        Ok(v) => {
            let mut out = io::BufWriter::new(io::stdout().lock());
            if serde_json::to_writer(&mut out, &v).is_ok()
                && out.write_all(b"\n").is_ok()
                && out.flush().is_ok()
            {
                return ExitCode::SUCCESS;
            }
            eprintln!("unable to write result");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
