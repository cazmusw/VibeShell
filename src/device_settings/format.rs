// Both patterns are literals so Rust checks placeholders in each locale.
macro_rules! device_format {
    ($ru:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::device_settings::t("ru", "en") == "en" {
            format!($en $(, $arg)*)
        } else {
            format!($ru $(, $arg)*)
        }
    };
}

pub(crate) use device_format;
