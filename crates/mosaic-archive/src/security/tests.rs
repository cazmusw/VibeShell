use super::*;
use std::fs;

fn file(path: &str, n: u64) -> EntryMeta {
    EntryMeta {
        path: path.into(),
        directory: false,
        size: Some(n),
        mode: Some(0o644),
        modified: Some(42),
    }
}
fn put(s: &mut Staging, name: &str, bytes: &[u8]) -> io::Result<()> {
    s.begin(file(name, bytes.len() as u64))?;
    s.write_chunk(bytes)?;
    s.end()
}
fn basic(root: &Path, p: Conflict) -> Staging {
    Staging::new(root, None, p, false, Limits::default()).unwrap()
}
#[test]
fn validators_do_not_reinterpret_paths_or_metatypes() {
    for s in [
        "",
        "/",
        "../other",
        "x/../y",
        "x//y",
        "./a",
        "C:/sample",
        "dir\\sample",
        "x\ny",
    ] {
        assert!(validate_name(s, 64).is_err(), "{s:?}");
    }
    assert!(validate_name("folder/readme.txt", 64).is_ok());
    assert!(validate_name("a/b/c", 2).is_err());
}
#[test]
fn measures_actual_bytes_and_never_partially_publishes_on_failure() {
    let root = tempfile::tempdir().unwrap();
    let limits = Limits {
        max_bytes: 3,
        max_file_bytes: 3,
        ..Limits::default()
    };
    {
        let mut s = Staging::new(root.path(), Some("new"), Conflict::Ask, false, limits).unwrap();
        s.begin(EntryMeta {
            size: None,
            ..file("note", 0)
        })
        .unwrap();
        s.write_chunk(b"ok").unwrap();
        assert!(s.write_chunk(b"!!").is_err());
    }
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
}
#[test]
fn ask_conflict_preserves_existing_and_publishes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("b"), b"before").unwrap();
    let mut s = basic(tmp.path(), Conflict::Ask);
    put(&mut s, "a", b"new").unwrap();
    put(&mut s, "b", b"new").unwrap();
    assert_eq!(s.commit().unwrap_err().kind(), io::ErrorKind::AlreadyExists);
    assert!(!tmp.path().join("a").exists());
    assert_eq!(fs::read(tmp.path().join("b")).unwrap(), b"before");
}
#[test]
fn rename_both_policies_preserve_contents() {
    for (policy, incoming, old) in [
        (Conflict::RenameIncoming, "note (2).txt", "note.txt"),
        (Conflict::RenameExisting, "note.txt", "note (2).txt"),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("note.txt"), b"old").unwrap();
        let mut s = basic(tmp.path(), policy);
        put(&mut s, "note.txt", b"new").unwrap();
        s.commit().unwrap();
        assert_eq!(fs::read(tmp.path().join(incoming)).unwrap(), b"new");
        assert_eq!(fs::read(tmp.path().join(old)).unwrap(), b"old");
    }
}
#[test]
fn skips_or_replaces_only_by_policy_and_keeps_source_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("source.zip");
    fs::write(&p, b"original").unwrap();
    for policy in [Conflict::Skip, Conflict::Newer] {
        let mut s = basic(tmp.path(), policy);
        put(&mut s, "source.zip", b"new").unwrap();
        s.commit().unwrap();
        assert_eq!(fs::read(&p).unwrap(), b"original");
    }
    let mut s = basic(tmp.path(), Conflict::Replace);
    s.protect_source(&p).unwrap();
    put(&mut s, "source.zip", b"new").unwrap();
    assert!(s.commit().is_err());
    assert_eq!(fs::read(&p).unwrap(), b"original");
    let mut s = basic(tmp.path(), Conflict::Replace);
    put(&mut s, "source.zip", b"new").unwrap();
    s.commit().unwrap();
    assert_eq!(fs::read(&p).unwrap(), b"new");
}
#[test]
fn rejects_implied_directories_as_soon_as_inode_budget_is_exhausted() {
    let t = tempfile::tempdir().unwrap();
    let mut s = Staging::new(
        t.path(),
        Some("new"),
        Conflict::Ask,
        false,
        Limits {
            max_entries: 2,
            ..Limits::default()
        },
    )
    .unwrap();
    assert!(s.begin(file("one/two/note", 0)).is_err());
    assert!(s.commit().is_err());
    assert!(fs::read_dir(t.path()).unwrap().next().is_none());
}
#[test]
fn cancellation_before_publish_preserves_exclusive_staging() {
    let t = tempfile::tempdir().unwrap();
    let mut s = basic(t.path(), Conflict::Ask);
    put(&mut s, "note.txt", b"x").unwrap();
    assert_eq!(
        s.commit_with(&AtomicBool::new(true)).unwrap_err().kind(),
        io::ErrorKind::Interrupted
    );
    assert_eq!(fs::read_dir(t.path()).unwrap().count(), 0);
}
#[test]
fn selected_directory_is_published_whole_with_safe_metadata() {
    let t = tempfile::tempdir().unwrap();
    let mut s = Staging::new(
        t.path(),
        Some("unpacked"),
        Conflict::Ask,
        false,
        Limits::default(),
    )
    .unwrap();
    s.preserve_permissions = true;
    s.begin(EntryMeta {
        path: "d".into(),
        directory: true,
        size: Some(0),
        mode: Some(0o7777),
        modified: Some(40),
    })
    .unwrap();
    s.end().unwrap();
    s.begin(EntryMeta {
        mode: Some(0o6755),
        ..file("d/f", 1)
    })
    .unwrap();
    s.write_chunk(b"x").unwrap();
    s.end().unwrap();
    assert!(!t.path().join("unpacked").exists());
    let path = s.commit().unwrap();
    let m = fs::metadata(path.join("d/f")).unwrap();
    assert_eq!(m.mode() & 0o7777, 0o755);
    assert_eq!(m.mtime(), 42);
    assert_eq!(fs::metadata(path.join("d")).unwrap().mtime(), 40);
}

