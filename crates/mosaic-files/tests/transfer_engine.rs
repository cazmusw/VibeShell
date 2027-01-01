#![cfg(feature = "transfer-engine")]
use mosaic_files::file_transfer::*;
use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

struct Rig {
    _root: tempfile::TempDir,
    x: PathBuf,
    out: PathBuf,
}
impl Rig {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let x = root.path().join("вход.txt");
        let out = root.path().join("диск 2");
        fs::create_dir(&out).unwrap();
        fs::write(&x, b"fresh").unwrap();
        Self {
            _root: root,
            x,
            out,
        }
    }
    fn target(&self) -> PathBuf {
        self.out.join(self.x.file_name().unwrap())
    }
    fn seed(&self) {
        fs::write(self.target(), b"old").unwrap();
    }
    fn go(&self, kind: Kind, p: ConflictPolicy) -> Result<Outcome, TransferError> {
        transfer(&self.x, &self.out, kind, p)
    }
}
#[test]
fn replace_retains_source_on_copy_consumes_it_on_move() {
    for k in [Kind::Copy, Kind::Move] {
        let r = Rig::new();
        r.seed();
        assert_eq!(
            r.go(k, ConflictPolicy::Replace).unwrap(),
            Outcome::Published(r.target())
        );
        assert_eq!(fs::read(r.target()).unwrap(), b"fresh");
        assert_eq!(r.x.exists(), k == Kind::Copy);
        assert_eq!(fs::read_dir(r.out).unwrap().count(), 1);
    }
}
#[test]
fn policies_filter_and_rename_without_touching_unrelated_data() {
    let r = Rig::new();
    r.seed();
    assert!(matches!(
        r.go(Kind::Move, ConflictPolicy::Ask),
        Err(TransferError::Conflict)
    ));
    assert_eq!(
        r.go(Kind::Move, ConflictPolicy::Skip).unwrap(),
        Outcome::Skipped
    );
    assert!(matches!(
        r.go(Kind::Move, ConflictPolicy::Cancel),
        Err(TransferError::Cancelled)
    ));
    assert!(
        r.go(Kind::Move, ConflictPolicy::Rename("../escape".into()))
            .is_err()
    );
    assert_eq!(
        r.go(Kind::Copy, ConflictPolicy::Rename("мой 2.txt".into()))
            .unwrap(),
        Outcome::Published(r.out.join("мой 2.txt"))
    );
    assert!(matches!(
        r.go(Kind::Copy, ConflictPolicy::Rename("мой 2.txt".into())),
        Err(TransferError::Conflict)
    ));
    assert_eq!(fs::read(r.target()).unwrap(), b"old");
    assert_eq!(fs::read(&r.x).unwrap(), b"fresh");
    assert!(matches!(
        r.go(Kind::Copy, ConflictPolicy::KeepBoth),
        Ok(Outcome::Published(_))
    ));
    assert_eq!(fs::read(r.out.join("вход — копия.txt")).unwrap(), b"fresh");
}
#[test]
fn compares_size_and_mtime_including_equal_values() {
    let r = Rig::new();
    r.seed();
    assert!(matches!(
        r.go(Kind::Copy, ConflictPolicy::ReplaceIfSizeDiffers),
        Ok(Outcome::Published(_))
    ));
    assert_eq!(
        r.go(Kind::Move, ConflictPolicy::ReplaceIfSizeDiffers)
            .unwrap(),
        Outcome::Skipped
    );
    let t = SystemTime::UNIX_EPOCH + Duration::from_secs(3600);
    for p in [&r.x, &r.target()] {
        fs::File::open(p)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(t))
            .unwrap();
    }
    assert_eq!(
        r.go(Kind::Move, ConflictPolicy::ReplaceIfNewer).unwrap(),
        Outcome::Skipped
    );
    fs::File::open(&r.x)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(t + Duration::from_secs(2)))
        .unwrap();
    assert!(matches!(
        r.go(Kind::Move, ConflictPolicy::ReplaceIfNewer),
        Ok(Outcome::Published(_))
    ));
}
struct Events<F>(F);
impl<F: FnMut(&Conflict) -> ConflictPolicy> Observer for Events<F> {
    fn decide(&mut self, c: &Conflict) -> ConflictPolicy {
        (self.0)(c)
    }
}
#[test]
fn destination_changed_while_asking_is_not_overwritten() {
    let r = Rig::new();
    r.seed();
    let mut o = Events(|c: &Conflict| {
        fs::write(&c.target, b"new unrelated content").unwrap();
        ConflictPolicy::Replace
    });
    assert!(matches!(
        transfer_with(&r.x, &r.out, Kind::Move, &mut o),
        Err(TransferError::Changed(_))
    ));
    assert_eq!(fs::read(&r.x).unwrap(), b"fresh");
    assert_eq!(fs::read(r.target()).unwrap(), b"new unrelated content");
}
#[test]
fn moving_a_directory_merges_nested_conflicts_and_leaves_skipped_sources() {
    let r = Rig::new();
    let tree = r._root.path().join("tree");
    let output = r.out.join("tree");
    for dir in [&tree, &output] {
        fs::create_dir_all(dir.join("sub")).unwrap();
    }
    for n in ["replace", "skip", "drop"] {
        fs::write(tree.join("sub").join(n), b"source").unwrap();
    }
    for n in ["replace", "skip", "unrelated"] {
        fs::write(output.join("sub").join(n), b"old").unwrap();
    }
    let mut o = Events(|c: &Conflict| {
        if c.incoming.ty == ObjectType::Directory {
            ConflictPolicy::MergeDirectories
        } else if c.source.ends_with("skip") {
            ConflictPolicy::Skip
        } else {
            ConflictPolicy::Replace
        }
    });
    assert_eq!(
        transfer_with(&tree, &r.out, Kind::Move, &mut o).unwrap(),
        Outcome::Skipped
    );
    assert_eq!(fs::read(tree.join("sub/skip")).unwrap(), b"source");
    assert!(!tree.join("sub/replace").exists());
    for n in ["replace", "drop"] {
        assert_eq!(fs::read(output.join("sub").join(n)).unwrap(), b"source");
    }
    for n in ["skip", "unrelated"] {
        assert_eq!(fs::read(output.join("sub").join(n)).unwrap(), b"old");
    }
}
#[test]
fn hardlinks_type_mismatches_and_dangling_links_do_not_damage_other_objects() {
    let r = Rig::new();
    fs::hard_link(&r.x, r.target()).unwrap();
    assert!(r.go(Kind::Move, ConflictPolicy::Replace).is_err());
    assert!(r.x.exists() && r.target().exists());
    fs::remove_file(r.target()).unwrap();
    fs::create_dir(r.target()).unwrap();
    assert!(r.go(Kind::Copy, ConflictPolicy::Replace).is_err());
    fs::remove_dir(r.target()).unwrap();
    let missing = r._root.path().join("absent");
    symlink(&missing, r.target()).unwrap();
    assert!(r.go(Kind::Copy, ConflictPolicy::Replace).is_ok());
    assert!(!missing.exists());
    assert_eq!(fs::read(r.target()).unwrap(), b"fresh");
    fs::remove_file(&r.x).unwrap();
    symlink("missing relative", &r.x).unwrap();
    assert!(r.go(Kind::Copy, ConflictPolicy::Replace).is_ok());
    assert_eq!(
        fs::read_link(r.target()).unwrap(),
        Path::new("missing relative")
    );
}
struct Fault {
    after: bool,
    mode: std::io::ErrorKind,
}
impl Observer for Fault {
    fn decide(&mut self, _: &Conflict) -> ConflictPolicy {
        ConflictPolicy::Replace
    }
    fn bytes(&mut self, _: u64) {
        self.after = true;
    }
    fn checkpoint(&mut self) -> Result<(), TransferError> {
        if self.after {
            if self.mode == std::io::ErrorKind::Interrupted {
                Err(TransferError::Cancelled)
            } else {
                Err(std::io::Error::from(self.mode).into())
            }
        } else {
            Ok(())
        }
    }
}
#[test]
fn cancellation_enospc_and_write_error_while_staging_leave_destination_and_cut_source_intact() {
    for mode in [
        std::io::ErrorKind::Interrupted,
        std::io::ErrorKind::StorageFull,
        std::io::ErrorKind::PermissionDenied,
    ] {
        let r = Rig::new();
        r.seed();
        fs::write(&r.x, vec![42u8; 500_000]).unwrap();
        assert!(
            transfer_with(&r.x, &r.out, Kind::Move, &mut Fault { after: false, mode }).is_err()
        );
        assert_eq!(fs::read(r.target()).unwrap(), b"old");
        assert_eq!(fs::metadata(r.x).unwrap().len(), 500_000);
        assert_eq!(fs::read_dir(r.out).unwrap().count(), 1);
    }
}
#[test]
fn real_exdev_moves_staged_verified_tree_without_source_loss() {
    use std::os::unix::fs::MetadataExt;
    let r = Rig::new();
    let other = tempfile::tempdir_in("/dev/shm").expect("real EXDEV needs writable /dev/shm");
    assert_ne!(
        fs::metadata(r._root.path()).unwrap().dev(),
        fs::metadata(other.path()).unwrap().dev(),
        "real EXDEV needs distinct devices"
    );
    let tree = r._root.path().join("tree");
    fs::create_dir(&tree).unwrap();
    fs::write(tree.join("проба"), b"x").unwrap();
    symlink("missing", tree.join("link")).unwrap();
    let t = other.path().join("tree");
    assert_eq!(
        transfer(&tree, other.path(), Kind::Move, ConflictPolicy::Ask).unwrap(),
        Outcome::Published(t.clone())
    );
    assert!(!tree.exists());
    assert_eq!(fs::read(t.join("проба")).unwrap(), b"x");
    assert_eq!(fs::read_link(t.join("link")).unwrap(), Path::new("missing"));
}

