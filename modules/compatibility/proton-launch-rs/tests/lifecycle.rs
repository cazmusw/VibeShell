use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread::{self, sleep},
    time::{Duration, Instant},
};
use tempfile::TempDir;
const BIN: &str = env!("CARGO_BIN_EXE_mosaic-proton-launch");
struct Fixture {
    dir: TempDir,
    sh: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let sh = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|p| p.join("sh"))
            .find(|p| p.is_file())
            .unwrap();
        let f = Self {
            dir: tempfile::tempdir().unwrap(),
            sh,
        };
        f.script(
            "priv",
            r#"[ "$1" = "--no-new-privs" ] && [ "$2" = "--" ] || exit 92; shift 2; exec "$@""#,
        );
        f.script(
            "systemd-run",
            r#"for a do case "$a" in --unit=*) unit=${a#--unit=};; esac; done
while [ "$1" != "--" ]; do shift; done; shift
echo "$$" > "$XDG_DATA_HOME/$unit"; exec "$@""#,
        );
        f.script(
            "systemctl",
            r#"for unit do :; done
[ -f "$XDG_DATA_HOME/$unit" ] || exit 3
read -r pid < "$XDG_DATA_HOME/$unit"
kill -0 "$pid" 2>/dev/null || exit 3
[ "$2" != "stop" ] || kill -TERM "$pid""#,
        );
        f.script("umu",r#"printf '%s\n' "$PWD" "$WINEPREFIX" "$PROTONPATH" "$1" > "$1.started"; [ "$PROTONPATH" = "/fixture/proton" ] || exit 91
if [ -n "${HOLD:-}" ]; then read -r line || :; fi"#);
        f.script("special",r#"printf '%s\n' "$WINEPREFIX" "$JAVA_TOOL_OPTIONS" "$WINEDLLOVERRIDES" "$1" > "$1.special""#);
        f
    }
    fn at(&self, p: &str) -> PathBuf {
        self.dir.path().join(p)
    }
    fn script(&self, name: &str, body: &str) {
        let p = self.at(name);
        fs::write(&p, format!("#!{}\n{}\n", self.sh.display(), body)).unwrap();
        fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fn exe(&self, n: &str) -> PathBuf {
        let p = self.at(n);
        fs::write(&p, b"").unwrap();
        p
    }
    fn cmd(&self, exe: &Path, flags: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.env_clear()
            .env("PATH", "/no-interpreters")
            .env("XDG_DATA_HOME", self.at("data"))
            .args([
                self.at("priv"),
                self.at("umu"),
                "/fixture/proton".into(),
                self.at("systemd-run"),
                self.at("systemctl"),
            ])
            .args(flags)
            .arg("--")
            .arg(exe);
        c
    }
    fn hold(&self, exe: &Path) -> Child {
        let c = self
            .cmd(exe, &[])
            .env("HOLD", "yes")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let m = format!("{}.started", exe.display());
        let until = Instant::now() + Duration::from_secs(3);
        while !Path::new(&m).exists() && Instant::now() < until {
            sleep(Duration::from_millis(10));
        }
        assert!(Path::new(&m).exists());
        // A visible child alone does not mean the start/stop critical section has ended.
        let op = fs::File::open(
            self.at("data/mosaic-shell/windows-proton/.locks")
                .join(format!("{}.launch", mosaic_proton_launch::legacy_key(exe))),
        )
        .unwrap();
        loop {
            match op.try_lock() {
                Ok(()) => break,
                Err(fs::TryLockError::WouldBlock) if Instant::now() < until => {
                    sleep(Duration::from_millis(5))
                }
                other => panic!("operation lock: {other:?}"),
            }
        }
        c
    }
}
#[test]
fn literal_path_cwd_prefix_and_argparse_separator() {
    let f = Fixture::new();
    let exe = f.exe("Program $(false); Ω.EXE");
    let out = f.cmd(&exe, &[]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let s = fs::read_to_string(format!("{}.started", exe.display())).unwrap();
    let lines: Vec<_> = s.lines().collect();
    assert_eq!(Path::new(lines[0]), f.dir.path());
    assert_eq!(lines[3], exe.to_str().unwrap());
    assert_eq!(Path::new(lines[1]).file_name().unwrap().len(), 64);
    assert_eq!(lines[2], "/fixture/proton");
}
#[test]
fn special_launchers_keep_wine_prefix_and_java_policy() {
    let f = Fixture::new();
    for (n, flag) in [
        ("LoliLand.exe", "--wine"),
        ("Claude Setup.exe", "--claude-installer"),
    ] {
        let exe = f.exe(n);
        let out = f
            .cmd(&exe, &[flag, f.at("special").to_str().unwrap()])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let s = fs::read_to_string(format!("{}.special", exe.display())).unwrap();
        assert!(s.contains("/windows-wine/"));
        assert_eq!(s.contains("jdk.net.unixdomain"), n == "LoliLand.exe");
        assert_eq!(s.contains("mscoree,mshtml="), n == "LoliLand.exe");
    }
}
#[test]
fn locks_canonical_duplicate_other_and_restart() {
    let f = Fixture::new();
    let exe = f.exe("a.exe");
    let other = f.exe("b.exe");
    let alias = f.at("alias.exe");
    std::os::unix::fs::symlink(&exe, &alias).unwrap();
    let mut a = f.hold(&exe);
    let mut b = f.hold(&other);
    let out = f.cmd(&alias, &[]).output().unwrap();
    assert_eq!(out.status.code(), Some(75));
    assert!(b.try_wait().unwrap().is_none());
    let out = f.cmd(&alias, &["--restart"]).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(a.wait().unwrap().success());
    assert!(b.try_wait().unwrap().is_none());
    drop(b.stdin.take());
    assert!(b.wait().unwrap().success());
}
#[test]
fn incompatible_lock_or_manager_stops_without_execution() {
    let f = Fixture::new();
    let exe = f.exe("no-side-effects.exe");
    f.script("systemctl", "exit 5");
    let out = f.cmd(&exe, &[]).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Cannot verify"));
    assert!(!f.at("no-side-effects.exe.started").exists());
    let key = mosaic_proton_launch::legacy_key(&exe);
    let dir = f.at("data/mosaic-shell/windows-proton/.locks");
    let op = fs::File::open(dir.join(format!("{key}.launch"))).unwrap();
    op.lock().unwrap();
    let out = f.cmd(&exe, &["--restart"]).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("still starting or stopping"));
    drop(op);
    fs::remove_file(dir.join(&key)).unwrap();
    let outside = f.exe("untouched.txt");
    fs::write(&outside, b"keep").unwrap();
    std::os::unix::fs::symlink(&outside, dir.join(&key)).unwrap();
    let out = f.cmd(&exe, &[]).output().unwrap();
    assert!(!out.status.success());
    assert_eq!(fs::read(outside).unwrap(), b"keep");
    assert!(!f.at("no-side-effects.exe.started").exists());
}
#[test]
fn raw_mode_never_claims_to_handle_catalog_operations() {
    let f = Fixture::new();
    let exe = f.exe("skip.exe");
    for flags in [
        &["--managed"][..],
        &["--install"][..],
        &["--retire-id", "abcd"][..],
    ] {
        let out = f.cmd(&exe, flags).output().unwrap();
        assert!(!out.status.success());
        assert!(!f.at("data").exists());
    }
}
fn tools_for(f: &Fixture) -> mosaic_proton_launch::Tools {
    mosaic_proton_launch::Tools {
        setpriv: f.at("priv"),
        umu: f.at("umu"),
        ge_proton: f.at("GE"),
        systemd_run: f.at("systemd-run"),
        systemctl: f.at("systemctl"),
        wine: Some(f.at("special")),
        wine_staging: Some(f.at("staging")),
        claude_installer: Some(f.at("claude")),
        wineland: Some(f.at("wineland")),
    }
}
#[test]
fn choose_explicit_persisted_and_auto_runners_exactly_once() {
    use mosaic_proton_launch::{profile::Family::*, Runner};
    let f = Fixture::new();
    let exe = f.exe("app.exe");
    let tools = tools_for(&f);
    fs::create_dir(f.at("GE")).unwrap();
    f.exe("GE/proton");
    assert!(matches!(tools.select(Auto,None,&exe).unwrap(), Runner::Proton(p) if p==f.at("GE")));
    fs::create_dir(f.at("wineland")).unwrap();
    f.exe("wineland/proton");
    assert!(
        matches!(tools.select(Auto,None,&exe).unwrap(), Runner::Proton(p) if p==f.at("wineland"))
    );
    assert!(
        matches!(tools.select(Auto,Some(GeProton),&exe).unwrap(), Runner::Proton(p) if p==f.at("GE"))
    );
    assert!(
        matches!(tools.select(WineStable,None,&exe).unwrap(), Runner::Wine(p) if p==f.at("special"))
    );
    assert!(tools.select(WineStaging, None, &exe).is_err());
    f.exe("staging");
    assert!(
        matches!(tools.select(WineStaging,Some(GeProton),&exe).unwrap(), Runner::Wine(p) if p==f.at("staging"))
    );
    let special = f.exe("Claude Setup.exe");
    assert!(tools.select(Auto, None, &special).is_err());
    f.exe("claude");
    assert!(
        matches!(tools.select(Auto,None,&special).unwrap(), Runner::Wine(p) if p==f.at("claude"))
    );
    assert!(
        matches!(tools.select(GeProton,None,&special).unwrap(),Runner::Proton(p) if p==f.at("GE"))
    );
}
#[test]
fn validated_profile_preserves_argv_and_rejects_untrusted_env_or_types() {
    use mosaic_proton_launch::profile::Profile;
    for invalid in [
        r#"{"display":"other"}"#,
        r#"{"environment":{"LD_PRELOAD":"anything"}}"#,
        r#"{"desktop":"640x480;cmd"}"#,
        r#"{"arguments":["a\u0000b"]}"#,
        r#"{"cwd":"relative"}"#,
        r#"{"version":"11"}"#,
        r#"{"scale":192}"#,
        r#"{"runner":null}"#,
    ] {
        assert!(Profile::parse(invalid).is_err(), "{invalid}");
    }
    let profile = Profile::parse(
        r#"{"runner":"wine-staging","desktop":"1920x1080","arguments":["/v:a b","$(echo)"]}"#,
    )
    .unwrap();
    let original = vec!["C:\\literal ; β.exe".into()];
    assert_eq!(
        profile.arguments(original.clone(), false, false),
        vec![
            "explorer",
            "/desktop=Mosaic,1920x1080",
            "C:\\literal ; β.exe",
            "/v:a b",
            "$(echo)"
        ]
    );
    assert_eq!(
        profile.arguments(original.clone(), true, false),
        vec![
            "explorer",
            "/desktop=Mosaic,1920x1080",
            "C:\\literal ; β.exe"
        ]
    );
    assert_eq!(profile.arguments(original.clone(), false, true), original);
}
#[test]
fn managed_plan_holds_lock_until_scope_dies_and_propagates_exit() {
    use mosaic_proton_launch::{launch_locked, profile::Profile, Launch, Runner};
    let f = Fixture::new();
    fs::create_dir(f.at("private")).unwrap();
    fs::set_permissions(f.at("private"), fs::Permissions::from_mode(0o700)).unwrap();
    // Stand in for a known user scope: child runner finishes, kernel flock stays
    // busy while the independent manager still reports a descendant.
    f.script("systemctl",r#"case "$2" in is-active) [ -f "${0%/*}/descendant" ] && exit 0 || exit 3;; *) exit 5;; esac"#);
    f.script(
        "systemd-run",
        r#"while [ "$1" != "--" ]; do shift; done; shift; exec "$@""#,
    );
    f.script("special",r#"printf '%s\0' "$@" > "${0%/*}/actual"; printf '%s|%s|%s' "$WINEDEBUG" "$DISPLAY" "$PROTON_ENABLE_WAYLAND" > "${0%/*}/effective"; : > "${0%/*}/descendant"; exit 19"#);
    let plan = Launch {
        exe: f.at("game.exe"),
        prefix: f.at("private"),
        lock_dir: f.at("private"),
        key: "00000000-0000-4000-8000-000000000001".into(),
        argv: vec!["argument with space".into(), "Ω;$(false)".into()],
        cwd: f.dir.path().into(),
        profile: Profile::parse(r#"{"display":"wayland","logging":"quiet"}"#).unwrap(),
        runner: Runner::Wine(f.at("special")),
        restart: false,
        wait_for_descendants: true,
    };
    let t = tools_for(&f);
    let marker = f.at("descendant");
    let key = plan.key.clone();
    let guard_dir = f.at("private");
    thread::scope(|s| {
        let job = s.spawn(|| launch_locked(&t, &plan).map_err(|e| e.to_string()));
        let until = Instant::now() + Duration::from_secs(3);
        while !marker.exists() && Instant::now() < until {
            sleep(Duration::from_millis(10));
        }
        assert!(marker.exists());
        let op = fs::File::open(guard_dir.join(format!("{key}.launch"))).unwrap();
        loop {
            if op.try_lock().is_ok() {
                break;
            }
            assert!(Instant::now() < until);
            sleep(Duration::from_millis(10));
        }
        drop(op);
        assert!(!job.is_finished());
        assert!(matches!(
            fs::File::open(guard_dir.join(key)).unwrap().try_lock(),
            Err(fs::TryLockError::WouldBlock)
        ));
        fs::remove_file(marker).unwrap();
        assert_eq!(job.join().unwrap().unwrap(), 19);
    });
    assert_eq!(
        fs::read(f.at("actual")).unwrap(),
        "argument with space\0Ω;$(false)\0".as_bytes()
    );
    assert_eq!(fs::read_to_string(f.at("effective")).unwrap(), "-all||1");
}
