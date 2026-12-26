//! Prepare the exact argv shown for authorization. No shell, PATH, cwd, or inherited
//! priority settings; Polkit's registered graphical agent handles authentication.
use super::invalid;
use std::{
    ffi::OsString,
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
fn restricted() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "Select a system-installed executable from a protected directory",
    )
}
fn secure_dir(m: &fs::Metadata) -> bool {
    m.uid() == 0 && m.is_dir() && (m.mode() & 0o022 == 0 || m.mode() & 0o1000 != 0)
}
fn parts(p: &Path) -> std::collections::VecDeque<OsString> {
    p.components()
        .filter_map(|c| match c {
            std::path::Component::Normal(v) => Some(v.to_owned()),
            std::path::Component::ParentDir => Some("..".into()),
            _ => None,
        })
        .collect()
}
fn installed(p: &Path) -> io::Result<PathBuf> {
    if !p.is_absolute() {
        return Err(invalid(
            "Enter the absolute path of an installed executable",
        ));
    }
    let mut at = PathBuf::from("/");
    if !secure_dir(&fs::metadata(&at)?) {
        return Err(restricted());
    }
    let mut pending = parts(p);
    let mut links = 0;
    while let Some(piece) = pending.pop_front() {
        if piece == ".." {
            at.pop();
            continue;
        }
        at.push(piece);
        let m = fs::symlink_metadata(&at)?;
        if m.uid() != 0 {
            return Err(restricted());
        }
        if m.is_symlink() {
            links += 1;
            if links > 40 {
                return Err(invalid("Too many symbolic links"));
            }
            let dest = fs::read_link(&at)?;
            if dest.is_absolute() {
                at = PathBuf::from("/");
            } else {
                at.pop();
            }
            let mut prefix = parts(&dest);
            prefix.append(&mut pending);
            pending = prefix;
            continue;
        }
        if pending.is_empty() {
            if m.is_file() && m.mode() & 0o111 != 0 && m.mode() & 0o022 == 0 {
                return Ok(p.to_owned());
            }
            return Err(restricted());
        }
        if !secure_dir(&m) {
            return Err(restricted());
        }
    }
    Err(invalid("An executable file is required"))
}
pub(super) fn validated_elevated_target(argv: &[OsString]) -> io::Result<Vec<OsString>> {
    let displayable = |arg: &OsString| {
        arg.to_str().is_some_and(|s|s.chars().all(|c| !c.is_control() && !matches!(c,'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')))
    };
    if argv.is_empty()
        || argv.len() > 128
        || argv.iter().map(|a| a.len()).sum::<usize>() > 16_384
        || !argv.iter().all(displayable)
    {
        return Err(invalid("Invalid command or undisplayable argument"));
    }
    let mut args = argv.to_vec();
    args[0] = installed(Path::new(&args[0]))?.into_os_string();
    Ok(args)
}
pub fn elevated_argv(argv: &[OsString]) -> io::Result<Vec<OsString>> {
    if rustix::process::getuid().as_raw() == 0
        || rustix::process::getuid() != rustix::process::geteuid()
        || rustix::process::getgid() != rustix::process::getegid()
    {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
    }
    let target = validated_elevated_target(argv)?;
    let pkexec = ["/run/wrappers/bin/pkexec", "/usr/bin/pkexec", "/bin/pkexec"]
        .into_iter()
        .map(Path::new)
        .find(|p| p.is_file())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Polkit pkexec is not installed"))?;
    let mut args = vec![
        installed(pkexec)?.into_os_string(),
        "--disable-internal-agent".into(),
    ];
    args.extend(target);
    Ok(args)
}
