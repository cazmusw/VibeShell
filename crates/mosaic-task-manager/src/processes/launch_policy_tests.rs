use super::*;
use crate::processes::{Identity, ProcessFiles};
fn id(pid: u32) -> Identity {
    Identity::from(&ProcessFiles::open(pid as i32).unwrap().stat().unwrap())
}
#[test]
fn live_policy_operates_only_on_a_retained_child_and_never_its_reused_pid() {
    if process::getuid().as_raw() == 0 {
        return;
    }
    let mut outsider = Command::new("sleep").arg("4").spawn().unwrap();
    let other = id(outsider.id());
    assert!(managed_policy(other).is_err());
    assert!(set_managed_policy(other, Some(19), None).is_err());
    assert!(outsider.try_wait().unwrap().is_none());
    outsider.kill().unwrap();
    outsider.wait().unwrap();
    let me = process::getpriority_process(None).unwrap();
    let mine = sched_getaffinity(None).unwrap();
    let n = (0..CpuSet::MAX_CPU)
        .find(|i| mine.is_set(*i))
        .unwrap()
        .to_string();
    let pid = launch_task(&["sleep".into(), "4".into()], None, None, None).unwrap();
    let child = id(pid);
    let stale = Identity {
        start_time: child.start_time.wrapping_add(1),
        ..child
    };
    assert!(set_managed_policy(stale, Some(19), None).is_err());
    let level = (me + 1).min(19);
    assert_eq!(managed_policy(child).unwrap().0, me);
    set_managed_policy(child, Some(level), None).unwrap();
    set_managed_policy(child, None, Some(&n)).unwrap();
    assert_eq!(managed_policy(child).unwrap(), (level, n));
    assert!(set_managed_policy(child, None, Some("500000")).is_err());
    assert_eq!(process::getpriority_process(None).unwrap(), me);
    assert_eq!(sched_getaffinity(None).unwrap(), mine);
    crate::processes::control::terminate(child, false).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while managed_policy(child).is_ok() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(set_managed_policy(child, Some(19), None).is_err());
}
#[test]
fn elevated_dialog_preserves_literal_arguments_and_refuses_ambiguous_targets() {
    // Nix's isolated builder has no FHS /usr/bin/true. Resolve an installed test
    // input from the build environment; it is inspected, never executed as root.
    let executable = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|p| p.join("true"))
        .find(|p| p.is_file())
        .expect("coreutils test input");
    let args = [
        executable.as_os_str().to_owned(),
        "two words; $(literal)".into(),
    ];
    let actual = validated_elevated_target(&args);
    // Restricted build namespaces may deliberately map host root to nobody. They
    // must not be accepted as an authorization environment. On a normal system,
    // verify the actual installed multicall executable without executing it.
    let trusted_namespace = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata("/").unwrap())
        == 0
        && std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&executable).unwrap()) == 0;
    if !trusted_namespace {
        assert_eq!(actual.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    } else {
        let checked = actual.unwrap();
        assert_eq!(
            checked[0],
            executable.as_os_str(),
            "preserve a multicall program’s explicit argv[0]"
        );
        assert_eq!(checked[1], args[1]);
    }
    for value in ["", "true", "--user", "/not/an/installed/program"] {
        assert!(validated_elevated_target(&[value.into()]).is_err());
    }
    assert!(
        validated_elevated_target(&[args[0].clone(), "foo\nDo something else".into()]).is_err()
    );
    assert!(validated_elevated_target(&[args[0].clone(), "right\u{202e}left".into()]).is_err());
}
#[test]
fn inherited_auto_reaping_disables_live_pid_scheduling() {
    if process::getuid().as_raw() == 0 {
        return;
    }
    let fixture = "processes::launch::policy_tests::fixture_ignored_sigchld";
    // Only the disposable test process inherits this signal disposition. No session
    // signal configuration, privileged program, or existing process is touched.
    // Dash resets an explicitly ignored CHLD on exec; Bash preserves it.
    let out = Command::new("bash")
        .args([
            "--noprofile",
            "--norc",
            "-c",
            "trap '' CHLD; exec \"$1\" --exact \"$2\" --nocapture",
            "mosaic-private-child",
        ])
        .arg(std::env::current_exe().unwrap())
        .arg(fixture)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("ignored-sigchld-refused"));
}
#[test]
fn fixture_ignored_sigchld() {
    if !std::env::args().any(|a| a == "processes::launch::policy_tests::fixture_ignored_sigchld") {
        return;
    }
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let ignored = status
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))
        .unwrap();
    let mask = u64::from_str_radix(ignored.trim(), 16).unwrap();
    assert_ne!(
        mask & (1u64 << (rustix::process::Signal::CHILD.as_raw() - 1)),
        0,
        "fixture requires an explicitly ignored SIGCHLD"
    );
    let pid = launch_task(&["sleep".into(), "0.4".into()], None, None, None).unwrap();
    let target = id(pid);
    assert!(!is_managed(target));
    assert_eq!(
        set_managed_policy(target, Some(19), None)
            .unwrap_err()
            .kind(),
        io::ErrorKind::Unsupported
    );
    println!("ignored-sigchld-refused");
}
