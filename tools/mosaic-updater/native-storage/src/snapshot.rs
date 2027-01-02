//! Private, bounded source snapshots for read-only Nix queries. The input
//! allowlist is supplied by the *installed binary*, never the chosen project.
use super::{
    err, hash_copy, open_directory, project_files::openat, stamp, Stamp, DIR, JSON_LIMIT,
    SNAPSHOT_LIMIT,
};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CString;
use std::fs::{File, OpenOptions, Permissions};
use std::io;
use std::io::Write;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
type Entries = BTreeMap<PathBuf, (u32, Option<[u8; 32]>)>;
const MANIFEST: &str = "settings/package-sources.json";
const LOCK: &str = "flake.lock";
#[derive(Clone, Copy)]
pub struct Inputs<'a> {
    pub manifest: &'a [u8],
    pub lock: &'a [u8],
}
impl<'a> Inputs<'a> {
    fn input(&self, path: &Path) -> Option<&'a [u8]> {
        match path.to_str() {
            Some(MANIFEST) => Some(self.manifest),
            Some(LOCK) => Some(self.lock),
            _ => None,
        }
    }
    fn check(&self) -> io::Result<()> {
        if [self.manifest, self.lock]
            .iter()
            .any(|b| b.len() as u64 > JSON_LIMIT)
        {
            return Err(err(libc::EFBIG));
        }
        Ok(())
    }
}
#[derive(PartialEq, Eq)]
struct Stamps {
    settings: (u64, u64),
    manifest: Stamp,
    lock: Stamp,
}
fn stamps(fd: &File) -> io::Result<Stamps> {
    let s = openat(fd, c"settings", DIR | libc::O_RDONLY)?;
    let m = s.metadata()?;
    let read = |d: &File, n: &std::ffi::CStr| -> io::Result<Stamp> {
        let f = openat(d, n, libc::O_RDONLY | libc::O_NONBLOCK)?;
        let m = f.metadata()?;
        if !m.is_file() || m.nlink() != 1 || m.len() > JSON_LIMIT {
            return Err(err(libc::EINVAL));
        }
        Ok(stamp(&m))
    };
    Ok(Stamps {
        settings: (m.dev(), m.ino()),
        manifest: read(&s, c"package-sources.json")?,
        lock: read(fd, c"flake.lock")?,
    })
}
fn fingerprint(entries: &Entries) -> [u8; 32] {
    use std::os::unix::ffi::OsStrExt;
    let mut hash = Sha256::new();
    for (p, (mode, h)) in entries {
        let n = p.as_os_str().as_bytes();
        hash.update((n.len() as u64).to_le_bytes());
        hash.update(n);
        hash.update(mode.to_le_bytes());
        hash.update([u8::from(h.is_some())]);
        if let Some(h) = h {
            hash.update(h)
        }
    }
    hash.finalize().into()
}