#[test]
fn normal_write_failure_mid_merge_undoes_already_replaced_data() {
    // No hostile files: an ordinary directory permits reading but not new children.
    if rustix::process::geteuid().is_root() {
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let locked = tmp.path().join("z");
    fs::create_dir(&locked).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o500)).unwrap();
    let old = tmp.path().join("a.txt");
    fs::write(&old, b"original bytes").unwrap();
    let mut s = basic(tmp.path(), Conflict::Replace);
    put(&mut s, "a.txt", b"replacement").unwrap();
    put(&mut s, "z/note.txt", b"second regular entry").unwrap();
    assert_eq!(
        s.commit().unwrap_err().kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(fs::read(old).unwrap(), b"original bytes");
    assert!(!locked.join("note.txt").exists());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 2);
}

#[test]
fn fresh_mode_does_not_create_new_members_or_directories() {
    let t = tempfile::tempdir().unwrap();
    let out = t.path();
    fs::write(out.join("existing"), b"old").unwrap();
    let mut stage = Staging::new(out, None, Conflict::Replace, false, Limits::default()).unwrap();
    stage.update = UpdateMode::Fresh;
    for name in ["existing", "missing/new"] {
        stage
            .begin(EntryMeta {
                path: name.into(),
                directory: false,
                size: Some(3),
                modified: Some(4_000_000_000),
                mode: None,
            })
            .unwrap();
        stage.write_chunk(b"new").unwrap();
        stage.end().unwrap();
    }
    stage.commit().unwrap();
    assert_eq!(fs::read(out.join("existing")).unwrap(), b"new");
    assert!(!out.join("missing").exists());
}

#[test]
fn individual_conflicts_preflight_before_any_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["a.txt", "b.txt"] {
        fs::write(dir.path().join(name), b"old").unwrap();
    }
    let mut stage = basic(dir.path(), Conflict::Ask);
    for name in ["a.txt", "b.txt"] {
        put(&mut stage, name, b"new").unwrap();
    }
    let mut count = 0;
    stage
        .commit_resolving(&AtomicBool::new(false), &mut |p| {
            count += 1;
            assert_eq!(fs::read(dir.path().join("a.txt"))?, b"old");
            Ok(if p.relative == Path::new("a.txt") {
                Conflict::Replace
            } else {
                Conflict::Skip
            })
        })
        .unwrap();
    assert_eq!(count, 2);
    assert_eq!(fs::read(dir.path().join("a.txt")).unwrap(), b"new");
    assert_eq!(fs::read(dir.path().join("b.txt")).unwrap(), b"old");
}

