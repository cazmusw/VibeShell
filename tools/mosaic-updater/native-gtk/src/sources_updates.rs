//! Native source and update views. Only UTF-8 display text and typed user
//! intents cross the GType boundary. Backend checks, precise proposal values,
//! and all project/mutation authority remain outside these widgets.
use super::{accessible, english, label};
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use std::cell::RefCell;
use std::sync::OnceLock;

fn rows<'a, const N: usize>(values: &[&'a str]) -> Option<Vec<[&'a str; N]>> {
    let chunks = values.chunks_exact(N);
    if !chunks.remainder().is_empty() {
        return None;
    }
    chunks.map(|chunk| chunk.try_into().ok()).collect()
}

fn selected_options<'a>(values: &[&'a str], current: &str) -> (Vec<&'a str>, u32) {
    let mut seen = std::collections::HashSet::new();
    let options: Vec<_> = values.iter().copied().filter(|v| seen.insert(*v)).collect();
    let selected = if options.is_empty() {
        gtk::INVALID_LIST_POSITION
    } else {
        options.iter().position(|v| *v == current).unwrap_or(0) as u32
    };
    (options, selected)
}

fn result_line(current: &str, latest: &str, status: &str) -> String {
    format!("{current} → {latest}   ·   {status}")
}

fn tr(en: bool, ru: &'static str, eng: &'static str) -> &'static str {
    if en {
        eng
    } else {
        ru
    }
}

fn group(page: &impl IsA<gtk::Box>, title: &str, body: Option<&str>) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
    card.add_css_class("record");
    card.append(&label(title, Some("section-title")));
    if let Some(body) = body.filter(|s| !s.is_empty()) {
        card.append(&label(body, Some("caption")));
    }
    page.append(&card);
    card
}

fn disclosure(parent: &impl IsA<gtk::Box>, title: &str, text: &str) {
    let exp = gtk::Expander::new(Some(title));
    let body = label(text, Some("code"));
    body.set_selectable(true);
    exp.set_child(Some(&body));
    parent.append(&exp);
}

fn button(
    owner: &impl IsA<glib::Object>,
    caption: &str,
    emit: impl Fn(&glib::Object) + 'static,
) -> gtk::Button {
    let b = gtk::Button::new();
    b.set_child(Some(&label(caption, None)));
    accessible(&b, caption);
    let weak = owner.upcast_ref::<glib::Object>().downgrade();
    b.connect_clicked(move |_| {
        if let Some(page) = weak.upgrade() {
            emit(&page);
        }
    });
    b
}

fn layout(page: &impl IsA<gtk::Box>) {
    page.upcast_ref::<gtk::Box>()
        .set_orientation(gtk::Orientation::Vertical);
    page.set_spacing(12);
}

fn invalid(page: &impl IsA<gtk::Box>, en: bool) {
    page.append(&label(
        tr(
            en,
            "Не удалось отобразить источники: неверные данные страницы.",
            "Cannot display sources: invalid page data.",
        ),
        Some("caption"),
    ));
}

mod sources_imp {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::NativeSources)]
    pub struct NativeSources {
        #[property(get, construct_only)]
        pinned_rows: RefCell<glib::StrV>,
        #[property(get, construct_only)]
        record_rows: RefCell<glib::StrV>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NativeSources {
        const NAME: &'static str = "MosaicUpdaterNativeSources";
        type Type = super::NativeSources;
        type ParentType = gtk::Box;
    }

    #[glib::derived_properties]
    impl ObjectImpl for NativeSources {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![glib::subclass::Signal::builder("open-source")
                    .param_types([u32::static_type()])
                    .build()]
            })
        }
        fn constructed(&self) {
            self.parent_constructed();
            super::populate_sources(&self.obj());
        }
    }
    impl WidgetImpl for NativeSources {}
    impl BoxImpl for NativeSources {}
}

glib::wrapper! {
    pub struct NativeSources(ObjectSubclass<sources_imp::NativeSources>)
        @extends gtk::Box,gtk::Widget,
        @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::Orientable;
}

