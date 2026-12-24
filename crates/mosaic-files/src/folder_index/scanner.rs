//! Bounded descriptor-relative metadata enumeration. No file contents or recursion.
use super::{
    EntryKind, EntryMeta, Identity, MountPolicy, Reason, SCAN_BATCH_LIMIT, ScanEntry, Totals,
};
use rustix::{
    fd::{AsFd, OwnedFd},
    fs::{self, AtFlags, Dir, FileType, Mode, OFlags, ResolveFlags, StatxFlags},
    io::Errno,
};
use std::{
    ffi::OsStr,
    io,
    os::unix::ffi::OsStrExt,
    path::{Component, Path, PathBuf},
    time::{Duration, Instant},
};

const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC)
    .union(OFlags::NONBLOCK);
// Amortize SQLite B-tree writes without changing the responsive time slice.
const QUANTUM: usize = SCAN_BATCH_LIMIT;
const LINK_FD_QUANTUM: usize = 8;
const SLICE_TIME: Duration = Duration::from_millis(8);

#[derive(Clone, Debug, Eq, PartialEq)]
struct Mount {
    id: u64,
    path: PathBuf,
    fs: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct MountTable(Vec<Mount>);

fn decode_mount_path(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'\\'
            && i + 3 < input.len()
            && input[i + 1..i + 4].iter().all(|v| matches!(v, b'0'..=b'7'))
        {
            let val = u16::from(input[i + 1] - b'0') * 64
                + u16::from(input[i + 2] - b'0') * 8
                + u16::from(input[i + 3] - b'0');
            if val <= 255 {
                out.push(val as u8);
                i += 4;
                continue;
            }
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

impl MountTable {
    pub fn read() -> io::Result<Self> {
        // procfs exposes only mount topology, no contents of indexed files.
        let bytes = std::fs::read("/proc/self/mountinfo")?;
        let mut mounts = Vec::new();
        for line in bytes.split(|&v| v == b'\n') {
            let fields: Vec<_> = line.split(|&v| v == b' ').collect();
            let Some(sep) = fields.iter().position(|f| *f == b"-") else {
                continue;
            };
            if sep < 6 || sep + 1 >= fields.len() {
                continue;
            }
            let Some(id) = std::str::from_utf8(fields[0])
                .ok()
                .and_then(|s| s.parse().ok())
            else {
                continue;
            };
            let path = PathBuf::from(OsStr::from_bytes(&decode_mount_path(fields[4])));
            mounts.push(Mount {
                id,
                path,
                fs: fields[sep + 1].to_vec(),
            });
        }
        if mounts.is_empty() {
            return Err(io::Error::other("empty mount table"));
        }
        // Deepest mount wins; same-path overmounts favor newest record.
        mounts.sort_by_key(|m| (m.path.as_os_str().as_bytes().len(), m.id));
        Ok(Self(mounts))
    }
    fn at(&self, path: &Path) -> Option<&Mount> {
        self.0.iter().rev().find(|m| path.starts_with(&m.path))
    }
    fn by_id(&self, id: u64, path: &Path) -> Option<&Mount> {
        self.0.iter().find(|m| m.id == id).or_else(|| self.at(path))
    }
    pub fn is_virtual(&self, id: u64, path: &Path) -> bool {
        self.by_id(id, path).is_some_and(|m| {
            matches!(
                m.fs.as_slice(),
                b"proc"
                    | b"sysfs"
                    | b"devtmpfs"
                    | b"devpts"
                    | b"cgroup"
                    | b"cgroup2"
                    | b"securityfs"
                    | b"tracefs"
                    | b"debugfs"
                    | b"pstore"
                    | b"configfs"
                    | b"mqueue"
                    | b"bpf"
                    | b"hugetlbfs"
                    | b"rpc_pipefs"
            )
        })
    }
    pub fn is_local(&self, path: &Path) -> bool {
        self.at(path).is_some_and(|m| {
            matches!(
                m.fs.as_slice(),
                b"ext4"
                    | b"ext3"
                    | b"ext2"
                    | b"btrfs"
                    | b"xfs"
                    | b"f2fs"
                    | b"tmpfs"
                    | b"overlay"
                    | b"bcachefs"
                    | b"vfat"
                    | b"exfat"
                    | b"ntfs3"
                    | b"zfs"
            )
        })
    }
    pub fn changed_paths(&self, new: &Self) -> Vec<PathBuf> {
        let mut out: Vec<_> = self
            .0
            .iter()
            .filter(|m| !new.0.contains(m))
            .chain(new.0.iter().filter(|m| !self.0.contains(m)))
            .map(|m| m.path.clone())
            .collect();
        out.sort();
        out.dedup();
        out
    }
    fn mount_id(&self, path: &Path) -> u64 {
        self.at(path).map_or(0, |m| m.id)
    }
}

pub(super) fn open_directory(path: &Path) -> io::Result<OwnedFd> {
    let rel = path
        .strip_prefix("/")
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "absolute path required"))?;
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "unsafe directory path",
        ));
    }
    let root = fs::open("/", DIR_FLAGS, Mode::empty())?;
    if rel.as_os_str().is_empty() {
        return Ok(root);
    }
    match fs::openat2(
        &root,
        rel,
        DIR_FLAGS,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
    ) {
        Ok(fd) => Ok(fd),
        Err(Errno::NOSYS | Errno::INVAL) => {
            // Old kernels: walk components with no-follow, at most two descriptors.
            let mut fd = root;
            for c in rel.components() {
                fd = fs::openat(&fd, c.as_os_str(), DIR_FLAGS, Mode::empty())?;
            }
            Ok(fd)
        }
        Err(e) => Err(e.into()),
    }
}

