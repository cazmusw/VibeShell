use super::*;
use std::fs;
#[test]
#[ignore = "Requires packaged MOSAIC_ARCHIVE_WORKER and Linux user namespaces; run explicitly outside nested build sandbox"]
fn indexed_edit_and_noclobber_roundtrip() {
    assert!(
        protocol::available(),
        "Build with a packaged MOSAIC_ARCHIVE_WORKER before running this test"
    );
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("новая задача.txt");
    fs::write(&src, b"archive fixture").unwrap();
    let archive = t.path().join("notes.zip");
    let cancel = AtomicBool::new(false);
    create(
        std::slice::from_ref(&src),
        &archive,
        &Default::default(),
        None,
        &cancel,
        &mut |_| {},
    )
    .unwrap();
    let old = fs::read(&archive).unwrap();
    assert!(
        create(
            std::slice::from_ref(&src),
            &archive,
            &Default::default(),
            None,
            &cancel,
            &mut |_| {}
        )
        .is_err()
    );
    assert_eq!(fs::read(&archive).unwrap(), old);
    let c = inspect(&archive, None, &cancel).unwrap();
    assert_eq!(c.entries.len(), 1);
    assert_eq!(c.entries[0].path, "новая задача.txt");
    assert_eq!(c.entries[0].crc32, Some(0x1db5222d));
    assert!(c.capabilities.update);
    update(
        &archive,
        &Change::NewFolder {
            path: "notes".into(),
        },
        None,
        &cancel,
        &mut |_| {},
    )
    .unwrap();
    let c = inspect(&archive, None, &cancel).unwrap();
    let id = c.entries.iter().find(|e| e.kind == "file").unwrap().id;
    update(
        &archive,
        &Change::Rename {
            id,
            new_path: "notes/final.txt".into(),
        },
        None,
        &cancel,
        &mut |_| {},
    )
    .unwrap();
    let c = inspect(&archive, None, &cancel).unwrap();
    let id = c
        .entries
        .iter()
        .find(|e| e.path == "notes/final.txt")
        .unwrap()
        .id;
    fs::write(&src, b"new contents").unwrap();
    update(
        &archive,
        &Change::Replace {
            id,
            source: src.clone(),
        },
        None,
        &cancel,
        &mut |_| {},
    )
    .unwrap();
    let c = inspect(&archive, None, &cancel).unwrap();
    let id = c
        .entries
        .iter()
        .find(|e| e.path == "notes/final.txt")
        .unwrap()
        .id;
    let mut result = Vec::new();
    visit(&archive, Some(&[id]), None, &cancel, &mut |e| {
        if let Event::Data(bytes) = e {
            result.extend_from_slice(bytes)
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(result, b"new contents");
    assert_eq!(test(&archive, None, &cancel).unwrap(), 1);
    update(
        &archive,
        &Change::Remove { ids: vec![id] },
        None,
        &cancel,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(test(&archive, None, &cancel).unwrap(), 0);
}
#[test]
#[ignore = "Requires packaged MOSAIC_ARCHIVE_WORKER and Linux user namespaces; run explicitly outside nested build sandbox"]
fn split_7z_reopens_from_middle_volume_and_checks_contiguity() {
    assert!(
        protocol::available(),
        "Build with a packaged MOSAIC_ARCHIVE_WORKER before running this test"
    );
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("record.bin");
    let mut state = 123u32;
    let bytes: Vec<_> = (0..9012)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 24) as u8
        })
        .collect();
    fs::write(&src, &bytes).unwrap();
    let out = t.path().join("set.7z");
    let c = AtomicBool::new(false);
    let mut verified = false;
    let mut publishing = false;
    create_checked(
        &[src],
        &out,
        &CreateOptions {
            format: Format::SevenZip,
            method: Some("store".into()),
            volume_bytes: Some(1024),
            ..Default::default()
        },
        None,
        &c,
        true,
        &mut |event| match event {
            CreateEvent::Verifying => {
                assert!(!out.with_extension("7z.001").exists());
                verified = true;
            }
            CreateEvent::Publishing => {
                assert!(verified);
                publishing = true;
            }
            _ => (),
        },
    )
    .unwrap();
    assert!(verified && publishing);
    let second = t.path().join("set.7z.002");
    let count = inspect(&second, None, &c).unwrap().entries.len();
    assert_eq!(count, 1);
    let mut result = Vec::new();
    visit(&second, None, None, &c, &mut |e| {
        if let Event::Data(d) = e {
            result.extend_from_slice(d)
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(bytes, result);
    fs::rename(&second, t.path().join("fixture-missing-part")).unwrap();
    assert!(inspect(&t.path().join("set.7z.001"), None, &c).is_err());
}

#[test]
#[ignore = "Requires packaged MOSAIC_ARCHIVE_WORKER and Linux user namespaces; run explicitly outside nested build sandbox"]
fn synchronization_publishes_only_the_explicitly_confirmed_plan() {
    assert!(
        protocol::available(),
        "Build with a packaged MOSAIC_ARCHIVE_WORKER before running this test"
    );
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("a");
    let b = t.path().join("b");
    let c = AtomicBool::new(false);
    fs::write(&a, b"first").unwrap();
    fs::write(&b, b"replacement").unwrap();
    let archive = t.path().join("u.zip");
    create(&[a], &archive, &Default::default(), None, &c, &mut |_| {}).unwrap();
    let original = fs::read(&archive).unwrap();
    let p = sync_plan(&archive, std::slice::from_ref(&b), &c).unwrap();
    assert_eq!(p.added, vec!["b"]);
    assert_eq!(p.removed, vec!["a"]);
    let mut wrong = p.clone();
    wrong.removed.clear();
    assert!(
        update(
            &archive,
            &Change::Synchronize {
                sources: vec![b.clone()],
                confirmed: wrong
            },
            None,
            &c,
            &mut |_| {}
        )
        .is_err()
    );
    assert_eq!(original, fs::read(&archive).unwrap());
    update(
        &archive,
        &Change::Synchronize {
            sources: vec![b],
            confirmed: p,
        },
        None,
        &c,
        &mut |_| {},
    )
    .unwrap();
    let entries = inspect(&archive, None, &c).unwrap().entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].path, "b");
}

#[test]
#[ignore = "Requires packaged MOSAIC_ARCHIVE_WORKER and Linux user namespaces"]
fn crc_only_opt_in_exports_non_executable_partial_and_preserves_source() {
    assert!(protocol::available());
    let t = tempfile::tempdir().unwrap();
    let source = t.path().join("member.bin");
    fs::write(&source, vec![b'a'; 1 << 20]).unwrap();
    let archive = t.path().join("fixture.zip");
    let cancel = AtomicBool::new(false);
    create(
        &[source],
        &archive,
        &CreateOptions {
            method: Some("store".into()),
            ..Default::default()
        },
        None,
        &cancel,
        &mut |_| {},
    )
    .unwrap();
    let mut damaged = fs::read(&archive).unwrap();
    let at = damaged.windows(100).position(|w| w == [b'a'; 100]).unwrap();
    damaged[at + 123] ^= 1;
    fs::write(&archive, &damaged).unwrap();
    let dest = t.path().join("out");
    fs::create_dir(&dest).unwrap();
    let opts = crate::security::ExtractOptions::default();
    assert!(
        crate::security::extract(&archive, &dest, &opts, None, &cancel, &mut |_, _| {}).is_err()
    );
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
    let opts = crate::security::ExtractOptions {
        keep_broken: true,
        ..opts
    };
    let error = crate::security::extract(&archive, &dest, &opts, None, &cancel, &mut |_, _| {})
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("unverified partial data saved separately"),
        "{error}"
    );
    assert!(!dest.join("member.bin").exists());
    let rows = fs::read_dir(&dest)
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(rows.len(), 1);
    let partial = rows[0].path().join("unverified-data.partial");
    use std::os::unix::fs::PermissionsExt;
    assert!(partial.metadata().unwrap().len() > 0);
    assert_eq!(
        partial.metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(rows[0].path().join("README.txt").is_file());
    assert_eq!(fs::read(&archive).unwrap(), damaged);
}

#[test]
fn read_only_archive_or_parent_prevents_edit_before_any_worker_or_publication() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let parent = t.path().join("approved");
    fs::create_dir(&parent).unwrap();
    let path = parent.join("document.zip");
    zip::ZipWriter::new(fs::File::create(&path).unwrap())
        .finish()
        .unwrap();
    let before = fs::read(&path).unwrap();
    for (file_mode, dir_mode) in [(0o444, 0o700), (0o600, 0o500)] {
        fs::set_permissions(&path, fs::Permissions::from_mode(file_mode)).unwrap();
        fs::set_permissions(&parent, fs::Permissions::from_mode(dir_mode)).unwrap();
        let error = update(
            &path,
            &Change::SetComment {
                comment: "must not write".into(),
            },
            None,
            &AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap_err();
        fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(&path).unwrap(), before);
        assert_eq!(fs::read_dir(&parent).unwrap().count(), 1);
    }
}

#[test]
fn a_member_update_stays_bound_to_the_catalog_that_supplied_its_ids() {
    let t = tempfile::tempdir().unwrap();
    let document = t.path().join("selected.zip");
    let latest = t.path().join("other-save.zip");
    for (p, label) in [(&document, "inspected"), (&latest, "different save")] {
        let mut writer = zip::ZipWriter::new(fs::File::create(p).unwrap());
        writer.set_comment(label).unwrap();
        writer.finish().unwrap();
    }
    let selected = stamp(&document).unwrap();
    let bytes = fs::read(&latest).unwrap();
    fs::rename(latest, &document).unwrap();
    let err = update_for_snapshot(
        &document,
        &Change::Remove { ids: vec![0] },
        None,
        &AtomicBool::new(false),
        &mut |_| {},
        selected,
    )
    .unwrap_err();
    assert!(err.to_string().contains("changed before update"), "{err}");
    assert_eq!(fs::read(&document).unwrap(), bytes);
    assert_eq!(fs::read_dir(t.path()).unwrap().count(), 1);
}