#[test]
fn sparse_source_larger_than_real_available_space_fails_before_publication() {
    let r = Rig::new();
    r.seed();
    let space = rustix::fs::statvfs(&r.out).unwrap();
    let free = space.f_bavail.saturating_mul(space.f_frsize);
    fs::OpenOptions::new()
        .write(true)
        .open(&r.x)
        .unwrap()
        .set_len(free + 1024 * 1024)
        .unwrap();
    let result = r.go(Kind::Move, ConflictPolicy::Replace);
    assert!(
        matches!(result,Err(TransferError::Io(e)) if e.kind()==std::io::ErrorKind::StorageFull)
    );
    assert_eq!(fs::read(r.target()).unwrap(), b"old");
    assert_eq!(fs::metadata(r.x).unwrap().len(), free + 1024 * 1024);
    assert_eq!(fs::read_dir(r.out).unwrap().count(), 1);
}
#[test]
fn read_only_parent_and_unreadable_source_leave_old_destination_intact() {
    use std::os::unix::fs::PermissionsExt;
    if rustix::process::getuid().is_root() {
        return;
    }
    let r = Rig::new();
    r.seed();
    for (p, deny, restore) in [(&r.out, 0o500, 0o700), (&r.x, 0, 0o600)] {
        fs::set_permissions(p, fs::Permissions::from_mode(deny)).unwrap();
        let res = r.go(Kind::Move, ConflictPolicy::Replace);
        fs::set_permissions(p, fs::Permissions::from_mode(restore)).unwrap();
        assert!(
            matches!(res,Err(TransferError::Io(e)) if e.kind()==std::io::ErrorKind::PermissionDenied)
        );
        assert_eq!(fs::read(r.target()).unwrap(), b"old");
        assert_eq!(fs::read(&r.x).unwrap(), b"fresh");
    }
}
#[test]
fn a_new_source_after_publication_is_not_consumed_as_part_of_a_cut() {
    struct ReplaceSource(PathBuf);
    impl Observer for ReplaceSource {
        fn decide(&mut self, _: &Conflict) -> ConflictPolicy {
            ConflictPolicy::Replace
        }
        fn published(&mut self, _: &Path) {
            fs::rename(&self.0, self.0.with_extension("confirmed-original")).unwrap();
            fs::write(&self.0, b"not the transferred source").unwrap();
        }
    }
    let r = Rig::new();
    r.seed();
    assert!(matches!(
        transfer_with(&r.x, &r.out, Kind::Move, &mut ReplaceSource(r.x.clone())),
        Err(TransferError::Changed(_))
    ));
    assert_eq!(fs::read(&r.x).unwrap(), b"not the transferred source");
    assert_eq!(fs::read(r.target()).unwrap(), b"fresh");
}