#[test]
fn conflict_review_uses_the_staged_size_original_member_and_confirmed_destination() {
    let dir = tempfile::tempdir().unwrap();
    let dst = dir.path().join("отчёт.txt");
    fs::write(&dst, b"old bytes").unwrap();
    let before = fs::metadata(&dst).unwrap();
    let mut stage = Staging::new(dir.path(), None, Conflict::Ask, true, Limits::default()).unwrap();
    stage
        .begin(EntryMeta {
            size: None,
            ..file("docs/отчёт.txt", 0)
        })
        .unwrap();
    stage.write_chunk(b"new").unwrap();
    stage.end().unwrap();
    let result = stage.commit_resolving(&AtomicBool::new(false), &mut |info| {
        assert_eq!(info.member, Path::new("docs/отчёт.txt"));
        assert_eq!(info.relative, Path::new("отчёт.txt"));
        assert_eq!((info.incoming_size, info.incoming_modified), (3, Some(42)));
        assert_eq!(
            (info.existing_size, info.existing_modified),
            (before.len(), before.mtime())
        );
        Err(io::Error::from(io::ErrorKind::Interrupted))
    });
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
    assert_eq!(fs::read(dst).unwrap(), b"old bytes");
}

#[test]
fn destination_edited_after_conflict_review_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let dst = dir.path().join("note.txt");
    fs::write(&dst, b"old").unwrap();
    let mut stage = basic(dir.path(), Conflict::Ask);
    put(&mut stage, "note.txt", b"from archive").unwrap();
    let result = stage.commit_resolving(&AtomicBool::new(false), &mut |_| {
        fs::write(&dst, b"edited meanwhile")?;
        Ok(Conflict::Replace)
    });
    assert!(result.is_err());
    assert_eq!(fs::read(dst).unwrap(), b"edited meanwhile");
}

#[test]
fn report_counts_successfully_published_files_skips_and_renames_only() {
    let dir = tempfile::tempdir().unwrap();
    let mut stage = basic(dir.path(), Conflict::Ask);
    for name in ["a.txt", "b.txt"] {
        fs::write(dir.path().join(name), b"old").unwrap();
    }
    for name in ["a.txt", "b.txt", "folder/c.txt"] {
        put(&mut stage, name, b"new").unwrap();
    }
    let out = stage
        .commit_resolving(&AtomicBool::new(false), &mut |p| {
            Ok(if p.relative == Path::new("a.txt") {
                Conflict::Skip
            } else {
                Conflict::RenameIncoming
            })
        })
        .unwrap();
    assert_eq!(out.destination, dir.path());
    assert_eq!((out.written, out.skipped, out.renamed), (2, 1, 1));
    assert_eq!(fs::read(dir.path().join("b (2).txt")).unwrap(), b"new");
    assert_eq!(fs::read(dir.path().join("a.txt")).unwrap(), b"old");
    assert_eq!(fs::read(dir.path().join("folder/c.txt")).unwrap(), b"new");
}
#[test]
fn explicitly_new_folder_never_falls_back_to_merging_with_a_late_new_directory() {
    let dir = tempfile::tempdir().unwrap();
    let mut stage = Staging::new(
        dir.path(),
        Some("separate"),
        Conflict::Replace,
        false,
        Limits::default(),
    )
    .unwrap();
    stage.require_new_folder = true;
    put(&mut stage, "note", b"new").unwrap();
    let out = dir.path().join("separate");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("note"), b"created while working").unwrap();
    assert_eq!(
        stage.commit().unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(
        fs::read(out.join("note")).unwrap(),
        b"created while working"
    );
}

#[test]
fn explicit_destination_subfolder_creates_only_one_new_private_directory() {
    let dir = tempfile::tempdir().unwrap();
    let out = create_destination_folder(dir.path(), "Новая папка").unwrap();
    assert_eq!(out, dir.path().join("Новая папка"));
    assert_eq!(fs::metadata(&out).unwrap().mode() & 0o777, 0o700);
    assert_eq!(
        create_destination_folder(dir.path(), "Новая папка")
            .unwrap_err()
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    assert!(create_destination_folder(dir.path(), "two/components").is_err());
    assert!(!dir.path().join("two").exists());
}
