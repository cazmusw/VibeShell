pub(super) fn pct(value: Option<u32>) -> String {
    value.map_or_else(|| "—".into(), |v| format!("{},{} %", v / 10, v % 10))
}

pub(super) fn rate(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = "Б/с";
    for next in ["КБ/с", "МБ/с", "ГБ/с", "ТБ/с"] {
        if value < 1000. {
            break;
        }
        value /= 1000.;
        unit = next;
    }
    if bytes < 1000 {
        format!("{bytes} {unit}")
    } else {
        format!("{value:.1} {unit}").replace('.', ",")
    }
}

pub(super) fn capacity(used: u64, total: u64) -> String {
    format!(
        "{:.1} / {:.1} ГиБ",
        used as f64 / 1073741824.,
        total as f64 / 1073741824.
    )
    .replace('.', ",")
}

pub(super) fn mem(rss: Option<u64>) -> String {
    match rss {
        Some(kib) if kib >= 1024 => format!("{:.1} МиБ", kib as f64 / 1024.).replace('.', ","),
        Some(kib) => format!("{kib} КиБ"),
        None => "—".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_missing_measurements_and_decimal_percent_format() {
        assert_eq!(pct(None), "—");
        assert_eq!(pct(Some(123)), "12,3 %");
        assert_eq!(mem(None), "—");
        assert_eq!(mem(Some(1023)), "1023 КиБ");
        assert_eq!(mem(Some(1536)), "1,5 МиБ");
    }

    #[test]
    fn keeps_decimal_transfer_units_and_binary_capacity_units() {
        assert_eq!(rate(999), "999 Б/с");
        assert_eq!(rate(1500), "1,5 КБ/с");
        assert_eq!(rate(2_000_000), "2,0 МБ/с");
        assert_eq!(capacity(1 << 29, 1 << 30), "0,5 / 1,0 ГиБ");
    }
}
