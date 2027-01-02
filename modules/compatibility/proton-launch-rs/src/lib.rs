//! Native Linux launch engine. Catalog transactions, consent, prefix lookup and
//! maintenance-plan revalidation are the caller's responsibility.
pub mod profile;
pub mod scope_guard;
use profile::{Family, Profile};
use sha2::{Digest, Sha256};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{self, DirBuilder, File, OpenOptions, TryLockError},
    io,
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
        process::ExitStatusExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn fail<T>(s: &str) -> Result<T> {
    Err(s.into())
}
pub fn require_user() -> Result<()> {
    // SAFETY: Linux getuid/geteuid take no pointers and do not mutate memory.
    if unsafe { libc::getuid() == 0 || libc::geteuid() == 0 || libc::getuid() != libc::geteuid() } {
        return fail("Launch Windows applications as a regular user");
    }
    Ok(())
}
pub struct Tools {
    pub setpriv: PathBuf,
    pub umu: PathBuf,
    pub ge_proton: PathBuf,
    pub systemd_run: PathBuf,
    pub systemctl: PathBuf,
    pub wine: Option<PathBuf>,
    pub wine_staging: Option<PathBuf>,
    pub claude_installer: Option<PathBuf>,
    pub wineland: Option<PathBuf>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Runner {
    Wine(PathBuf),
    Proton(PathBuf),
}
impl Tools {
    fn special(&self, exe: &Path) -> Option<&PathBuf> {
        let name = exe.file_name()?.as_bytes();
        if name.eq_ignore_ascii_case(b"loliland.exe") {
            self.wine.as_ref()
        } else if name.eq_ignore_ascii_case(b"claude setup.exe")
            || name.eq_ignore_ascii_case(b"claudesetup.exe")
        {
            self.claude_installer.as_ref()
        } else {
            None
        }
    }
    /// Apply a saved prefix family before auto-detection; explicit settings win.
    pub fn select(
        &self,
        requested: Family,
        prefix_family: Option<Family>,
        exe: &Path,
    ) -> Result<Runner> {
        let family = if requested == Family::Auto {
            if let Some(special) = self.special(exe) {
                return if special.is_file() {
                    Ok(Runner::Wine(special.clone()))
                } else {
                    fail("Special runner unavailable")
                };
            }
            prefix_family.unwrap_or(Family::Auto)
        } else {
            requested
        };
        let wine = match family {
            Family::WineStable => Some(&self.wine),
            Family::WineStaging => Some(&self.wine_staging),
            _ => None,
        };
        if let Some(w) = wine {
            return w
                .as_ref()
                .filter(|p| p.is_file())
                .cloned()
                .map(Runner::Wine)
                .ok_or("Selected Wine runner is unavailable".into());
        }
        let proton = match family {
            Family::Wineland => self.wineland.as_ref(),
            Family::Auto
                if self
                    .wineland
                    .as_ref()
                    .is_some_and(|p| p.join("proton").is_file()) =>
            {
                self.wineland.as_ref()
            }
            _ => Some(&self.ge_proton),
        };
        proton
            .filter(|p| p.join("proton").is_file())
            .cloned()
            .map(Runner::Proton)
            .ok_or("Selected Proton runner is unavailable".into())
    }
}
pub struct Launch {
    pub exe: PathBuf,
    pub prefix: PathBuf,
    pub lock_dir: PathBuf,
    pub key: String,
    pub argv: Vec<OsString>,
    pub cwd: PathBuf,
    pub profile: Profile,
    pub runner: Runner,
    pub restart: bool,
    pub wait_for_descendants: bool,
}
pub fn legacy_key(exe: &Path) -> String {
    Sha256::digest(exe.as_os_str().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn valid_key(k: &str) -> bool {
    let hex = |c: u8| c.is_ascii_digit() || (b'a'..=b'f').contains(&c);
    (k.len() == 64 && k.bytes().all(hex))
        || (k.len() == 36
            && k.bytes().enumerate().all(|(i, c)| {
                if [8, 13, 18, 23].contains(&i) {
                    c == b'-'
                } else {
                    hex(c)
                }
            }))
}
fn check_dir(p: &Path, strict: bool) -> Result<()> {
    let m = fs::symlink_metadata(p)?;
    if !m.is_dir()
        || m.uid() != unsafe { libc::getuid() }
        || m.mode() & if strict { 0o077 } else { 0o022 } != 0
    {
        return fail("Expected a user-owned application directory with safe permissions");
    }
    Ok(())
}
fn ensure_dir(p: &Path, strict: bool) -> Result<()> {
    match DirBuilder::new().mode(0o700).create(p) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    };
    check_dir(p, strict)
}
fn lock_file(dir: &Path, key: &str) -> Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(key))?;
    let m = f.metadata()?;
    if !m.is_file()
        || m.nlink() != 1
        || m.uid() != unsafe { libc::getuid() }
        || m.mode() & 0o077 != 0
    {
        return fail("Unsafe launch lock file");
    }
    Ok(f)
}
fn attempt(file: &File) -> Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(e) => Err(e.into()),
    }
}
fn status_with_timeout(mut c: Command, d: Duration) -> Result<ExitStatus> {
    let mut child = c.stdin(Stdio::null()).spawn()?;
    let deadline = Instant::now() + d;
    loop {
        if let Some(s) = child.try_wait()? {
            return Ok(s);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return fail("Timed out contacting the user service manager");
        }
        sleep(Duration::from_millis(10));
    }
}
fn scope_active(t: &Tools, unit: &str) -> Result<bool> {
    let mut c = Command::new(&t.systemctl);
    c.args(["--user", "is-active", "--quiet", unit]);
    match status_with_timeout(c, Duration::from_secs(5))?.code() {
        Some(0) => Ok(true),
        Some(3 | 4) => Ok(false),
        _ => fail("Cannot verify the user scope; no additional launch was attempted"),
    }
}
fn start(t: &Tools, p: &Launch, unit: &str) -> Result<Child> {
    let mut c = Command::new(&t.systemd_run);
    let e = p.profile.env();
    let effective = |k: &str| e.get(k).map(OsString::from).or_else(|| env::var_os(k));
    c.envs(&e).env("WINEPREFIX", &p.prefix).current_dir(&p.cwd);
    let runner = match &p.runner {
        Runner::Wine(w) => w,
        Runner::Proton(proton) => {
            c.env("PROTONPATH", proton)
                .env("GAMEID", "umu-default")
                .env("STORE", "none");
            if effective("WAYLAND_DISPLAY").is_some_and(|s| !s.is_empty())
                && effective("DISPLAY").is_none_or(|s| s.is_empty())
                && effective("PROTON_ENABLE_WAYLAND").is_none()
            {
                c.env("PROTON_ENABLE_WAYLAND", "1");
            }
            &t.umu
        }
    };
    if p.exe
        .file_name()
        .is_some_and(|s| s.as_bytes().eq_ignore_ascii_case(b"loliland.exe"))
    {
        if matches!(p.runner, Runner::Wine(_)) && effective("WINEDLLOVERRIDES").is_none() {
            c.env("WINEDLLOVERRIDES", "mscoree,mshtml=");
        }
        let mut j = effective("JAVA_TOOL_OPTIONS").unwrap_or_default();
        if !j.is_empty() {
            j.push(" ");
        }
        j.push(r"-Djdk.net.unixdomain.tmpdir=C:\mosaic-no-unix-sockets");
        c.env("JAVA_TOOL_OPTIONS", j);
    }
    c.args([
        "--user",
        "--scope",
        "--quiet",
        "--collect",
        "--expand-environment=no",
    ])
    .arg(format!("--unit={unit}"))
    .args(["--property=TimeoutStopSec=5s", "--"])
    .arg(&t.setpriv)
    .args(["--no-new-privs", "--"])
    .arg(runner)
    .args(&p.argv);
    Ok(c.spawn()?)
}
/// Run exactly one command with the established scope and original lock namespace.
/// Never try another runner after a child has started.
pub fn launch_locked(t: &Tools, p: &Launch) -> Result<i32> {
    launch_guarded(t, p, |_, _| Ok(()), |_| Ok(()))
}
/// Managed callers revalidate their typed plan inside the same start/stop lock
/// immediately before restart or spawn, and commit status before unlocking.
pub fn launch_guarded(
    t: &Tools,
    p: &Launch,
    mut verify: impl FnMut(bool, bool) -> Result<()>,
    complete: impl FnOnce(i32) -> Result<()>,
) -> Result<i32> {
    require_user()?;
    if !valid_key(&p.key) || p.argv.is_empty() {
        return fail("Invalid launch identity or empty command");
    }
    check_dir(&p.lock_dir, true)?;
    check_dir(&p.prefix, !p.wait_for_descendants)?;
    let unit = format!("mosaic-windows-{}.scope", p.key);
    let handle = lock_file(&p.lock_dir, &p.key)?;
    let mut process = {
        let op = lock_file(&p.lock_dir, &format!("{}.launch", p.key))?;
        if !attempt(&op)? {
            return fail("The previous Windows launch is still starting or stopping.");
        }
        let mut held = attempt(&handle)?;
        let active = scope_active(t, &unit)?;
        if !held || active {
            if !p.restart {
                eprintln!("mosaic-umu-run: This Windows application is already running");
                return Ok(75);
            }
            verify(false, active)?;
            if active {
                let mut c = Command::new(&t.systemctl);
                c.args(["--user", "stop", &unit]);
                if !status_with_timeout(c, Duration::from_secs(10))?.success() {
                    return fail("Could not stop the original application scope");
                }
            }
            let end = Instant::now() + Duration::from_secs(2);
            while !held && Instant::now() < end {
                sleep(Duration::from_millis(50));
                held = attempt(&handle)?;
            }
            if !held {
                return fail("The previous Windows launch is still stopping or started with an older Mosaic launcher.");
            }
            if scope_active(t, &unit)? {
                return fail("The previous Windows scope is still active");
            }
        }
        verify(true, false)?;
        let mut child = start(t, p, &unit)?;
        let end = Instant::now() + Duration::from_secs(2);
        while child.try_wait()?.is_none() && Instant::now() < end {
            match scope_active(t, &unit) {
                Ok(true) => break,
                Ok(false) => sleep(Duration::from_millis(50)),
                Err(e) => {
                    // Already started: reap it, never kill an unrelated process or replay.
                    let _ = child.wait();
                    return Err(e);
                }
            }
        }
        child
    };
    let status = process.wait()?;
    if p.wait_for_descendants {
        while scope_active(t, &unit)? {
            sleep(Duration::from_millis(250));
        }
    }
    let code = status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(1));
    complete(code)?;
    Ok(if !p.wait_for_descendants && code == 143 {
        0
    } else {
        code
    })
}
pub fn launch_legacy(t: &Tools, path: &Path, restart: bool) -> Result<i32> {
    require_user()?;
    let exe = fs::canonicalize(path)?;
    if !exe.is_file()
        || !exe
            .extension()
            .is_some_and(|s| s.as_bytes().eq_ignore_ascii_case(b"exe"))
    {
        return fail("Choose a readable local .exe file");
    }
    File::open(&exe)?;
    let data = env::var_os("XDG_DATA_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or("Missing application data directory")?;
    if !data.is_absolute() {
        return fail("XDG_DATA_HOME must be absolute");
    }
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&data)?;
    let mosaic = data.join("mosaic-shell");
    ensure_dir(&mosaic, false)?;
    let root = mosaic.join("windows-proton");
    ensure_dir(&root, true)?;
    let key = legacy_key(&exe);
    let (prefix, runner) = if let Some(w) = t.special(&exe) {
        let r = mosaic.join("windows-wine");
        ensure_dir(&r, true)?;
        (r.join(&key), Runner::Wine(w.clone()))
    } else {
        (root.join(&key), Runner::Proton(t.ge_proton.clone()))
    };
    ensure_dir(&prefix, true)?;
    let lock_dir = root.join(".locks");
    ensure_dir(&lock_dir, true)?;
    let p = Launch {
        cwd: exe.parent().ok_or("Missing working directory")?.into(),
        argv: vec![exe.as_os_str().into()],
        exe,
        lock_dir,
        prefix,
        key,
        runner,
        restart,
        profile: Profile::default(),
        wait_for_descendants: false,
    };
    launch_locked(t, &p)
}

