//! Reads are rooted by the caller in a trusted, non-writable directory.
use crate::R;
use std::{
    fs::OpenOptions,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
pub fn protected(path: &Path, uid: u32, limit: u64) -> R<Vec<u8>> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| "trust-unavailable")?;
    let m = f.metadata().map_err(|_| "read-failed")?;
    if !m.is_file() || m.uid() != uid || m.mode() & 0o022 != 0 || m.nlink() != 1 || m.len() > limit
    {
        return Err("untrusted-input");
    }
    let mut out = Vec::new();
    f.take(limit + 1)
        .read_to_end(&mut out)
        .map_err(|_| "read-failed")?;
    if out.len() as u64 > limit {
        return Err("input-too-large");
    }
    Ok(out)
}
pub fn store_path(s: &str) -> bool {
    let Some(p) = s.strip_prefix("/nix/store/") else {
        return false;
    };
    let Some((hash, name)) = p.split_once('-') else {
        return false;
    };
    hash.len() == 32
        && hash
            .bytes()
            .all(|b| b"0123456789abcdfghijklmnpqrsvwxyz".contains(&b))
        && !name.is_empty()
        && name.len() <= 211
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-._?=".contains(&b))
}
use crate::{bus::Backend, Broker, Proposal, Record, Snapshot};
use mosaic_updater_core::operations::{cards, load_current, GenerationInputs, TrustedEvidence};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs::{self, File},
    os::fd::AsRawFd,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
