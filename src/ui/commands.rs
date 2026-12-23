use super::*;

impl View {
    pub(super) fn dispatch(self: &Rc<Self>, command: Command) -> std::ops::ControlFlow<()> {
        match command {
            Command::TrashStatus(reply) => {
                let _ = reply.try_send(Ok(self.trash.state().name().into()));
            }
            Command::Launcher(hint) => self.launcher(None, &hint),
            Command::ControlCenter(hint) => self.request_settings("control-center", &hint),
            Command::Wifi(hint) => self.request_settings("wifi", &hint),
            Command::Bluetooth(hint) => self.request_settings("bluetooth", &hint),
            Command::Brightness(hint) => self.request_settings("brightness", &hint),
            Command::Temperatures(hint) => self.request_settings("temperatures", &hint),
            Command::Power(hint) => self.request_settings("power", &hint),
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
                    self.launch_settings(
                        "wallpaper",
                        monitor.connector().as_deref().unwrap_or(""),
                        Some(std::path::Path::new(&path)),
                    )
                    .map_err(|e| ApiError::Failed(e.to_string()))
                } else {
                    Err(ApiError::InvalidArgument("monitor unavailable".into()))
                };
                let _ = reply.try_send(result);
            }
            Command::Settings(section) => self.open_settings_page(&section),
            Command::CloseDialog => {
                if self.dialog_info().mapped {
                    self.close_dialog();
                } else {
                    glib::spawn_future_local(close_native_settings());
                }
            }
            Command::DialogInfo(reply) => {
                let local = self.dialog_info();
                glib::spawn_future_local(async move {
                    let state = if local.mapped {
                        local
                    } else {
                        native_settings_state().await
                    };
                    let _ = reply.try_send(Ok(state));
                });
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

const SETTINGS_BUS: &str = "org.mosaic.Settings";
async fn native_settings_state() -> DialogInfo {
    let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
        return DialogInfo::default();
    };
    let result = bus
        .call_future(
            Some(SETTINGS_BUS),
            "/org/mosaic/Settings",
            "org.gtk.Actions",
            "Describe",
            Some(&("page-state",).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            700,
        )
        .await;
    let Some((mapped, kind, connector)) = result.ok().and_then(|v| {
        let entry = v.try_child_value(0)?;
        let values = entry.try_child_value(2)?;
        values
            .try_child_value(0)?
            .as_variant()?
            .get::<(bool, String, String)>()
    }) else {
        return DialogInfo::default();
    };
    DialogInfo {
        mapped,
        kind,
        connector,
    }
}
async fn close_native_settings() {
    if let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await {
        let args = (
            "close-page",
            Vec::<glib::Variant>::new(),
            std::collections::HashMap::<String, glib::Variant>::new(),
        )
            .to_variant();
        let _ = bus
            .call_future(
                Some(SETTINGS_BUS),
                "/org/mosaic/Settings",
                "org.gtk.Actions",
                "Activate",
                Some(&args),
                None,
                gio::DBusCallFlags::NO_AUTO_START,
                700,
            )
            .await;
    }
}
