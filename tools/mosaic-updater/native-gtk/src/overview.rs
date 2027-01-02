//! The real Overview page: localized view state, accessible controls and typed
//! user intents. Recovery/edit authorization remains with the project model.
use super::{accessible, english, label};
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Intent {
    Restore,
    Discard,
    Search,
    Updates,
    History,
}

#[derive(Debug, PartialEq, Eq)]
struct Section {
    title: &'static str,
    body: String,
    actions: &'static [Intent],
}

impl Intent {
    fn signal(self) -> &'static str {
        match self {
            Self::Restore => "restore-draft",
            Self::Discard => "discard-draft",
            Self::Search => "find-application",
            Self::Updates => "check-updates",
            Self::History => "open-history",
        }
    }

    fn caption(self, en: bool) -> &'static str {
        let copy = match self {
            Self::Restore => ("Восстановить черновик", "Restore draft"),
            Self::Discard => ("Удалить черновик", "Discard draft"),
            Self::Search => ("Найти приложение", "Find an application"),
            Self::Updates => ("Проверить обновления", "Check updates"),
            Self::History => ("Журнал", "History"),
        };
        translate(copy, en)
    }
}

const NAVIGATION: &[Intent] = &[Intent::Search, Intent::Updates, Intent::History];
const RECOVERY: &[Intent] = &[Intent::Restore, Intent::Discard];

fn translate(copy: (&'static str, &'static str), en: bool) -> &'static str {
    if en {
        copy.1
    } else {
        copy.0
    }
}

fn sections(
    en: bool,
    project: &str,
    generation: &str,
    last_error: &str,
    recoverable: bool,
) -> Vec<Section> {
    let mut rows = Vec::new();
    let mut push = |copy, body: &str, actions| {
        rows.push(Section {
            title: translate(copy, en),
            body: body.to_owned(),
            actions,
        })
    };
    push(("Рабочая копия", "Project folder"), project, &[]);
    push(
        ("Активное поколение", "Active generation"),
        if generation.is_empty() {
            translate(("Не удалось подтвердить", "Not verified"), en)
        } else {
            generation
        },
        &[],
    );
    if !last_error.is_empty() {
        push(("Последняя ошибка", "Last error"), last_error, &[]);
    }
    if recoverable {
        push(
            ("Найден сохранённый черновик", "Recovered draft available"),
            translate(
                (
                    "Восстановление вернёт изменения в очередь, не применяя их.",
                    "Restore to the queue without applying changes.",
                ),
                en,
            ),
            RECOVERY,
        );
    }
    push(("Как вносить изменения", "Working with changes"),
         translate(("Добавьте приложения в очередь. Перед записью сравните исходный и предлагаемый файлы. Сохранение не переключает поколение.",
                    "Queue the apps you want. Review the proposed changes before saving. Saving never switches the active generation."), en), &[]);
    rows
}

mod imp {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::Overview)]
    pub struct Overview {
        #[property(get, construct_only, default = "")]
        project_folder: RefCell<String>,
        #[property(get, construct_only, default = "")]
        active_generation: RefCell<String>,
        #[property(get, construct_only, default = "")]
        last_error: RefCell<String>,
        #[property(get, construct_only)]
        recovered_draft: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Overview {
        const NAME: &'static str = "MosaicUpdaterNativeOverview";
        type Type = super::Overview;
        type ParentType = gtk::Box;
    }

    #[glib::derived_properties]
    impl ObjectImpl for Overview {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                RECOVERY
                    .iter()
                    .chain(NAVIGATION)
                    .map(|intent| glib::subclass::Signal::builder(intent.signal()).build())
                    .collect()
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            let page = self.obj();
            let en = english();
            let rows = sections(
                en,
                &self.project_folder.borrow(),
                &self.active_generation.borrow(),
                &self.last_error.borrow(),
                self.recovered_draft.get(),
            );
            super::populate(&page, en, rows);
        }
    }
    impl WidgetImpl for Overview {}
    impl BoxImpl for Overview {}
}

