//! Catalogue and inventory widgets. Only immutable, typed display snapshots
//! and signals cross the GTK boundary, never the project or async controller.
use super::{accessible, english, label, named};
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

type CatalogueRows = Vec<(String, String)>;
type InventoryRows = Vec<(String, String, String)>;

fn decode_rows<T: glib::variant::FromVariant>(value: Option<&glib::Variant>) -> Option<T> {
    value.and_then(glib::Variant::get::<T>)
}

fn tr(en: bool, ru: &'static str, eng: &'static str) -> &'static str {
    if en {
        eng
    } else {
        ru
    }
}

fn row(parent: &impl IsA<gtk::Box>, title: &str, body: &str) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
    card.add_css_class("record");
    card.append(&label(title, Some("section-title")));
    if !body.is_empty() {
        card.append(&label(body, Some("caption")));
    }
    parent.append(&card);
    card
}

fn action<W: IsA<gtk::Widget>>(
    page: &W,
    caption: &str,
    intent: impl Fn(&W) + 'static,
) -> gtk::Button {
    let button = gtk::Button::new();
    button.set_child(Some(&label(caption, None)));
    accessible(&button, caption);
    let owner = page.downgrade();
    button.connect_clicked(move |_| {
        if let Some(page) = owner.upgrade() {
            intent(&page);
        }
    });
    button
}

fn flowbox() -> gtk::FlowBox {
    gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(false)
        .column_spacing(6)
        .row_spacing(4)
        .min_children_per_line(1)
        .max_children_per_line(6)
        .build()
}

fn invalid(parent: &impl IsA<gtk::Box>, en: bool) {
    parent.append(&label(
        tr(
            en,
            "Не удалось отобразить записи: недопустимый текст.",
            "Cannot display records: invalid text.",
        ),
        None,
    ));
}

mod catalog {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::Catalog)]
    pub struct Catalog {
        #[property(get, construct_only, default = "")]
        query: RefCell<String>,
        #[property(get, construct_only)]
        group_captions: RefCell<glib::StrV>,
        #[property(get, construct_only)]
        group_index: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Catalog {
        const NAME: &'static str = "MosaicUpdaterNativeCatalog";
        type Type = super::Catalog;
        type ParentType = gtk::Box;
    }

    #[glib::derived_properties]
    impl ObjectImpl for Catalog {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    glib::subclass::Signal::builder("search-changed")
                        .param_types([String::static_type()])
                        .build(),
                    glib::subclass::Signal::builder("submit-search").build(),
                    glib::subclass::Signal::builder("group-changed")
                        .param_types([u32::static_type()])
                        .build(),
                ]
            })
        }
        fn constructed(&self) {
            self.parent_constructed();
            super::populate_catalog(&self.obj());
        }
    }
    impl WidgetImpl for Catalog {}
    impl BoxImpl for Catalog {}
}

glib::wrapper! {
    pub struct Catalog(ObjectSubclass<catalog::Catalog>)
        @extends gtk::Box,gtk::Widget,
        @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::Orientable;
}

fn populate_catalog(page: &Catalog) {
    let en = english();
    page.set_orientation(gtk::Orientation::Vertical);
    page.set_spacing(12);
    let query = named(
        gtk::Entry::builder()
            .text(page.query())
            .placeholder_text(tr(
                en,
                "Найти приложение или pkgs.атрибут",
                "Search for an application or pkgs.attribute",
            ))
            .build(),
        "catalog-search",
    );
    accessible(
        &query,
        tr(
            en,
            "Поиск по закреплённым источникам",
            "Search pinned sources",
        ),
    );
    let owner = page.downgrade();
    query.connect_changed(move |entry| {
        if let Some(page) = owner.upgrade() {
            page.emit_by_name::<()>("search-changed", &[&entry.text()]);
        }
    });
    let owner = page.downgrade();
    query.connect_activate(move |_| {
        if let Some(page) = owner.upgrade() {
            page.emit_by_name::<()>("submit-search", &[]);
        }
    });
    page.append(&query);
    let captions = page.group_captions();
    let strings: Vec<_> = captions.iter().map(|value| value.as_str()).collect();
    let selector = named(gtk::DropDown::from_strings(&strings), "catalog-group");
    selector.set_selected(page.group_index());
    accessible(&selector, tr(en, "Группа результатов", "Result group"));
    let owner = page.downgrade();
    selector.connect_selected_notify(move |control| {
        if let Some(page) = owner.upgrade() {
            page.emit_by_name::<()>("group-changed", &[&control.selected()]);
        }
    });
    page.append(&selector);
    page.append(&named(
        gtk::Box::new(gtk::Orientation::Vertical, 6),
        "catalog-results",
    ));
}

