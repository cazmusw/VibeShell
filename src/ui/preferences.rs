use super::*;
impl View {
    pub(super) fn open_settings_page(&self, section: &str) {
        self.request_settings(section, "");
    }
    pub(super) fn request_settings(&self, page: &str, connector: &str) {
        if let Err(e) = self.launch_settings(page, connector, None) {
            self.fail(&format!(
                "{}: {e}",
                crate::device_settings::t(
                    "Не удалось открыть настройки Mosaic",
                    "Could not open Mosaic Settings"
                )
            ));
        }
    }
    pub(super) fn launch_settings(
        &self,
        page: &str,
        connector: &str,
        preview: Option<&std::path::Path>,
    ) -> std::io::Result<()> {
        // Only the sibling packaged with the shell, never a fallback window or arbitrary PATH program.
        let exe = std::env::current_exe()?.with_file_name("mosaic-settings");
        let mut cmd = std::process::Command::new(exe);
        gpu::restore(&mut cmd);
        cmd.args(["--page", crate::device_settings::canonical(page)]);
        if !connector.is_empty() {
            cmd.args(["--output", connector]);
        }
        if let Some(path) = preview {
            cmd.arg("--preview-wallpaper").arg(path);
        }
        let mut child = cmd.spawn()?;
        self.close_dialog();
        self.release_dock_focus();
        self.tray.close_popovers();
        for p in self.outputs.panels.borrow().iter() {
            p.close_calendar();
        }
        for d in self.docks() {
            d.close_cards();
            d.close_popup();
        }
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}