glib::wrapper! {
    pub struct Overview(ObjectSubclass<imp::Overview>)
        @extends gtk::Box,gtk::Widget,
        @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::Orientable;
}

fn populate(page: &Overview, en: bool, rows: Vec<Section>) {
    page.set_orientation(gtk::Orientation::Vertical);
    page.set_spacing(12);
    for row in rows {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
        card.add_css_class("record");
        card.append(&label(row.title, Some("section-title")));
        if !row.body.is_empty() {
            card.append(&label(&row.body, Some("caption")));
        }
        if !row.actions.is_empty() {
            card.append(&actions(page, en, row.actions));
        }
        page.append(&card);
    }
    page.append(&actions(page, en, NAVIGATION));
}

fn actions(page: &Overview, en: bool, intents: &[Intent]) -> gtk::FlowBox {
    let flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(false)
        .column_spacing(6)
        .row_spacing(4)
        .min_children_per_line(1)
        .max_children_per_line(6)
        .build();
    for intent in intents.iter().copied() {
        let button = gtk::Button::new();
        let text = intent.caption(en);
        if intent == Intent::Search {
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            content.append(&gtk::Image::from_icon_name("system-search-symbolic"));
            content.append(&label(text, None));
            button.set_child(Some(&content));
        } else {
            button.set_child(Some(&label(text, None)));
        }
        accessible(&button, text);
        let owner = page.downgrade();
        button.connect_clicked(move |_| {
            if let Some(page) = owner.upgrade() {
                page.emit_by_name::<()>(intent.signal(), &[]);
            }
        });
        flow.insert(&button, -1);
    }
    flow
}

#[cfg(test)]
mod tests {
    use super::*;