fn populate_sources(page: &NativeSources) {
    let en = english();
    layout(page);
    let pins = page.pinned_rows();
    let records = page.record_rows();
    let pins: Vec<_> = pins.iter().map(|s| s.as_str()).collect();
    let records: Vec<_> = records.iter().map(|s| s.as_str()).collect();
    let (Some(pins), Some(records)) = (rows::<3>(&pins), rows::<2>(&records)) else {
        invalid(page, en);
        return;
    };
    if u32::try_from(records.len()).is_err() {
        invalid(page, en);
        return;
    }
    for [key, rev, detail] in pins {
        let caption = if rev.is_empty() {
            tr(en, "Ревизия неизвестна", "Unknown revision")
        } else {
            rev
        };
        let card = group(page, key, Some(caption));
        disclosure(
            &card,
            tr(en, "Закрепление flake.lock", "Lock details"),
            detail,
        );
    }
    for (index, [section, key]) in records.into_iter().enumerate() {
        let id = index as u32;
        page.append(&button(page, &format!("{key} · {section}"), move |owner| {
            owner.emit_by_name::<()>("open-source", &[&id]);
        }));
    }
}

mod updates_imp {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::NativeUpdates)]
    pub struct NativeUpdates {
        #[property(get, construct_only)]
        source_options: RefCell<glib::StrV>,
        #[property(get, construct_only, default = "")]
        default_source: RefCell<String>,
        #[property(get, construct_only)]
        result_rows: RefCell<glib::StrV>,
        #[property(get, construct_only)]
        review_only_keys: RefCell<glib::StrV>,
        #[property(get, construct_only)]
        private_check_keys: RefCell<glib::StrV>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NativeUpdates {
        const NAME: &'static str = "MosaicUpdaterNativeUpdates";
        type Type = super::NativeUpdates;
        type ParentType = gtk::Box;
    }

    #[glib::derived_properties]
    impl ObjectImpl for NativeUpdates {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    glib::subclass::Signal::builder("check-channel")
                        .param_types([String::static_type()])
                        .build(),
                    glib::subclass::Signal::builder("check-release")
                        .param_types([String::static_type()])
                        .build(),
                    glib::subclass::Signal::builder("check-shell").build(),
                    glib::subclass::Signal::builder("stage-result")
                        .param_types([u32::static_type()])
                        .build(),
                ]
            })
        }
        fn constructed(&self) {
            self.parent_constructed();
            super::populate_updates(&self.obj());
        }
    }
    impl WidgetImpl for NativeUpdates {}
    impl BoxImpl for NativeUpdates {}
}

glib::wrapper! {
    pub struct NativeUpdates(ObjectSubclass<updates_imp::NativeUpdates>)
        @extends gtk::Box,gtk::Widget,
        @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::Orientable;
}

