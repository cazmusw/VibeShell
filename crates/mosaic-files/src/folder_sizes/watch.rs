//! A single nonblocking kernel queue, shared by every indexed window and tree.
use rustix::{
    fd::{AsFd, AsRawFd, OwnedFd},
    fs::{
        fstatfs,
        inotify::{self, CreateFlags, ReadFlags, WatchFlags},
    },
    io::Errno,
};
use std::{
    collections::{HashMap, HashSet},
    mem::MaybeUninit,
};

pub(super) type Id = (u64, u64);
pub(super) const MAX_WATCHES: usize = 8192;

pub(super) enum Events {
    Changed(HashSet<Id>),
    Lost,
}

pub(super) struct Watches {
    fd: Option<OwnedFd>,
    by_id: HashMap<Id, i32>,
    by_wd: HashMap<i32, Id>,
    local: HashMap<u64, bool>,
    limit: usize,
}

impl Watches {
    pub fn new(limit: usize) -> Self {
        Self {
            fd: inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).ok(),
            by_id: HashMap::new(),
            by_wd: HashMap::new(),
            local: HashMap::new(),
            limit,
        }
    }

    /// Register the pinned inode *before* reading it, not a possibly rebound pathname.
    pub fn track(&mut self, file: impl AsFd, id: Id) -> bool {
        if self.by_id.contains_key(&id) {
            return true;
        }
        let Some(fd) = &self.fd else { return false };
        if self.by_id.len() >= self.limit {
            return false;
        }
        // Only local filesystems with native notifications. Network/FUSE changes
        // from another machine need bounded revalidation even if add_watch succeeds.
        let local = self.local.entry(id.0).or_insert_with(|| {
            fstatfs(&file).is_ok_and(|s| {
                matches!(
                    s.f_type as u64,
                    0xEF53
                        | 0x9123683E
                        | 0x58465342
                        | 0x01021994
                        | 0x794C7630
                        | 0x2FC12FC1
                        | 0xF2F52010
                        | 0x52654973
                        | 0x4d44
                        | 0x2011bab0
                )
            })
        });
        if !*local {
            return false;
        }
        let mask = WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::MOVE
            | WatchFlags::MOVE_SELF
            | WatchFlags::DELETE_SELF
            | WatchFlags::CLOSE_WRITE
            | WatchFlags::MODIFY
            | WatchFlags::ATTRIB;
        let path = format!("/proc/self/fd/{}", file.as_fd().as_raw_fd());
        let Ok(wd) = inotify::add_watch(fd, path, mask) else {
            return false;
        };
        self.by_wd.insert(wd, id);
        self.by_id.insert(id, wd);
        true
    }

    pub fn poll(&mut self) -> Events {
        let mut changed = HashSet::new();
        let Some(fd) = &self.fd else {
            return Events::Changed(changed);
        };
        let mut buf = [MaybeUninit::uninit(); 16384];
        let mut events = inotify::Reader::new(fd, &mut buf);
        let mut n = 0usize;
        loop {
            let event = match events.next() {
                Ok(e) => e,
                Err(Errno::AGAIN) => break,
                Err(Errno::INTR) => continue,
                Err(_) => return Events::Lost,
            };
            n += 1;
            if n > 65_536 {
                return Events::Lost;
            }
            if event
                .events()
                .intersects(ReadFlags::QUEUE_OVERFLOW | ReadFlags::UNMOUNT)
            {
                return Events::Lost;
            }
            if let Some(&id) = self.by_wd.get(&event.wd()) {
                changed.insert(id);
                if event.events().contains(ReadFlags::IGNORED) {
                    self.by_id.remove(&id);
                    self.by_wd.remove(&event.wd());
                }
            }
        }
        Events::Changed(changed)
    }

    pub fn retain(&mut self, used: &HashSet<Id>) {
        let Some(fd) = &self.fd else { return };
        self.by_id.retain(|id, wd| {
            if used.contains(id) {
                return true;
            }
            let _ = inotify::remove_watch(fd, *wd);
            self.by_wd.remove(wd);
            false
        });
        self.local
            .retain(|dev, _| used.iter().any(|id| id.0 == *dev));
    }
}
