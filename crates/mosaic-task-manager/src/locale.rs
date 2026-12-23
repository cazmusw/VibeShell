use std::sync::{
    LazyLock,
    atomic::{AtomicBool, Ordering},
};
fn explicit() -> Option<bool> {
    std::env::var("MOSAIC_LANGUAGE").ok().and_then(|s| {
        if s.starts_with("en") {
            Some(true)
        } else if s.starts_with("ru") {
            Some(false)
        } else {
            None
        }
    })
}
fn ambient() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|s| !s.is_empty())
        .unwrap_or_default()
        .starts_with("en")
}
static ENGLISH: LazyLock<AtomicBool> =
    LazyLock::new(|| AtomicBool::new(explicit().unwrap_or_else(ambient)));
/// Resolve persisted theme language only on the GTK thread. Background telemetry
/// can then translate its own labels without touching thread-bound GTK state.
pub fn reload() -> bool {
    let next = explicit()
        .or_else(mosaic_design::language_override)
        .unwrap_or_else(ambient);
    ENGLISH.swap(next, Ordering::Relaxed) != next
}
pub fn t<'a>(ru: &'a str, en: &'a str) -> &'a str {
    if ENGLISH.load(Ordering::Relaxed) {
        en
    } else {
        ru
    }
}
pub fn state(s: &str) -> &str {
    match s {
        "Работает" => t(s, "Running"),
        "Ожидание" => t(s, "Sleeping"),
        "Ввод-вывод" => t(s, "I/O wait"),
        "Остановлен" => t(s, "Stopped"),
        "Зомби" => t(s, "Zombie"),
        "Простой" => t(s, "Idle"),
        "Завершён" => t(s, "Exited"),
        "Прочее" => t(s, "Other"),
        _ => s,
    }
}
