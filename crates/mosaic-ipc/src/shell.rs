use crate::contract::{ApiError, Command, DialogInfo, DockInfo, OutputInfo, Reply, Shared};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

pub struct ShellApi {
    pub tx: async_channel::Sender<Command>,
    pub windows: Shared,
}
impl ShellApi {
    fn request<T>(&self, build: impl FnOnce(Reply<T>, Instant) -> Command) -> Result<T, ApiError> {
        let (tx, rx) = mpsc::sync_channel(1);
        let deadline = Instant::now() + Duration::from_secs(2);
        self.tx
            .try_send(build(tx, deadline))
            .map_err(|_| ApiError::Failed("UI queue unavailable or full".into()))?;
        rx.recv_timeout(Duration::from_secs(2))
            .map_err(|_| ApiError::Timeout("UI deadline exceeded".into()))?
    }
    fn send(&self, command: Command) -> zbus::fdo::Result<()> {
        self.tx
            .try_send(command)
            .map_err(|_| zbus::fdo::Error::Failed("UI queue unavailable or full".into()))
    }
    fn validate_output_hint(output_hint: &str) -> zbus::fdo::Result<()> {
        if output_hint.len() > 256 || output_hint.chars().any(char::is_control) {
            return Err(zbus::fdo::Error::InvalidArgs(
                "invalid output connector".into(),
            ));
        }
        Ok(())
    }
    fn launcher_at(&self, output_hint: &str) -> zbus::fdo::Result<()> {
        Self::validate_output_hint(output_hint)?;
        self.send(Command::Launcher(output_hint.into()))
    }
}
#[zbus::interface(name = "org.mosaic.Shell1")]
impl ShellApi {
    fn show_launcher(&self, output_hint: &str) -> zbus::fdo::Result<()> {
        self.launcher_at(output_hint)
    }
    fn show_applications(&self, output_hint: &str) -> zbus::fdo::Result<()> {
        self.launcher_at(output_hint)
    }
    fn toggle_control_center(&self, output_hint: &str) -> zbus::fdo::Result<()> {
        Self::validate_output_hint(output_hint)?;
        self.send(Command::ControlCenter(output_hint.into()))
    }
    fn show_wifi(&self, output_hint: &str) -> zbus::fdo::Result<()> {
        Self::validate_output_hint(output_hint)?;
        self.send(Command::Wifi(output_hint.into()))
    }
    fn show_bluetooth(&self, output_hint: &str) -> zbus::fdo::Result<()> {
        Self::validate_output_hint(output_hint)?;
        self.send(Command::Bluetooth(output_hint.into()))
    }
    fn show_brightness(&self, output_hint: &str) -> zbus::fdo::Result<()> {
        Self::validate_output_hint(output_hint)?;
        self.send(Command::Brightness(output_hint.into()))
    }
    fn show_temperatures(&self, output_hint: &str) -> zbus::fdo::Result<()> {
        Self::validate_output_hint(output_hint)?;
        self.send(Command::Temperatures(output_hint.into()))
    }
    fn show_power(&self, output_hint: &str) -> zbus::fdo::Result<()> {
        Self::validate_output_hint(output_hint)?;
        self.send(Command::Power(output_hint.into()))
    }
    fn show_notifications(&self, output_hint: &str) -> zbus::fdo::Result<()> {
        Self::validate_output_hint(output_hint)?;
        self.send(Command::Notifications(output_hint.into()))
    }
    fn show_dock(&self, output_hint: &str) -> Result<(), ApiError> {
        Self::validate_output_hint(output_hint)
            .map_err(|_| ApiError::InvalidArgument("invalid output connector".into()))?;
        self.request(|reply, _| Command::Dock(output_hint.into(), reply))
    }
    fn get_wallpaper_accent(&self) -> Result<String, ApiError> {
        self.request(|reply, _| Command::WallpaperAccent(reply))
    }
    #[zbus(signal)]
    async fn wallpaper_accent_changed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        color: &str,
    ) -> zbus::Result<()>;
    fn get_wallpaper_runtime(&self) -> Result<String, ApiError> {
        self.request(|reply, _| Command::WallpaperRuntime(reply))
    }
    fn preview_wallpaper(&self, output_hint: &str, path: &str) -> Result<(), ApiError> {
        Self::validate_output_hint(output_hint)
            .map_err(|_| ApiError::InvalidArgument("invalid output connector".into()))?;
        if path.len() > 4096
            || path.chars().any(char::is_control)
            || !std::path::Path::new(path).is_absolute()
        {
            return Err(ApiError::InvalidArgument(
                "expected a local absolute path".into(),
            ));
        }
        self.request(|reply, _| Command::PreviewWallpaper(output_hint.into(), path.into(), reply))
    }
    fn open_settings(&self, section: &str) -> zbus::fdo::Result<()> {
        if section.len() > 64
            || !section
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        {
            return Err(zbus::fdo::Error::InvalidArgs(
                "invalid settings page".into(),
            ));
        }
        self.send(Command::Settings(section.into()))
    }
    fn get_dialog_state(&self) -> Result<DialogInfo, ApiError> {
        self.request(|reply, _| Command::DialogInfo(reply))
    }
    fn close_dialog(&self) -> zbus::fdo::Result<()> {
        self.send(Command::CloseDialog)
    }
    fn quit(&self) -> zbus::fdo::Result<()> {
        self.send(Command::Quit)
    }
    fn launch(&self, desktop_id: &str) -> zbus::fdo::Result<()> {
        self.send(Command::Launch(desktop_id.into()))
    }
    fn pin(&self, desktop_id: &str, pinned: bool) -> zbus::fdo::Result<()> {
        self.send(Command::Pin(desktop_id.into(), pinned))
    }
    fn request_window(&self, epoch: u64, id: u32, action: &str) -> zbus::fdo::Result<()> {
        if ![
            "activate",
            "minimize",
            "close",
            "fullscreen",
            "unfullscreen",
        ]
        .contains(&action)
        {
            return Err(zbus::fdo::Error::InvalidArgs("unknown action".into()));
        }
        if !mosaic_core::desktop::valid_window(
            &self
                .windows
                .lock()
                .map_err(|_| zbus::fdo::Error::Failed("state unavailable".into()))?,
            epoch,
            id,
        ) {
            return Err(zbus::fdo::Error::InvalidArgs("stale window".into()));
        }
        self.send(Command::Window(epoch, id, action.into()))
    }
    fn get_windows(&self) -> Vec<(u64, u32, String, bool, bool)> {
        self.windows
            .lock()
            .map(|w| {
                w.iter()
                    .map(|w| (w.epoch, w.id, w.app_id.clone(), w.active, w.minimized))
                    .collect()
            })
            .unwrap_or_default()
    }
    fn get_config(&self) -> Result<(u64, String), ApiError> {
        let settings = self.request(|reply, _| Command::ReadConfig(reply))?;
        Ok((
            settings.revision,
            toml::to_string(&settings)
                .map_err(|_| ApiError::Failed("config serialization".into()))?,
        ))
    }
    #[zbus(signal)]
    async fn config_changed(
        ctx: &zbus::object_server::SignalEmitter<'_>,
        revision: u64,
        config: &str,
    ) -> zbus::Result<()>;
    fn reset_config(&self, revision: u64, scope: &str) -> Result<(u64, String), ApiError> {
        if scope.len() > 32 {
            return Err(ApiError::InvalidArgument("invalid scope".into()));
        }
        let result = self.request(|reply, deadline| {
            Command::ResetConfig(revision, scope.into(), deadline, reply)
        })?;
        Ok((
            result.revision,
            toml::to_string(&result).map_err(|_| ApiError::Failed("serialize settings".into()))?,
        ))
    }
    fn replace_config(&self, revision: u64, text: &str) -> Result<(u64, String), ApiError> {
        if text.len() > 65_536 {
            return Err(ApiError::InvalidArgument("config exceeds 64 KiB".into()));
        }
        let result = self.request(|reply, deadline| {
            Command::ReplaceConfig(revision, text.into(), deadline, reply)
        })?;
        Ok((
            result.revision,
            toml::to_string(&result).map_err(|_| ApiError::Failed("serialize settings".into()))?,
        ))
    }
    fn recover_config(&self) -> Result<(u64, String), ApiError> {
        let result = self.request(|reply, deadline| Command::RecoverConfig(deadline, reply))?;
        Ok((
            result.revision,
            toml::to_string(&result).map_err(|_| ApiError::Failed("serialize settings".into()))?,
        ))
    }
    fn validate_patch(&self, patch: &str) -> Result<String, ApiError> {
        if patch.len() > 8192 {
            return Err(ApiError::InvalidArgument("patch exceeds 8 KiB".into()));
        }
        self.request(|reply, _| Command::ValidatePatch(patch.into(), reply))
    }
    fn apply_patch(&self, expected_revision: u64, patch: &str) -> Result<(u64, String), ApiError> {
        if patch.len() > 8192 {
            return Err(ApiError::InvalidArgument("patch exceeds 8 KiB".into()));
        }
        let settings = self.request(|reply, deadline| {
            Command::ApplyPatch(expected_revision, patch.into(), deadline, reply)
        })?;
        Ok((
            settings.revision,
            toml::to_string(&settings)
                .map_err(|_| ApiError::Failed("config serialization".into()))?,
        ))
    }
    fn reorder_pin(
        &self,
        expected_revision: u64,
        source: &str,
        before: &str,
    ) -> Result<(u64, String), ApiError> {
        if source.len() > 256 || before.len() > 256 {
            return Err(ApiError::InvalidArgument("desktop ID too long".into()));
        }
        let settings = self.request(|reply, deadline| {
            Command::Reorder(
                expected_revision,
                source.into(),
                before.into(),
                deadline,
                reply,
            )
        })?;
        Ok((
            settings.revision,
            toml::to_string(&settings)
                .map_err(|_| ApiError::Failed("config serialization".into()))?,
        ))
    }
    fn reload(&self) -> Result<(), ApiError> {
        self.request(|reply, _| Command::Reload(reply)).map(|_| ())
    }
    fn get_tray_state(&self) -> Result<String, ApiError> {
        self.request(|reply, _| Command::TrayState(reply))
    }
    fn get_trash_status(&self) -> Result<String, ApiError> {
        self.request(|reply, _| Command::TrashStatus(reply))
    }
    fn get_outputs(&self) -> Result<Vec<OutputInfo>, ApiError> {
        self.request(|reply, _| Command::Outputs(reply))
    }
    fn get_window_outputs(&self) -> zbus::fdo::Result<Vec<(u64, u32, Vec<String>)>> {
        Ok(self
            .windows
            .lock()
            .map_err(|_| zbus::fdo::Error::Failed("state unavailable".into()))?
            .iter()
            .map(|w| (w.epoch, w.id, w.outputs.clone()))
            .collect())
    }
    fn get_dock_cards(&self) -> Result<Vec<u32>, ApiError> {
        self.get_dock_cards_for_output("")
    }
    fn get_dock_cards_for_output(&self, output_hint: &str) -> Result<Vec<u32>, ApiError> {
        Self::validate_output_hint(output_hint)
            .map_err(|_| ApiError::InvalidArgument("invalid output connector".into()))?;
        self.request(|reply, _| Command::DockCards(output_hint.into(), reply))
    }
    fn get_dock_state(&self) -> Result<DockInfo, ApiError> {
        self.get_dock_state_for_output("")
    }
    fn get_dock_state_for_output(&self, output_hint: &str) -> Result<DockInfo, ApiError> {
        if Self::validate_output_hint(output_hint).is_err() {
            return Err(ApiError::InvalidArgument("invalid output connector".into()));
        }
        self.request(|reply, _| Command::DockInfo(output_hint.into(), reply))
    }
    fn get_health(&self) -> (&str, bool) {
        (env!("CARGO_PKG_VERSION"), true)
    }
}
pub fn ui_bus(
    tx: async_channel::Sender<Command>,
    windows: Shared,
) -> zbus::Result<zbus::blocking::Connection> {
    let bus = zbus::blocking::connection::Builder::session()?
        .method_timeout(std::time::Duration::from_secs(3))
        .serve_at(crate::SHELL_PATH, ShellApi { tx, windows })?
        .build()?;
    bus.request_name_with_flags(
        crate::SHELL_BUS,
        zbus::fdo::RequestNameFlags::DoNotQueue.into(),
    )?;
    Ok(bus)
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
