use super::*;
use std::io::Write;
fn clear() -> AtomicBool {
    AtomicBool::new(false)
}
#[test]
fn wildcard_regex_metadata_and_nesting_limits() {
    let e = Entry {
        path: "src/Меню.rs".into(),
        kind: "file".into(),
        size: Some(7),
        modified: Some(2),
        ..Default::default()
    };
    let mut s = Search {
        name: "меню".into(),
        extension: "rs".into(),
        pattern: "*.rs".into(),
        glob: true,
        min_size: Some(7),
        after: Some(2),
        ..Default::default()
    };
    assert!(super::analysis::matches(
        &e,
        &s,
        super::analysis::expression(&s).unwrap().as_ref()
    ));
    s.pattern = "*".repeat(513);
    assert!(super::analysis::expression(&s).is_err());
    assert!(open_nested(Path::new("unused"), &e, 3, None, &clear()).is_err());
}
#[test]
fn checksum_file_matches_only_explicit_name() {
    let mut f = NamedTempFile::new().unwrap();
    writeln!(f, "abcd  wanted.txt\n0000  ../other").unwrap();
    assert!(verify_checksum_file(f.path(), "wanted.txt", "ABCD").unwrap());
    assert!(!verify_checksum_file(f.path(), "wanted.txt", "0000").unwrap());
    assert!(verify_checksum_file(f.path(), "missing", "0000").is_err());
    writeln!(f, "abcd  wanted.txt").unwrap();
    assert!(verify_checksum_file(f.path(), "wanted.txt", "abcd").is_err());
}
#[test]
fn cancelled_or_colliding_batches_publish_nothing() {
    let d = tempfile::tempdir().unwrap();
    let target = d.path().join("x.zip");
    fs::write(&target, b"previous").unwrap();
    assert!(
        batch_pack(
            &[d.path().join("x")],
            d.path(),
            "{name}",
            "zip",
            &Default::default(),
            BatchMode::PerItem,
            &clear()
        )
        .is_err()
    );
    assert_eq!(fs::read(target).unwrap(), b"previous");
}
#[test]
#[ignore = "Requires the real packaged archive worker and pinned digest tools"]
fn sandboxed_advanced_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let c = clear();
    let input = p.join("examples");
    fs::create_dir_all(input.join("empty")).unwrap();
    fs::write(input.join("Code.rs"), "let message = \"Mosaic\";").unwrap();
    fs::write(input.join("large.txt"), vec![b'a'; TEXT_LIMIT + 33]).unwrap();
    let inner = p.join("inner.zip");
    backend::create(
        &[input.join("Code.rs")],
        &inner,
        &Default::default(),
        None,
        &c,
        &mut |_| {},
    )
    .unwrap();
    fs::copy(&inner, input.join("nested.zip")).unwrap();
    let zip = p.join("outer.zip");
    backend::create(&[input], &zip, &Default::default(), None, &c, &mut |_| {}).unwrap();
    let e = selected(&zip, Path::new("examples/large.txt"), None, &c).unwrap();
    let (head, trunc) = member_bytes(&zip, &e, None, &c, TEXT_LIMIT, true).unwrap();
    assert!(trunc);
    assert_eq!(head.len(), TEXT_LIMIT);
    let m = search(
        &zip,
        &Search {
            content: "mosaic".into(),
            ..Default::default()
        },
        None,
        &c,
    )
    .unwrap();
    assert_eq!(m.paths, ["examples/Code.rs"]);
    assert!(m.skipped > 0);
    let e = selected(&zip, Path::new("examples/nested.zip"), None, &c).unwrap();
    let (_tmp, nested, _) = open_nested(&zip, &e, 0, None, &c).unwrap();
    assert_eq!(integrity(&nested, None, &c).unwrap().checked, 1);
    let scratch = p.join("scratch");
    fs::create_dir(&scratch).unwrap();
    let (private, nested, _) = open_nested_at(&zip, &e, 0, None, &c, Some(&scratch)).unwrap();
    assert!(nested.starts_with(&scratch));
    assert_eq!(
        fs::metadata(&nested).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(integrity(&nested, None, &c).unwrap().checked, 1);
    drop(private);
    assert_eq!(fs::read_dir(&scratch).unwrap().count(), 0);
    let link = p.join("scratch-link");
    std::os::unix::fs::symlink(&scratch, &link).unwrap();
    assert!(open_nested_at(&zip, &e, 0, None, &c, Some(&link)).is_err());
    let writable = p.join("untrusted-parent");
    fs::create_dir(&writable).unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&writable, fs::Permissions::from_mode(0o777)).unwrap();
    let child = writable.join("owned-scratch");
    fs::create_dir(&child).unwrap();
    assert!(
        open_nested_at(&zip, &e, 0, None, &c, Some(&child)).is_err(),
        "nonsticky writable ancestor must be rejected"
    );
    assert_eq!(fs::read_dir(&child).unwrap().count(), 0);
    let zst = p.join("repacked.tar.zst");
    let n = convert(
        &zip,
        &zst,
        &backend::CreateOptions {
            format: backend::Format::TarZst,
            ..Default::default()
        },
        None,
        None,
        &c,
    )
    .unwrap();
    assert_eq!(n, 3);
    assert_eq!(integrity(&zst, None, &c).unwrap().checked, 3);
    let r = compare(&zip, &zip, None, &c).unwrap();
    assert_eq!(r.changed + r.added + r.removed, 0);
    let e = selected(&zip, Path::new("examples/Code.rs"), None, &c).unwrap();
    let edit = EditSession::start(&zip, &e, None, &c).unwrap();
    let stale = EditSession::start(&zip, &e, None, &c).unwrap();
    edit.write_text("updated text\n").unwrap();
    edit.save(&c).unwrap();
    stale.write_text("keep this\n").unwrap();
    assert!(stale.save(&c).is_err());
    let preserved = stale.retain();
    assert_eq!(fs::read_to_string(&preserved).unwrap(), "keep this\n");
    fs::remove_file(&preserved).unwrap();
    fs::remove_dir(preserved.parent().unwrap()).unwrap();
    let e = selected(&zip, Path::new("examples/Code.rs"), None, &c).unwrap();
    let data = member_bytes(&zip, &e, None, &c, TEXT_LIMIT, false).unwrap();
    assert_eq!(data.0, b"updated text\n");
    for algo in [
        DigestKind::Crc32,
        DigestKind::Sha256,
        DigestKind::Sha512,
        DigestKind::Md5,
        DigestKind::Sha1,
        DigestKind::Blake3,
    ] {
        let member_hash = checksum(&zip, Some(&e), algo, None, &c).unwrap();
        let plain = p.join("plain");
        fs::write(&plain, b"updated text\n").unwrap();
        assert_eq!(member_hash, checksum(&plain, None, algo, None, &c).unwrap());
    }
    let report = compare(&zip, &zst, None, &c).unwrap();
    assert_eq!(report.changed, 1);
    let inputs = p.join("group");
    fs::create_dir(&inputs).unwrap();
    let file1 = inputs.join("uno");
    let file2 = inputs.join("dos");
    fs::write(&file1, b"one").unwrap();
    fs::write(&file2, b"two").unwrap();
    let dest = p.join("batch");
    fs::create_dir(&dest).unwrap();
    let res = batch_pack(
        &[file1, file2],
        &dest,
        "{n}-{name}",
        "zip",
        &Default::default(),
        BatchMode::PerItem,
        &c,
    )
    .unwrap();
    assert_eq!(res.len(), 2);
    let converted_dir = p.join("converted");
    fs::create_dir(&converted_dir).unwrap();
    let opts = backend::CreateOptions {
        format: backend::Format::TarGz,
        ..Default::default()
    };
    let converted = batch_convert(&res, &converted_dir, &opts, None, None, &c).unwrap();
    assert_eq!(converted.len(), 2);
    assert!(
        converted
            .iter()
            .all(|p| integrity(p, None, &c).unwrap().checked == 1)
    );
    assert!(batch_convert(&res, &converted_dir, &opts, None, None, &c).is_err());
}

