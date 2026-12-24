//! One bounded kernel event stream; preserve names, masks, and move cookies.
use super::DirId;
use rustix::{
    fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
    fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags},
    io::Errno,
};
use std::{
    collections::{HashMap, HashSet},
    io,
    mem::MaybeUninit,
};

pub(super) const MAX_WATCHES: usize = 8192;
const MAX_EVENTS: usize = 16384;

#[derive(Debug)]
pub(super) struct Event {
    pub dir: DirId,
    pub edge_parent: Option<Vec<u8>>,
    pub name: Vec<u8>,
    pub mask: ReadFlags,
    pub cookie: u32,
}
#[derive(Debug)]
pub(super) enum Events {
    Batch(Vec<Event>),
    Lost { kernel: bool },
}

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
enum Target {
    Dir(DirId),
    Link(DirId, Vec<u8>),
    Edge(Vec<u8>),
}

pub(super) struct Watches {
    fd: OwnedFd,
    by_id: HashMap<Target, i32>,
    by_wd: HashMap<i32, HashSet<Target>>,
    limit: usize,
}

impl Watches {
    pub fn new(limit: usize) -> io::Result<Self> {
        Ok(Self {
            fd: inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?,
            by_id: HashMap::new(),
            by_wd: HashMap::new(),
            limit: limit.min(MAX_WATCHES),
        })
    }
    pub fn fd(&self) -> BorrowedFd<'_> {
        self.fd.as_fd()
    }
    pub fn count(&self) -> usize {
        self.by_id.len()
    }
    pub fn track(&mut self, pinned: impl AsFd, id: DirId) -> bool {
        self.track_target(pinned, Target::Dir(id))
    }
    pub fn track_link(&mut self, pinned: impl AsFd, id: DirId, name: Vec<u8>) -> bool {
        self.track_target(pinned, Target::Link(id, name))
    }
    pub fn track_edge(&mut self, pinned: impl AsFd, path: Vec<u8>) -> bool {
        self.track_target(pinned, Target::Edge(path))
    }
    pub fn has_edge(&self, path: &[u8]) -> bool {
        self.by_id.contains_key(&Target::Edge(path.to_vec()))
    }
    pub fn retain_edges(&mut self, mut keep: impl FnMut(&[u8]) -> bool) {
        let remove: Vec<_> = self
            .by_id
            .keys()
            .filter_map(|t| match t {
                Target::Edge(p) if !keep(p) => Some(t.clone()),
                _ => None,
            })
            .collect();
        for target in remove {
            if let Some(wd) = self.by_id.remove(&target)
                && let Some(ids) = self.by_wd.get_mut(&wd)
            {
                ids.remove(&target);
                if ids.is_empty() {
                    self.by_wd.remove(&wd);
                    let _ = inotify::remove_watch(&self.fd, wd);
                }
            }
        }
    }
    pub fn has_dir(&self, id: DirId) -> bool {
        self.by_id.contains_key(&Target::Dir(id))
    }
    pub fn dirs(&self) -> Vec<DirId> {
        self.by_id
            .keys()
            .filter_map(|t| match t {
                Target::Dir(id) => Some(*id),
                _ => None,
            })
            .collect()
    }
    fn track_target(&mut self, pinned: impl AsFd, id: Target) -> bool {
        if !self.by_id.contains_key(&id) && self.count() >= self.limit {
            return false;
        }
        let flags = WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVE
            | WatchFlags::MOVE_SELF
            | WatchFlags::DELETE_SELF
            | WatchFlags::CLOSE_WRITE
            | WatchFlags::MODIFY
            | WatchFlags::ATTRIB;
        let path = format!("/proc/self/fd/{}", pinned.as_fd().as_raw_fd());
        let Ok(wd) = inotify::add_watch(&self.fd, path, flags) else {
            return false;
        };
        if let Some(old) = self.by_id.insert(id.clone(), wd)
            && old != wd
            && let Some(ids) = self.by_wd.get_mut(&old)
        {
            ids.remove(&id);
            if ids.is_empty() {
                self.by_wd.remove(&old);
                let _ = inotify::remove_watch(&self.fd, old);
            }
        }
        self.by_wd.entry(wd).or_default().insert(id);
        true
    }
    pub fn drain(&mut self) -> Events {
        let mut out = Vec::new();
        let mut lost = false;
        let mut kernel = false;
        let mut count = 0usize;
        let mut buf = [MaybeUninit::uninit(); 16384];
        let mut reader = inotify::Reader::new(&self.fd, &mut buf);
        loop {
            match reader.next() {
                Ok(e) => {
                    count += 1;
                    if count > MAX_EVENTS * 2 {
                        return Events::Lost { kernel };
                    }
                    let mask = e.events();
                    let wd = e.wd();
                    if mask.contains(ReadFlags::QUEUE_OVERFLOW) {
                        lost = true;
                        kernel = true;
                    }
                    if let Some(ids) = self.by_wd.get(&wd) {
                        if !lost && out.len().saturating_add(ids.len()) <= MAX_EVENTS {
                            for target in ids {
                                let (dir, name, edge_parent) = match target {
                                    Target::Dir(id) => (
                                        *id,
                                        e.file_name()
                                            .map_or_else(Vec::new, |s| s.to_bytes().to_vec()),
                                        None,
                                    ),
                                    Target::Link(id, name) => (*id, name.clone(), None),
                                    Target::Edge(path) => (
                                        DirId(0),
                                        e.file_name()
                                            .map_or_else(Vec::new, |s| s.to_bytes().to_vec()),
                                        Some(path.clone()),
                                    ),
                                };
                                out.push(Event {
                                    dir,
                                    edge_parent,
                                    name,
                                    mask,
                                    cookie: e.cookie(),
                                });
                            }
                        } else {
                            lost = true;
                            out.clear();
                        }
                        if mask.contains(ReadFlags::IGNORED)
                            && let Some(ids) = self.by_wd.remove(&wd)
                        {
                            for id in ids {
                                self.by_id.remove(&id);
                            }
                        }
                    }
                }
                Err(Errno::AGAIN) => break,
                Err(Errno::INTR) => continue,
                Err(_) => {
                    lost = true;
                    break;
                }
            }
        }
        if lost {
            Events::Lost { kernel }
        } else {
            Events::Batch(out)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use rustix::fs::inotify::ReadFlags;
    #[test]
    fn preserves_rename_cookie_and_exact_raw_name() {
        let t = tempfile::tempdir().unwrap();
        let file = std::fs::File::open(t.path()).unwrap();
        let mut w = Watches::new(4).unwrap();
        assert!(w.track(&file, DirId(1)));
        std::fs::write(t.path().join("one"), b"x").unwrap();
        std::fs::rename(t.path().join("one"), t.path().join("two")).unwrap();
        let Events::Batch(events) = w.drain() else {
            panic!("lost")
        };
        let from = events
            .iter()
            .find(|e| e.mask.contains(ReadFlags::MOVED_FROM))
            .unwrap();
        let to = events
            .iter()
            .find(|e| e.mask.contains(ReadFlags::MOVED_TO))
            .unwrap();
        assert_eq!(from.name, b"one");
        assert_eq!(to.name, b"two");
        assert_ne!(from.cookie, 0);
        assert_eq!(from.cookie, to.cookie);
        assert_eq!(from.dir, DirId(1));
        assert_eq!(to.dir, DirId(1));
    }
    #[test]
    fn watch_limit_and_shared_alias_descriptor() {
        let t = tempfile::tempdir().unwrap();
        let a = std::fs::File::open(t.path()).unwrap();
        let u = tempfile::tempdir().unwrap();
        let b = std::fs::File::open(u.path()).unwrap();
        let mut w = Watches::new(2).unwrap();
        assert!(w.track(&a, DirId(1)));
        assert!(w.track(&a, DirId(2)));
        assert!(!w.track(&b, DirId(3)));
        std::fs::write(t.path().join("x"), b"x").unwrap();
        let Events::Batch(events) = w.drain() else {
            panic!("lost")
        };
        assert!(events.iter().any(|e| e.dir == DirId(1) && e.name == b"x"));
        assert!(events.iter().any(|e| e.dir == DirId(2) && e.name == b"x"));
        assert_eq!(w.count(), 2);
    }
}
