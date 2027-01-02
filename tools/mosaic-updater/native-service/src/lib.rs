//! Transaction state and system-bus protocol. No client strings become commands or paths.
pub mod host;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Mutex,
};
pub type R<T> = Result<T, &'static str>;
pub const TTL: u64 = 300;
const MAX_RECORDS: usize = 256;
const CAP: u64 = 8 * 1024 * 1024;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Caller {
    pub uid: u32,
    pub unique: String,
    pub bus: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub generation: String,
    pub hashes: BTreeMap<String, String>,
}
impl Snapshot {
    fn valid(&self) -> bool {
        host::store_path(&self.generation)
            && self.hashes.len() <= 16
            && [
                "hardware", "manifest", "lock", "policy", "machine", "source",
            ]
            .iter()
            .all(|k| self.hashes.contains_key(*k))
            && self.hashes.values().all(|h| {
                h.len() == 64
                    && h.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub before: Snapshot,
    pub after: Snapshot,
    pub changes: Vec<Value>,
    pub affected: Vec<String>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Stage {
    Prepared,
    Building,
    Committing,
    Verifying,
    Completed,
    Cancelled,
    BuildFailed,
    RolledBack,
    RecoveryRequired,
}
impl Stage {
    pub fn can_cancel(self) -> bool {
        matches!(self, Self::Prepared | Self::Building)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub id: String,
    pub owner: Caller,
    pub created: u64,
    pub expires: u64,
    pub state: Stage,
    pub plan: Proposal,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Records {
    version: u32,
    rows: BTreeMap<String, Record>,
}
pub fn validate(actions: &[(String, String)]) -> R<()> {
    if actions.is_empty() || actions.len() > 64 {
        return Err("invalid-actions");
    }
    for (a, k) in actions {
        if !matches!(
            a.as_str(),
            "install" | "remove" | "update" | "update-source"
        ) || k.is_empty()
            || k.len() > 192
            || !k.as_bytes()[0].is_ascii_alphanumeric()
            || !k
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
        {
            return Err("invalid-actions");
        }
    }
    Ok(())
}
pub struct Broker {
    dir: PathBuf,
    _lease: File,
    rows: Mutex<Records>,
}
impl Broker {
    pub fn open(dir: &Path, uid: u32) -> R<Self> {
        let meta = fs::symlink_metadata(dir).map_err(|_| "state-directory")?;
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o022 != 0 {
            return Err("unsafe-state-directory");
        }
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(dir.join("service.lock"))
            .map_err(|_| "state-lock")?;
        let m = f.metadata().map_err(|_| "state-lock")?;
        if !m.is_file() || m.nlink() != 1 || m.uid() != uid || m.mode() & 0o077 != 0 {
            return Err("unsafe-state-lock");
        }
        f.try_lock().map_err(|_| "daemon-busy")?;
        let p = dir.join("transactions-v1.json");
        let mut rows = match fs::symlink_metadata(&p) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Records {
                version: 1,
                rows: BTreeMap::new(),
            },
            Ok(m) if m.mode() & 0o077 == 0 => {
                serde_json::from_slice::<Records>(&host::protected(&p, uid, CAP)?)
                    .map_err(|_| "corrupt-journal")?
            }
            _ => return Err("unsafe-journal"),
        };
        if rows.version != 1 || rows.rows.len() > MAX_RECORDS {
            return Err("corrupt-journal");
        }
        for (k, v) in rows.rows.iter_mut() {
            if k != &v.id
                || !valid_id(k)
                || !v.plan.before.valid()
                || !v.plan.after.valid()
                || v.created.checked_add(TTL) != Some(v.expires)
            {
                return Err("corrupt-journal");
            }
            v.state = match v.state {
                Stage::Building => Stage::BuildFailed,
                Stage::Committing | Stage::Verifying => Stage::RecoveryRequired,
                s => s,
            };
        }
        let b = Self {
            dir: dir.into(),
            _lease: f,
            rows: Mutex::new(rows),
        };
        b.change(|_| Ok(()))?;
        Ok(b)
    }
    /// Commit a full new journal with fsync before returning the transition.
    fn change<T>(&self, f: impl FnOnce(&mut Records) -> R<T>) -> R<T> {
        let mut guard = self.rows.lock().map_err(|_| "state-unavailable")?;
        let mut next = guard.clone();
        let result = f(&mut next)?;
        let bytes = serde_json::to_vec(&next).map_err(|_| "journal-write")?;
        if bytes.len() > CAP as usize {
            return Err("journal-full");
        }
        let mut tmp = tempfile::NamedTempFile::new_in(&self.dir).map_err(|_| "journal-write")?;
        tmp.write_all(&bytes)
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|_| "journal-write")?;
        tmp.persist(self.dir.join("transactions-v1.json"))
            .map_err(|_| "journal-write")?;
        *guard = next;
        if File::open(&self.dir).and_then(|d| d.sync_all()).is_err() {
            for row in guard.rows.values_mut() {
                if matches!(
                    row.state,
                    Stage::Building | Stage::Committing | Stage::Verifying
                ) {
                    row.state = Stage::RecoveryRequired
                }
            }
            return Err("journal-sync");
        };
        Ok(result)
    }
    pub fn prepare(&self, owner: Caller, plan: Proposal, now: u64) -> R<Record> {
        if !plan.before.valid()
            || !plan.after.valid()
            || plan.changes.is_empty()
            || plan.changes.len() > 128
            || plan.affected.is_empty()
            || plan.affected.len() > 2048
        {
            return Err("invalid-plan");
        }
        let size = serde_json::to_vec(&plan).map_err(|_| "invalid-plan")?.len();
        if size > 65536 {
            return Err("plan-too-large");
        }
        self.change(|d| {
            if d.rows.values().any(|r| r.state == Stage::RecoveryRequired) {
                return Err("recovery-required");
            }
            if d.rows.values().any(|r| {
                matches!(
                    r.state,
                    Stage::Building | Stage::Committing | Stage::Verifying
                )
            }) {
                return Err("busy");
            }
            // Each client is bounded; stale prepared plans retain no authority.
            for r in d.rows.values_mut() {
                if r.state == Stage::Prepared && (r.expires <= now || r.created > now) {
                    r.state = Stage::Cancelled;
                }
            }
            if d.rows
                .values()
                .filter(|r| r.owner.uid == owner.uid && r.state == Stage::Prepared)
                .count()
                >= 8
            {
                return Err("too-many-plans");
            }
            if d.rows.len() >= MAX_RECORDS {
                let old = d
                    .rows
                    .values()
                    .filter(|r| {
                        matches!(
                            r.state,
                            Stage::Cancelled
                                | Stage::Completed
                                | Stage::RolledBack
                                | Stage::BuildFailed
                        )
                    })
                    .min_by_key(|r| r.created)
                    .map(|r| r.id.clone())
                    .ok_or("journal-full")?;
                d.rows.remove(&old);
            }
            let mut bits = [0u8; 16];
            File::open("/dev/urandom")
                .and_then(|mut f| f.read_exact(&mut bits))
                .map_err(|_| "id-unavailable")?;
            let id = bits.iter().map(|b| format!("{b:02x}")).collect::<String>();
            if d.rows.contains_key(&id) {
                return Err("id-unavailable");
            }
            let record = Record {
                id: id.clone(),
                owner,
                created: now,
                expires: now.checked_add(TTL).ok_or("clock-error")?,
                plan,
                state: Stage::Prepared,
            };
            d.rows.insert(id, record.clone());
            Ok(record)
        })
    }
    pub fn status(&self, c: &Caller, id: &str) -> R<Record> {
        if !valid_id(id) {
            return Err("unknown-plan");
        }
        self.rows
            .lock()
            .map_err(|_| "state-unavailable")?
            .rows
            .get(id)
            .filter(|r| r.owner.uid == c.uid)
            .cloned()
            .ok_or("unknown-plan")
    }
    /// Reconcile under the same lock as Begin. A vanished initiating connection or expired preview cannot cross this point.
    pub fn reconcile_preview(
        &self,
        c: &Caller,
        id: &str,
        now: u64,
        disconnected: bool,
    ) -> R<Record> {
        let row = self.status(c, id)?;
        if row.state != Stage::Prepared
            || (!disconnected && now >= row.created && now < row.expires)
        {
            return Ok(row);
        }
        self.change(|d| {
            let row = d
                .rows
                .get_mut(id)
                .filter(|r| r.owner.uid == c.uid)
                .ok_or("unknown-plan")?;
            if row.state == Stage::Prepared
                && (disconnected || now < row.created || now >= row.expires)
            {
                row.state = Stage::Cancelled
            }
            Ok(row.clone())
        })
    }
    pub fn begin(
        &self,
        c: &Caller,
        id: &str,
        actual: &Snapshot,
        now: u64,
        authorized: bool,
    ) -> R<Record> {
        self.change(|d| {
            let r = d.rows.get(id).ok_or("unknown-plan")?;
            if r.owner != *c {
                return Err("not-plan-owner");
            }
            if !authorized {
                return Err("not-authorized");
            }
            if r.state != Stage::Prepared {
                return Err("already-started");
            }
            if now < r.created || now >= r.expires {
                return Err("expired");
            }
            if r.plan.before != *actual {
                return Err("changed-inputs");
            }
            if d.rows.values().any(|r| r.state == Stage::RecoveryRequired) {
                return Err("recovery-required");
            }
            if d.rows.values().any(|r| {
                matches!(
                    r.state,
                    Stage::Building | Stage::Committing | Stage::Verifying
                )
            }) {
                return Err("busy");
            }
            let r = d.rows.get_mut(id).ok_or("unknown-plan")?;
            r.state = Stage::Building;
            Ok(r.clone())
        })
    }
    pub fn cancel(&self, c: &Caller, id: &str) -> R<Record> {
        self.change(|d| {
            let r = d.rows.get_mut(id).ok_or("unknown-plan")?;
            if r.owner != *c {
                return Err("not-plan-owner");
            }
            if !r.state.can_cancel() {
                return Err("commit-in-progress");
            }
            r.state = Stage::Cancelled;
            Ok(r.clone())
        })
    }
    pub fn built(&self, id: &str, before: &Snapshot, candidate: &Snapshot, _now: u64) -> R<()> {
        let valid = self.change(|d| {
            let r = d.rows.get_mut(id).ok_or("unknown-plan")?;
            if r.state != Stage::Building {
                return Err("not-building");
            }
            let valid = r.plan.before == *before && r.plan.after == *candidate;
            r.state = if valid {
                Stage::Committing
            } else {
                Stage::BuildFailed
            };
            Ok(valid)
        })?;
        if valid {
            Ok(())
        } else {
            Err("changed-inputs")
        }
    }
    pub fn build_failed(&self, id: &str) -> R<()> {
        self.change(|d| {
            let r = d.rows.get_mut(id).ok_or("unknown-plan")?;
            if r.state == Stage::Cancelled {
                return Ok(());
            }
            if r.state != Stage::Building {
                return Err("not-building");
            }
            r.state = Stage::BuildFailed;
            Ok(())
        })
    }
    pub fn switched(&self, id: &str) -> R<()> {
        self.change(|d| {
            let r = d.rows.get_mut(id).ok_or("unknown-plan")?;
            if r.state != Stage::Committing {
                return Err("not-committing");
            }
            r.state = Stage::Verifying;
            Ok(())
        })
    }
    pub fn verify(&self, id: &str, observed: &Snapshot) -> R<()> {
        let ok = self.change(|d| {
            let r = d.rows.get_mut(id).ok_or("unknown-plan")?;
            if r.state != Stage::Verifying {
                return Err("not-verifying");
            }
            let ok = observed == &r.plan.after;
            r.state = if ok {
                Stage::Completed
            } else {
                Stage::RecoveryRequired
            };
            Ok(ok)
        })?;
        if ok {
            Ok(())
        } else {
            Err("verification-failed")
        }
    }
    pub fn needs_recovery(&self) -> R<Vec<Record>> {
        Ok(self
            .rows
            .lock()
            .map_err(|_| "state-unavailable")?
            .rows
            .values()
            .filter(|r| r.state == Stage::RecoveryRequired)
            .cloned()
            .collect())
    }
    pub fn mark_recovery(&self, id: &str) -> R<()> {
        self.change(|d| {
            let r = d.rows.get_mut(id).ok_or("unknown-plan")?;
            if !matches!(
                r.state,
                Stage::Committing | Stage::Verifying | Stage::RecoveryRequired
            ) {
                return Err("not-committing");
            }
            r.state = Stage::RecoveryRequired;
            Ok(())
        })
    }
    pub fn rollback_verified(&self, id: &str, observed: &Snapshot) -> R<()> {
        self.change(|d| {
            let r = d.rows.get_mut(id).ok_or("unknown-plan")?;
            if r.state != Stage::RecoveryRequired || r.plan.before != *observed {
                return Err("recovery-required");
            }
            r.state = Stage::RolledBack;
            Ok(())
        })
    }
    pub fn blocked(&self) -> bool {
        self.rows
            .lock()
            .map(|d| d.rows.values().any(|r| r.state == Stage::RecoveryRequired))
            .unwrap_or(true)
    }
}
fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub mod bus;

#[cfg(feature = "acceptance-vm")]
pub mod fixture;