fn kind(mode: u32) -> EntryKind {
    match FileType::from_raw_mode(mode) {
        FileType::Directory => EntryKind::Directory,
        FileType::RegularFile => EntryKind::Regular,
        FileType::Symlink => EntryKind::Symlink,
        _ => EntryKind::Other,
    }
}

fn totals(mode: EntryKind, size: u64, blocks: u64) -> io::Result<Totals> {
    Ok(Totals {
        logical: if mode == EntryKind::Regular { size } else { 0 },
        allocated: blocks
            .checked_mul(512)
            .ok_or_else(|| io::Error::other("block count overflow"))?,
    })
}

fn metadata(
    fd: impl AsFd,
    name: &OsStr,
    path: &Path,
    mounts: &MountTable,
    empty: bool,
) -> io::Result<EntryMeta> {
    let mut flags = AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT;
    if empty {
        flags |= AtFlags::EMPTY_PATH;
    }
    match fs::statx(
        &fd,
        name,
        flags,
        StatxFlags::BASIC_STATS | StatxFlags::BTIME | StatxFlags::MNT_ID,
    ) {
        Ok(s)
            if (s.stx_mask & StatxFlags::BASIC_STATS.bits()) == StatxFlags::BASIC_STATS.bits() =>
        {
            let mode = s.stx_mode as u32;
            let k = kind(mode);
            Ok(EntryMeta {
                identity: Identity {
                    dev: fs::makedev(s.stx_dev_major, s.stx_dev_minor),
                    ino: s.stx_ino,
                    mount_id: if s.stx_mask & StatxFlags::MNT_ID.bits() != 0 {
                        s.stx_mnt_id
                    } else {
                        mounts.mount_id(path)
                    },
                    birth: (s.stx_mask & StatxFlags::BTIME.bits() != 0)
                        .then_some((s.stx_btime.tv_sec, s.stx_btime.tv_nsec)),
                    ctime: (s.stx_ctime.tv_sec, s.stx_ctime.tv_nsec),
                },
                kind: k,
                totals: totals(k, s.stx_size, s.stx_blocks)?,
                nlink: s.stx_nlink as u64,
                mode,
            })
        }
        Ok(_) | Err(Errno::NOSYS | Errno::INVAL) => {
            let s = if empty {
                fs::fstat(&fd)?
            } else {
                fs::statat(&fd, name, flags)?
            };
            let k = kind(s.st_mode);
            Ok(EntryMeta {
                identity: Identity {
                    dev: s.st_dev,
                    ino: s.st_ino,
                    mount_id: mounts.mount_id(path),
                    birth: None,
                    ctime: (s.st_ctime, s.st_ctime_nsec as u32),
                },
                kind: k,
                totals: totals(
                    k,
                    s.st_size.max(0) as u64,
                    u64::try_from(s.st_blocks)
                        .map_err(|_| io::Error::other("invalid block count"))?,
                )?,
                nlink: s.st_nlink,
                mode: s.st_mode,
            })
        }
        Err(e) => Err(e.into()),
    }
}

