use mosaic_updater_storage::snapshot::Snapshot;
use std::{fs, os::unix::fs::symlink};
fn inputs() -> Vec<String> {
    ["flake.nix", "flake.lock", "settings/package-sources.json"]
        .map(str::to_string)
        .to_vec()
}
fn base() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    fs::create_dir(t.path().join("settings")).unwrap();
    for name in inputs() {
        fs::write(t.path().join(&name), name.as_bytes()).unwrap()
    }
    fs::create_dir(t.path().join("tests")).unwrap();
    fs::write(t.path().join("tests/fixture"), b"audit only").unwrap();
    t
}
#[test]
fn private_snapshot_exports_only_trusted_inputs() {
    let t = base();
    let s = Snapshot::capture(t.path(), &inputs()).unwrap();
    assert_eq!(
        fs::read(s.path().join("flake.lock")).unwrap(),
        b"flake.lock"
    );
    assert!(!s.path().join("tests").exists());
    s.verify().unwrap();
    fs::write(t.path().join("tests/fixture"), b"new").unwrap();
    assert!(s.verify().is_err());
}
#[test]
fn stale_staged_file_fails() {
    let t = base();
    let s = Snapshot::capture(t.path(), &inputs()).unwrap();
    fs::write(s.path().join("flake.lock"), b"other").unwrap();
    assert!(s.verify().is_err());
}
#[test]
fn unknown_files_and_links_never_exported() {
    let t = base();
    fs::write(t.path().join("personal.txt"), b"secret").unwrap();
    assert!(Snapshot::capture(t.path(), &inputs()).is_err());
    fs::remove_file(t.path().join("personal.txt")).unwrap();
    fs::remove_file(t.path().join("flake.lock")).unwrap();
    symlink("flake.nix", t.path().join("flake.lock")).unwrap();
    assert!(Snapshot::capture(t.path(), &inputs()).is_err());
    fs::remove_file(t.path().join("flake.lock")).unwrap();
    fs::hard_link(t.path().join("flake.nix"), t.path().join("flake.lock")).unwrap();
    assert!(Snapshot::capture(t.path(), &inputs()).is_err());
}

