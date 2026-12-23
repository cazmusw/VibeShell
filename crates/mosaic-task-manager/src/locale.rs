use std::sync::LazyLock;
static ENGLISH: LazyLock<bool> = LazyLock::new(|| {
    let lang = ["MOSAIC_LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|s| !s.is_empty())
        .unwrap_or_default();
    lang.starts_with("en")
});
pub fn t<'a>(ru: &'a str, en: &'a str) -> &'a str {
    if *ENGLISH { en } else { ru }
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
