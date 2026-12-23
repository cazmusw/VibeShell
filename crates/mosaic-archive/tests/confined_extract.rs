//! Run explicitly against the packaged worker in a user namespace (not a root CI build).
use mosaic_archive::{
    backend,
    security::{Conflict, ExtractOptions, Limits, extract},
};
use std::{fs, io, sync::atomic::AtomicBool};
#[test]
#[ignore = "requires the packaged bubblewrap worker and unprivileged user namespaces"]
fn real_round_trip_quota_conflict_and_flat_selection() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("notes");
    fs::create_dir(&input).unwrap();
    fs::write(input.join("hello.txt"), b"small ordinary archive text").unwrap();
    fs::write(input.join("other.txt"), b"other").unwrap();
    let target = dir.path().join("sample.zip");
    let stop = AtomicBool::new(false);
    backend::create(
        &[input],
        &target,
        &backend::CreateOptions::default(),
        None,
        &stop,
        &mut |_| {},
    )
    .unwrap();
    let original = fs::read(&target).unwrap();
    let catalog = backend::inspect(&target, None, &stop).unwrap();
    let selected = catalog
        .entries
        .iter()
        .find(|e| e.path.ends_with("/hello.txt"))
        .unwrap()
        .id;
    let out = dir.path().join("destination");
    fs::create_dir(&out).unwrap();
    let mut progress = (0, 0);
    let options = ExtractOptions {
        selected: Some(vec![selected]),
        flatten: true,
        ..ExtractOptions::default()
    };
    extract(&target, &out, &options, None, &stop, &mut |b, n| {
        progress = (b, n)
    })
    .unwrap();
    let note = out.join("hello.txt");
    assert_eq!(fs::read(&note).unwrap(), b"small ordinary archive text");
    assert_eq!(progress, (27, 1));
    assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
    fs::write(&note, b"existing").unwrap();
    let err = extract(&target, &out, &options, None, &stop, &mut |_, _| {}).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&note).unwrap(), b"existing");
    let low = ExtractOptions {
        folder: Some("budget".into()),
        limits: Limits {
            max_bytes: 4,
            max_file_bytes: 4,
            ..Limits::default()
        },
        ..ExtractOptions::default()
    };
    assert!(extract(&target, &out, &low, None, &stop, &mut |_, _| {}).is_err());
    assert!(!out.join("budget").exists());
    assert_eq!(fs::read_dir(&out).unwrap().count(), 1);
    let full = ExtractOptions {
        folder: Some("complete".into()),
        conflict: Conflict::Ask,
        ..ExtractOptions::default()
    };
    let p = extract(&target, &out, &full, None, &stop, &mut |_, _| {}).unwrap();
    assert_eq!(fs::read(p.join("notes/other.txt")).unwrap(), b"other");
    assert_eq!(fs::read(target).unwrap(), original);
}