mod results {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::CatalogResults)]
    pub struct CatalogResults {
        #[property(get, construct_only, builder(glib::VariantTy::new("a(ss)").expect("fixed type")))]
        rows: RefCell<Option<glib::Variant>>,
        #[property(get, construct_only, default = "")]
        tail: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CatalogResults {
        const NAME: &'static str = "MosaicUpdaterNativeCatalogResults";
        type Type = super::CatalogResults;
        type ParentType = gtk::Box;
    }

    #[glib::derived_properties]
    impl ObjectImpl for CatalogResults {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    glib::subclass::Signal::builder("open-details")
                        .param_types([String::static_type()])
                        .build(),
                    glib::subclass::Signal::builder("show-more").build(),
                ]
            })
        }
        fn constructed(&self) {
            self.parent_constructed();
            super::populate_results(&self.obj());
        }
    }
    impl WidgetImpl for CatalogResults {}
    impl BoxImpl for CatalogResults {}
}

glib::wrapper! {
    pub struct CatalogResults(ObjectSubclass<results::CatalogResults>)
        @extends gtk::Box,gtk::Widget,
        @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::Orientable;
}

fn populate_results(page: &CatalogResults) {
    let en = english();
    page.set_orientation(gtk::Orientation::Vertical);
    page.set_spacing(6);
    let Some(rows) = decode_rows::<CatalogueRows>(page.rows().as_ref()) else {
        invalid(page, en);
        return;
    };
    for (key, body) in rows {
        let card = row(page, &key, &body);
        let caption = format!("{} · {key}", tr(en, "Открыть карточку", "Open details"));
        card.append(&action(page, &caption, move |page| {
            page.emit_by_name::<()>("open-details", &[&key]);
        }));
    }
    match page.tail().as_str() {
        "hint" => page.append(&label(
            tr(
                en,
                "Ищите по имени, например vlc. Допустимы вложенные атрибуты.",
                "Search by package name, for example vlc. Nested attributes are supported.",
            ),
            Some("caption"),
        )),
        "searching" => page.append(&label(tr(en, "Идёт поиск…", "Searching…"), None)),
        "more" => page.append(&action(
            page,
            tr(en, "Показать ещё", "Show more"),
            |page| {
                page.emit_by_name::<()>("show-more", &[]);
            },
        )),
        "no-results" => page.append(&label(tr(en, "Ничего не найдено.", "No results."), None)),
        _ => {}
    }
}

mod inventory {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::Inventory)]
    pub struct Inventory {
        #[property(get, construct_only, builder(glib::VariantTy::new("a(sss)").expect("fixed type")))]
        rows: RefCell<Option<glib::Variant>>,
        #[property(get, construct_only, default = "")]
        count_caption: RefCell<String>,
        #[property(get, construct_only)]
        advanced: Cell<bool>,
        #[property(get, construct_only)]
        paging: Cell<bool>,
        #[property(get, construct_only)]
        previous: Cell<bool>,
        #[property(get, construct_only)]
        following: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Inventory {
        const NAME: &'static str = "MosaicUpdaterNativeInventory";
        type Type = super::Inventory;
        type ParentType = gtk::Box;
    }

    #[glib::derived_properties]
    impl ObjectImpl for Inventory {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    glib::subclass::Signal::builder("compare-generation").build(),
                    glib::subclass::Signal::builder("open-record")
                        .param_types([String::static_type(), String::static_type()])
                        .build(),
                    glib::subclass::Signal::builder("move-page")
                        .param_types([i32::static_type()])
                        .build(),
                ]
            })
        }
        fn constructed(&self) {
            self.parent_constructed();
            super::populate_inventory(&self.obj());
        }
    }
    impl WidgetImpl for Inventory {}
    impl BoxImpl for Inventory {}
}

