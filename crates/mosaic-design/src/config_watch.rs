//! Follow atomic replacements while the session service is offline; never write a user file.
use super::Design;
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::{Rc, Weak},
    time::Duration,
};
fn file() -> PathBuf {
    glib::user_config_dir().join("mosaic-shell/config.toml")
}
pub(super) fn reload(s: &Rc<Design>) {
    if !s.online.get()
        && let Ok(next) = mosaic_platform::config::load(&file())
    {
        s.current.replace(next);
        s.apply();
    }
}
pub(super) struct Watch {
    state: Weak<Design>,
    monitor: RefCell<Option<(PathBuf, gio::FileMonitor)>>,
    pending: Cell<bool>,
}
impl Watch {
    pub fn start(state: &Rc<Design>) -> Rc<Self> {
        let w = Rc::new(Self {
            state: Rc::downgrade(state),
            monitor: RefCell::default(),
            pending: Cell::default(),
        });
        w.arm();
        w
    }
    fn arm(self: &Rc<Self>) {
        let file = file();
        // When the config directory does not exist, watch the next component on
        // its nearest existing ancestor. Move the watch down when it appears.
        let Some(dir) = file.ancestors().skip(1).find(|x| x.is_dir()) else {
            return;
        };
        if self
            .monitor
            .borrow()
            .as_ref()
            .is_some_and(|(p, _)| p == dir)
        {
            return;
        }
        let Some(next) = file
            .strip_prefix(dir)
            .ok()
            .and_then(|r| r.components().next())
            .map(|x| dir.join(x))
        else {
            return;
        };
        let Ok(m) = gio::File::for_path(dir)
            .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
        else {
            return;
        };
        let weak = Rc::downgrade(self);
        m.connect_changed(move |_, f, other, _| {
            let Some(w) = weak.upgrade() else { return };
            let matches = |p: Option<PathBuf>| p.is_some_and(|p| p == next || next.starts_with(&p));
            if (!matches(f.path()) && !matches(other.and_then(|x| x.path())))
                || w.pending.replace(true)
            {
                return;
            }
            let weak = Rc::downgrade(&w);
            glib::timeout_add_local_once(Duration::from_millis(70), move || {
                if let Some(w) = weak.upgrade() {
                    w.pending.set(false);
                    w.arm();
                    if let Some(s) = w.state.upgrade() {
                        reload(&s)
                    }
                }
            });
        });
        if let Some((_, old)) = self.monitor.replace(Some((dir.to_owned(), m))) {
            old.cancel();
        }
    }
}