pub fn root_chain(dir: &Path) -> R<()> {
    if !dir.is_absolute() {
        return Err("untrusted-input");
    }
    for p in dir.ancestors() {
        let m = fs::symlink_metadata(p).map_err(|_| "trust-unavailable")?;
        if !m.is_dir() || m.uid() != 0 || m.mode() & 0o022 != 0 {
            return Err("untrusted-input");
        }
    }
    Ok(())
}
fn store_root(p: &Path) -> R<PathBuf> {
    let r = p.canonicalize().map_err(|_| "trust-unavailable")?;
    if !store_path(r.to_str().ok_or("untrusted-input")?) {
        return Err("untrusted-input");
    }
    let m = fs::metadata(&r).map_err(|_| "read-failed")?;
    if !m.is_dir() || m.uid() != 0 || m.mode() & 0o022 != 0 {
        return Err("untrusted-input");
    }
    Ok(r)
}
fn immutable_path(p: &Path) -> R<PathBuf> {
    let r = p.canonicalize().map_err(|_| "trust-unavailable")?;
    let rel = r
        .strip_prefix("/nix/store")
        .map_err(|_| "untrusted-input")?;
    let first = rel.iter().next().ok_or("untrusted-input")?;
    let root = Path::new("/nix/store").join(first);
    store_root(&root)?;
    let mut a = r.parent();
    while let Some(d) = a {
        if d == root {
            break;
        }
        let m = fs::symlink_metadata(d).map_err(|_| "untrusted-input")?;
        if !m.is_dir() || m.uid() != 0 || m.mode() & 0o022 != 0 {
            return Err("untrusted-input");
        }
        a = d.parent()
    }
    Ok(r)
}
fn immutable(p: &Path) -> R<Vec<u8>> {
    let f = File::open(immutable_path(p)?).map_err(|_| "read-failed")?;
    let m = f.metadata().map_err(|_| "read-failed")?;
    if !m.is_file() || m.uid() != 0 || m.mode() & 0o022 != 0 || m.len() > 4_194_304 {
        return Err("untrusted-input");
    }
    let mut result = Vec::new();
    f.take(4_194_305)
        .read_to_end(&mut result)
        .map_err(|_| "read-failed")?;
    if result.len() > 4_194_304 {
        return Err("input-too-large");
    }
    Ok(result)
}
fn direct(g: &Path) -> R<BTreeSet<String>> {
    let sw = store_root(&g.join("sw"))?;
    let bin = immutable_path(&sw.join("bin/nix-store"))?;
    let mut child = Command::new(bin)
        .env_clear()
        .env("HOME", "/var/empty")
        .env("LC_ALL", "C")
        .args(["--query", "--references"])
        .arg(sw)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "profile-query-unavailable")?;
    let result = (|| {
        let mut out = child.stdout.take().ok_or("read-failed")?;
        let fd = out.as_raw_fd();
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return Err("profile-query-unavailable");
        }
        let mut bytes = Vec::new();
        let start = Instant::now();
        let mut buf = [0; 8192];
        loop {
            if start.elapsed() > Duration::from_secs(3) {
                return Err("profile-query-timeout");
            }
            match out.read(&mut buf) {
                Ok(0) => {
                    if let Some(st) = child.try_wait().map_err(|_| "read-failed")? {
                        if !st.success() {
                            return Err("profile-query-unavailable");
                        }
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5))
                }
                Ok(n) => {
                    bytes.extend_from_slice(&buf[..n]);
                    if bytes.len() > 2_097_152 {
                        return Err("input-too-large");
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                Err(_) => return Err("read-failed"),
            }
        }
        let lines = std::str::from_utf8(&bytes)
            .map_err(|_| "read-failed")?
            .lines()
            .collect::<Vec<_>>();
        if lines.len() > 16384 || lines.iter().any(|x| !store_path(x)) {
            return Err("invalid-profile-query");
        }
        Ok(lines.into_iter().map(str::to_owned).collect())
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}
pub struct Current {
    pub manifest: Value,
    pub evidence: TrustedEvidence,
}
pub fn load() -> R<Current> {
    let cfg = Path::new("/etc/nixos");
    let active = Path::new("/run/current-system");
    let boot = Path::new("/nix/var/nix/profiles/system");
    root_chain(&cfg.join("settings"))?;
    root_chain(&cfg.join("hosts/nixos"))?;
    let generation = store_root(active)?;
    let prof = store_root(boot)?;
    if generation != prof {
        return Err("generation-mismatch");
    }
    let manifest = protected(&cfg.join("settings/package-sources.json"), 0, 2_097_152)?;
    let lock = protected(&cfg.join("flake.lock"), 0, 2_097_152)?;
    let hardware = protected(
        &cfg.join("hosts/nixos/hardware-configuration.nix"),
        0,
        1_048_576,
    )?;
    if hardware.is_empty() {
        return Err("hardware-profile-unavailable");
    }
    let pr = immutable(&generation.join("etc/mosaic-updater/provenance.json"))?;
    let cat = immutable(&generation.join("etc/mosaic-updater/catalog.json"))?;
    let direct = direct(&generation).ok();
    let end = store_root(active)?;
    let endprof = store_root(boot)?;
    if generation != end
        || prof != endprof
        || manifest != protected(&cfg.join("settings/package-sources.json"), 0, 2_097_152)?
        || lock != protected(&cfg.join("flake.lock"), 0, 2_097_152)?
        || hardware
            != protected(
                &cfg.join("hosts/nixos/hardware-configuration.nix"),
                0,
                1_048_576,
            )?
    {
        return Err("changed-inputs");
    }
    let name = generation.to_str().ok_or("invalid-generation")?;
    let (manifest, evidence) = load_current(GenerationInputs {
        manifest: &manifest,
        lock: &lock,
        provenance: &pr,
        catalog: &cat,
        generation: name,
        observed_generation: name,
        profile_generation: name,
        catalog_generation: name,
        direct_paths: direct.as_ref(),
        module_paths: None,
    })
    .map_err(|_| "invalid-generation-projection")?;
    Ok(Current { manifest, evidence })
}
#[derive(Default)]
pub struct Machine {
    cache: Mutex<Option<(Instant, R<Value>)>>,
}
impl Backend for Machine {
    fn summary(&self) -> R<Value> {
        let mut guard = self.cache.lock().map_err(|_| "read-failed")?;
        if let Some((t, v)) = &*guard {
            if t.elapsed() < Duration::from_secs(4) {
                return v.clone();
            }
        }
        let v=load().and_then(|c|cards(&c.manifest,&c.evidence).map_err(|_|"invalid-generation-projection")).map(|cards|json!({"state":"read-only","available":true,"canApply":false,"code":"protected-policy-unavailable","cards":cards}));
        *guard = Some((Instant::now(), v.clone()));
        v
    }
    fn proposal(&self, _actions: &[(String, String)]) -> R<Proposal> {
        self.summary()?;
        Err("protected-policy-unavailable")
    }
    fn current(&self) -> R<Snapshot> {
        Err("protected-policy-unavailable")
    }
    fn can_apply(&self) -> bool {
        false
    }
    fn start(&self, _: Arc<Broker>, _: Record) -> R<()> {
        Err("protected-policy-unavailable")
    }
}