glib::wrapper! {
    pub struct Inventory(ObjectSubclass<inventory::Inventory>)
        @extends gtk::Box,gtk::Widget,
        @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::Orientable;
}

fn populate_inventory(page: &Inventory) {
    let en = english();
    page.set_orientation(gtk::Orientation::Vertical);
    page.set_spacing(12);
    let Some(rows) = decode_rows::<InventoryRows>(page.rows().as_ref()) else {
        invalid(page, en);
        return;
    };
    page.append(&action(
        page,
        tr(
            en,
            "Сверить с активным поколением",
            "Compare with active generation",
        ),
        |page| {
            page.emit_by_name::<()>("compare-generation", &[]);
        },
    ));
    let count = page.count_caption();
    if count.is_empty() {
        page.append(&label(
            tr(
                en,
                "Нет записей. Найдите приложение в каталоге.",
                "No entries. Find an application in the catalogue.",
            ),
            None,
        ));
    }
    if page.advanced() {
        page.append(&named(
            gtk::Box::new(gtk::Orientation::Vertical, 0),
            "inventory-advanced",
        ));
    }
    if !count.is_empty() {
        page.append(&label(&count, Some("caption")));
    }
    for (section, key, body) in rows {
        let card = row(page, &key, &body);
        let caption = format!("{} · {key}", tr(en, "Открыть", "Details"));
        card.append(&action(page, &caption, move |page| {
            page.emit_by_name::<()>("open-record", &[&section, &key]);
        }));
    }
    if page.paging() {
        let flow = flowbox();
        let previous = action(
            page,
            tr(en, "Назад · страница", "Previous page"),
            |page| {
                page.emit_by_name::<()>("move-page", &[&-1_i32]);
            },
        );
        let following = action(
            page,
            tr(en, "Дальше · страница", "Next page"),
            |page| {
                page.emit_by_name::<()>("move-page", &[&1_i32]);
            },
        );
        previous.set_sensitive(page.previous());
        following.set_sensitive(page.following());
        flow.insert(&previous, -1);
        flow.insert(&following, -1);
        page.append(&flow);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glib::variant::ToVariant;

    #[test]
    fn catalog_and_inventory_text_defaults_and_explicit_values_reach_real_setters() {
        crate::tests::assert_string_defaults::<catalog::Catalog>(1);
        crate::tests::assert_string_defaults::<results::CatalogResults>(1);
        crate::tests::assert_string_defaults::<inventory::Inventory>(1);
    }
    #[test]
    fn catalog_tuple_rows_keep_unicode_and_separators_in_order() {
        let rows = vec![
            ("пакет,α".to_owned(), "stable: 1\nQueued · a,b".to_owned()),
            ("x".to_owned(), "".to_owned()),
        ];
        let variant = rows.to_variant();
        assert_eq!(
            decode_rows::<Vec<(String, String)>>(Some(&variant)),
            Some(rows)
        );
        assert_eq!(
            decode_rows::<Vec<(String, String, String)>>(Some(&variant)),
            None
        );
    }

    #[test]
    fn inventory_preserves_exact_section_key_pairs_and_empty_rows() {
        let rows = vec![
            ("external".to_owned(), "same".to_owned(), "外部".to_owned()),
            (
                "packages".to_owned(),
                "same".to_owned(),
                "Needs verification".to_owned(),
            ),
        ];
        let variant = rows.to_variant();
        assert_eq!(
            decode_rows::<Vec<(String, String, String)>>(Some(&variant)),
            Some(rows)
        );
        assert_eq!(
            decode_rows::<Vec<(String, String, String)>>(Some(
                &Vec::<(String, String, String)>::new().to_variant()
            )),
            Some(vec![])
        );
        assert_eq!(decode_rows::<Vec<(String, String, String)>>(None), None);
    }
}