fn audited(p: &Path) -> bool {
    matches!(
        p.to_str(),
        Some(
            ".gitignore"
                | ".github"
                | ".github/workflows"
                | ".github/workflows/mosaic-apps-package.yml"
                | "README.ru.md"
                | "VERIFICATION.txt"
                | "install.sh"
                | "restart-mosaic.sh"
                | "hosts/nixos/prepare-profile.sh"
                | "modules/compatibility/windows/README.md"
                | "modules/compatibility/windows-native/README.ru.md"
                | "modules/compatibility/windows-native/MANAGED.ru.md"
                | "modules/compatibility/proton-launch-rs/README.md"
        )
    ) || p.starts_with("docs")
        || p.starts_with("tests")
}
struct Policy {
    files: BTreeSet<PathBuf>,
    dirs: BTreeSet<PathBuf>,
}
impl Policy {
    fn new(names: &[String]) -> io::Result<Self> {
        let mut files = BTreeSet::new();
        let mut dirs = BTreeSet::new();
        for n in names {
            let p = Path::new(n);
            if p.as_os_str().is_empty()
                || n.split('/').any(|c| matches!(c, "" | "." | ".."))
                || p.components().any(|c| !matches!(c, Component::Normal(_)))
                || !files.insert(p.to_owned())
            {
                return Err(err(libc::EINVAL));
            }
            dirs.extend(p.ancestors().skip(1).map(Path::to_owned));
        }
        if files.iter().any(|p| dirs.contains(p))
            || !["flake.nix", "flake.lock", "settings/package-sources.json"]
                .iter()
                .all(|n| files.contains(Path::new(n)))
        {
            return Err(err(libc::EINVAL));
        }
        Ok(Self { files, dirs })
    }
}
/// Verified identity of the *one* controlled result symlink created by Nix.
/// It is not a trusted file/path supplied by the selected project.
#[derive(PartialEq, Eq)]
pub struct GcLink {
    stage: (u64, u64),
    signature: Stamp,
    target: PathBuf,
}
fn read_result(fd: &File, expected: &Path) -> io::Result<GcLink> {
    if expected.parent() != Some(Path::new("/nix/store")) || expected.file_name().is_none() {
        return Err(err(libc::EINVAL));
    }
    let root = fd.metadata()?;
    // O_PATH|O_NOFOLLOW opens the symlink inode itself; fstat and readlinkat
    // then describe exactly that inode, not whoever replaces the pathname.
    let f = openat(fd, c"result", libc::O_PATH)?;
    let m = f.metadata()?;
    if !m.file_type().is_symlink() || m.nlink() != 1 || m.uid() != unsafe { libc::geteuid() } {
        return Err(err(libc::EINVAL));
    }
    let mut buf = [0u8; 4096];
    let len = unsafe {
        libc::readlinkat(
            f.as_raw_fd(),
            c"".as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    if len < 0 {
        return Err(io::Error::last_os_error());
    }
    if len as usize == buf.len() {
        return Err(err(libc::EFBIG));
    }
    use std::os::unix::ffi::OsStrExt;
    let target = Path::new(std::ffi::OsStr::from_bytes(&buf[..len as usize]));
    if target != expected || stamp(&m) != stamp(&openat(fd, c"result", libc::O_PATH)?.metadata()?) {
        return Err(err(libc::ESTALE));
    }
    Ok(GcLink {
        stage: (root.dev(), root.ino()),
        signature: stamp(&m),
        target: target.to_owned(),
    })
}
#[derive(Clone, Copy)]
enum Scan<'a> {
    Source,
    Stage(Option<&'a GcLink>),
}
struct Capture<'a> {
    policy: &'a Policy,
    entries: Entries,
    remaining: u64,
    out: Option<&'a Path>,
    overlay: Option<(Inputs<'a>, Inputs<'a>)>,
    scan: Scan<'a>,
}
impl Capture<'_> {
    fn walk(&mut self, fd: &File, rel: &Path, depth: u8) -> io::Result<()> {
        if depth > 80 {
            return Err(err(libc::E2BIG));
        }
        let dm = fd.metadata()?;
        let here = PathBuf::from(format!("/proc/self/fd/{}", fd.as_raw_fd()));
        for ent in std::fs::read_dir(&here)? {
            let ent = ent?;
            let os = ent.file_name();
            let n = os.to_str().ok_or_else(|| err(libc::EINVAL))?;
            if matches!(
                n,
                ".git" | ".idea" | "__pycache__" | ".pytest_cache" | ".mypy_cache" | ".direnv"
            ) {
                if matches!(self.scan, Scan::Source) {
                    continue;
                }
                return Err(err(libc::EINVAL));
            }
            if n.chars().any(|c| c.is_control()) {
                return Err(err(libc::EINVAL));
            }
            let p = rel.join(n);
            let meta = std::fs::symlink_metadata(here.join(n))?;
            if depth == 0
                && meta.file_type().is_symlink()
                && (n == "result"
                    || n.strip_prefix("result-")
                        .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())))
            {
                match self.scan {
                    Scan::Source => continue,
                    Scan::Stage(Some(link))
                        if n == "result"
                            && read_result(fd, &link.target)? == *link
                            && stamp(&meta) == link.signature =>
                    {
                        continue
                    }
                    _ => return Err(err(libc::ESTALE)),
                }
            }
            let file = self.policy.files.contains(&p);
            let dir = self.policy.dirs.contains(&p);
            // This exact project-local tool is not a flake input. Record the top-level
            // directory identity only: never enumerate it, read credentials or stage it.
            if p == Path::new("tools/agent-desktops") {
                if !matches!(self.scan, Scan::Source) || file || dir || !meta.is_dir() {
                    return Err(err(libc::EINVAL));
                }
                let mut identity = Sha256::new();
                identity.update(meta.dev().to_le_bytes());
                identity.update(meta.ino().to_le_bytes());
                identity.update(meta.ctime().to_le_bytes());
                identity.update(meta.ctime_nsec().to_le_bytes());
                self.entries
                    .insert(p, (meta.mode() & 0o7777, Some(identity.finalize().into())));
                continue;
            }
            if !(file || dir || matches!(self.scan, Scan::Source) && audited(&p))
                || file && !meta.is_file()
                || dir && !meta.is_dir()
            {
                return Err(err(libc::EINVAL));
            }
            if self.entries.len() >= 50000 {
                return Err(err(libc::EFBIG));
            }
            let name = CString::new(n).map_err(|_| err(libc::EINVAL))?;
            let t = self.out.filter(|_| file || dir).map(|d| d.join(&p));
            let mode = meta.mode() & 0o7777;
            if meta.is_dir() {
                let sub = openat(fd, &name, DIR | libc::O_RDONLY)?;
                if stamp(&sub.metadata()?) != stamp(&meta) {
                    return Err(err(libc::ESTALE));
                }
                self.entries.insert(p.clone(), (mode, None));
                if let Some(t) = &t {
                    std::fs::create_dir(t)?
                }
                self.walk(&sub, &p, depth + 1)?;
                if let Some(t) = t {
                    std::fs::set_permissions(t, Permissions::from_mode(mode & 0o777))?
                }
            } else if meta.is_file() {
                if file && meta.nlink() != 1 {
                    return Err(err(libc::EMLINK));
                }
                let src = openat(fd, &name, libc::O_RDONLY | libc::O_NONBLOCK)?;
                if stamp(&src.metadata()?) != stamp(&meta) {
                    return Err(err(libc::ESTALE));
                }
                let mut dest = t
                    .as_ref()
                    .map(|t| {
                        OpenOptions::new()
                            .write(true)
                            .create_new(true)
                            .mode(0o600)
                            .open(t)
                    })
                    .transpose()?;
                let replacement = self
                    .overlay
                    .and_then(|(old, new)| Some((old.input(&p)?, new.input(&p)?)));
                let (len, digest) = hash_copy(
                    src.as_fd(),
                    if replacement.is_some() {
                        None
                    } else {
                        dest.as_ref().map(AsFd::as_fd)
                    },
                    self.remaining,
                )?;
                self.remaining -= len;
                if let Some((old, new)) = replacement {
                    if digest != <[u8; 32]>::from(Sha256::digest(old)) {
                        return Err(err(libc::ESTALE));
                    }
                    dest.as_mut()
                        .ok_or_else(|| err(libc::EINVAL))?
                        .write_all(new)?;
                }
                if stamp(&src.metadata()?) != stamp(&meta) {
                    return Err(err(libc::ESTALE));
                }
                if let Some(d) = dest {
                    d.set_permissions(Permissions::from_mode(mode & 0o777))?
                }
                self.entries.insert(p, (mode, Some(digest)));
            } else {
                return Err(err(libc::EINVAL));
            }
        }
        if stamp(&fd.metadata()?) != stamp(&dm) {
            return Err(err(libc::ESTALE));
        }
        Ok(())
    }
}
fn capture(
    fd: &File,
    policy: &Policy,
    out: Option<&Path>,
    overlay: Option<(Inputs, Inputs)>,
    scan: Scan,
) -> io::Result<Entries> {
    let mut c = Capture {
        policy,
        entries: BTreeMap::new(),
        remaining: SNAPSHOT_LIMIT,
        out,
        overlay,
        scan,
    };
    c.walk(fd, Path::new(""), 0)?;
    if !["flake.nix", "flake.lock", "settings/package-sources.json"]
        .iter()
        .all(|n| c.entries.contains_key(Path::new(n)))
    {
        return Err(err(libc::ENOENT));
    }
    Ok(c.entries)
}
pub struct Snapshot {
    root: PathBuf,
    identity: (u64, u64),
    tmp: tempfile::TempDir,
    policy: Policy,
    baseline: Entries,
    staged: Entries,
    source_stamps: Stamps,
    staged_stamps: Stamps,
}
impl Snapshot {
    pub fn capture(root: &Path, trusted_inputs: &[String]) -> io::Result<Self> {
        Self::create(root, trusted_inputs, None)
    }
    /// Materialize fixed, reviewed replacements only while copying into a fresh
    /// private tree. Caller validates the schema and lock proposal first. No
    /// arbitrary filename or source-file writer exists at this boundary.
    pub fn capture_candidate(
        root: &Path,
        trusted_inputs: &[String],
        original: Inputs,
        candidate: Inputs,
    ) -> io::Result<Self> {
        original.check()?;
        candidate.check()?;
        Self::create(root, trusted_inputs, Some((original, candidate)))
    }
    fn create(
        root: &Path,
        trusted_inputs: &[String],
        overlay: Option<(Inputs, Inputs)>,
    ) -> io::Result<Self> {
        if unsafe { libc::geteuid() } == 0 {
            return Err(err(libc::EPERM));
        }
        let source = File::from(open_directory(root)?);
        let m = source.metadata()?;
        let source_stamps = stamps(&source)?;
        let policy = Policy::new(trusted_inputs)?;
        let temp = std::env::temp_dir().canonicalize()?;
        if temp.starts_with(root) || temp.starts_with("/etc/nixos") {
            return Err(err(libc::EPERM));
        }
        let tmp = tempfile::Builder::new()
            .prefix("mosaic-source-")
            .permissions(Permissions::from_mode(0o700))
            .tempdir_in(temp)?;
        let baseline = capture(&source, &policy, Some(tmp.path()), overlay, Scan::Source)?;
        let staged = baseline
            .iter()
            .filter(|(p, _)| policy.files.contains(*p) || policy.dirs.contains(*p))
            .map(|(p, (m, h))| {
                let h = overlay
                    .and_then(|(_, new)| new.input(p))
                    .map(|new| Sha256::digest(new).into())
                    .or(*h);
                (p.clone(), (m & 0o777, h))
            })
            .collect();
        let staged_stamps = stamps(&File::from(open_directory(tmp.path())?))?;
        let s = Self {
            root: root.to_owned(),
            identity: (m.dev(), m.ino()),
            tmp,
            policy,
            baseline,
            staged,
            source_stamps,
            staged_stamps,
        };
        s.verify()?;
        Ok(s)
    }
    pub fn path(&self) -> &Path {
        self.tmp.path()
    }
    pub fn fingerprints(&self) -> ([u8; 32], [u8; 32]) {
        (fingerprint(&self.baseline), fingerprint(&self.staged))
    }
    /// Includes the actual selected root/settings identity and exact file
    /// stamps (including inode and ctime), without exposing those identifiers
    /// to the GUI or confusing byte-equivalent replacements with one revision.
    pub fn source_revision(&self) -> [u8; 32] {
        let mut h = Sha256::new();
        for n in [
            self.identity.0,
            self.identity.1,
            self.source_stamps.settings.0,
            self.source_stamps.settings.1,
        ] {
            h.update(n.to_le_bytes())
        }
        for (dev, ino, mode, len, mt, mtn, ct, ctn) in
            [self.source_stamps.manifest, self.source_stamps.lock]
        {
            h.update(dev.to_le_bytes());
            h.update(ino.to_le_bytes());
            h.update(mode.to_le_bytes());
            h.update(len.to_le_bytes());
            for n in [mt, mtn, ct, ctn] {
                h.update(n.to_le_bytes())
            }
        }
        h.finalize().into()
    }
    /// Only call after a successful explicit build of the checked derivation,
    /// with the expected output independently verified by the Nix adapter.
    pub fn record_result(&self, expected: &Path) -> io::Result<GcLink> {
        let stage = File::from(open_directory(self.path())?);
        let link = read_result(&stage, expected)?;
        self.verify_result(&link)?;
        Ok(link)
    }
    pub fn verify_result(&self, link: &GcLink) -> io::Result<()> {
        self.verify_inner(Some(link))
    }
    pub fn verify(&self) -> io::Result<()> {
        self.verify_inner(None)
    }
    fn verify_inner(&self, result: Option<&GcLink>) -> io::Result<()> {
        let src = File::from(open_directory(&self.root)?);
        let m = src.metadata()?;
        let stage = File::from(open_directory(self.path())?);
        if (m.dev(), m.ino()) != self.identity
            || stamps(&src)? != self.source_stamps
            || stamps(&stage)? != self.staged_stamps
            || capture(&src, &self.policy, None, None, Scan::Source)? != self.baseline
            || capture(&stage, &self.policy, None, None, Scan::Stage(result))? != self.staged
            || stamps(&src)? != self.source_stamps
            || stamps(&stage)? != self.staged_stamps
        {
            return Err(err(libc::ESTALE));
        }
        if let Some(link) = result {
            if read_result(&stage, &link.target)? != *link {
                return Err(err(libc::ESTALE));
            }
        }
        Ok(())
    }
}
