//! Present only in the independently built disposable NixOS acceptance package.
//! All executable paths and action plans originate in root-owned, machine-bound policy.
//! Even here we actually build a specific derivation, set the boot profile and
//! switch to the exact realized system; there is no success-by-simulation branch.
use crate::{
    bus::Backend,
    host::{immutable, immutable_path, protected, root_chain, store_path, store_root},
    *,
};
use serde_json::json;
use std::sync::Arc;
use std::{
    collections::BTreeSet,
    ffi::CString,
    os::unix::{ffi::OsStrExt, fs::PermissionsExt, process::CommandExt},
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
const CFG: &str = "/etc/nixos";
const MAN: &str = "/etc/nixos/settings/package-sources.json";
const LOCK: &str = "/etc/nixos/flake.lock";
const HW: &str = "/etc/nixos/hosts/nixos/hardware-configuration.nix";
const POLICY: &str = "/var/lib/mosaic-updater-vm/policy.json";
const ROOTS: &str = "/nix/var/nix/gcroots/mosaic-updater-vm";
const ACTIVE: &str = "/run/current-system";
const BOOT: &str = "/nix/var/nix/profiles/system";
fn hash(data: &[u8]) -> String {
    mosaic_updater_core::project::digest_bytes(data)
}
fn ok_id(k: &str) -> bool {
    !k.is_empty()
        && k.len() < 80
        && k.as_bytes()[0].is_ascii_alphanumeric()
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
fn gate() -> R<()> {
    if unsafe { libc::geteuid() } != 0 {
        return Err("not-acceptance-guest");
    }
    let args = fs::read_to_string("/proc/cmdline").map_err(|_| "not-acceptance-guest")?;
    let dmi = fs::read_to_string("/sys/class/dmi/id/sys_vendor")
        .map_err(|_| "not-acceptance-guest")?
        .to_lowercase();
    if !args
        .split_whitespace()
        .any(|a| a == "mosaic.updater.acceptance_vm=1")
        || !(dmi.contains("qemu") || dmi.contains("bochs"))
    {
        return Err("not-acceptance-guest");
    }
    Ok(())
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Policy {
    format_version: u32,
    machine_id_hash: String,
    hardware_hash: String,
    states: BTreeMap<String, Image>,
    transitions: Vec<Edge>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Image {
    system: String,
    derivation: String,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Edge {
    from: String,
    to: String,
    actions: Vec<(String, String)>,
}
#[derive(Deserialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Binding {
    version: String,
    store_path: String,
}
struct Facts {
    snap: Snapshot,
    manifest: Vec<u8>,
    lock: Vec<u8>,
    bindings: BTreeMap<String, Binding>,
}
struct Registry {
    policy: Policy,
    digest: String,
}
fn one(p: &str, cap: u64) -> R<Vec<u8>> {
    let p = Path::new(p);
    root_chain(p.parent().ok_or("untrusted-input")?)?;
    protected(p, 0, cap)
}
impl Registry {
    fn open() -> R<Self> {
        gate()?;
        root_chain(Path::new(ROOTS))?;
        if fs::symlink_metadata(POLICY)
            .map_err(|_| "trust-unavailable")?
            .mode()
            & 0o077
            != 0
        {
            return Err("untrusted-profile");
        }
        let policy = one(POLICY, 131072)?;
        let p: Policy = serde_json::from_slice(&policy).map_err(|_| "invalid-test-policy")?;
        if p.format_version != 1
            || p.states.len() < 2
            || p.states.len() > 16
            || p.transitions.is_empty()
            || p.transitions.len() > 64
            || p.machine_id_hash != hash(&one("/etc/machine-id", 4096)?)
            || p.hardware_hash != hash(&one(HW, 1_048_576)?)
        {
            return Err("untrusted-profile");
        }
        let mut paths = BTreeSet::new();
        for (k, v) in &p.states {
            if !ok_id(k)
                || !store_path(&v.system)
                || !store_path(&v.derivation)
                || !v.derivation.ends_with(".drv")
                || !paths.insert(&v.system)
            {
                return Err("invalid-test-policy");
            }
            if store_root(&Path::new(ROOTS).join(k))? != Path::new(&v.system)
                || !immutable_path(Path::new(&v.derivation))?.is_file()
            {
                return Err("missing-pinned-system");
            }
        }
        let mut keys = BTreeSet::new();
        for e in &p.transitions {
            validate(&e.actions)?;
            if e.from == e.to
                || !p.states.contains_key(&e.from)
                || !p.states.contains_key(&e.to)
                || !keys.insert((&e.from, &e.actions))
                || e.actions.iter().any(|(a, k)| {
                    !ok_id(k) || !matches!(a.as_str(), "install" | "remove" | "update")
                })
            {
                return Err("invalid-test-policy");
            }
        }
        Ok(Self {
            policy: p,
            digest: hash(&policy),
        })
    }
    fn by_path(&self, p: &Path) -> R<&str> {
        self.policy
            .states
            .iter()
            .find(|(_, s)| Path::new(&s.system) == p)
            .map(|(k, _)| k.as_str())
            .ok_or("unapproved-generation")
    }
    fn facts(&self, name: &str) -> R<Facts> {
        let i = self
            .policy
            .states
            .get(name)
            .ok_or("unapproved-generation")?;
        let root = Path::new(&i.system);
        let etc = root.join("etc/mosaic-updater");
        let manifest = immutable(&etc.join("vm-manifest.json"))?;
        let lock = immutable(&etc.join("vm-lock.json"))?;
        mosaic_updater_core::project::verify_lock(&lock).map_err(|_| "invalid-lock")?;
        let bs = immutable(&etc.join("vm-bindings.json"))?;
        let bindings: BTreeMap<String, Binding> =
            serde_json::from_slice(&bs).map_err(|_| "invalid-bindings")?;
        if bindings.len() > 32 {
            return Err("invalid-bindings");
        }
        for (id, b) in &bindings {
            if !ok_id(id)
                || b.version.is_empty()
                || b.version.len() > 100
                || !store_path(&b.store_path)
            {
                return Err("invalid-bindings");
            }
            let bin = immutable_path(&root.join("sw/bin").join(id))?;
            if !bin.starts_with(&b.store_path)
                || !bin.metadata().map_err(|_| "invalid-bindings")?.is_file()
                || bin.metadata().map_err(|_| "invalid-bindings")?.mode() & 0o111 == 0
            {
                return Err("binary-provenance-mismatch");
            }
        }
        let universe: BTreeSet<_> = self
            .policy
            .transitions
            .iter()
            .flat_map(|x| x.actions.iter().map(|(_, i)| i))
            .collect();
        for id in universe {
            if !bindings.contains_key(id) {
                match fs::symlink_metadata(root.join("sw/bin").join(id)) {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                    _ => return Err("unexpected-direct-binary"),
                }
            }
        }
        let m: Value = serde_json::from_slice(&manifest).map_err(|_| "invalid-manifest")?;
        let apps = m["applications"].as_object().ok_or("invalid-manifest")?;
        if m["formatVersion"] != 2
            || apps.len() != bindings.len()
            || bindings.keys().any(|k| !apps.contains_key(k))
        {
            return Err("declaration-provenance-mismatch");
        }
        let snap = Snapshot {
            generation: i.system.clone(),
            hashes: [
                ("hardware", self.policy.hardware_hash.clone()),
                ("machine", self.policy.machine_id_hash.clone()),
                ("policy", self.digest.clone()),
                ("manifest", hash(&manifest)),
                ("lock", hash(&lock)),
                ("source", hash(i.derivation.as_bytes())),
                ("project", source_digest(Path::new(CFG), 0)?),
                ("bindings", hash(&bs)),
            ]
            .into_iter()
            .map(|(k, v)| (k.into(), v))
            .collect(),
        };
        Ok(Facts {
            snap,
            manifest,
            lock,
            bindings,
        })
    }
    fn current(&self) -> R<(String, Facts)> {
        let run = store_root(Path::new(ACTIVE))?;
        if run != store_root(Path::new(BOOT))? {
            return Err("generation-mismatch");
        }
        let id = self.by_path(&run)?.to_owned();
        let f = self.facts(&id)?;
        if one(MAN, 2_097_152)? != f.manifest
            || one(LOCK, 2_097_152)? != f.lock
            || store_root(Path::new(ACTIVE))? != run
            || store_root(Path::new(BOOT))? != run
        {
            return Err("changed-inputs");
        }
        Ok((id, f))
    }
    fn pair(&self, r: &Record) -> R<(Facts, Facts, &Image)> {
        let a = self.by_path(Path::new(&r.plan.before.generation))?;
        let b = self.by_path(Path::new(&r.plan.after.generation))?;
        let x = self.facts(a)?;
        let y = self.facts(b)?;
        if x.snap != r.plan.before || y.snap != r.plan.after {
            return Err("changed-inputs");
        }
        Ok((
            x,
            y,
            self.policy.states.get(b).ok_or("unapproved-generation")?,
        ))
    }
}
/// Exclusive writable fixture permits only ordinary declared package entries;
/// no module, role, setting, executable template or unrelated record may change.
pub fn validate_transition(base: &Value, next: &Value, actions: &[(String, String)]) -> R<()> {
    validate(actions)?;
    let mut a = base.clone();
    let mut b = next.clone();
    let am = a
        .as_object_mut()
        .and_then(|o| o.remove("applications"))
        .ok_or("invalid-manifest")?;
    let bm = b
        .as_object_mut()
        .and_then(|o| o.remove("applications"))
        .ok_or("invalid-manifest")?;
    if a != b || a["formatVersion"] != 2 {
        return Err("protected-change");
    }
    let am = am.as_object().ok_or("invalid-manifest")?;
    let bm = bm.as_object().ok_or("invalid-manifest")?;
    let mut wanted = BTreeSet::new();
    for (action, id) in actions {
        if !ok_id(id) || !wanted.insert(id) {
            return Err("invalid-actions");
        }
        let l = am.get(id);
        let r = bm.get(id);
        for row in [l, r].into_iter().flatten() {
            let o = row.as_object().ok_or("protected-change")?;
            if o.keys()
                .any(|k| !["type", "source", "attribute", "group", "title"].contains(&k.as_str()))
                || o.get("type").and_then(Value::as_str) != Some("package")
                || o.get("source").and_then(Value::as_str) != Some("stable")
                || !o.get("group").is_some_and(Value::is_string)
                || o.get("attribute")
                    .is_some_and(|s| s.as_str() != Some(id.as_str()))
            {
                return Err("protected-change");
            }
        }
        if !match action.as_str() {
            "install" => l.is_none() && r.is_some(),
            "remove" => l.is_some() && r.is_none(),
            "update" => l.is_some() && r.is_some(),
            _ => false,
        } {
            return Err("invalid-transition");
        }
    }
    for id in am.keys().chain(bm.keys()) {
        if !wanted.contains(id) && am.get(id) != bm.get(id) {
            return Err("unrelated-change");
        }
    }
    Ok(())
}
/// Atomic exchange preserves the displaced inode; on an unexpected concurrent
/// write it is retained for recovery, not discarded with a temporary file.
pub struct StagedFile {
    path: PathBuf,
    expected: Vec<u8>,
    temp: tempfile::NamedTempFile,
    uid: u32,
}
impl StagedFile {
    pub fn prepare(path: &Path, from: &[u8], to: &[u8], uid: u32) -> R<Self> {
        if protected(path, uid, 2_097_152)? != from {
            return Err("changed-inputs");
        }
        let parent = path.parent().ok_or("untrusted-input")?;
        let m = fs::metadata(path).map_err(|_| "read-failed")?;
        if m.mode() & 0o7000 != 0 {
            return Err("untrusted-input");
        }
        let mut tmp = tempfile::Builder::new()
            .prefix(".mosaic-displaced-")
            .tempfile_in(parent)
            .map_err(|_| "stage-failed")?;
        use std::os::fd::AsRawFd;
        if tmp.as_file().metadata().map_err(|_| "stage-failed")?.gid() != m.gid()
            && unsafe { libc::fchown(tmp.as_file().as_raw_fd(), uid, m.gid()) } != 0
        {
            return Err("stage-failed");
        }
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(m.mode() & 0o777))
            .map_err(|_| "stage-failed")?;
        tmp.write_all(to)
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|_| "stage-failed")?;
        Ok(Self {
            path: path.to_owned(),
            expected: from.into(),
            temp: tmp,
            uid,
        })
    }
    pub fn commit(self) -> R<()> {
        let parent = self.path.parent().ok_or("untrusted-input")?;
        let (_f, name) = self.temp.keep().map_err(|_| "stage-failed")?;
        let c = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(|_| "untrusted-input");
        let src = c(&name)?;
        let dst = c(&self.path)?;
        if unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                src.as_ptr(),
                libc::AT_FDCWD,
                dst.as_ptr(),
                libc::RENAME_EXCHANGE,
            )
        } != 0
        {
            let _ = fs::remove_file(&name);
            return Err("exchange-failed");
        }
        File::open(parent)
            .and_then(|f| f.sync_all())
            .map_err(|_| "journal-sync")?;
        if protected(&name, self.uid, 2_097_152)? != self.expected {
            return Err("displaced-foreign-file");
        }
        fs::remove_file(name).map_err(|_| "stage-cleanup")?;
        File::open(parent)
            .and_then(|f| f.sync_all())
            .map_err(|_| "journal-sync")?;
        Ok(())
    }
}
pub fn replace_exact(path: &Path, from: &[u8], to: &[u8], uid: u32) -> R<()> {
    if from == to {
        return if protected(path, uid, 2_097_152)? == from {
            Ok(())
        } else {
            Err("changed-inputs")
        };
    }
    StagedFile::prepare(path, from, to, uid)?.commit()
}
/// Bounded, deterministic digest of the rest of the root-owned config. The
/// manifest and lock have separate transactional hashes; no Git paths are ignored.
pub fn source_digest(root: &Path, uid: u32) -> R<String> {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    let mut count = 0usize;
    let mut total = 0usize;
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        let m = fs::symlink_metadata(&dir).map_err(|_| "read-failed")?;
        if !m.is_dir() || m.uid() != uid || m.mode() & 0o022 != 0 {
            return Err("untrusted-project");
        }
        let mut items: Vec<_> = fs::read_dir(&dir)
            .map_err(|_| "read-failed")?
            .take(1025)
            .collect::<std::io::Result<_>>()
            .map_err(|_| "read-failed")?;
        items.sort_by_key(|x| x.file_name());
        for e in items {
            count += 1;
            if count > 1024 {
                return Err("project-too-large");
            }
            let p = e.path();
            let rel = p.strip_prefix(root).map_err(|_| "untrusted-project")?;
            let raw = rel.as_os_str().as_bytes();
            if raw.len() > 1024 {
                return Err("project-too-large");
            }
            let m = fs::symlink_metadata(&p).map_err(|_| "read-failed")?;
            if m.uid() != uid || m.mode() & 0o022 != 0 || m.mode() & 0o7000 != 0 {
                return Err("untrusted-project");
            }
            if e.file_name()
                .as_encoded_bytes()
                .starts_with(b".mosaic-displaced-")
            {
                return Err("manual-recovery-required");
            }
            h.update((raw.len() as u64).to_be_bytes());
            h.update(raw);
            h.update(m.mode().to_be_bytes());
            h.update(m.gid().to_be_bytes());
            if m.is_dir() {
                dirs.push(p);
                continue;
            }
            if !m.is_file() || m.nlink() != 1 {
                return Err("untrusted-project");
            };
            if rel == Path::new("settings/package-sources.json") || rel == Path::new("flake.lock") {
                continue;
            }
            let bytes = protected(&p, uid, 2_097_152)?;
            total += bytes.len();
            if total > 33_554_432 {
                return Err("project-too-large");
            }
            h.update((bytes.len() as u64).to_be_bytes());
            h.update(bytes);
        }
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
fn space(path: &str, needed: u64) -> R<()> {
    let p = CString::new(path).map_err(|_| "invalid-path")?;
    let mut st = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(p.as_ptr(), st.as_mut_ptr()) } != 0 {
        return Err("space-unavailable");
    }
    let s = unsafe { st.assume_init() };
    if s.f_bavail.saturating_mul(s.f_frsize) < needed {
        return Err("insufficient-space");
    }
    Ok(())
}
fn command(
    bin: &Path,
    arg0: &str,
    args: &[&str],
    limit: Duration,
    alive: impl Fn() -> bool,
) -> R<Vec<u8>> {
    use std::os::fd::AsRawFd;
    let exe = immutable_path(bin)?;
    let mut c = Command::new(exe)
        .arg0(arg0)
        .env_clear()
        .env("HOME", "/root")
        .env("PATH", "/run/current-system/sw/bin")
        .env("LC_ALL", "C")
        .process_group(0)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| "command-unavailable")?;
    let result = (|| {
        let mut out = c.stdout.take().ok_or("command-failed")?;
        let fd = out.as_raw_fd();
        let fl = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if fl < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, fl | libc::O_NONBLOCK) } < 0 {
            return Err("command-failed");
        }
        let mut buf = [0; 8192];
        let mut bytes = Vec::new();
        let when = Instant::now();
        loop {
            if when.elapsed() > limit || !alive() {
                return Err("command-cancelled");
            }
            match out.read(&mut buf) {
                Ok(0) => {
                    if let Some(s) = c.try_wait().map_err(|_| "command-failed")? {
                        if s.success() {
                            return Ok(bytes);
                        }
                        return Err("command-failed");
                    }
                    std::thread::sleep(Duration::from_millis(20))
                }
                Ok(n) => {
                    bytes.extend_from_slice(&buf[..n]);
                    if bytes.len() > 1_048_576 {
                        return Err("command-output-limit");
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Err(_) => return Err("command-failed"),
            }
        }
    })();
    if result.is_err() && c.try_wait().ok().flatten().is_none() {
        unsafe {
            libc::kill(-(c.id() as i32), libc::SIGKILL);
        }
        let _ = c.wait();
    }
    result
}
fn set_boot(path: &str) -> R<()> {
    command(
        &Path::new(ACTIVE).join("sw/bin/nix-env"),
        "nix-env",
        &["--profile", BOOT, "--set", path],
        Duration::from_secs(120),
        || true,
    )
    .map(|_| ())
}
fn switch(path: &str) -> R<()> {
    command(
        &Path::new(path).join("bin/switch-to-configuration"),
        "switch-to-configuration",
        &["switch"],
        Duration::from_secs(240),
        || true,
    )
    .map(|_| ())
}
fn time_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|x| x.as_secs())
        .unwrap_or_default()
}
fn clean_dirs() -> R<()> {
    for p in [CFG, "/etc/nixos/settings"] {
        root_chain(Path::new(p))?;
        for a in fs::read_dir(p).map_err(|_| "read-failed")? {
            let a = a.map_err(|_| "read-failed")?;
            if a.file_name()
                .as_encoded_bytes()
                .starts_with(b".mosaic-displaced-")
            {
                return Err("manual-recovery-required");
            }
        }
    }
    Ok(())
}
fn approved_actual(from: &Facts, to: &Facts) -> R<()> {
    clean_dirs()?;
    let policy = Registry::open()?;
    if from.snap.hashes.get("policy") != Some(&policy.digest)
        || from.snap.hashes.get("project") != Some(&source_digest(Path::new(CFG), 0)?)
        || to.snap.hashes.get("project") != from.snap.hashes.get("project")
    {
        return Err("changed-inputs");
    }
    for p in [ACTIVE, BOOT] {
        let actual = store_root(Path::new(p))?;
        if actual != Path::new(&from.snap.generation) && actual != Path::new(&to.snap.generation) {
            return Err("foreign-generation");
        }
    }
    for (p, old, new) in [
        (MAN, &from.manifest, &to.manifest),
        (LOCK, &from.lock, &to.lock),
    ] {
        let v = one(p, 2_097_152)?;
        if &v != old && &v != new {
            return Err("foreign-file");
        }
    }
    Ok(())
}
fn rollback(b: &Broker, r: &Record) -> R<()> {
    b.mark_recovery(&r.id)?;
    let reg = Registry::open()?;
    let (old, new, _) = reg.pair(r)?;
    approved_actual(&old, &new)?;
    for (p, a, z) in [
        (MAN, &old.manifest, &new.manifest),
        (LOCK, &old.lock, &new.lock),
    ] {
        approved_actual(&old, &new)?;
        let v = one(p, 2_097_152)?;
        if &v == z {
            replace_exact(Path::new(p), z, a, 0)?
        }
    }
    approved_actual(&old, &new)?;
    if store_root(Path::new(BOOT))? != Path::new(&old.snap.generation) {
        set_boot(&old.snap.generation)?
    }
    // Even if /run/current-system still points to the old generation, a failed
    // switch may have partially reconfigured services. Re-run the exact old switch.
    approved_actual(&old, &new)?;
    switch(&old.snap.generation)?;
    let reg = Registry::open()?;
    let (_, restored) = reg.current()?;
    b.rollback_verified(&r.id, &restored.snap)
}
fn execute(b: &Broker, r: &Record) -> R<()> {
    let reg = Registry::open()?;
    let (old, new, dest) = reg.pair(r)?;
    let drv = format!("{}^out", dest.derivation);
    let built = command(
        &Path::new(ACTIVE).join("sw/bin/nix"),
        "nix",
        &[
            "--extra-experimental-features",
            "nix-command",
            "build",
            "--offline",
            "--no-link",
            "--print-out-paths",
            &drv,
        ],
        Duration::from_secs(1200),
        || {
            b.status(&r.owner, &r.id)
                .is_ok_and(|rec| rec.state == Stage::Building)
        },
    )?;
    if std::str::from_utf8(&built).ok().map(str::trim) != Some(new.snap.generation.as_str()) {
        return Err("wrong-build-output");
    }
    let reg = Registry::open()?;
    for dir in [CFG, "/var/lib/mosaic-updater", "/nix/var/nix/profiles"] {
        space(dir, 16_777_216)?;
    }
    let (current, check) = reg.current()?;
    if current != reg.by_path(Path::new(&old.snap.generation))? {
        return Err("changed-inputs");
    }
    let (_, candidate, _) = reg.pair(r)?;
    clean_dirs()?;
    b.built(&r.id, &check.snap, &candidate.snap, time_now())?;
    for (p, a, z) in [
        (MAN, &old.manifest, &new.manifest),
        (LOCK, &old.lock, &new.lock),
    ] {
        approved_actual(&old, &new)?;
        replace_exact(Path::new(p), a, z, 0)?
    }
    approved_actual(&old, &new)?;
    set_boot(&new.snap.generation)?;
    if store_root(Path::new(BOOT))? != Path::new(&new.snap.generation) {
        return Err("profile-switch-failed");
    }
    approved_actual(&old, &new)?;
    switch(&new.snap.generation)?;
    b.switched(&r.id)?;
    let reg = Registry::open()?;
    let (_, found) = reg.current()?;
    b.verify(&r.id, &found.snap)
}
pub struct Acceptance;
impl Acceptance {
    pub fn open() -> R<Self> {
        gate()?;
        Ok(Self)
    }
    pub fn reconcile(&self, b: &Broker) -> R<()> {
        for r in b.needs_recovery()? {
            let _ = rollback(b, &r);
        }
        Ok(())
    }
}
impl Backend for Acceptance {
    fn recovery_observation(&self) -> Value {
        // Observations are intentionally separate: neither the profile nor the JSON alone proves success.
        json!({"administratorAction":"inspect-journal-and-retained-files","activeGeneration":store_root(Path::new(ACTIVE)).ok(),
          "bootGeneration":store_root(Path::new(BOOT)).ok(),"manifestHash":one(MAN,2_097_152).ok().map(|b|hash(&b)),
          "lockHash":one(LOCK,2_097_152).ok().map(|b|hash(&b)),"retainedFilePossible":clean_dirs().is_err()})
    }
    fn summary(&self) -> R<Value> {
        let reg = Registry::open()?;
        let (state, base) = reg.current()?;
        let mut ids = BTreeSet::new();
        for edge in &reg.policy.transitions {
            for (_, id) in &edge.actions {
                ids.insert(id.clone());
            }
        }
        let mut cards = Vec::new();
        for id in ids {
            let actual = base.bindings.get(&id);
            let mut actions = BTreeSet::new();
            let mut available = actual.map(|b| b.version.clone());
            for e in reg.policy.transitions.iter().filter(|e| e.from == state) {
                if let Some((a, _)) = e.actions.iter().find(|(_, k)| k == &id) {
                    actions.insert(a);
                    if let Some(v) = reg.facts(&e.to)?.bindings.get(&id) {
                        available = Some(v.version.clone());
                    }
                }
            }
            cards.push(json!({"id":id,"title":id,"kind":"package","source":"stable","attribute":id,"availableVersion":available,"declared":actual.is_some(),"actual":if actual.is_some(){"direct"}else{"absent"},"actualVersion":actual.map(|b|&b.version),"externalProviders":[],"requiredBy":[],"expected":null,"actions":actions,"blocked":[],"updateState":if actions.contains(&"update".to_string()){"available"}else{"none"}}));
        }
        Ok(json!({"state":"ready","available":true,"canApply":true,"cards":cards}))
    }
    fn proposal(&self, actions: &[(String, String)]) -> R<Proposal> {
        let reg = Registry::open()?;
        let (name, old) = reg.current()?;
        clean_dirs()?;
        for dir in [CFG, "/var/lib/mosaic-updater", "/nix/var/nix/profiles"] {
            space(dir, 16_777_216)?;
        }
        let edge = reg
            .policy
            .transitions
            .iter()
            .find(|e| e.from == name && e.actions == actions)
            .ok_or("unapproved-transition")?;
        let new = reg.facts(&edge.to)?;
        let a: Value = serde_json::from_slice(&old.manifest).map_err(|_| "invalid-manifest")?;
        let z: Value = serde_json::from_slice(&new.manifest).map_err(|_| "invalid-manifest")?;
        validate_transition(&a, &z, actions)?;
        let ids = actions
            .iter()
            .map(|(_, i)| i.clone())
            .collect::<BTreeSet<_>>();
        for i in old.bindings.keys().chain(new.bindings.keys()) {
            if !ids.contains(i) && old.bindings.get(i) != new.bindings.get(i) {
                return Err("unrelated-package");
            }
        }
        let mut changes = Vec::new();
        for (action, id) in actions {
            let aa = old.bindings.get(id);
            let zz = new.bindings.get(id);
            if action == "update"
                && (aa == zz
                    || aa.map(|a| &a.version) == zz.map(|z| &z.version)
                    || old.lock == new.lock && old.manifest == new.manifest)
            {
                return Err("not-an-update");
            }
            changes.push(json!({"action":action,"id":id,"fromVersion":aa.map(|b|&b.version),"toVersion":zz.map(|b|&b.version),"previousDeclaration":a["applications"].get(id),"nextDeclaration":z["applications"].get(id),"affectedIds":[id],"inputLockHash":old.snap.hashes.get("lock"),"resultLockHash":new.snap.hashes.get("lock")}));
        }
        let old_lock: Value = serde_json::from_slice(&old.lock).map_err(|_| "invalid-lock")?;
        let new_lock: Value = serde_json::from_slice(&new.lock).map_err(|_| "invalid-lock")?;
        if let Some(first) = changes.first_mut() {
            first["lockChanges"] = review_lock(&old_lock, &new_lock)?;
            first["lockFormattingOnly"] = json!(old.lock != new.lock && old_lock == new_lock);
        }
        Ok(Proposal {
            before: old.snap,
            after: new.snap,
            affected: ids.into_iter().collect(),
            changes,
        })
    }
    fn current(&self) -> R<Snapshot> {
        Registry::open()?.current().map(|(_, g)| g.snap)
    }
    fn can_apply(&self) -> bool {
        true
    }
    fn start(&self, b: Arc<Broker>, r: Record) -> R<()> {
        std::thread::Builder::new()
            .name("mosaic-vm-apply".into())
            .spawn(move || {
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| execute(&b, &r)));
                if !matches!(result, Ok(Ok(()))) {
                    if let Ok(current) = b.status(&r.owner, &r.id) {
                        match current.state {
                            Stage::Building => {
                                let _ = b.build_failed(&r.id);
                            }
                            Stage::Committing | Stage::Verifying | Stage::RecoveryRequired => {
                                let _ = rollback(&b, &r);
                            }
                            _ => {}
                        }
                    }
                }
            })
            .map_err(|_| "worker-unavailable")?;
        Ok(())
    }
}
/// Review-only overlay. The original bytes and immutable plan hashes remain the
/// authorization boundary. Never return URLs, paths, query strings or arbitrary
/// source fields. Follows expressions are identified by digest, not guessed.
pub fn review_lock(before: &Value, after: &Value) -> R<Value> {
    type Ob = serde_json::Map<String, Value>;
    fn name(s: &str) -> bool {
        !s.is_empty()
            && s.len() <= 128
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    }
    fn dig(v: &Value) -> String {
        hash(v.to_string().as_bytes())
    }
    fn parts(v: &Value) -> R<(&Ob, &str, Option<&Ob>)> {
        let all = v["nodes"].as_object().ok_or("invalid-lock")?;
        let root = v["root"]
            .as_str()
            .filter(|v| name(v))
            .ok_or("invalid-lock")?;
        if all.len() > 2048 || !all.contains_key(root) {
            return Err("invalid-lock");
        }
        let inputs = all[root].get("inputs");
        if inputs.is_some_and(|x| !x.is_object()) {
            return Err("invalid-lock");
        }
        Ok((all, root, inputs.and_then(Value::as_object)))
    }
    fn brief(v: Option<&Value>) -> Value {
        let Some(v) = v else { return Value::Null };
        let x = &v["locked"];
        let rev = x["rev"]
            .as_str()
            .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit()));
        let nar = x["narHash"].as_str().filter(|s| {
            s.strip_prefix("sha256-").is_some_and(|h| {
                h.len() == 44
                    && h.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"+/=".contains(&c))
            })
        });
        json!({"revision":rev,"contentHash":nar,"nodeDigest":dig(v)})
    }
    fn target<'a>(all: &'a Ob, link: Option<&Value>) -> (Value, Option<&'a str>) {
        match link {
            None => (Value::Null, None),
            Some(v) => match v.as_str().and_then(|k| all.get_key_value(k)) {
                Some((k, node)) => (brief(Some(node)), Some(k)),
                None => (
                    json!({"revision":null,"resolution":"unknown","referenceDigest":dig(v)}),
                    None,
                ),
            },
        }
    }
    fn push(rows: &mut Vec<Value>, scope: &str, input: &str, l: Value, r: Value) -> R<()> {
        if !name(input) {
            return Err("lock-name-unreviewable");
        }
        if rows.len() >= 64 {
            return Err("lock-diff-too-large");
        }
        rows.push(json!({"input":input,"scope":scope,"change":if l.is_null(){"added"}else if r.is_null(){"removed"}else{"changed"},"before":l,"after":r}));
        Ok(())
    }
    let (a, ar, al) = parts(before)?;
    let (b, br, bl) = parts(after)?;
    let keys: BTreeSet<_> = al
        .into_iter()
        .flat_map(|x| x.keys())
        .chain(bl.into_iter().flat_map(|x| x.keys()))
        .collect();
    let mut represented = BTreeSet::<String>::new();
    let mut rows = Vec::new();
    for id in keys {
        let l = al.and_then(|m| m.get(id));
        let r = bl.and_then(|m| m.get(id));
        let (lv, lk) = target(a, l);
        let (rv, rk) = target(b, r);
        if l != r || lv != rv {
            push(&mut rows, "root-input", id, lv, rv)?
        }
        if lk == rk {
            if let Some(k) = lk {
                represented.insert(k.to_owned());
            }
        }
    }
    let keys: BTreeSet<_> = a.keys().chain(b.keys()).collect();
    for k in keys {
        if (k == ar || k == br) || represented.contains(k) || a.get(k) == b.get(k) {
            continue;
        }
        push(&mut rows, "lock-node", k, brief(a.get(k)), brief(b.get(k)))?
    }
    if before != after && rows.is_empty() {
        rows.push(json!({"input":"root","scope":"lock-metadata","change":"changed","before":{"nodeDigest":dig(before)},"after":{"nodeDigest":dig(after)}}))
    }
    Ok(Value::Array(rows))
}
