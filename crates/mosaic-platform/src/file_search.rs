use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const LIMIT: usize = 200;

/// Visits matching names, reading the optional home directory before the rest of the root.
/// Returns true when the result limit is reached, not when the caller stops or cancels the walk.
pub fn search_names(
    root: &Path,
    home: Option<&Path>,
    hidden: bool,
    cancel: &AtomicBool,
    mut matches: impl FnMut(&OsStr) -> bool,
    mut found: impl FnMut(PathBuf) -> bool,
) -> bool {
    let mut walk = Vec::new();
    if let Ok(entries) = fs::read_dir(root) {
        walk.push(entries);
    }
    if let Some(home) = home
        && let Ok(entries) = fs::read_dir(home)
    {
        walk.push(entries);
    }
    let mut count = 0;
    while let Some(entries) = walk.last_mut() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(entry) = entries.next() else {
            walk.pop();
            continue;
        };
        let Ok(entry) = entry else { continue };
        let name = entry.file_name();
        if !hidden && name.as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let path = entry.path();
        if ["/dev", "/proc", "/sys"]
            .iter()
            .any(|skip| path == Path::new(skip))
        {
            continue;
        }
        if entry.file_type().is_ok_and(|kind| kind.is_dir())
            && home != Some(path.as_path())
            && let Ok(entries) = fs::read_dir(&path)
        {
            walk.push(entries);
        }
        if matches(&name) {
            if !found(path) {
                break;
            }
            count += 1;
            if count == LIMIT {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct Directory(PathBuf);

    impl Directory {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "mosaic-file-search-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn visits_home_first_without_repeating_it_from_root() {
        let root = Directory::new();
        let home = root.0.join("home");
        let sibling = root.0.join("sibling");
        for directory in [&home, &sibling] {
            fs::create_dir(directory).unwrap();
            fs::write(directory.join("hit"), b"").unwrap();
        }
        let cancel = AtomicBool::new(false);
        let mut results = Vec::new();
        assert!(!search_names(
            &root.0,
            Some(&home),
            false,
            &cancel,
            |name| name == OsStr::new("hit"),
            |path| {
                results.push(path);
                true
            },
        ));
        assert_eq!(results, [home.join("hit"), sibling.join("hit")]);
    }

    #[test]
    fn reports_the_result_limit_but_not_early_consumer_stop() {
        let root = Directory::new();
        for index in 0..=LIMIT {
            fs::write(root.0.join(index.to_string()), b"").unwrap();
        }
        let cancel = AtomicBool::new(false);
        let mut accepted = 0;
        assert!(search_names(
            &root.0,
            None,
            false,
            &cancel,
            |_| true,
            |_| {
                accepted += 1;
                true
            },
        ));
        assert_eq!(accepted, LIMIT);
        assert!(!search_names(
            &root.0,
            None,
            false,
            &cancel,
            |_| true,
            |_| false,
        ));
    }
}