pub(super) fn reason(error: &io::Error) -> Reason {
    match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => Reason::Disconnected,
        io::ErrorKind::PermissionDenied => Reason::Permission,
        _ => Reason::Other,
    }
}

pub(super) fn same_identity(a: Identity, b: Identity) -> bool {
    a.dev == b.dev
        && a.ino == b.ino
        && a.mount_id == b.mount_id
        && match (a.birth, b.birth) {
            (Some(x), Some(y)) => x == y,
            _ => true,
        }
}

pub(super) struct ScanBatch {
    pub entries: Vec<ScanEntry>,
    pub finished: bool,
    pub reason: Option<Reason>,
    pub final_meta: Option<EntryMeta>,
    pub links: Vec<(Vec<u8>, OwnedFd)>,
    pub unwatched_link: bool,
}

pub(super) struct DirectoryScan {
    dir: Dir,
    pub meta: EntryMeta,
    path: PathBuf,
    policy: MountPolicy,
    mounts: MountTable,
    problem: Option<Reason>,
    pub local: bool,
}

impl DirectoryScan {
    pub fn open(path: &Path, policy: MountPolicy, mounts: &MountTable) -> io::Result<Self> {
        if mounts.is_virtual(mounts.mount_id(path), path) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "virtual filesystem",
            ));
        }
        let fd = open_directory(path)?;
        let meta = metadata(&fd, OsStr::new(""), path, mounts, true)?;
        if mounts.is_virtual(meta.identity.mount_id, path) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "virtual filesystem",
            ));
        }
        Ok(Self {
            dir: Dir::new(fd)?,
            meta,
            path: path.to_owned(),
            policy,
            mounts: mounts.clone(),
            problem: None,
            local: mounts.is_local(path),
        })
    }
    pub fn descriptor(&self) -> io::Result<OwnedFd> {
        Ok(rustix::io::fcntl_dupfd_cloexec(self.dir.fd()?, 0)?)
    }
    pub fn slice(&mut self) -> ScanBatch {
        let mut entries = Vec::with_capacity(QUANTUM);
        let deadline = Instant::now() + SLICE_TIME;
        let mut finished = false;
        let mut links = Vec::new();
        let mut unwatched_link = false;
        for _ in 0..QUANTUM {
            let Some(child) = self.dir.read() else {
                finished = true;
                break;
            };
            match child {
                Ok(child) => {
                    let name = child.file_name().to_bytes();
                    if matches!(name, b"." | b"..") {
                        continue;
                    }
                    let child_path = self.path.join(OsStr::from_bytes(name));
                    let child_mount = self.mounts.mount_id(&child_path);
                    if self.mounts.is_virtual(child_mount, &child_path)
                        || self.policy == MountPolicy::SameMount
                            && child_mount != self.meta.identity.mount_id
                    {
                        continue;
                    }
                    if self.policy == MountPolicy::IncludeMounts
                        && self.local
                        && !self.mounts.is_local(&child_path)
                    {
                        self.problem = Some(Reason::Unwatched);
                        continue;
                    }
                    let value = self.dir.fd().map_err(io::Error::from).and_then(|fd| {
                        metadata(
                            fd,
                            OsStr::from_bytes(name),
                            &child_path,
                            &self.mounts,
                            false,
                        )
                    });
                    match value {
                        Ok(meta)
                            if include(
                                &self.mounts,
                                self.policy,
                                self.meta.identity,
                                &child_path,
                                meta.identity,
                            ) =>
                        {
                            if meta.kind == EntryKind::Regular && meta.nlink > 1 {
                                if links.len() < LINK_FD_QUANTUM {
                                    match self.dir.fd().map_err(io::Error::from).and_then(|fd| {
                                        pinned_link(
                                            fd,
                                            OsStr::from_bytes(name),
                                            &child_path,
                                            &self.mounts,
                                            meta.identity,
                                        )
                                    }) {
                                        Ok(fd) => links.push((name.to_vec(), fd)),
                                        Err(_) => unwatched_link = true,
                                    }
                                } else {
                                    unwatched_link = true;
                                }
                            }
                            entries.push(ScanEntry {
                                name: name.to_vec(),
                                meta,
                            });
                        }
                        Ok(_) => {}
                        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                        Err(e) => {
                            self.problem = Some(reason(&e));
                        }
                    }
                }
                Err(e) => {
                    self.problem = Some(reason(&e.into()));
                    finished = true;
                    break;
                }
            }
            // Yield before the next linked inode would exceed the pinned-FD
            // budget; returning the cursor preserves every observation.
            if links.len() >= LINK_FD_QUANTUM || Instant::now() >= deadline {
                break;
            }
        }
        let final_meta = if finished {
            match self
                .dir
                .fd()
                .map_err(io::Error::from)
                .and_then(|fd| metadata(fd, OsStr::new(""), &self.path, &self.mounts, true))
            {
                Ok(meta) => Some(meta),
                Err(e) => {
                    self.problem = Some(reason(&e));
                    None
                }
            }
        } else {
            None
        };
        ScanBatch {
            entries,
            finished,
            reason: self.problem,
            final_meta,
            links,
            unwatched_link,
        }
    }
}