#[test]
fn same_length_source_edit_with_restored_mtime_after_publish_is_not_retired() {
    struct Edit {
        path: PathBuf,
    }
    impl Observer for Edit {
        fn decide(&mut self, _: &Conflict) -> ConflictPolicy {
            ConflictPolicy::Replace
        }
        fn published(&mut self, _: &Path) {
            let t = fs::metadata(&self.path).unwrap().modified().unwrap();
            fs::write(&self.path, b"OTHER").unwrap();
            fs::File::open(&self.path)
                .unwrap()
                .set_times(fs::FileTimes::new().set_modified(t))
                .unwrap();
        }
    }
    let r = Rig::new();
    r.seed();
    let res = transfer_with(&r.x, &r.out, Kind::Move, &mut Edit { path: r.x.clone() });
    assert!(matches!(res, Err(TransferError::Changed(_))));
    assert_eq!(fs::read(&r.x).unwrap(), b"OTHER");
    assert_eq!(fs::read(r.target()).unwrap(), b"fresh");
}

#[test]
fn a_replaced_approved_merge_parent_is_never_used_for_the_next_child() {
    struct Swap {
        dir: PathBuf,
    }
    impl Observer for Swap {
        fn decide(&mut self, c: &Conflict) -> ConflictPolicy {
            if c.incoming.ty == ObjectType::Directory {
                ConflictPolicy::MergeDirectories
            } else {
                ConflictPolicy::Replace
            }
        }
        fn published(&mut self, _: &Path) {
            if !self.dir.with_extension("before").exists() {
                fs::rename(&self.dir, self.dir.with_extension("before")).unwrap();
                fs::create_dir(&self.dir).unwrap();
                fs::write(self.dir.join("unrelated"), b"keep").unwrap();
            }
        }
    }
    let r = Rig::new();
    let tree = r._root.path().join("tree");
    let target = r.out.join("tree");
    fs::create_dir(&tree).unwrap();
    fs::create_dir(&target).unwrap();
    for n in ["one", "two"] {
        fs::write(tree.join(n), b"source").unwrap();
    }
    let res = transfer_with(
        &tree,
        &r.out,
        Kind::Move,
        &mut Swap {
            dir: target.clone(),
        },
    );
    assert!(matches!(res, Err(TransferError::Changed(_))));
    assert_eq!(fs::read_dir(target).unwrap().count(), 1);
    assert_eq!(fs::read_dir(tree).unwrap().count(), 1);
}

