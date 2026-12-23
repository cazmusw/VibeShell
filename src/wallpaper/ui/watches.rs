use super::*;
impl Wallpapers {
    pub(super) fn watch_config(self: &Rc<Self>) {
        use gio::FileMonitorFlags;
        // GIO cannot reliably follow a later-created ancestor on a first login.
        // Create only the application's own XDG directory, with a private mode.
        use std::os::unix::fs::DirBuilderExt;
        if let Some(dir) = self.path.parent()
            && !dir.exists()
            && std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .is_err()
        {
            return;
        }
        let file = gio::File::for_path(&self.path);
        let watched = file
            .parent()
            .and_then(|directory| {
                directory
                    .monitor_directory(FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
                    .ok()
            })
            .or_else(|| {
                file.monitor_file(FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
                    .ok()
            });
        let Some(monitor) = watched else {
            return;
        };
        let weak = Rc::downgrade(self);
        monitor.connect_changed(move |_, first, second, _| {
            if !first.equal(&file) && !second.is_some_and(|candidate| candidate.equal(&file)) {
                return;
            }
            let Some(state) = weak.upgrade() else {
                return;
            };
            if let Some(id) = state.delayed_reload.borrow_mut().take() {
                id.remove();
            }
            let weak = Rc::downgrade(&state);
            *state.delayed_reload.borrow_mut() = Some(glib::timeout_add_local_once(
                Duration::from_millis(180),
                move || {
                    if let Some(state) = weak.upgrade() {
                        state.delayed_reload.borrow_mut().take();
                        let Ok(new) = Settings::load(&state.path) else {
                            diagnostics::event("shell", "wallpaper_settings_reload_failed", 1);
                            return;
                        };
                        if state.settings.borrow().outputs != new.outputs {
                            state.settings.replace(new);
                            let monitors = state.monitors.borrow().clone();
                            state.sync(&monitors);
                            state.sync_power_watch();
                        }
                    }
                },
            ));
        });
        self.config_watch.replace(Some(monitor));
    }

    pub(super) fn sync_power_watch(self: &Rc<Self>) {
        let enabled = self
            .settings
            .borrow()
            .outputs
            .values()
            .any(|p| p.pause_on_battery || p.pause_on_power_saver);
        if !enabled {
            if let Some(id) = self.power_watch.borrow_mut().take() {
                id.remove();
            }
            self.battery.set(None);
            self.saver.set(false);
            return;
        }
        if self.power_watch.borrow().is_some() {
            return;
        }
        self.refresh_power();
        let weak = Rc::downgrade(self);
        *self.power_watch.borrow_mut() = Some(glib::timeout_add_seconds_local(10, move || {
            let Some(state) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            state.refresh_power();
            glib::ControlFlow::Continue
        }));
    }

    pub(super) fn refresh_after_wake(self: &Rc<Self>) {
        if self.power_watch.borrow().is_some() {
            self.refresh_power();
        }
    }
    fn refresh_power(self: &Rc<Self>) {
        if self.power_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let snap = crate::power_ui::read_snapshot().await;
            let Some(state) = weak.upgrade() else {
                return;
            };
            state.power_pending.set(false);
            state.battery.set(snap.on_battery);
            state.saver.set(
                snap.profiles
                    .is_some_and(|p| p.active == crate::power::Profile::PowerSaver),
            );
            for (name, out) in state.layers.borrow().iter() {
                out.playback
                    .animate(state.can_animate(name, &out.preference));
            }
        });
    }
}
