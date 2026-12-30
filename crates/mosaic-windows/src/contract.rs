//! Stable, argv-only interface to the NixOS scoped launcher.
use std::ffi::{OsStr, OsString};
use std::path::Path;
pub const RUNNERS: &[(&str, &str)] = &[
    ("auto", "Auto"),
    ("wineland", "Proton Wineland"),
    ("ge-proton", "GE-Proton"),
    ("wine-stable", "Wine Stable"),
    ("wine-staging", "Wine Staging"),
];
pub fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, c)| {
            if [8, 13, 18, 23].contains(&i) {
                c == b'-'
            } else {
                c.is_ascii_digit() || (b'a'..=b'f').contains(&c)
            }
        })
}
pub fn supported(p: &Path) -> bool {
    p.extension().and_then(OsStr::to_str).is_some_and(|s| {
        ["exe", "msi", "msp", "lnk", "reg", "bat", "cmd"]
            .iter()
            .any(|e| s.eq_ignore_ascii_case(e))
    })
}
pub fn launch(
    path: &Path,
    install: bool,
    runner: &str,
    env: Option<&str>,
) -> Result<Vec<OsString>, String> {
    if !supported(path) || !path.is_absolute() {
        return Err("Expected local Windows file".into());
    }
    if !RUNNERS.iter().any(|(id, _)| *id == runner) {
        return Err("Unknown runner".into());
    }
    let mut args = vec!["--confirm".into(), "--runner".into(), runner.into()];
    if install {
        args.push("--install".into());
    }
    if let Some(id) = env {
        if !uuid(id) {
            return Err("Invalid environment ID".into());
        }
        args.extend(["--environment".into(), id.into()]);
    }
    args.extend(["--".into(), path.as_os_str().to_owned()]);
    Ok(args)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uuid_validation() {
        assert!(uuid("6e1ca3cf-f58d-4027-8fd5-d99404cad1ba"));
        assert!(!uuid("6E1ca3cf-f58d-4027-8fd5-d99404cad1ba"));
        assert!(!uuid("6e1ca3cf/f58d-4027-8fd5-d99404cad1ba"));
    }
    #[test]
    fn formats_and_path() {
        for e in ["EXE", "Msi", "MSP", "LNK", "Reg", "bAt", "CMD"] {
            assert!(supported(&Path::new("x").with_extension(e)));
        }
        assert!(!supported(Path::new("x.msi.zip")));
    }
    #[test]
    fn argv_preserves_unicode_and_spaces() {
        let path = Path::new("/tmp/путь с пробелами/--name.exe");
        let args = launch(path, true, "wineland", None).unwrap();
        assert_eq!(args.last().unwrap(), path.as_os_str());
        assert_eq!(args[args.len() - 2], "--");
        assert!(args.contains(&"--confirm".into()));
        assert!(args.contains(&"--install".into()));
    }
    #[test]
    fn no_unknown_runner_or_env() {
        assert!(launch(Path::new("/x.exe"), false, "/bin/sh", None).is_err());
        assert!(launch(Path::new("/x.exe"), false, "auto", Some("../env")).is_err());
    }
}
