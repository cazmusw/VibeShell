//! Mandatory native CI gate, on private temp files only. No GTK or elevated privileges.
use mosaic_files::file_transfer::{ConflictPolicy, Kind, Outcome, TransferError, transfer};
use rustix::fs::{XattrFlags, lgetxattr, lsetxattr};
use std::fs;
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::Path;
use std::process::Command;

const USER_KEY: &str = "user.mosaic-exdev";
const ACL: &str = "system.posix_acl_access";

fn acl() -> Vec<u8> {
    let mut bytes = 2u32.to_le_bytes().to_vec();
    for (tag, mode, id) in [
        (1u16, 6u16, u32::MAX),
        (2, 0, rustix::process::getuid().as_raw()),
        (4, 0, u32::MAX),
        (16, 0, u32::MAX),
        (32, 0, u32::MAX),
    ] {
        bytes.extend(tag.to_le_bytes());
        bytes.extend(mode.to_le_bytes());
        bytes.extend(id.to_le_bytes());
    }
    bytes
}

fn assert_attr(p: &Path, key: &str, value: &[u8]) {
    let mut actual = [0; 128];
    let len = lgetxattr(p, key, &mut actual[..]).expect("read fixture attribute");
    assert_eq!(&actual[..len], value);
}

fn check_refusal(src: &Path, out: &Path) {
    for kind in [Kind::Move, Kind::Copy] {
        assert!(matches!(
            transfer(src, out, kind, ConflictPolicy::Replace),
            Err(TransferError::Metadata(_))
        ));
        assert_eq!(fs::read(src).unwrap(), b"original");
        assert_attr(src, ACL, &acl());
        assert_eq!(
            fs::read(out.join("acl-fixture")).unwrap(),
            b"keep destination"
        );
        assert_eq!(fs::read_dir(out).unwrap().count(), 1);
    }
}

fn main() {
    assert!(
        !rustix::process::getuid().is_root(),
        "unprivileged runtime required"
    );
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let [op, src, out] = &args[..] {
        assert_eq!(op, "--restricted-acl-fixture");
        let probe = Path::new(out).join("acl-fixture");
        assert_eq!(
            lsetxattr(&probe, USER_KEY, b"probe", XattrFlags::empty()),
            Err(rustix::io::Errno::NOTSUP)
        );
        check_refusal(Path::new(src), Path::new(out));
        return;
    }
    assert!(args.is_empty(), "unexpected metadata fixture arguments");
    let root = tempfile::tempdir().expect("private native source tempdir");
    let dst = tempfile::tempdir_in("/dev/shm").expect("private native target tempdir on /dev/shm");
    let canonical_root = root.path().canonicalize().unwrap();
    let root = canonical_root.as_path();
    let dst = dst.path();
    assert_ne!(
        fs::metadata(root).unwrap().dev(),
        fs::metadata(dst).unwrap().dev(),
        "fixture devices must differ"
    );

    // Check both devices and exercise a real kernel EXDEV, not only an st_dev comparison.
    for dir in [root, dst] {
        let p = dir.join("capability");
        fs::write(&p, []).unwrap();
        lsetxattr(&p, USER_KEY, b"capable", XattrFlags::empty())
            .expect("both filesystems need user xattrs");
        assert_attr(&p, USER_KEY, b"capable");
    }
    assert_eq!(
        fs::rename(root.join("capability"), dst.join("rename-target"))
            .unwrap_err()
            .raw_os_error(),
        Some(rustix::io::Errno::XDEV.raw_os_error())
    );
    let tree = root.join("tree");
    fs::create_dir(&tree).unwrap();
    let file = tree.join("проба");
    fs::write(&file, b"x").unwrap();
    lsetxattr(&file, USER_KEY, b"cross-device", XattrFlags::empty()).unwrap();
    symlink("missing", tree.join("link")).unwrap();
    let target = dst.join("tree");
    assert_eq!(
        transfer(&tree, dst, Kind::Move, ConflictPolicy::Ask).unwrap(),
        Outcome::Published(target.clone())
    );
    assert!(!tree.exists());
    assert_eq!(fs::read(target.join("проба")).unwrap(), b"x");
    assert_attr(&target.join("проба"), USER_KEY, b"cross-device");
    assert_eq!(
        fs::read_link(target.join("link")).unwrap(),
        Path::new("missing")
    );

    // Original same-device cut/replace contract, including replacement of the actual old name.
    let same = root.join("same");
    fs::create_dir(&same).unwrap();
    let input = root.join("вход.txt");
    let output = same.join("вход.txt");
    fs::write(&input, b"fresh").unwrap();
    fs::write(&output, b"old").unwrap();
    lsetxattr(
        &input,
        USER_KEY,
        b"owned synthetic metadata",
        XattrFlags::empty(),
    )
    .unwrap();
    assert_eq!(
        transfer(&input, &same, Kind::Move, ConflictPolicy::Replace).unwrap(),
        Outcome::Published(output.clone())
    );
    assert!(!input.exists());
    assert_eq!(fs::read(&output).unwrap(), b"fresh");
    assert_attr(&output, USER_KEY, b"owned synthetic metadata");

    // The source must really carry a named ACL. Test both copy and cross-device behavior.
    let src = root.join("acl-fixture");
    let old_out = dst.join("rollback");
    fs::create_dir(&old_out).unwrap();
    let old = old_out.join("acl-fixture");
    fs::write(&old, b"keep destination").unwrap();
    fs::write(&src, b"original").unwrap();
    lsetxattr(&src, ACL, &acl(), XattrFlags::empty())
        .expect("native source must support POSIX ACL");
    assert_attr(&src, ACL, &acl());
    assert_eq!(
        transfer(&src, &same, Kind::Copy, ConflictPolicy::Ask).unwrap(),
        Outcome::Published(same.join("acl-fixture"))
    );
    assert_attr(&same.join("acl-fixture"), ACL, &acl());

    // Always exercise target refusal through the real engine. In this child only, deny
    // attribute writes AFTER creating the ACL. Do not equate injection with a real FS limitation.
    let exe = std::env::current_exe().unwrap();
    let helper = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/restrict_xattr_fixture.py");
    assert!(
        Command::new("python3")
            .arg(helper)
            .arg(exe)
            .arg("--restricted-acl-fixture")
            .arg(&src)
            .arg(&old_out)
            .status()
            .expect("launch restricted child")
            .success()
    );
    match lsetxattr(dst.join("capability"), ACL, &acl(), XattrFlags::empty()) {
        Err(rustix::io::Errno::NOTSUP) => {
            check_refusal(&src, &old_out);
            println!(
                "Real target ACL unsupported: rollback bytes, source ACL and cleanup verified"
            );
        }
        Ok(()) => {
            assert_eq!(
                transfer(&src, &old_out, Kind::Move, ConflictPolicy::Replace).unwrap(),
                Outcome::Published(old.clone())
            );
            assert!(!src.exists());
            assert_eq!(fs::read(&old).unwrap(), b"original");
            assert_attr(&old, ACL, &acl());
            println!(
                "Real target ACL capable: cross-device ACL preserved; refusal tested by injection only"
            );
        }
        Err(e) => panic!("unexpected native target ACL capability: {e}"),
    }
    println!(
        "Passed: real EXDEV+xattr tree, same-device xattr replace, native ACL and injected ACL refusal."
    );
}
