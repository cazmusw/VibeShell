use super::*;

impl View {
    pub(super) fn commit(self: &Rc<Self>, next: Settings) -> Result<Settings, ApiError> {
        if self.path.is_symlink() {
            return Err(ApiError::PermissionDenied("managed configuration".into()));
        }
        if next == *self.settings.borrow() {
            return Ok(next);
        }
        let saved = settings::save(&self.path, &next).map_err(|e| {
            if e.kind() == std::io::ErrorKind::PermissionDenied {
                ApiError::PermissionDenied("managed configuration".into())
            } else if e.to_string().contains("revision") {
                ApiError::Conflict("revision changed".into())
            } else {
                ApiError::Failed("cannot save config".into())
            }
        })?;
        *self.settings.borrow_mut() = saved.clone();
        self.publisher.notify(&saved);
        self.fail("");
        self.reconfigure();
        self.redraw();
        Ok(saved)
    }
    pub(super) fn patch(self: &Rc<Self>, revision: u64, patch: &str) -> Result<Settings, ApiError> {
        if self.settings.borrow().revision != revision {
            return Err(ApiError::Conflict("stale expected_revision".into()));
        }
        let next = settings::patched(&self.settings.borrow(), patch)
            .map_err(|_| ApiError::InvalidArgument("invalid config patch".into()))?;
        self.commit(next)
    }
    pub(super) fn change(self: &Rc<Self>, patch: &str) {
        if self.syncing.get() {
            return;
        }
        let revision = self.settings.borrow().revision;
        if let Err(error) = self.patch(revision, patch) {
            self.show_error(&error);
            self.sync_preferences();
            if let Some(prefs) = self.preferences.borrow().as_ref() {
                prefs.error.set_text(&self.status_text.borrow());
                prefs.error.set_visible(true);
            }
            if let Some(quick) = self.quick_appearance.borrow().as_ref() {
                quick.error.set_text(&self.status_text.borrow());
                quick.error.set_visible(true);
            }
            if let Some(prefs) = self.notification_preferences.borrow().as_ref() {
                prefs.error.set_text(&self.status_text.borrow());
                prefs.error.set_visible(true);
            }
        }
    }
    pub(super) fn pin(self: &Rc<Self>, id: &str, pinned: bool) {
        let mut next = self.settings.borrow().clone();
        if pinned {
            let Some(entry) = self.app_entry(id) else {
                self.fail("Приложение не найдено");
                return;
            };
            if next.pins.iter().any(|pin| {
                self.app_entry(pin)
                    .is_some_and(|pinned| pinned.model.id == entry.model.id)
            }) {
                return;
            }
            next.pins.push(id.into());
        } else {
            next.pins.retain(|p| p != id);
        }
        if let Err(error) = self.commit(next) {
            self.show_error(&error);
        }
    }
    pub(super) fn drop_desktop_file(self: &Rc<Self>, drop: gdk::Drop, before: String) {
        let view = self.clone();
        glib::spawn_future_local(async move {
            if view.dropping_file.replace(true) {
                drop.finish(gdk::DragAction::empty());
                return;
            }
            let result = view.pin_dropped_file(&drop, &before).await;
            view.dropping_file.set(false);
            if let Err(error) = result {
                if matches!(error, ApiError::InvalidArgument(_)) {
                    view.fail("Перетащите один ярлык установленного приложения");
                } else {
                    view.show_error(&error);
                }
                drop.finish(gdk::DragAction::empty());
            } else {
                view.fail("");
                drop.finish(gdk::DragAction::COPY);
            }
        });
    }
    async fn resolve_dropped_app(&self, drop: &gdk::Drop) -> Option<String> {
        let path = read_desktop_drop(drop).await?;
        let candidates: Vec<_> = self
            .apps
            .borrow()
            .entries
            .iter()
            .filter_map(|app| {
                let file = app.desktop_file.as_ref()?;
                (file.file_name() == path.file_name()).then(|| (app.model.id.clone(), file.clone()))
            })
            .collect();
        if candidates.is_empty() {
            return None;
        }
        desktop::resolve_desktop_drop(&path, &candidates).await
    }
    async fn pin_dropped_file(
        self: &Rc<Self>,
        drop: &gdk::Drop,
        before: &str,
    ) -> Result<(), ApiError> {
        let id = {
            let mut read = std::pin::pin!(self.resolve_dropped_app(drop));
            let mut deadline = glib::timeout_future_seconds(4);
            poll_fn(|cx| {
                if let Poll::Ready(id) = read.as_mut().poll(cx) {
                    Poll::Ready(id.ok_or_else(|| {
                        ApiError::InvalidArgument("expected one installed desktop launcher".into())
                    }))
                } else {
                    deadline
                        .as_mut()
                        .poll(cx)
                        .map(|_| Err(ApiError::Timeout("desktop drop deadline exceeded".into())))
                }
            })
            .await
        }?;
        let mut next = self.settings.borrow().clone();
        if self.path.is_symlink() {
            return Err(ApiError::PermissionDenied("managed configuration".into()));
        }
        if !next.pins.iter().any(|pin| {
            pin == &id
                || self
                    .app_entry(pin)
                    .is_some_and(|entry| entry.model.id == id)
        }) {
            let position = next
                .pins
                .iter()
                .position(|pin| pin == before)
                .unwrap_or(next.pins.len());
            next.pins.insert(position, id);
            self.commit(next)?;
        }
        Ok(())
    }
    pub(super) fn reorder(
        self: &Rc<Self>,
        revision: u64,
        source: &str,
        before: &str,
    ) -> Result<Settings, ApiError> {
        if revision != self.settings.borrow().revision {
            return Err(ApiError::Conflict("stale expected_revision".into()));
        }
        let mut next = self.settings.borrow().clone();
        next.pins = crate::dock_model::reorder(&next.pins, source, before)
            .map_err(ApiError::InvalidArgument)?;
        self.commit(next)
    }
    pub(super) fn reorder_pin(self: &Rc<Self>, source: &str, before: &str) {
        let revision = self.settings.borrow().revision;
        if let Err(error) = self.reorder(revision, source, before) {
            self.show_error(&error);
        }
    }
    pub(super) fn reload(self: &Rc<Self>) -> Result<Settings, ApiError> {
        let next = settings::load(&self.path).map_err(|_| {
            ApiError::InvalidArgument("invalid config; last working settings retained".into())
        })?;
        *self.settings.borrow_mut() = next.clone();
        self.publisher.notify(&next);
        self.reconfigure();
        self.redraw();
        self.fail("");
        Ok(next)
    }
}
