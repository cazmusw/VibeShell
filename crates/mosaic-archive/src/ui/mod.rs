mod actions;
mod browser;
mod commands;
mod customize;
mod data;
mod prefs;
mod rows;
mod shell;
mod table;
pub use shell::App;
pub fn tr(ru: &'static str, en: &'static str) -> &'static str {
    let explicit = std::env::var("MOSAIC_LANGUAGE")
        .ok()
        .and_then(|v| match v.as_str() {
            "ru" => Some(false),
            "en" => Some(true),
            _ => None,
        });
    let english = explicit
        .or_else(mosaic_design::language_override)
        .unwrap_or_else(|| {
            !["LC_ALL", "LC_MESSAGES", "LANG"]
                .into_iter()
                .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
                .unwrap_or_default()
                .starts_with("ru")
        });
    if english { en } else { ru }
}
pub fn style() {
    if let Some(d) = gtk::gdk::Display::default() {
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("style.css"));
        gtk::style_context_add_provider_for_display(
            &d,
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 2,
        );
    }
}

mod symbols;

mod sync;

mod drag;
