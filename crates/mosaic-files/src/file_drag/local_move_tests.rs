use super::*;
use std::os::unix::fs::symlink;

fn paths(inputs: &[&str]) -> Vec<PathBuf> {
    inputs.iter().map(PathBuf::from).collect()
}

#[test]
fn selection_preserves_order_and_rejects_a_same_folder_noop() {
    let move_ = MoveSelection::new(paths(&["/view/b", "/view/a", "/view/b"])).unwrap();
    assert_eq!(&*move_.sources, paths(&["/view/b", "/view/a"]));
    assert!(move_.allows(Path::new("/view/folder")));
    assert!(move_.allows(Path::new("/")));
    assert!(!move_.allows(Path::new("/view")));
}

#[test]
fn rejects_whole_drop_on_selected_directory_descendant_or_invalid_location() {
    let move_ = MoveSelection::new(paths(&["/view/a", "/view/sub"])).unwrap();
    assert!(!move_.allows(Path::new("/view/sub")));
    assert!(!move_.allows(Path::new("/view/sub/deeper")));
    assert!(move_.allows(Path::new("/view/submarine")));
    assert!(!move_.allows(Path::new("not-local")));
    assert!(!move_.allows(Path::new("/view/../view/sub")));
    for bad in [
        &[][..],
        &["/"][..],
        &["/ok", "relative"][..],
        &["/ok/../x"][..],
    ] {
        assert!(MoveSelection::new(paths(bad)).is_none());
    }
}

#[test]
fn drop_rechecks_all_paths_before_moving_any_including_symlink_aliases() {
    let tmp = tempfile::tempdir().unwrap();
    let top = tmp.path();
    let from = top.join("view");
    let child = from.join("child");
    let dest = top.join("actual");
    let link = from.join("link");
    std::fs::create_dir_all(child.join("nested")).unwrap();
    std::fs::create_dir(&dest).unwrap();
    std::fs::write(from.join("file"), b"keep").unwrap();
    symlink(child.join("nested"), top.join("alias")).unwrap();
    symlink(&dest, &link).unwrap();
    let batch = MoveSelection::new(vec![from.join("file"), child.clone()]).unwrap();
    assert!(batch.check_destination(&top.join("alias")).is_err());
    assert!(batch.check_destination(&from.join("file")).is_err());
    assert_eq!(batch.check_destination(&dest).unwrap(), dest);
    std::fs::remove_dir_all(&child).unwrap();
    assert!(batch.check_destination(&dest).is_err());
    assert_eq!(std::fs::read(from.join("file")).unwrap(), b"keep");
    // A selected symlink is the directory entry being moved, not its referent.
    let link_only = MoveSelection::new(vec![link]).unwrap();
    assert_eq!(link_only.check_destination(&dest).unwrap(), dest);
}

#[test]
fn non_utf8_sources_stay_lossless_and_broken_symlink_is_still_an_entry() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("to");
    std::fs::create_dir(&dir).unwrap();
    let link = root.path().join(OsString::from_vec(vec![0xff, b'x']));
    symlink("missing", &link).unwrap();
    let batch = MoveSelection::new(vec![link.clone(), link.clone()]).unwrap();
    assert_eq!(batch.sources, [link]);
    assert_eq!(batch.check_destination(&dir).unwrap(), dir);
}
