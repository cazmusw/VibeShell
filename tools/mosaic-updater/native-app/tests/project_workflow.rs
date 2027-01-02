use mosaic_updater_application::project_workflow::*;
use mosaic_updater_core::project::{digest_bytes, Edit, Project};
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
fn template() -> &'static [u8] {
    br#"{ "formatVersion":2, "applications":{"first":{"type":"package","group":"apps","settings":{"color":"blue"}}}, "future": {"$serde_json::private::Number":"extension","precise":123456789012345678901234567890123456789.5000000001} }
"#
}
struct Tree(PathBuf);
impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn tree() -> Tree {
    static N: AtomicUsize = AtomicUsize::new(0);
    let path = std::env::temp_dir().join(format!(
        "mosaic-format2-test-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&path).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir_all(path.join("project/settings")).unwrap();
    fs::write(
        path.join("project/settings/package-sources.json"),
        template(),
    )
    .unwrap();
    fs::write(
        path.join("project/flake.lock"),
        br#"{"root":"root","version":7,"nodes":{"root":{"inputs":{}}}}"#,
    )
    .unwrap();
    Tree(path)
}
fn model() -> Project {
    let mut p = Project::parse(template()).unwrap();
    p.apply(Edit::AddPackage {
        key: "vlc".into(),
        source: "stable".into(),
        group: "video".into(),
    })
    .unwrap();
    p
}
#[test]
fn private_backup_exact_restore_and_no_activation() {
    let t = tree();
    let root = t.0.join("project");
    let state = t.0.join("state");
    let p = model();
    let r = preview_save(&root, &p).unwrap();
    assert_eq!(r.before_sha, digest_bytes(template()));
    assert_eq!(r.changes.len(), 1);
    assert!(preview_restore(&root, &state).unwrap().is_none());
    confirm_save(&root, &state, &p, &r).unwrap();
    let rec = preview_restore(&root, &state).unwrap().unwrap();
    assert_eq!(rec.after_sha, r.after_sha);
    assert_eq!(rec.before_sha, r.before_sha);
    assert!(!rec.when.is_empty());
    confirm_restore(&root, &state, &rec).unwrap();
    assert_eq!(
        fs::read(root.join("settings/package-sources.json")).unwrap(),
        template()
    );
    assert!(preview_restore(&root, &state).unwrap().is_none());
}
#[test]
fn stale_revision_and_forged_receipt_rejected() {
    let t = tree();
    let root = t.0.join("project");
    let state = t.0.join("state");
    let p = model();
    let r = preview_save(&root, &p).unwrap();
    let f = root.join("settings/package-sources.json");
    fs::rename(&f, f.with_extension("before")).unwrap();
    fs::write(&f, template()).unwrap();
    assert!(confirm_save(&root, &state, &p, &r).is_err());
    assert_eq!(fs::read(&f).unwrap(), template());
    let r = preview_save(&root, &p).unwrap();
    confirm_save(&root, &state, &p, &r).unwrap();
    let rec = preview_restore(&root, &state).unwrap().unwrap();
    let key = digest_bytes(root.to_str().unwrap().as_bytes());
    let path = state
        .join("mosaic-applications/project-backups")
        .join(format!("{key}.json"));
    let mut raw: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let s = String::from_utf8(template().to_vec())
        .unwrap()
        .replace("extension", "forged");
    raw["before_sha"] = digest_bytes(s.as_bytes()).into();
    raw["before"] = s.into();
    fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
    assert!(preview_restore(&root, &state).is_err());
    assert!(confirm_restore(&root, &state, &rec).is_err());
    assert_eq!(digest_bytes(&fs::read(f).unwrap()), r.after_sha);
}
#[test]
fn draft_replay_strict_private_scope() {
    let t = tree();
    let root = t.0.join("project");
    let state = t.0.join("state");
    let p = model();
    let mut b = Project::parse(template()).unwrap();
    assert!(!load_draft(&root, &state, &mut b).unwrap());
    persist_draft(&root, &state, &p).unwrap();
    let dir = state.join("mosaic-applications/drafts");
    let path = fs::read_dir(&dir).unwrap().next().unwrap().unwrap().path();
    assert_eq!(
        fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(load_draft(&root, &state, &mut b).unwrap());
    assert_eq!(b.document(), p.document());
    clear_draft(&root, &state).unwrap();
    fs::write(t.0.join("foreign"), b"foreign").unwrap();
    symlink(t.0.join("foreign"), &path).unwrap();
    assert!(persist_draft(&root, &state, &p).is_err());
    assert!(clear_draft(&root, &state).is_err());
    assert_eq!(fs::read(t.0.join("foreign")).unwrap(), b"foreign");
}
#[test]
fn finishing_old_session_never_clears_a_different_draft() {
    let t = tree();
    let root = t.0.join("project");
    let state = t.0.join("state");
    let a = model();
    let mut b = model();
    b.apply(Edit::AddPackage {
        key: "other".into(),
        source: "unstable".into(),
        group: "apps".into(),
    })
    .unwrap();
    persist_draft(&root, &state, &b).unwrap();
    assert!(!clear_draft_if_matches(&root, &state, &a).unwrap());
    let mut recovered = Project::parse(template()).unwrap();
    assert!(load_draft(&root, &state, &mut recovered).unwrap());
    assert_eq!(b.document(), recovered.document());
    assert!(clear_draft_if_matches(&root, &state, &b).unwrap());
    assert!(!clear_draft_if_matches(&root, &state, &b).unwrap());
}
