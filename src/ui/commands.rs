use super::*;

impl View {
    pub(super) fn dispatch(self: &Rc<Self>, command: Command) -> std::ops::ControlFlow<()> {
        match command {
            Command::TrashStatus(reply) => {
                let _ = reply.try_send(Ok(self.trash.state().name().into()));
            }
            Command::Launcher(hint) => self.launcher(None, &hint),
            Command::ControlCenter(hint) => self.toggle_control_center(None, &hint),
            Command::Wifi(hint) => self.show_wifi(None, &hint),
            Command::Bluetooth(hint) => self.show_bluetooth(None, &hint),
            Command::Brightness(hint) => self.show_brightness(None, &hint),
            Command::Temperatures(hint) => self.show_temperatures(None, &hint),
            Command::Power(hint) => self.show_power(None, &hint),
            Command::Notifications(hint) => self.show_notifications(None, &hint),
            Command::Settings => self.settings(None),
            Command::CloseDialog => self.close_dialog(),
            Command::DialogInfo(reply) => {
                let _ = reply.try_send(Ok(self.dialog_info()));
            }
            Command::Dock(hint, reply) => {
                let result = self.resolve_dock(&hint).and_then(|target| {
                    self.close_dialog();
                    self.release_dock_focus();
                    if target.dock.show(true) {
                        Ok(())
                    } else {
                        Err(ApiError::Conflict(
                            "Dock is hidden during fullscreen".into(),
                        ))
                    }
                });
                let _ = reply.try_send(result);
            }
            Command::Quit => {
                self.app.quit();
                return std::ops::ControlFlow::Break(());
            }
            Command::Launch(id) => self.launch(&id),
            Command::Pin(id, pinned) => self.pin(&id, pinned),
            Command::ReadConfig(reply) => {
                let _ = reply.try_send(Ok(self.settings.borrow().clone()));
            }
            Command::ValidatePatch(patch, reply) => {
                let result = settings::patched(&self.settings.borrow(), &patch)
                    .map_err(|_| ApiError::InvalidArgument("invalid config patch".into()))
                    .and_then(|s| {
                        toml::to_string(&s).map_err(|_| ApiError::Failed("serialization".into()))
                    });
                let _ = reply.try_send(result);
            }
            Command::ApplyPatch(revision, patch, deadline, reply) => {
                let result = if std::time::Instant::now() > deadline {
                    Err(ApiError::Timeout("deadline expired".into()))
                } else {
                    self.patch(revision, &patch)
                };
                let _ = reply.try_send(result);
            }
            Command::Reorder(revision, source, before, deadline, reply) => {
                let result = if std::time::Instant::now() > deadline {
                    Err(ApiError::Timeout("deadline expired".into()))
                } else {
                    self.reorder(revision, &source, &before)
                };
                let _ = reply.try_send(result);
            }
            Command::Reload(reply) => {
                let result = self.reload();
                if let Err(e) = &result {
                    self.show_error(e);
                }
                let _ = reply.try_send(result);
            }
            Command::TrayState(reply) => {
                let _ = reply.try_send(
                    toml::to_string(&self.tray.info())
                        .map_err(|_| ApiError::Failed("tray state".into())),
                );
            }
            Command::Outputs(reply) => {
                let _ = reply.try_send(Ok(self.output_info()));
            }
            Command::DockCards(hint, reply) => {
                let ids = self.resolve_dock(&hint).map(|dock| {
                    dock.cards
                        .borrow()
                        .as_ref()
                        .filter(|open| open.popup.is_mapped())
                        .map(|open| open.rows.iter().map(|row| row.key.1).collect())
                        .unwrap_or_default()
                });
                let _ = reply.try_send(ids);
            }
            Command::DockInfo(hint, reply) => {
                let _ = reply.try_send(self.resolve_dock(&hint).map(|d| d.dock.info()));
            }
            Command::Window(epoch, id, action) => {
                if action == "activate" {
                    self.close_dialog();
                }
                if let Err(e) = self.tracker.borrow().request(epoch, id, &action) {
                    self.fail(&e);
                }
            }
        }
        std::ops::ControlFlow::Continue(())
    }
}
