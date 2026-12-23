use mosaic_shell_tools::diagnostics::Journal;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "mosaic-journal-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn bounds_retention_and_keeps_private_modes() {
    let dir = Directory::new();
    let path = dir.0.join("mosaic");
    let journal = Journal::open(path.clone(), 256);
    for index in 0..70 {
        // An unrelated parallel CLI test can briefly inherit a locked descriptor
        // between fork and exec. Contention is an explicitly supported journal result.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        loop {
            match journal.record("files", "open_failed", index) {
                Ok(()) => break,
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        && std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(2))
                }
                Err(e) => panic!("write to private test journal failed: {e}"),
            }
        }
    }
    let lines = journal.recent(3).unwrap();
    assert_eq!(lines.len(), 3);
    assert!(lines.last().unwrap().ends_with("\tfiles\topen_failed\t69"));
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o700
    );
    for name in ["events.log", "events.log.1"] {
        let meta = fs::metadata(path.join(name)).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert!(meta.len() <= 256);
    }
}

#[test]
fn refuses_unstructured_text_and_leaves_symlink_target_alone() {
    let dir = Directory::new();
    let path = dir.0.join("mosaic");
    let journal = Journal::open(path.clone(), 256);
    journal.record("files", "open_failed", 4).unwrap();
    assert!(journal.record("files", "/home/private", 0).is_err());
    let other = dir.0.join("outside");
    fs::write(&other, "private").unwrap();
    fs::remove_file(path.join("events.log")).unwrap();
    symlink(&other, path.join("events.log")).unwrap();
    assert!(journal.record("files", "open_failed", 4).is_err());
    assert_eq!(fs::read_to_string(other).unwrap(), "private");
}

#[test]
fn session_cli_writes_and_reads_the_isolated_xdg_journal() {
    let dir = Directory::new();
    let root = dir.0.canonicalize().unwrap();
    let state = root.join("state");
    let home = root.join("home");
    let log = state.join("mosaic").join("events.log");
    let shellctl = |args: &[&str]| {
        let result = Command::new(env!("CARGO_BIN_EXE_shellctl"))
            .args(args)
            .env_clear()
            .env("XDG_STATE_HOME", &state)
            .env("HOME", &home)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "shellctl {args:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    };

    assert_eq!(
        shellctl(&["logs", "--path"]),
        format!("{}\n", log.display()).into_bytes()
    );
    assert!(shellctl(&["logs"]).is_empty());
    assert!(!log.exists());

    shellctl(&["__session-event", "start", "0"]);
    shellctl(&["__session-event", "ui_exit", "23"]);
    let stored = fs::read(&log).unwrap();
    assert_eq!(shellctl(&["logs"]), stored);
    let text = String::from_utf8(stored).unwrap();
    let events: Vec<_> = text
        .lines()
        .map(|line| line.splitn(4, '\t').nth(3).unwrap())
        .collect();
    assert_eq!(events, ["session\tstart\t0", "session\tui_exit\t23"]);
    assert!(!home.exists(), "XDG state must take precedence over HOME");
}
