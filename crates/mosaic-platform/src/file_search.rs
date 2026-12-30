use std::{
    collections::HashSet,
    ffi::{OsStr, OsString},
    fs,
    os::unix::{ffi::OsStringExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const LIMIT: usize = 200;

struct Frame {
    entries: fs::ReadDir,
    identity: (u64, u64),
}

fn frame(path: &Path) -> Option<Frame> {
    let stat = fs::symlink_metadata(path).ok()?;
    if !stat.is_dir() {
        return None;
    }
    Some(Frame {
        entries: fs::read_dir(path).ok()?,
        identity: (stat.dev(), stat.ino()),
    })
}

// Linux encodes these four characters in mountinfo; filenames need not be UTF-8.
fn mount_path(field: &[u8]) -> PathBuf {
    let mut bytes = Vec::with_capacity(field.len());
    let mut rest = field;
    while let Some((&byte, tail)) = rest.split_first() {
        if byte == b'\\' {
            let code = match tail.get(..3) {
                Some(b"040") => Some(b' '),
                Some(b"011") => Some(b'\t'),
                Some(b"012") => Some(b'\n'),
                Some(b"134") => Some(b'\\'),
                _ => None,
            };
            if let Some(decoded) = code {
                bytes.push(decoded);
                rest = &tail[3..];
                continue;
            }
        }
        bytes.push(byte);
        rest = tail;
    }
    OsString::from_vec(bytes).into()
}

fn excluded_mounts(raw: &[u8]) -> HashSet<PathBuf> {
    let mut excluded = HashSet::new();
    for line in raw.split(|b| *b == b'\n') {
        let mut fields = line.split(|b| *b == b' ');
        let Some(mount) = fields.nth(4) else { continue };
        if !fields.any(|f| f == b"-") {
            continue;
        }
        let Some(kind) = fields.next() else { continue };
        if matches!(
            kind,
            b"proc"
                | b"sysfs"
                | b"devtmpfs"
                | b"devpts"
                | b"cgroup"
                | b"cgroup2"
                | b"debugfs"
                | b"tracefs"
                | b"securityfs"
                | b"configfs"
                | b"bpf"
                | b"pstore"
                | b"mqueue"
                | b"autofs"
                | b"rpc_pipefs"
                | b"nfs"
                | b"nfs4"
                | b"cifs"
                | b"smb3"
                | b"ceph"
                | b"afs"
                | b"9p"
                | b"fuse.sshfs"
                | b"fuse.rclone"
                | b"fuse.gvfsd-fuse"
                | b"fuse.portal"
        ) {
            excluded.insert(mount_path(mount));
        }
    }
    excluded
}

/// Search names in accessible local folders, without following symlinks. Interleave
/// HOME and the rest of the filesystem so a busy HOME cannot take all result slots.
/// Returns true when the result limit is reached, not when the caller stops or cancels.
pub fn search_names(
    root: &Path,
    home: Option<&Path>,
    hidden: bool,
    cancel: &AtomicBool,
    mut matches: impl FnMut(&OsStr) -> bool,
    mut found: impl FnMut(PathBuf) -> bool,
) -> bool {
    if cancel.load(Ordering::Relaxed) {
        return false;
    }
    let mut excluded = if root == Path::new("/") {
        fs::read("/proc/self/mountinfo")
            .map_or_else(|_| HashSet::new(), |raw| excluded_mounts(&raw))
    } else {
        HashSet::new()
    };
    excluded.extend(["dev", "proc", "sys"].map(|p| root.join(p)));
    let home = home.filter(|p| {
        *p != root && p.starts_with(root) && !p.ancestors().any(|a| excluded.contains(a))
    });
    let mut walks = [
        home.and_then(frame).into_iter().collect::<Vec<_>>(),
        frame(root).into_iter().collect(),
    ];
    let mut count = 0;
    while walks.iter().any(|walk| !walk.is_empty()) {
        for (i, walk) in walks.iter_mut().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            let Some(top) = walk.last_mut() else { continue };
            let Some(entry) = top.entries.next() else {
                walk.pop();
                continue;
            };
            let Ok(entry) = entry else { continue };
            let name = entry.file_name();
            if !hidden && name.as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let path = entry.path();
            if excluded.contains(&path) {
                continue;
            }
            if !(i == 1 && home == Some(path.as_path()))
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
                && let Some(next) = frame(&path)
                // A bind mount can point at an ancestor even though it is not a symlink.
                && !walk.iter().any(|ancestor| ancestor.identity == next.identity)
            {
                walk.push(next);
            }
            if matches(&name) {
                if !found(path) {
                    return false;
                }
                count += 1;
                if count == LIMIT {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct Directory(PathBuf);

    impl Directory {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "mosaic-file-search-{}-{}",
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
    fn visits_home_first_without_repeating_it_from_root() {
        let root = Directory::new();
        let home = root.0.join("home");
        let sibling = root.0.join("sibling");
        for directory in [&home, &sibling] {
            fs::create_dir(directory).unwrap();
            fs::write(directory.join("hit"), b"").unwrap();
        }
        let cancel = AtomicBool::new(false);
        let mut results = Vec::new();
        assert!(!search_names(
            &root.0,
            Some(&home),
            false,
            &cancel,
            |name| name == OsStr::new("hit"),
            |path| {
                results.push(path);
                true
            },
        ));
        assert_eq!(results, [home.join("hit"), sibling.join("hit")]);
    }

    #[test]
    fn visits_matches_beyond_the_first_two_hundred_without_truncating() {
        let root = Directory::new();
        for index in 0..517 {
            fs::write(root.0.join(index.to_string()), b"").unwrap();
        }
        let cancel = AtomicBool::new(false);
        let mut accepted = 0;
        assert!(!search_names(
            &root.0,
            None,
            false,
            &cancel,
            |_| true,
            |_| {
                accepted += 1;
                true
            },
        ));
        assert_eq!(accepted, 517);
        assert!(!search_names(
            &root.0,
            None,
            false,
            &cancel,
            |_| true,
            |_| false,
        ));
    }
    #[test]
    fn a_home_equal_to_the_filesystem_root_is_not_searched_twice() {
        let root = Directory::new();
        fs::write(root.0.join("unique"), b"").unwrap();
        let mut results = Vec::new();
        search_names(
            &root.0,
            Some(&root.0),
            false,
            &AtomicBool::new(false),
            |_| true,
            |path| {
                results.push(path);
                true
            },
        );
        assert_eq!(results, [root.0.join("unique")]);
    }

    #[test]
    fn enough_matches_in_home_do_not_starve_other_top_level_folders() {
        let root = Directory::new();
        let home = root.0.join("home");
        fs::create_dir(&home).unwrap();
        for n in 0..=200 {
            fs::write(home.join(format!("hit-{n}")), b"").unwrap();
        }
        let outside_home = root.0.join("hit-outside");
        fs::write(&outside_home, b"").unwrap();
        let mut results = Vec::new();
        assert!(!search_names(
            &root.0,
            Some(&home),
            false,
            &AtomicBool::new(false),
            |name| name.as_encoded_bytes().starts_with(b"hit"),
            |path| {
                results.push(path);
                true
            }
        ));
        assert!(results.contains(&outside_home));
    }
    #[test]
    fn mount_policy_skips_pseudo_and_remote_but_keeps_local_volumes() {
        let raw = b"10 1 8:1 / / rw - ext4 /dev/a rw\n11 1 0:1 / /odd/proc rw - proc proc rw\n12 1 0:2 / /mnt/Work\\040Drive rw shared:1 - nfs4 host:/path rw\n13 1 8:2 / /run/media/local rw - btrfs /dev/b rw\n14 1 0:3 / /mnt/auto rw - autofs systemd rw\n";
        let paths = excluded_mounts(raw);
        assert!(paths.contains(Path::new("/odd/proc")));
        assert!(paths.contains(Path::new("/mnt/Work Drive")));
        assert!(paths.contains(Path::new("/mnt/auto")));
        assert!(!paths.contains(Path::new("/run/media/local")) && !paths.contains(Path::new("/")));
    }
}