pub fn raw_cli(args: impl IntoIterator<Item = OsString>) -> Result<i32> {
    let mut it = args.into_iter();
    let mut pos = Vec::new();
    let mut literal = false;
    let mut restart = false;
    let mut wine = None;
    let mut claude = None;
    while let Some(a) = it.next() {
        if !literal && a == "--" {
            literal = true;
            continue;
        }
        if !literal && a == "--restart" {
            restart = true;
            continue;
        }
        if !literal && (a == "--wine" || a == "--claude-installer") {
            let path = PathBuf::from(it.next().ok_or("Expected a runner path")?);
            if a == "--wine" {
                wine = Some(path)
            } else {
                claude = Some(path)
            };
            continue;
        }
        if !literal && a.as_bytes().starts_with(b"-") {
            return fail("Unsupported option for native low-level launcher");
        }
        pos.push(a)
    }
    let [setpriv, umu, proton, systemd_run, systemctl, exe]: [OsString; 6] = pos
        .try_into()
        .map_err(|_| "Expected five runner paths and one local Windows file")?;
    let tools = Tools {
        setpriv: setpriv.into(),
        umu: umu.into(),
        ge_proton: proton.into(),
        systemd_run: systemd_run.into(),
        systemctl: systemctl.into(),
        wine,
        wine_staging: None,
        claude_installer: claude,
        wineland: None,
    };
    launch_legacy(&tools, Path::new(OsStr::new(&exe)), restart)
}
