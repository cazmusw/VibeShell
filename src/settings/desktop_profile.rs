//! Explicit allowlist for portable desktop preferences. Never enumerate
//! connection, proxy or Bluetooth schemas.
use gtk::{gio, glib, prelude::*};
use serde_json::Value;

pub fn available_schema(sch: &str, key: &str) -> Option<gtk::gio::SettingsSchema> {
    use gtk::gio;
    thread_local! { static SOURCES:Vec<gio::SettingsSchemaSource>={
        let mut sources=gio::SettingsSchemaSource::default().into_iter().collect::<Vec<_>>();
        if let Some(path)=option_env!("MOSAIC_DESKTOP_SCHEMA_DIR") && let Ok(fallback)=gio::SettingsSchemaSource::from_directory(path,sources.first(),true){sources.push(fallback);}
        sources
    }; }
    SOURCES.with(|sources| {
        sources
            .iter()
            .find_map(|s| s.lookup(sch, true).filter(|s| s.has_key(key)))
    })
}

const KEYS: &[(&str, &str)] = &[
    ("org.gnome.desktop.interface", "text-scaling-factor"),
    ("org.gnome.desktop.interface", "cursor-size"),
    ("org.gnome.desktop.interface", "font-name"),
    ("org.gnome.desktop.interface", "icon-theme"),
    ("org.gnome.desktop.interface", "cursor-theme"),
    ("org.gnome.desktop.a11y.interface", "high-contrast"),
    ("org.gnome.desktop.privacy", "remember-recent-files"),
    ("org.gnome.desktop.privacy", "remember-app-usage"),
];

fn preferences() -> impl Iterator<Item = (&'static str, gio::Settings)> {
    KEYS.iter().filter_map(|&(id, key)| {
        let schema = available_schema(id, key)?;
        Some((
            key,
            gio::Settings::new_full(&schema, None::<&gio::SettingsBackend>, None),
        ))
    })
}

pub fn snapshot() -> Value {
    let mut result = serde_json::json!({});
    for (key, settings) in preferences() {
        result[key] = Value::String(settings.value(key).print(true).to_string());
    }
    result
}

pub(crate) fn restore(values: &Value) -> std::io::Result<()> {
    for (key, settings) in preferences() {
        let Some(raw) = values.get(key).and_then(Value::as_str) else {
            continue;
        };
        let current = settings.value(key);
        let value =
            glib::Variant::parse(Some(current.type_()), raw).map_err(std::io::Error::other)?;
        if value != current && settings.is_writable(key) {
            settings
                .set_value(key, &value)
                .map_err(std::io::Error::other)?;
        }
    }
    Ok(())
}
