//! Explain the actual declared leaf change, not the evaluated machine state.
use super::nix_literals::LiteralValue;
#[derive(Clone)]
pub(super) struct Demo {
    pub(super) path: String,
    pub(super) before: LiteralValue,
    pub(super) after: LiteralValue,
}
impl Demo {
    fn role(&self, en: bool) -> &'static str {
        match (&self.before, self.path.as_str()) {
            (LiteralValue::Bool(_), p) if p.starts_with("services.") && p.ends_with(".enable") => {
                if en {
                    "Requested service state"
                } else {
                    "Запрошенное состояние службы"
                }
            }
            (LiteralValue::Bool(_), "powerManagement.enable") => {
                if en {
                    "Requested power-management state"
                } else {
                    "Запрошенное управление питанием"
                }
            }
            (LiteralValue::Text(_), "i18n.defaultLocale") => {
                if en {
                    "Requested locale"
                } else {
                    "Запрошенная локаль"
                }
            }
            (LiteralValue::Text(_), "time.timeZone") => {
                if en {
                    "Requested time zone"
                } else {
                    "Запрошенный часовой пояс"
                }
            }
            (LiteralValue::Bool(_), _) => {
                if en {
                    "Declared switch"
                } else {
                    "Объявленный переключатель"
                }
            }
            (LiteralValue::Integer(_), _) => {
                if en {
                    "Declared integer"
                } else {
                    "Объявленное целое значение"
                }
            }
            (LiteralValue::Text(_), _) => {
                if en {
                    "Declared string"
                } else {
                    "Объявленная строка"
                }
            }
        }
    }
    fn value(v: &LiteralValue, en: bool) -> String {
        match v {
            LiteralValue::Bool(true) => if en { "On (true)" } else { "Вкл. (true)" }.into(),
            LiteralValue::Bool(false) => if en {
                "Off (false)"
            } else {
                "Выкл. (false)"
            }
            .into(),
            LiteralValue::Integer(n) => n.to_string(),
            LiteralValue::Text(s) => format!("{s:?}"),
        }
    }
    pub(super) fn captions(&self, en: bool) -> (String, String, String) {
        let t = |ru, english| if en { english } else { ru };
        let before = Self::value(&self.before, en);
        let after = Self::value(&self.after, en);
        (
            format!("{}: {} · {} → {}", self.role(en), self.path, before, after),
            format!("{}: {}", t("До", "Before"), before),
            format!("{}: {}", t("После", "After"), after),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn declares_effect_without_claiming_runtime() {
        let d = Demo {
            path: "services.openssh.enable".into(),
            before: LiteralValue::Bool(false),
            after: LiteralValue::Bool(true),
        };
        let (en, b, a) = d.captions(true);
        let (ru, _, _) = d.captions(false);
        assert!(en.contains("Requested service state: services.openssh.enable"));
        assert!(ru.contains("Запрошенное состояние службы"));
        assert!(b.contains("false"));
        assert!(a.contains("true"));
        let locale = Demo {
            path: "i18n.defaultLocale".into(),
            before: LiteralValue::Text("en_US.UTF-8".into()),
            after: LiteralValue::Text("ru_RU.UTF-8".into()),
        };
        assert_eq!(
            locale.captions(true).0,
            "Requested locale: i18n.defaultLocale · \"en_US.UTF-8\" → \"ru_RU.UTF-8\""
        );
    }
}