#[test]
#[ignore = "Requires the real packaged archive worker and pinned digest tools"]
fn safe_copy_partial_salvage_and_pdf() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let c = clear();
    let src = p.join("source.zip");
    let a = p.join("alpha.txt");
    let b = p.join("beta.txt");
    let text_a = "Known original alpha document.\n".repeat(90);
    let text_b = "Known original beta document.\n".repeat(90);
    fs::write(&a, &text_a).unwrap();
    fs::write(&b, &text_b).unwrap();
    let opts = backend::CreateOptions {
        format: backend::Format::Zip,
        method: Some("store".into()),
        ..Default::default()
    };
    backend::create(&[a.clone(), b], &src, &opts, None, &c, &mut |_| {}).unwrap();
    let dest = p.join("other.zip");
    backend::create(&[a], &dest, &opts, None, &c, &mut |_| {}).unwrap();
    let member = selected(&src, Path::new("beta.txt"), None, &c).unwrap();
    copy_member(&src, &member, &dest, None, &c).unwrap();
    assert!(copy_member(&src, &member, &dest, None, &c).is_err());
    assert!(copy_member(&src, &member, &src, None, &c).is_err());
    let recovered = p.join("recovered.zip");
    assert!(repair_zip(&src, &recovered, &c).is_err());
    assert!(!recovered.exists());
    let mut data = fs::read(&src).unwrap();
    let where_ = data
        .windows(text_b.len())
        .position(|v| v == text_b.as_bytes())
        .expect("stored data");
    data[where_] = b'x';
    fs::write(&src, &data).unwrap();
    assert!(
        integrity(&src, None, &c)
            .err()
            .unwrap()
            .to_string()
            .contains("beta.txt")
    );
    let reason = repair_zip(&src, &recovered, &c).unwrap();
    assert!(reason.contains("PARTIAL SALVAGE"));
    assert_eq!(integrity(&recovered, None, &c).unwrap().checked, 1);
    let a = selected(&recovered, Path::new("alpha.txt"), None, &c).unwrap();
    assert_eq!(
        member_bytes(&recovered, &a, None, &c, TEXT_LIMIT, false)
            .unwrap()
            .0,
        text_a.as_bytes()
    );
    assert_eq!(fs::read(&src).unwrap(), data);
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (n, obj) in [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 64 64] /Resources << >> >>",
    ]
    .into_iter()
    .enumerate()
    {
        offsets.push(pdf.len());
        writeln!(pdf, "{} 0 obj\n{}\nendobj", n + 1, obj).unwrap();
    }
    let xref = pdf.len();
    write!(pdf, "xref\n0 4\n0000000000 65535 f \n").unwrap();
    for o in offsets {
        writeln!(pdf, "{o:010} 00000 n ").unwrap();
    }
    writeln!(
        pdf,
        "trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"
    )
    .unwrap();
    assert!(pdf_first_page(&pdf, &c).unwrap().starts_with(b"\x89PNG"));
}

#[test]
fn external_documents_use_fixed_types_not_member_handlers() {
    assert_eq!(
        document_type("hidden/source.py", b"print('hello')")
            .unwrap()
            .mime,
        "text/plain"
    );
    assert_eq!(
        document_type("a.jpg", &[0xff, 0xd8, 0xff, 0xd9])
            .unwrap()
            .extension,
        "jpg"
    );
    assert_eq!(
        document_type("p/report.docx", b"PK\x03\x04data")
            .unwrap()
            .extension,
        "docx"
    );
    assert!(document_type("setup.exe", b"example").is_err());
    assert!(document_type("start.desktop", b"[Desktop Entry]").is_err());
    assert!(document_type("not-a-document.png", b"plain data").is_err());
    assert!(document_type("macro.docm", b"PK\x03\x04data").is_err());
    assert!(document_type("disguised.txt", &[0, 1, 2]).is_err());
}