#[test]
fn cancel_after_source_capture_restores_without_overwriting_a_new_arrival() {
    struct DuringRetire {
        path: PathBuf,
        published: bool,
    }
    impl Observer for DuringRetire {
        fn decide(&mut self, _: &Conflict) -> ConflictPolicy {
            ConflictPolicy::Replace
        }
        fn published(&mut self, _: &Path) {
            self.published = true;
        }
        fn checkpoint(&mut self) -> Result<(), TransferError> {
            if self.published && !self.path.exists() {
                fs::write(&self.path, b"new arrival").unwrap();
                return Err(TransferError::Cancelled);
            }
            Ok(())
        }
    }
    let r = Rig::new();
    r.seed();
    let res = transfer_with(
        &r.x,
        &r.out,
        Kind::Move,
        &mut DuringRetire {
            path: r.x.clone(),
            published: false,
        },
    );
    let Err(TransferError::Recovery(recovery, _)) = res else {
        panic!("expected explicit recovery")
    };
    assert_eq!(fs::read(recovery).unwrap(), b"fresh");
    assert_eq!(fs::read(&r.x).unwrap(), b"new arrival");
    assert_eq!(fs::read(r.target()).unwrap(), b"fresh");
}

#[test]
fn a_cut_preserves_source_and_old_target_when_special_mode_is_not_represented() {
    use std::os::unix::fs::PermissionsExt;
    let r = Rig::new();
    r.seed();
    fs::set_permissions(&r.x, fs::Permissions::from_mode(0o1640)).unwrap();
    let result = r.go(Kind::Move, ConflictPolicy::Replace);
    assert!(result.is_err());
    assert_eq!(fs::read(&r.x).unwrap(), b"fresh");
    assert_eq!(fs::read(r.target()).unwrap(), b"old");
}

#[test]
fn explicit_copy_warning_for_an_unrepresentable_file_mode() {
    use std::os::unix::fs::PermissionsExt;
    let r = Rig::new();
    r.seed();
    fs::set_permissions(&r.x, fs::Permissions::from_mode(0o1640)).unwrap();
    assert_eq!(
        r.go(Kind::Copy, ConflictPolicy::Replace).unwrap(),
        Outcome::PublishedWithMetadataWarning(r.target())
    );
    assert_eq!(fs::read(&r.x).unwrap(), b"fresh");
    assert_eq!(fs::read(r.target()).unwrap(), b"fresh");
}

#[test]
fn external_drop_rejects_replaced_folder_and_symlink_ancestors() {
    let r = Rig::new();
    let dest = DropDirectory::capture(&r.out).unwrap();
    let moved = r.out.with_extension("old");
    fs::rename(&r.out, &moved).unwrap();
    fs::create_dir(&r.out).unwrap();
    assert!(dest.validate().is_err());
    let alias = r.out.with_extension("alias");
    symlink(&moved, &alias).unwrap();
    assert!(DropDirectory::capture(&alias).is_err());
    fs::create_dir(moved.join("sub")).unwrap();
    assert!(DropDirectory::capture(&alias.join("sub")).is_err());
    assert!(DropDirectory::capture(&moved.join("sub/..")).is_err());
    assert!(!r.target().exists());
}
