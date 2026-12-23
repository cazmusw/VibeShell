use crate::locale::t;
pub(super) fn elapsed(seconds: Option<u64>) -> String {
    seconds.map_or_else(
        || "—".into(),
        |s| {
            let h = s / 3600;
            let m = s % 3600 / 60;
            let sec = s % 60;
            format!("{h}:{m:02}:{sec:02}")
        },
    )
}
fn decimal(value: f64) -> String {
    let s = format!("{value:.1}");
    if t("ru", "en") == "ru" {
        s.replace('.', ",")
    } else {
        s
    }
}
pub(super) fn pct(v: Option<u32>) -> String {
    v.map_or_else(
        || "—".into(),
        |x| format!("{} %", decimal(f64::from(x) / 10.)),
    )
}
pub(super) fn rate(bytes: u64) -> String {
    let mut v = bytes as f64;
    let mut unit = t("Б/с", "B/s");
    for u in [
        t("КБ/с", "kB/s"),
        t("МБ/с", "MB/s"),
        t("ГБ/с", "GB/s"),
        t("ТБ/с", "TB/s"),
    ] {
        if v < 1000. {
            break;
        }
        v /= 1000.;
        unit = u;
    }
    if bytes < 1000 {
        format!("{bytes} {unit}")
    } else {
        format!("{} {unit}", decimal(v))
    }
}
pub(super) fn capacity(used: u64, total: u64) -> String {
    format!(
        "{} / {} {}",
        decimal(used as f64 / 1073741824.),
        decimal(total as f64 / 1073741824.),
        t("ГиБ", "GiB")
    )
}
pub(super) fn mem(value: Option<u64>) -> String {
    match value {
        Some(x) if x >= 1024 => format!("{} {}", decimal(x as f64 / 1024.), t("МиБ", "MiB")),
        Some(x) => format!("{x} {}", t("КиБ", "KiB")),
        None => "—".into(),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_units_and_tenths() {
        assert_eq!(pct(None), "—");
        assert_eq!(pct(Some(123)), t("12,3 %", "12.3 %"));
        assert_eq!(mem(None), "—");
        assert_eq!(mem(Some(1023)), t("1023 КиБ", "1023 KiB"));
        assert_eq!(mem(Some(1536)), t("1,5 МиБ", "1.5 MiB"));
    }
    #[test]
    fn binary_ram_and_decimal_io() {
        assert_eq!(rate(999), t("999 Б/с", "999 B/s"));
        assert_eq!(rate(1500), t("1,5 КБ/с", "1.5 kB/s"));
        assert_eq!(
            capacity(1 << 29, 1 << 30),
            t("0,5 / 1,0 ГиБ", "0.5 / 1.0 GiB")
        );
    }
}
