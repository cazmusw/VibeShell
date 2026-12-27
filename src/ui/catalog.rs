use super::*;

impl View {
    pub(super) fn app_entry(&self, id: &str) -> Option<Rc<AppEntry>> {
        let apps = self.apps.borrow();
        apps.entries
            .iter()
            .find(|entry| entry.model.id == id)
            .or_else(|| {
                let id = desktop::match_app(id, &apps.models)?;
                apps.entries.iter().find(|entry| entry.model.id == id)
            })
            .cloned()
    }
    pub(super) fn key(&self, w: &Window) -> String {
        desktop::match_app(&w.app_id, &self.apps.borrow().models)
            .map(|id| {
                self.settings
                    .borrow()
                    .pins
                    .iter()
                    .find(|pin| {
                        pin.as_str() == id
                            || self
                                .app_entry(pin)
                                .is_some_and(|entry| entry.model.id == id)
                    })
                    .cloned()
                    .unwrap_or(id)
            })
            .unwrap_or_else(|| {
                if w.app_id.is_empty() {
                    format!("window:{}:{}", w.epoch, w.id)
                } else {
                    format!("window:{}", w.app_id)
                }
            })
    }
    pub(super) fn fail(&self, message: &str) {
        *self.status_text.borrow_mut() = message.into();
        for p in self.outputs.panels.borrow().iter() {
            p.status.set_text(message);
        }
    }
    pub(super) fn show_error(&self, error: &ApiError) {
        let category = match error {
            ApiError::Conflict(_) => "settings_conflict",
            ApiError::PermissionDenied(_) => "settings_denied",
            ApiError::InvalidArgument(_) => "settings_invalid",
            _ => "settings_failed",
        };
        crate::diagnostics::event("shell", category, 1);
        self.fail(match error {
            ApiError::Conflict(_) => "Настройки изменились. Повторите действие после обновления.",
            ApiError::PermissionDenied(_) => "Настройки управляются декларативной конфигурацией.",
            ApiError::InvalidArgument(_) => "Некорректные значения настроек.",
            _ => "Не удалось применить настройки.",
        });
    }
    pub(super) fn launch(self: &Rc<Self>, id: &str) {
        self.release_dock_focus();
        let Some(entry) = self.app_entry(id) else {
            crate::diagnostics::event("shell", "launcher_entry_missing", 1);
            self.fail("Приложение не найдено");
            return;
        };
        let context = gdk::Display::default().map(|d| crate::ui::gpu::context(&d));
        match entry.info.launch(&[], context.as_ref()) {
            Ok(()) => {
                self.close_dialog();
                self.fail("");
                let id = entry.model.id.as_str();
                let has_window = self.windows.borrow().iter().any(|window| {
                    desktop::match_app(&window.app_id, &self.apps.borrow().models).as_deref()
                        == Some(id)
                });
                if !has_window {
                    self.track_launch(id);
                }
                self.redraw();
            }
            Err(_) => {
                crate::diagnostics::event("shell", "launcher_failed", 1);
                self.fail("Не удалось запустить приложение");
            }
        }
    }
    fn track_launch(self: &Rc<Self>, id: &str) {
        let token = self.pending.borrow_mut().start(id);
        let id = id.to_owned();
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_secs(10), move || {
            if let Some(view) = weak.upgrade() {
                let expired = view.pending.borrow_mut().expire(&id, token);
                if expired {
                    crate::diagnostics::event("shell", "launcher_window_unobserved", 0);
                    view.redraw();
                }
            }
        });
    }
}