#[test]
fn candidate_readmes_are_audit_only_and_their_changes_invalidate() {
    let t = base();
    let mut allowed = inputs();
    let packages = [
        ("modules/compatibility/proton-launch-rs", "README.md"),
        ("modules/compatibility/windows-native", "README.ru.md"),
        ("modules/compatibility/windows-native", "MANAGED.ru.md"),
    ];
    for (dir, readme) in packages {
        let d = t.path().join(dir);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("Cargo.toml"), b"package fixture").unwrap();
        fs::write(d.join(readme), b"not a build input").unwrap();
        let file = format!("{dir}/Cargo.toml");
        if !allowed.contains(&file) {
            allowed.push(file);
        }
    }
    for (dir, readme) in packages {
        let s = Snapshot::capture(t.path(), &allowed).unwrap();
        for (dir, readme) in packages {
            assert!(!s.path().join(dir).join(readme).exists());
            assert!(s.path().join(dir).join("Cargo.toml").is_file());
        }
        fs::write(t.path().join(dir).join(readme), b"changed notes").unwrap();
        assert!(s.verify().is_err());
    }
}
#[test]
fn candidate_materializes_only_the_two_reviewed_files_and_detects_stale_inodes() {
    use mosaic_updater_storage::snapshot::Inputs;
    let t = base();
    let before_manifest = fs::read(t.path().join("settings/package-sources.json")).unwrap();
    let before_lock = fs::read(t.path().join("flake.lock")).unwrap();
    let original = Inputs {
        manifest: &before_manifest,
        lock: &before_lock,
    };
    let proposed = Inputs {
        manifest: b"new manifest",
        lock: b"new lock",
    };
    let s = Snapshot::capture_candidate(t.path(), &inputs(), original, proposed).unwrap();
    assert_eq!(
        fs::read(s.path().join("settings/package-sources.json")).unwrap(),
        proposed.manifest
    );
    assert_eq!(
        fs::read(s.path().join("flake.lock")).unwrap(),
        proposed.lock
    );
    assert_eq!(
        fs::read(t.path().join("settings/package-sources.json")).unwrap(),
        before_manifest
    );
    assert_eq!(fs::read(t.path().join("flake.lock")).unwrap(), before_lock);
    let (a, b) = s.fingerprints();
    assert_ne!(a, b);
    s.verify().unwrap();
    let revision = s.source_revision();
    let f = t.path().join("flake.lock");
    let other = t.path().join("temporarily-old-lock");
    fs::rename(&f, &other).unwrap();
    fs::write(&f, &before_lock).unwrap();
    fs::remove_file(other).unwrap();
    // Exact bytes are not an excuse to reuse a previous lock revision.
    assert!(s.verify().is_err());
    let s = Snapshot::capture_candidate(t.path(), &inputs(), original, proposed).unwrap();
    assert_ne!(s.source_revision(), revision);
    fs::write(s.path().join("settings/package-sources.json"), b"mutation").unwrap();
    assert!(s.verify().is_err());
    assert!(Snapshot::capture_candidate(
        t.path(),
        &inputs(),
        Inputs {
            manifest: b"stale",
            lock: &before_lock
        },
        proposed
    )
    .is_err());
    assert_eq!(
        fs::read(t.path().join("settings/package-sources.json")).unwrap(),
        before_manifest
    );
    assert_eq!(fs::read(t.path().join("flake.lock")).unwrap(), before_lock);
}
#[test]
fn newly_injected_stage_exclusions_are_not_source_exemptions() {
    use std::os::unix::fs::symlink;
    let t = base();
    // Existing source-only exclusions are never copied. Their names are NOT
    // exempt once introduced into the stage offered to Nix.
    for name in [
        ".git",
        ".idea",
        "__pycache__",
        ".pytest_cache",
        ".mypy_cache",
        ".direnv",
        "docs",
        "tests",
    ] {
        fs::create_dir_all(t.path().join(name)).unwrap();
        fs::write(t.path().join(name).join("secret"), b"keep local").unwrap();
    }
    let s = Snapshot::capture(t.path(), &inputs()).unwrap();
    for name in [
        ".git",
        ".idea",
        "__pycache__",
        ".pytest_cache",
        ".mypy_cache",
        ".direnv",
        "docs",
        "tests",
        "settings/.git",
        "settings/__pycache__",
    ] {
        let p = s.path().join(name);
        assert!(!p.exists());
        fs::create_dir(&p).unwrap();
        fs::write(p.join("injected"), b"must not export").unwrap();
        assert!(s.verify().is_err(), "{name}");
        fs::remove_dir_all(&p).unwrap();
        s.verify().unwrap();
    }
    for name in ["result", "result-2"] {
        let link = s.path().join(name);
        symlink("/nix/store/00000000000000000000000000000000-system", &link).unwrap();
        assert!(s.verify().is_err(), "{name}");
        fs::remove_file(&link).unwrap();
    }
}
#[test]
fn successful_build_link_must_keep_exact_target_and_identity() {
    use std::os::unix::fs::symlink;
    use std::path::Path;
    let t = base();
    let s = Snapshot::capture(t.path(), &inputs()).unwrap();
    let expected = Path::new("/nix/store/00000000000000000000000000000000-system");
    let link = s.path().join("result");
    assert!(s.record_result(expected).is_err());
    symlink(expected, &link).unwrap();
    let proof = s.record_result(expected).unwrap();
    assert!(s.verify().is_err());
    s.verify_result(&proof).unwrap();
    symlink(expected, s.path().join("result-2")).unwrap();
    assert!(s.verify_result(&proof).is_err());
    fs::remove_file(s.path().join("result-2")).unwrap();
    let before = s.path().join("displaced");
    fs::rename(&link, &before).unwrap();
    symlink(expected, &link).unwrap();
    fs::remove_file(before).unwrap();
    assert!(s.verify_result(&proof).is_err());
    fs::remove_file(&link).unwrap();
    symlink("/tmp/private", &link).unwrap();
    assert!(s.record_result(expected).is_err());
}

#[test]
fn private_agent_desktops_is_opaque_only_in_the_source() {
    let source = base();
    let mut names = inputs();
    names.push("tools/mosaic-updater/package.nix".into());
    let tools = source.path().join("tools");
    fs::create_dir_all(tools.join("mosaic-updater")).unwrap();
    fs::write(tools.join("mosaic-updater/package.nix"), b"{}").unwrap();
    let private = tools.join("agent-desktops");
    fs::create_dir(&private).unwrap();
    symlink("/private/must-not-be-followed", private.join("unread")).unwrap();
    let snapshot = Snapshot::capture(source.path(), &names).unwrap();
    assert!(!snapshot.path().join("tools/agent-desktops").exists());
    snapshot.verify().unwrap();
    fs::create_dir(snapshot.path().join("tools/agent-desktops")).unwrap();
    assert!(snapshot.verify().is_err());
    fs::remove_file(private.join("unread")).unwrap();
    fs::remove_dir(&private).unwrap();
    symlink(source.path(), &private).unwrap();
    assert!(Snapshot::capture(source.path(), &names).is_err());
    fs::remove_file(&private).unwrap();
    fs::create_dir(tools.join("agent-desktops-other")).unwrap();
    assert!(Snapshot::capture(source.path(), &names).is_err());
}
