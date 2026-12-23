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
            Command::WallpaperAccent(reply) => {
                let _ = reply.try_send(Ok(self.wallpapers.current_accent()));
            }
            Command::WallpaperRuntime(reply) => {
                let wallpapers = self.wallpapers.clone();
                glib::spawn_future_local(async move {
                    let _ = reply.try_send(wallpapers.runtime_snapshot().await);
                });
            }
            Command::PreviewWallpaper(hint, path, reply) => {
                let monitor = self
                    .dialog_monitor(None, &hint)
                    .filter(|m| hint.is_empty() || m.connector().as_deref() == Some(hint.as_str()));
                let result = if let Some(monitor) = monitor {
                    self.wallpapers
                        .preview_external(&monitor, PathBuf::from(path));
                    Ok(())
                } else {
                    Err(ApiError::InvalidArgument("monitor unavailable".into()))
                };
                let _ = reply.try_send(result);
            }
            Command::Settings(section) => self.open_settings_page(&section),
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
            Command::ReplaceConfig(revision, text, deadline, reply) => {
                let result = if Instant::now() > deadline {
                    Err(ApiError::Timeout("deadline expired".into()))
                } else if revision != self.settings.borrow().revision {
                    Err(ApiError::Conflict("stale revision".into()))
                } else {
                    let result = settings::imported(&self.settings.borrow(), &text)
                        .map_err(|e| ApiError::InvalidArgument(e.to_string()));
                    result.and_then(|next| self.commit(next))
                };
                let _ = reply.try_send(result);
            }
            Command::ResetConfig(revision, scope, deadline, reply) => {
                let result = if Instant::now() > deadline {
                    Err(ApiError::Timeout("deadline expired".into()))
                } else if revision != self.settings.borrow().revision {
                    Err(ApiError::Conflict("stale revision".into()))
                } else {
                    let result = settings::reset(&self.settings.borrow(), &scope)
                        .map_err(|e| ApiError::InvalidArgument(e.to_string()));
                    result.and_then(|next| self.commit(next))
                };
                let _ = reply.try_send(result);
            }
            Command::RecoverConfig(deadline, reply) => {
                let result = if Instant::now() > deadline {
                    Err(ApiError::Timeout("deadline expired".into()))
                } else {
                    settings::recover(&self.path)
                        .map_err(|e| ApiError::Failed(e.to_string()))
                        .and_then(|_| self.reload())
                };
                let _ = reply.try_send(result);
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