    // GtkWidget needs a GDK display. Exercise the *real* GObject constructor
    // headlessly with the production ParamSpecString defaults and then call the
    // Overview derive-generated setters themselves on the observed GValues.
    // Keeping the actual setter outside the C callback makes RED a Rust test
    // failure instead of a panic across the GObject ABI.
    use glib::subclass::object::DerivedObjectProperties;
    mod probe_imp {
        use super::*;
        #[derive(Default)]
        pub struct Probe {
            pub values: RefCell<std::collections::BTreeMap<String, glib::Value>>,
        }
        #[glib::object_subclass]
        impl ObjectSubclass for Probe {
            const NAME: &'static str = "MosaicUpdaterOverviewConstructorProbe";
            type Type = super::Probe;
            type ParentType = glib::Object;
        }
        impl ObjectImpl for Probe {
            fn properties() -> &'static [glib::ParamSpec] {
                static SPECS: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
                SPECS.get_or_init(|| {
                    imp::Overview::derived_properties()
                        .iter()
                        .filter(|s| s.downcast_ref::<glib::ParamSpecString>().is_some())
                        .map(|s| {
                            let default = s.default_value().get::<Option<String>>().unwrap();
                            glib::ParamSpecString::builder(s.name())
                                .default_value(default.as_deref())
                                .construct_only()
                                .build()
                        })
                        .collect()
                })
            }
            fn set_property(&self, _: usize, v: &glib::Value, s: &glib::ParamSpec) {
                self.values
                    .borrow_mut()
                    .insert(s.name().to_owned(), v.clone());
            }
            fn property(&self, _: usize, s: &glib::ParamSpec) -> glib::Value {
                self.values.borrow()[s.name()].clone()
            }
        }
    }
    glib::wrapper! {pub struct Probe(ObjectSubclass<probe_imp::Probe>);}
    #[test]
    fn text_construct_defaults_and_explicit_values_reach_real_setters() {
        crate::tests::assert_string_defaults::<imp::Overview>(3);
    }
    #[test]
    fn overview_constructor_omitted_optional_text_reaches_production_setters() {
        let obj: Probe = glib::Object::builder()
            .property("project-folder", "/work dir")
            .build();
        let actual = imp::Overview::default();
        let observed = obj.imp().values.borrow();
        let mut got = std::collections::BTreeMap::new();
        for (i, s) in imp::Overview::derived_properties().iter().enumerate() {
            if s.downcast_ref::<glib::ParamSpecString>().is_none() {
                continue;
            }
            // GObject supplied the actual default for omitted construct-only
            // properties. The product setter must accept the observed value.
            let v = &observed[s.name()];
            actual.derived_set_property(i + 1, v, s);
            got.insert(
                s.name(),
                actual.derived_property(i + 1, s).get::<String>().unwrap(),
            );
        }
        assert_eq!(got["project-folder"], "/work dir");
        assert_eq!(got["active-generation"], "");
        assert_eq!(got["last-error"], "");
        let projected = sections(
            true,
            &got["project-folder"],
            &got["active-generation"],
            &got["last-error"],
            false,
        );
        assert_eq!(projected[1].body, "Not verified");
    }

    #[test]
    fn overview_without_draft_is_read_only_and_shows_unverified_generation() {
        let ru = sections(false, "/папка с пробелами", "", "", false);
        assert_eq!(ru.len(), 3);
        assert_eq!(
            (ru[0].title, ru[0].body.as_str()),
            ("Рабочая копия", "/папка с пробелами")
        );
        assert_eq!(
            (ru[1].title, ru[1].body.as_str()),
            ("Активное поколение", "Не удалось подтвердить")
        );
        assert_eq!(ru[2].title, "Как вносить изменения");
        assert!(ru.iter().all(|section| section.actions.is_empty()));
        let en = sections(true, "/work dir", "", "", false);
        assert_eq!(en.len(), 3);
        assert_eq!(
            (en[0].title, en[0].body.as_str()),
            ("Project folder", "/work dir")
        );
        assert_eq!(
            (en[1].title, en[1].body.as_str()),
            ("Active generation", "Not verified")
        );
        assert_eq!(en[2].title, "Working with changes");
    }

    #[test]
    fn recovery_intents_exist_only_with_an_actual_recoverable_draft() {
        for (en, error, recovered) in [
            (false, "Последняя ошибка", "Найден сохранённый черновик"),
            (true, "Last error", "Recovered draft available"),
        ] {
            let rows = sections(
                en,
                "/project",
                "/generation",
                "<b>error & details</b>",
                true,
            );
            assert_eq!(rows.len(), 5);
            assert_eq!(rows[1].body, "/generation");
            assert_eq!(
                (rows[2].title, rows[2].body.as_str()),
                (error, "<b>error & details</b>")
            );
            assert_eq!(rows[3].title, recovered);
            assert_eq!(rows[3].actions, [Intent::Restore, Intent::Discard]);
            assert!(rows[..3]
                .iter()
                .chain(rows[4..].iter())
                .all(|section| section.actions.is_empty()));
        }
    }

    #[test]
    fn navigation_and_recovery_have_distinct_localized_labels_and_signal_names() {
        let intents: Vec<_> = RECOVERY.iter().chain(NAVIGATION).copied().collect();
        let signals: Vec<_> = intents.iter().map(|intent| intent.signal()).collect();
        assert_eq!(
            signals,
            [
                "restore-draft",
                "discard-draft",
                "find-application",
                "check-updates",
                "open-history"
            ]
        );
        let ru: Vec<_> = intents.iter().map(|intent| intent.caption(false)).collect();
        assert_eq!(
            ru,
            [
                "Восстановить черновик",
                "Удалить черновик",
                "Найти приложение",
                "Проверить обновления",
                "Журнал"
            ]
        );
        let en: Vec<_> = intents.iter().map(|intent| intent.caption(true)).collect();
        assert_eq!(
            en,
            [
                "Restore draft",
                "Discard draft",
                "Find an application",
                "Check updates",
                "History"
            ]
        );
    }
}
