//! Localized presentation data is independent from source content, tokens and work.
#[derive(Default, Clone)]
pub(super) struct Message {
    ru: String,
    en: String,
}
impl Message {
    pub(super) fn pair(ru: impl Into<String>, en: impl Into<String>) -> Self {
        Self {
            ru: ru.into(),
            en: en.into(),
        }
    }
    pub(super) fn get(&self, en: bool) -> &str {
        if en { &self.en } else { &self.ru }
    }
}
impl From<&str> for Message {
    fn from(s: &str) -> Self {
        Self::pair(s, s)
    }
}
impl From<&String> for Message {
    fn from(s: &String) -> Self {
        Self::from(s.as_str())
    }
}

// The raw diff is retained unmodified and only its explanatory header is translated.
pub(super) struct ReviewText {
    pub(super) raw: String,
    pub(super) paths: Vec<String>,
    pub(super) running: Option<String>,
    pub(super) boot: Option<String>,
}
impl ReviewText {
    pub(super) fn render(&self, en: bool) -> String {
        let t = |ru, en_text| if en { en_text } else { ru };
        let unknown = t("не определено", "not available");
        format!(
            "{}: {}\n{}: {}\n{}\n\n{}:\n{}\n\n{}",
            t("Текущее поколение", "Running generation"),
            self.running.as_deref().unwrap_or(unknown),
            t("Загрузочное поколение", "Boot generation"),
            self.boot.as_deref().unwrap_or(unknown),
            t(
                "После подтверждения исходники сборки могут читать другие пользователи в Nix store.",
                "After confirmation, other users may read the build sources in the Nix store."
            ),
            t(
                "Все изменения относительно Git HEAD и изменение целевого файла",
                "All changes relative to Git HEAD and the target-file edit"
            ),
            self.paths.join("\n"),
            self.raw
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn relabel_keeps_raw_review_content_and_paths_byte_identical() {
        let review = ReviewText {
            raw: "-description = \"Было\";\n+description = \"Стало\";\n".into(),
            paths: vec!["hosts/nixos/locale.nix".into()],
            running: Some("generation-a".into()),
            boot: None,
        };
        let ru = review.render(false);
        let en = review.render(true);
        assert!(ru.starts_with("Текущее поколение: generation-a"));
        assert!(en.starts_with("Running generation: generation-a"));
        for text in [ru, en] {
            assert!(text.contains("hosts/nixos/locale.nix"));
            assert!(text.ends_with(&review.raw));
        }
        let m = Message::pair("Проверка…", "Validation…");
        assert_ne!(m.get(false), m.get(true));
        let raw = Message::from("unknown helper response");
        assert_eq!(raw.get(false), raw.get(true));
    }
}