fn include(
    mounts: &MountTable,
    policy: MountPolicy,
    parent: Identity,
    path: &Path,
    child: Identity,
) -> bool {
    !mounts.is_virtual(child.mount_id, path)
        && (policy == MountPolicy::IncludeMounts
            || (parent.dev == child.dev && parent.mount_id == child.mount_id))
}

fn pinned_link(
    fd: impl AsFd,
    name: &OsStr,
    path: &Path,
    mounts: &MountTable,
    expected: Identity,
) -> io::Result<OwnedFd> {
    let fd = fs::openat(
        fd,
        name,
        OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    if !same_identity(
        expected,
        metadata(&fd, OsStr::new(""), path, mounts, true)?.identity,
    ) {
        return Err(io::Error::other("linked inode replaced"));
    }
    Ok(fd)
}

pub(super) struct Restat {
    pub parent: EntryMeta,
    pub entry: Option<EntryMeta>,
    pub link: Option<OwnedFd>,
}

pub(super) fn restat(
    path: &Path,
    expected: Identity,
    name: &[u8],
    policy: MountPolicy,
    mounts: &MountTable,
) -> io::Result<Restat> {
    if name.is_empty() || name.contains(&b'/') || name.contains(&0) || matches!(name, b"." | b"..")
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid entry name",
        ));
    }
    let fd = open_directory(path)?;
    let current = metadata(&fd, OsStr::new(""), path, mounts, true)?;
    if !same_identity(expected, current.identity) {
        return Err(io::Error::other("directory identity changed"));
    }
    let child_path = path.join(OsStr::from_bytes(name));
    let entry = match metadata(&fd, OsStr::from_bytes(name), &child_path, mounts, false) {
        Ok(meta) => {
            include(mounts, policy, current.identity, &child_path, meta.identity).then_some(meta)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let link = entry
        .filter(|m| m.kind == EntryKind::Regular && m.nlink > 1)
        .and_then(|m| {
            pinned_link(
                &fd,
                OsStr::from_bytes(name),
                &child_path,
                mounts,
                m.identity,
            )
            .ok()
        });
    Ok(Restat {
        parent: current,
        entry,
        link,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::{ffi::OsStrExt, fs::symlink},
        path::Path,
    };
    #[test]
    fn resumed_scan_visits_each_entry_once_without_following_symlink() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        assert_eq!(QUANTUM, 2048, "bounded scan batch must match store budget");
        for n in 0..4500 {
            fs::write(root.join(format!("f{n}")), b"x").unwrap();
        }
        symlink(Path::new("/"), root.join("link")).unwrap();
        let mut scanner =
            DirectoryScan::open(root, MountPolicy::SameMount, &MountTable::read().unwrap())
                .unwrap();
        let mut seen = std::collections::HashSet::new();
        let mut slices = 0;
        loop {
            let b = scanner.slice();
            slices += 1;
            assert!(b.entries.len() <= 2048);
            for e in b.entries {
                assert!(seen.insert(e.name.clone()));
                if e.name == b"link" {
                    assert_eq!(e.meta.kind, EntryKind::Symlink);
                }
            }
            if b.finished {
                assert!(b.reason.is_none());
                break;
            }
        }
        assert_eq!(seen.len(), 4501);
        assert!(slices >= 3);
    }
    #[test]
    fn linked_fd_budget_yields_without_losing_alias_observations() {
        let t = tempfile::tempdir().unwrap();
        let original = t.path().join("original");
        fs::write(&original, b"x").unwrap();
        for n in 0..15 {
            fs::hard_link(&original, t.path().join(format!("alias-{n}"))).unwrap();
        }
        let mut scanner = DirectoryScan::open(
            t.path(),
            MountPolicy::SameMount,
            &MountTable::read().unwrap(),
        )
        .unwrap();
        let mut seen = std::collections::HashSet::new();
        let mut slices = 0;
        loop {
            let b = scanner.slice();
            slices += 1;
            assert!(slices <= 32, "resumed scan must make progress");
            assert!(b.links.len() <= 8);
            assert!(
                !b.unwatched_link,
                "FD cap must yield, not discard observations"
            );
            assert_eq!(b.links.len(), b.entries.len());
            for e in b.entries {
                assert_eq!(e.meta.nlink, 16);
                assert!(seen.insert(e.name));
            }
            if b.finished {
                assert!(b.reason.is_none());
                break;
            }
        }
        assert_eq!(seen.len(), 16);
        assert!(slices >= 2);
    }
    #[test]
    fn raw_names_sparse_and_hardlink_metadata() {
        let t = tempfile::tempdir().unwrap();
        let name = std::ffi::OsStr::from_bytes(b"nonutf-\xff");
        let p = t.path().join(name);
        fs::File::create(&p).unwrap().set_len(1024 * 1024).unwrap();
        fs::hard_link(&p, t.path().join("alias")).unwrap();
        let mut scanner = DirectoryScan::open(
            t.path(),
            MountPolicy::SameMount,
            &MountTable::read().unwrap(),
        )
        .unwrap();
        let b = scanner.slice();
        assert!(b.finished);
        let one = b
            .entries
            .iter()
            .find(|e| e.name == name.as_bytes())
            .unwrap();
        let two = b.entries.iter().find(|e| e.name == b"alias").unwrap();
        assert_eq!(one.meta.identity, two.meta.identity);
        assert_eq!(one.meta.nlink, 2);
        assert_eq!(one.meta.totals.logical, 1024 * 1024);
        assert!(one.meta.totals.allocated < one.meta.totals.logical);
    }
    #[test]
    fn does_not_follow_symlink_components() {
        let t = tempfile::tempdir().unwrap();
        fs::create_dir(t.path().join("real")).unwrap();
        fs::create_dir(t.path().join("real/child")).unwrap();
        symlink(t.path().join("real"), t.path().join("link")).unwrap();
        assert!(
            DirectoryScan::open(
                &t.path().join("link/child"),
                MountPolicy::SameMount,
                &MountTable::read().unwrap()
            )
            .is_err()
        );
    }
    #[test]
    fn virtual_mount_is_rejected_without_enumeration() {
        let mounts = MountTable::read().unwrap();
        let scratch = tempfile::tempdir().unwrap();
        // These paths deliberately do not exist. A virtual mount must be
        // rejected before even attempting to open a directory, under both
        // policies, regardless of which real mounts a test sandbox exposes.
        for (fs_type, name) in [
            (b"proc".as_slice(), "not-proc"),
            (b"sysfs".as_slice(), "not-sys"),
        ] {
            let path = scratch.path().join(name);
            let synthetic = MountTable(vec![Mount {
                id: 1,
                path: path.clone(),
                fs: fs_type.to_vec(),
            }]);
            assert!(!path.exists());
            for policy in [MountPolicy::SameMount, MountPolicy::IncludeMounts] {
                assert!(
                    matches!(DirectoryScan::open(&path, policy, &synthetic), Err(e) if e.kind()==std::io::ErrorKind::Unsupported)
                );
            }
        }
        // Confirm real virtual mounts when present. Nix's isolated build
        // namespace can omit /sys or supply an ordinary directory: its name
        // alone must never cause a local filesystem to be classified as sysfs.
        for path in [Path::new("/proc"), Path::new("/sys")] {
            let virtual_mount = mounts.is_virtual(mounts.mount_id(path), path);
            for policy in [MountPolicy::SameMount, MountPolicy::IncludeMounts] {
                let rejected = matches!(
                    DirectoryScan::open(path, policy, &mounts),
                    Err(e) if e.kind() == std::io::ErrorKind::Unsupported
                );
                assert_eq!(
                    rejected, virtual_mount,
                    "actual mount classification: {path:?}"
                );
            }
        }
        let ordinary = scratch.path().join("sys");
        fs::create_dir(&ordinary).unwrap();
        assert!(!mounts.is_virtual(mounts.mount_id(&ordinary), &ordinary));
        assert!(DirectoryScan::open(&ordinary, MountPolicy::IncludeMounts, &mounts).is_ok());
    }
    #[test]
    fn inaccessible_directory_is_not_mistaken_for_empty() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("private");
        fs::create_dir(&p).unwrap();
        fs::write(p.join("file"), b"x").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o0)).unwrap();
        let result = DirectoryScan::open(&p, MountPolicy::SameMount, &MountTable::read().unwrap());
        fs::set_permissions(&p, fs::Permissions::from_mode(0o700)).unwrap();
        if rustix::process::getuid().as_raw() != 0 {
            assert!(matches!(result,Err(e)if e.kind()==std::io::ErrorKind::PermissionDenied));
        }
    }
    #[test]
    fn deep_tree_uses_a_single_directory_cursor_per_scan() {
        let t = tempfile::tempdir().unwrap();
        let mut p = t.path().to_path_buf();
        for _ in 0..212 {
            p.push("d");
            fs::create_dir(&p).unwrap();
        }
        fs::write(p.join("file"), b"abc").unwrap();
        symlink(t.path(), p.join("loop")).unwrap();
        let mounts = MountTable::read().unwrap();
        let mut p = t.path().to_path_buf();
        let mut dirs = 0usize;
        loop {
            let mut scan = DirectoryScan::open(&p, MountPolicy::SameMount, &mounts).unwrap();
            let batch = scan.slice();
            assert!(batch.finished);
            if let Some(e) = batch
                .entries
                .iter()
                .find(|e| e.meta.kind == EntryKind::Directory)
            {
                p.push(std::ffi::OsStr::from_bytes(&e.name));
                dirs += 1;
            } else {
                assert_eq!(batch.entries.len(), 2);
                break;
            }
        }
        assert_eq!(dirs, 212);
    }
}
