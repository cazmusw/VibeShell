//! Native, unprivileged user-project save and recovery. Public previews carry
//! an exact private before/after pair; an old confirmation cannot be reused.
use mosaic_updater_core::project::{digest_bytes as digest, receipt_object, Change, Project};
use mosaic_updater_storage::journal::{Area, Journal, Slot};
use mosaic_updater_storage::project_files::{
    read_lock, read_manifest_revision, save_manifest, Revision,
};
use serde_json::json;
use std::io;
use std::path::Path;
const SCHEMA: &[u8] = include_bytes!("../../resources/package-sources.schema.json");
fn io_err(e: io::Error) -> String {
    e.to_string()
}
fn name(p: &Path) -> Result<&str, String> {
    p.to_str().ok_or_else(|| "Unsupported project path".into())
}
fn checked(p: &Project, root: &Path) -> Result<Vec<u8>, String> {
    p.checked_content(SCHEMA, root)
}
fn bounded(changes: &[Change]) -> Result<(), String> {
    let mut n = 0;
    for c in changes {
        n += c.path.iter().map(|k| k.len() + 1).sum::<usize>()
            + c.before.as_ref().map_or(0, |v| v.to_string().len())
            + c.after.as_ref().map_or(0, |v| v.to_string().len());
        if n > 512 * 1024 {
            return Err("Comparison exceeds 512 KiB; not approved".into());
        }
    }
    Ok(())
}
fn valid_time(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 25 {
        return false;
    }
    for (i, b) in bytes.iter().enumerate() {
        if !match i {
            4 | 7 => *b == b'-',
            10 => *b == b'T',
            13 | 16 | 22 => *b == b':',
            19 => matches!(*b, b'+' | b'-'),
            _ => b.is_ascii_digit(),
        } {
            return false;
        }
    }
    true
}
fn now() -> Result<String, String> {
    let at = unsafe { libc::time(std::ptr::null_mut()) };
    let mut buf = std::mem::MaybeUninit::uninit();
    if unsafe { libc::gmtime_r(&at, buf.as_mut_ptr()) }.is_null() {
        return Err("Cannot record recovery time".into());
    }
    let t = unsafe { buf.assume_init() };
    Ok(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}+00:00",
        t.tm_year + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec
    ))
}
pub struct SaveReview {
    pub changes: Vec<Change>,
    pub before_sha: String,
    pub after_sha: String,
    rev: Revision,
    content: Vec<u8>,
}
pub fn preview_save(root: &Path, project: &Project) -> Result<SaveReview, String> {
    let rev = read_manifest_revision(root).map_err(io_err)?;
    if rev.bytes() != project.baseline() {
        return Err("Project changed; re-read or resolve conflicts".into());
    }
    let changes = project.changes();
    if changes.is_empty() {
        return Err("No pending changes".into());
    }
    bounded(&changes)?;
    let content = checked(project, root)?;
    // Never present a destructive save as recoverable when the reverse editor
    // policy cannot faithfully reconstruct an opaque or unsupported record.
    let mut reversed = Project::parse(&content)?.with_lock(&read_lock(root).map_err(io_err)?)?;
    reversed.review_reverse(rev.bytes())?;
    checked(&reversed, root)?;
    Ok(SaveReview {
        changes,
        before_sha: digest(rev.bytes()),
        after_sha: digest(&content),
        rev,
        content,
    })
}
pub fn confirm_save(
    root: &Path,
    state: &Path,
    p: &Project,
    review: &SaveReview,
) -> Result<(), String> {
    let journal = Journal::open(root, state, Area::Backups, true).map_err(io_err)?;
    let cur = preview_save(root, p)?;
    if cur.rev.bytes() != review.rev.bytes()
        || cur.content != review.content
        || cur.before_sha != review.before_sha
        || cur.after_sha != review.after_sha
    {
        return Err("Save preview is stale".into());
    }
    // Preserve the last completed receipt. Pending becomes active only when
    // exact new bytes are present; a crash before the CAS leaves Current valid.
    let receipt = json!({"v":1,"key":journal.key(),"time":now()?,"before_sha":cur.before_sha,"after_sha":cur.after_sha,"before":std::str::from_utf8(cur.rev.bytes()).map_err(|_|"Invalid baseline")?});
    let raw = serde_json::to_vec(&receipt).map_err(|e| e.to_string())?;
    // If the previous save succeeded but final journal promotion was interrupted,
    // promote its valid pending receipt before reusing that slot.
    if let Some(old) = journal.read(Slot::Pending).map_err(io_err)? {
        let receipt = receipt_object(&old)?;
        if receipt["after_sha"] == cur.before_sha {
            journal.promote().map_err(io_err)?;
        }
    }
    journal.write(Slot::Pending, &raw).map_err(io_err)?;
    save_manifest(root, &review.rev, &review.content).map_err(io_err)?;
    let published = read_manifest_revision(root)
        .map_err(|e| format!("Manifest written, cannot confirm recovery receipt: {e}"))?;
    if published.bytes() != cur.content {
        return Err("Manifest has changed since saving; recovery receipt not promoted".into());
    }
    journal
        .promote()
        .map_err(|e| format!("Saved; pending recovery receipt retained: {e}"))
}
pub struct RestoreReview {
    pub changes: Vec<Change>,
    pub before_sha: String,
    pub after_sha: String,
    pub when: String,
    receipt: Vec<u8>,
    before: Vec<u8>,
    rev: Revision,
}
fn inspect(root: &Path, journal: &Journal) -> Result<Option<RestoreReview>, String> {
    let rev = read_manifest_revision(root).map_err(io_err)?;
    let current_sha = digest(rev.bytes());
    let pending = journal.read(Slot::Pending).map_err(io_err)?;
    let active = journal.read(Slot::Current).map_err(io_err)?;
    let rec = match pending {
        Some(raw) if receipt_object(&raw)?["after_sha"] == current_sha => Some(raw),
        _ => active,
    };
    let Some(raw) = rec else { return Ok(None) };
    let obj = receipt_object(&raw)?;
    let before = obj["before"]
        .as_str()
        .ok_or("Malformed receipt")?
        .as_bytes()
        .to_vec();
    let when = obj["time"]
        .as_str()
        .ok_or("Missing recovery timestamp")?
        .to_owned();
    if obj.as_object().unwrap().len() != 6
        || obj["v"].as_u64() != Some(1)
        || obj["key"] != journal.key()
        || obj["before_sha"] != digest(&before)
        || !valid_time(&when)
    {
        return Err("Invalid recovery receipt".into());
    }
    if before == rev.bytes() {
        return Ok(None);
    }
    if obj["after_sha"] != current_sha {
        return Err("File changed after save; restore blocked".into());
    }
    let mut model = Project::parse(rev.bytes())?.with_lock(&read_lock(root).map_err(io_err)?)?;
    model.review_reverse(&before)?;
    checked(&model, root)?;
    let changes = model.changes();
    bounded(&changes)?;
    Ok(Some(RestoreReview {
        changes,
        when,
        before_sha: digest(&before),
        after_sha: current_sha,
        receipt: raw,
        before,
        rev,
    }))
}
pub fn preview_restore(root: &Path, state: &Path) -> Result<Option<RestoreReview>, String> {
    let j = match Journal::open(root, state, Area::Backups, false) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        r => r.map_err(io_err)?,
    };
    inspect(root, &j)
}
pub fn confirm_restore(root: &Path, state: &Path, review: &RestoreReview) -> Result<(), String> {
    let j = Journal::open(root, state, Area::Backups, false).map_err(io_err)?;
    let r = inspect(root, &j)?.ok_or("No restorable revision")?;
    if r.receipt != review.receipt
        || r.before != review.before
        || r.rev.bytes() != review.rev.bytes()
        || r.before_sha != review.before_sha
        || r.after_sha != review.after_sha
    {
        return Err("Recovery confirmation is stale".into());
    }
    save_manifest(root, &review.rev, &review.before).map_err(io_err)?;
    if read_manifest_revision(root).map_err(io_err)?.bytes() != review.before {
        return Err("Restore could not be verified".into());
    }
    Ok(())
}
pub fn persist_draft(root: &Path, state: &Path, p: &Project) -> Result<(), String> {
    let raw = p.draft(name(root)?)?;
    let j = Journal::open(root, state, Area::Drafts, true).map_err(io_err)?;
    j.write(Slot::Current, &raw).map_err(io_err)
}
pub fn load_draft(root: &Path, state: &Path, p: &mut Project) -> Result<bool, String> {
    let j = match Journal::open(root, state, Area::Drafts, false) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        r => r.map_err(io_err)?,
    };
    let Some(raw) = j.read(Slot::Current).map_err(io_err)? else {
        return Ok(false);
    };
    if read_manifest_revision(root).map_err(io_err)?.bytes() != p.baseline() {
        return Err("Project changed since draft".into());
    }
    p.restore_draft(name(root)?, &raw)
}
pub fn clear_draft(root: &Path, state: &Path) -> Result<(), String> {
    let j = match Journal::open(root, state, Area::Drafts, false) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        r => r.map_err(io_err)?,
    };
    j.clear(Slot::Current).map_err(io_err)
}
/// A background save may finish after another UI has changed the journal.
/// Compare the full serialized draft and clear under the same directory lock.
pub fn clear_draft_if_matches(root: &Path, state: &Path, p: &Project) -> Result<bool, String> {
    let expected = p.draft(name(root)?)?;
    let j = match Journal::open(root, state, Area::Drafts, false) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        r => r.map_err(io_err)?,
    };
    if j.read(Slot::Current).map_err(io_err)?.as_deref() != Some(&expected) {
        return Ok(false);
    }
    j.clear(Slot::Current).map_err(io_err)?;
    Ok(true)
}
