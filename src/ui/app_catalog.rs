use super::*;

pub(super) struct AppEntry {
    pub(super) info: gio::AppInfo,
    pub(super) model: Desktop,
    pub(super) name: String,
    pub(super) desktop_file: Option<PathBuf>,
}
pub(super) struct AppCatalog {
    pub(super) entries: Vec<Rc<AppEntry>>,
    pub(super) models: Vec<Desktop>,
}
impl AppCatalog {
    pub(super) fn load() -> Self {
        let mut entries: Vec<_> = gio::AppInfo::all()
            .into_iter()
            .filter(|a| a.should_show())
            .filter_map(|info| {
                let id = info.id()?.to_string();
                let desktop = gio_unix::DesktopAppInfo::new(&id);
                let wm_class = desktop
                    .as_ref()
                    .and_then(|d| d.startup_wm_class())
                    .map(|s| s.to_string());
                let desktop_file = desktop.and_then(|d| d.filename());
                let name = info.display_name().to_string();
                Some(Rc::new(AppEntry {
                    info,
                    model: Desktop { id, wm_class },
                    name,
                    desktop_file,
                }))
            })
            .collect();
        entries.sort_by_cached_key(|a| a.name.to_lowercase());
        let models = entries.iter().map(|a| a.model.clone()).collect();
        Self { entries, models }
    }
}
