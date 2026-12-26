//! Session-local identity for kernel sensor objects, independently of display names.
//! Pin source objects during observations and until the next sample. Keeping the
//! previous node alive prevents relying on an unpinned potentially recycled inode.
//! This is an instance identity, not a physical GPU serial or inventory identity.
use std::{
    collections::HashMap,
    fs::{self, File},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};
const MAX_SOURCES: usize = 128;
type Node = (u64, u64);
#[derive(Default)]
pub(crate) struct Tracker {
    previous: HashMap<PathBuf, Ticket>,
    current: HashMap<PathBuf, Ticket>,
    next: u64,
}
pub(crate) struct Ticket {
    path: PathBuf,
    source: File,
    physical: Option<File>,
    source_id: Node,
    physical_id: Option<Node>,
    generation: u64,
}
fn directory(file: &File) -> Option<Node> {
    let m = file.metadata().ok()?;
    m.is_dir().then_some((m.dev(), m.ino()))
}
fn current_node(path: &Path) -> Option<Node> {
    let m = fs::metadata(path).ok()?;
    m.is_dir().then_some((m.dev(), m.ino()))
}
impl Ticket {
    fn matches_path(&self) -> bool {
        // Touch the pinned FDs as well: both the held objects and their visible
        // paths must still denote exactly the same directories.
        directory(&self.source) == Some(self.source_id)
            && current_node(&self.path) == Some(self.source_id)
            && self.physical.as_ref().and_then(directory) == self.physical_id
            && current_node(&self.path.join("device")) == self.physical_id
    }
}
impl Tracker {
    pub(crate) fn begin(&mut self, path: &Path, physical: bool) -> Option<Ticket> {
        if self.current.len() >= MAX_SOURCES || self.current.contains_key(path) {
            return None;
        }
        let source = File::open(path).ok()?;
        let source_id = directory(&source)?;
        let device = path.join("device");
        let device_is_present = fs::symlink_metadata(&device).is_ok();
        let physical = if physical || device_is_present {
            Some(File::open(&device).ok()?)
        } else {
            None
        };
        let physical_id = match &physical {
            Some(f) => Some(directory(f)?),
            None => None,
        };
        let generation = if let Some(old) = self
            .previous
            .get(path)
            .filter(|old| old.source_id == source_id && old.physical_id == physical_id)
        {
            old.generation
        } else {
            self.next = self.next.checked_add(1)?;
            self.next
        };
        let ticket = Ticket {
            path: path.to_owned(),
            source,
            physical,
            source_id,
            physical_id,
            generation,
        };
        ticket.matches_path().then_some(ticket)
    }
    pub(crate) fn finish(&mut self, ticket: Ticket) -> Option<String> {
        if !ticket.matches_path() {
            return None;
        }
        let generation = format!("sysfs:{}", ticket.generation);
        self.current.insert(ticket.path.clone(), ticket);
        Some(generation)
    }
    pub(crate) fn advance(&mut self) {
        std::mem::swap(&mut self.previous, &mut self.current);
        self.current.clear();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        time::{SystemTime, UNIX_EPOCH},
    };
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!(
                "mosaic-source-test-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn sample(t: &mut Tracker, p: &Path, physical: bool) -> Option<String> {
        let id = t.begin(p, physical).and_then(|ticket| t.finish(ticket));
        t.advance();
        id
    }
    #[test]
    fn same_label_replacement_changes_generation_without_absent_frame() {
        let root = Fixture::new();
        let p = root.0.join("card0");
        fs::create_dir_all(p.join("device")).unwrap();
        let mut t = Tracker::default();
        let a = sample(&mut t, &p, true).unwrap();
        assert_eq!(sample(&mut t, &p, true), Some(a.clone()));
        fs::rename(&p, root.0.join("old-card0")).unwrap();
        fs::create_dir_all(p.join("device")).unwrap();
        let b = sample(&mut t, &p, true).unwrap();
        assert_ne!(
            a, b,
            "a same-label kernel source is not the previous object"
        );
        assert_eq!(sample(&mut t, &p, true), Some(b));
    }
    #[test]
    fn replacement_during_read_is_unknown_and_does_not_seed_new_source() {
        let root = Fixture::new();
        let p = root.0.join("card0");
        fs::create_dir_all(p.join("device")).unwrap();
        let mut t = Tracker::default();
        let a = sample(&mut t, &p, true).unwrap();
        let ticket = t.begin(&p, true).unwrap();
        fs::rename(p.join("device"), root.0.join("old-device")).unwrap();
        fs::create_dir_all(p.join("device")).unwrap();
        assert_eq!(t.finish(ticket), None);
        t.advance();
        assert_ne!(sample(&mut t, &p, true), Some(a));
        assert_eq!(sample(&mut t, &root.0.join("missing"), false), None);
    }
    #[test]
    fn missing_physical_identity_and_absence_break_continuity() {
        let root = Fixture::new();
        let p = root.0.join("card0");
        fs::create_dir(&p).unwrap();
        let mut t = Tracker::default();
        assert_eq!(sample(&mut t, &p, true), None);
        let hwmon = sample(&mut t, &p, false).unwrap();
        t.advance();
        assert_ne!(sample(&mut t, &p, false), Some(hwmon));
    }
}