fn populate_updates(page: &NativeUpdates) {
    let en = english();
    layout(page);
    let results = page.result_rows();
    let data: Vec<_> = results.iter().map(|s| s.as_str()).collect();
    let Some(results) = rows::<8>(&data) else {
        invalid(page, en);
        return;
    };
    if u32::try_from(results.len()).is_err() {
        invalid(page, en);
        return;
    }
    page.append(&label(tr(en,
        "Проверки сравнивают источники во временной копии. Ничего не записывается автоматически.",
        "Checks compare source revisions in a temporary copy. Nothing is written automatically."), Some("caption")));
    let channel = group(page, tr(en, "Каналы nixpkgs", "nixpkgs channels"), None);
    let options = page.source_options();
    let options: Vec<_> = options.iter().map(|s| s.as_str()).collect();
    let (options, selected) = selected_options(&options, &page.default_source());
    let select = gtk::DropDown::from_strings(&options);
    select.set_selected(selected);
    select.set_hexpand(true);
    select.set_halign(gtk::Align::Fill);
    let title = tr(en, "Вход flake", "Flake input");
    accessible(&select, title);
    channel.append(&label(title, Some("caption")));
    channel.append(&select);
    channel.append(&button(
        page,
        tr(en, "Сравнить канал", "Compare channel"),
        move |owner| {
            if let Some(item) = select.selected_item().and_downcast::<gtk::StringObject>() {
                owner.emit_by_name::<()>("check-channel", &[&item.string()]);
            }
        },
    ));
    let release = group(page, tr(en, "Отдельный релиз", "Individual release"), None);
    let title = tr(en, "Ключ записи", "Record key");
    let key = gtk::Entry::builder().hexpand(true).build();
    accessible(&key, title);
    release.append(&label(title, Some("caption")));
    release.append(&key);
    release.append(&button(
        page,
        tr(en, "Проверить релиз", "Check release"),
        move |owner| {
            owner.emit_by_name::<()>("check-release", &[&key.text()]);
        },
    ));
    let shell = group(page, tr(en, "Оболочка", "Shell"), None);
    shell.append(&button(
        page,
        tr(en, "Проверить ветку оболочки", "Check shell branch"),
        |owner| {
            owner.emit_by_name::<()>("check-shell", &[]);
        },
    ));
    for (index, [name, current, latest, status, error, last_success, affected, changes]) in
        results.into_iter().enumerate()
    {
        let card = group(page, name, Some(&result_line(current, latest, status)));
        if !error.is_empty() {
            card.append(&label(error, Some("caption")));
        }
        if !last_success.is_empty() {
            card.append(&label(
                &format!(
                    "{}{}",
                    tr(
                        en,
                        "Последняя успешная проверка: ",
                        "Last successful check: "
                    ),
                    last_success
                ),
                None,
            ));
        }
        if !affected.is_empty() {
            disclosure(
                &card,
                tr(en, "Затронутые пакеты", "Affected packages"),
                affected,
            );
        }
        if !changes.is_empty() {
            disclosure(
                &card,
                tr(en, "Предложенные изменения", "Proposed changes"),
                changes,
            );
            if page.review_only_keys().iter().any(|id| id.as_str() == name) {
                card.append(&label(
                    tr(
                        en,
                        "Только сравнение: эта сборка не применяет изменения flake.lock.",
                        "Comparison only: this build cannot apply flake.lock updates.",
                    ),
                    Some("caption"),
                ));
                continue;
            }
            let private_check = page
                .private_check_keys()
                .iter()
                .any(|id| id.as_str() == name);
            let id = index as u32;
            card.append(&button(
                page,
                if private_check {
                    tr(
                        en,
                        "Просмотреть и проверить в изолированной копии…",
                        "Review and check in a private copy…",
                    )
                } else {
                    tr(en, "В очередь", "Queue update")
                },
                move |owner| {
                    owner.emit_by_name::<()>("stage-result", &[&id]);
                },
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_construct_defaults_and_explicit_values_reach_real_setters() {
        crate::tests::assert_string_defaults::<updates_imp::NativeUpdates>(1);
    }
    #[test]
    fn complete_source_projection_has_stable_indices_and_no_delimiter_parsing() {
        let pins = [
            "nixpkgs",
            "a42",
            "{\n  \"future\": 1.1234567890123456789\n}",
            "empty",
            "",
            "{}",
        ];
        let parsed = rows::<3>(&pins).unwrap();
        assert_eq!(
            parsed,
            [[pins[0], pins[1], pins[2]], [pins[3], pins[4], pins[5]]]
        );
        assert_eq!(
            rows::<2>(&["editor", "idea · name", "shell", "мозаика"]).unwrap(),
            [["editor", "idea · name"], ["shell", "мозаика"]]
        );
        assert_eq!(rows::<2>(&[]).unwrap(), Vec::<[&str; 2]>::new());
        assert!(rows::<3>(&pins[..5]).is_none());
        assert!(rows::<2>(&["editor"]).is_none());
    }

    #[test]
    fn results_keep_status_and_exact_text_without_reinterpreting_proposals() {
        let result = [
            "release / idea",
            "3",
            "4",
            "update",
            "",
            "2027-01-01",
            "[x]",
            "{\"precise\": 0.123456789012345678901}",
        ];
        let parsed = rows::<8>(&result).unwrap();
        assert_eq!(parsed, [result]);
        assert_eq!(
            result_line(parsed[0][1], parsed[0][2], parsed[0][3]),
            "3 → 4   ·   update"
        );
        assert_eq!(result_line("—", "—", "error"), "— → —   ·   error");
        assert!(rows::<8>(&result[..7]).is_none());
    }

    #[test]
    fn channel_selection_preserves_order_default_and_no_options() {
        assert_eq!(
            selected_options(&["stable", "unstable", "stable"], "unstable"),
            (vec!["stable", "unstable"], 1)
        );
        assert_eq!(
            selected_options(&["unstable", "stable"], "missing"),
            (vec!["unstable", "stable"], 0)
        );
        assert_eq!(
            selected_options(&[], "stable"),
            (vec![], gtk::INVALID_LIST_POSITION)
        );
    }
}
