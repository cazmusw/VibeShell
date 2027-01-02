//! Settings view and typed intents only. Project changes remain in the existing
//! controller; this widget does not open files or persist preferences.
use super::{accessible, english, label};
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

fn choice_state<'a>(
    values: impl IntoIterator<Item = &'a str>,
    current: &str,
) -> (Vec<&'a str>, u32) {
    let mut seen = std::collections::HashSet::new();
    let options: Vec<_> = values.into_iter().filter(|v| seen.insert(*v)).collect();
    let selected = if options.is_empty() {
        gtk::INVALID_LIST_POSITION
    } else {
        options.iter().position(|v| *v == current).unwrap_or(0) as u32
    };
    (options, selected)
}

mod imp {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::NativeSettings)]
    pub struct NativeSettings {
        #[property(get, construct_only, default = "")]
        project_folder: RefCell<String>,
        #[property(get, construct_only)]
        has_model: Cell<bool>,
        #[property(get, construct_only)]
        source_options: RefCell<glib::StrV>,
        #[property(get, construct_only, default = "")]
        default_source: RefCell<String>,
        #[property(get, construct_only, default = "")]
        theme_mode: RefCell<String>,
        #[property(get, construct_only)]
        advanced: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NativeSettings {
        const NAME: &'static str = "MosaicUpdaterNativeSettings";
        type Type = super::NativeSettings;
        type ParentType = gtk::Box;
    }

    #[glib::derived_properties]
    impl ObjectImpl for NativeSettings {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    glib::subclass::Signal::builder("open-project")
                        .param_types([String::static_type()])
                        .build(),
                    glib::subclass::Signal::builder("choose-directory").build(),
                    glib::subclass::Signal::builder("use-preferences")
                        .param_types([
                            String::static_type(),
                            String::static_type(),
                            bool::static_type(),
                        ])
                        .build(),
                    glib::subclass::Signal::builder("clear-search-cache").build(),
                ]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            super::populate(&self.obj());
        }
    }
    impl WidgetImpl for NativeSettings {}
    impl BoxImpl for NativeSettings {}
}

glib::wrapper! {
    pub struct NativeSettings(ObjectSubclass<imp::NativeSettings>)
        @extends gtk::Box,gtk::Widget,
        @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::Orientable;
}

fn group(page: &NativeSettings, title: &str, body: Option<&str>) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
    card.add_css_class("record");
    card.append(&label(title, Some("section-title")));
    if let Some(body) = body {
        card.append(&label(body, Some("caption")));
    }
    page.append(&card);
    card
}

fn button(
    page: &NativeSettings,
    text: &str,
    intent: impl Fn(&NativeSettings) + 'static,
) -> gtk::Button {
    let button = gtk::Button::new();
    button.set_child(Some(&label(text, None)));
    accessible(&button, text);
    let owner = page.downgrade();
    button.connect_clicked(move |_| {
        if let Some(page) = owner.upgrade() {
            intent(&page);
        }
    });
    button
}

fn dropdown<'a>(
    card: &gtk::Box,
    title: &str,
    values: impl IntoIterator<Item = &'a str>,
    current: &str,
) -> gtk::DropDown {
    let (options, selected) = choice_state(values, current);
    let control = gtk::DropDown::from_strings(&options);
    control.set_selected(selected);
    control.set_hexpand(true);
    control.set_halign(gtk::Align::Fill);
    accessible(&control, title);
    card.append(&label(title, Some("caption")));
    card.append(&control);
    control
}

fn selected(control: &gtk::DropDown) -> String {
    control
        .selected_item()
        .and_downcast::<gtk::StringObject>()
        .map(|item| item.string().to_string())
        .unwrap_or_default()
}

fn populate(page: &NativeSettings) {
    let en = english();
    fn tr(en: bool, ru: &'static str, eng: &'static str) -> &'static str {
        if en {
            eng
        } else {
            ru
        }
    }
    page.set_orientation(gtk::Orientation::Vertical);
    page.set_spacing(12);
    let project = group(page, tr(en, "Рабочая копия", "Working copy"), None);
    let title = tr(en, "Папка проекта", "Project folder");
    let path = gtk::Entry::builder()
        .text(page.project_folder())
        .hexpand(true)
        .build();
    accessible(&path, title);
    project.append(&label(title, Some("caption")));
    project.append(&path);
    let actions = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(false)
        .column_spacing(6)
        .row_spacing(4)
        .min_children_per_line(1)
        .max_children_per_line(6)
        .build();
    actions.insert(
        &button(page, tr(en, "Открыть", "Open"), move |page| {
            page.emit_by_name::<()>("open-project", &[&path.text()]);
        }),
        -1,
    );
    actions.insert(
        &button(
            page,
            tr(en, "Выбрать папку…", "Choose folder…"),
            |page| {
                page.emit_by_name::<()>("choose-directory", &[]);
            },
        ),
        -1,
    );
    project.append(&actions);

    if !page.has_model() {
        return;
    }
    let preferences = group(
        page,
        tr(en, "Параметры окна", "Window preferences"),
        Some(tr(
            en,
            "Действуют в этом окне, не изменяют проект.",
            "Apply to this window only; do not modify the project.",
        )),
    );
    let source_options = page.source_options();
    let source = dropdown(
        &preferences,
        tr(en, "Канал по умолчанию", "Default channel"),
        source_options.iter().map(|value| value.as_str()),
        &page.default_source(),
    );
    let theme = dropdown(
        &preferences,
        tr(en, "Тема", "Theme"),
        ["system", "dark", "light"],
        &page.theme_mode(),
    );
    let advanced = gtk::CheckButton::builder()
        .label(tr(en, "Расширенный редактор", "Advanced editor"))
        .active(page.advanced())
        .build();
    preferences.append(&advanced);
    preferences.append(&button(
        page,
        tr(en, "Сохранить параметры окна", "Use these preferences"),
        move |page| {
            page.emit_by_name::<()>(
                "use-preferences",
                &[&selected(&source), &selected(&theme), &advanced.is_active()],
            );
        },
    ));
    preferences.append(&button(
        page,
        tr(en, "Очистить кеш поиска", "Clear search cache"),
        |page| {
            page.emit_by_name::<()>("clear-search-cache", &[]);
        },
    ));
    preferences.append(&label(tr(en,
        "Ограничения сборки задаёт Nix daemon. Это окно не меняет системные настройки.",
        "Build limits are managed by the Nix daemon. This window does not change system settings."), Some("caption")));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_construct_defaults_and_explicit_values_reach_real_setters() {
        crate::tests::assert_string_defaults::<imp::NativeSettings>(3);
    }
    #[test]
    fn settings_choice_keeps_first_unique_option_and_selected_source() {
        let values = ["stable", "нестабильный", "stable", "α", "нестабильный"];
        assert_eq!(
            choice_state(values, "α"),
            (vec!["stable", "нестабильный", "α"], 2)
        );
        assert_eq!(
            choice_state(values, "нестабильный"),
            (vec!["stable", "нестабильный", "α"], 1)
        );
    }

    #[test]
    fn settings_missing_choice_uses_first_or_no_selection_like_python() {
        assert_eq!(
            choice_state(["unstable", "stable"], "stale"),
            (vec!["unstable", "stable"], 0)
        );
        assert_eq!(
            choice_state([], "stable"),
            (vec![], gtk::INVALID_LIST_POSITION)
        );
        assert_eq!(
            choice_state(["system", "dark", "light"], "light"),
            (vec!["system", "dark", "light"], 2)
        );
    }
}
