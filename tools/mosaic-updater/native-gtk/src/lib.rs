//! Native GTK navigation chrome. PyGObject uses a registered GType, never raw widget pointers.
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

mod catalog_inventory;
mod changes_history;
mod groups;
mod overview;
mod settings;
mod sources_updates;

struct Route {
    key: &'static str,
    ru: &'static str,
    en: &'static str,
    icon: &'static str,
}
const ROUTES: &[Route] = &[
    Route {
        key: "overview",
        ru: "Обзор",
        en: "Overview",
        icon: "view-grid-symbolic",
    },
    Route {
        key: "catalog",
        ru: "Каталог",
        en: "Catalogue",
        icon: "system-search-symbolic",
    },
    Route {
        key: "mine",
        ru: "Мои приложения",
        en: "My applications",
        icon: "application-x-executable-symbolic",
    },
    Route {
        key: "updates",
        ru: "Обновления",
        en: "Updates",
        icon: "software-update-available-symbolic",
    },
    Route {
        key: "sources",
        ru: "Источники",
        en: "Sources",
        icon: "network-server-symbolic",
    },
    Route {
        key: "groups",
        ru: "Группы и роли",
        en: "Groups and roles",
        icon: "folder-symbolic",
    },
    Route {
        key: "changes",
        ru: "Изменения",
        en: "Changes",
        icon: "document-edit-symbolic",
    },
    Route {
        key: "history",
        ru: "История",
        en: "History",
        icon: "document-open-recent-symbolic",
    },
    Route {
        key: "settings",
        ru: "Настройки",
        en: "Settings",
        icon: "preferences-system-symbolic",
    },
];
fn english() -> bool {
    ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.is_empty())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .starts_with("en")
}
fn named<T: IsA<gtk::Widget>>(widget: T, suffix: &str) -> T {
    widget.set_widget_name(&format!("mosaic-apps-{suffix}"));
    widget
}
fn label(text: &str, class: Option<&str>) -> gtk::Label {
    let l = gtk::Label::builder()
        .label(text)
        .halign(gtk::Align::Fill)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .build();
    if let Some(css) = class {
        l.add_css_class(css)
    }
    l
}
fn accessible<W: IsA<gtk::Accessible>>(widget: &W, name: &str) {
    widget.update_property(&[gtk::accessible::Property::Label(name)]);
}
mod imp {
    use super::*;
    #[derive(Default)]
    pub struct Shell;
    #[glib::object_subclass]
    impl ObjectSubclass for Shell {
        const NAME: &'static str = "MosaicUpdaterNativeShell";
        type Type = super::Shell;
        type ParentType = gtk::Box;
    }
    impl ObjectImpl for Shell {
        fn constructed(&self) {
            self.parent_constructed();
            let shell = self.obj();
            super::populate(&shell);
        }
    }
    impl WidgetImpl for Shell {}
    impl BoxImpl for Shell {}
}
glib::wrapper! {
    pub struct Shell(ObjectSubclass<imp::Shell>)
        @extends gtk::Box,gtk::Widget,
        @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::Orientable;
}
fn populate(shell: &Shell) {
    let en = english();
    shell.set_orientation(gtk::Orientation::Vertical);
    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    toolbar.add_css_class("chrome");
    shell.append(&toolbar);
    let menu = named(
        gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .build(),
        "menu",
    );
    accessible(
        &menu,
        if en {
            "Navigation"
        } else {
            "Навигация"
        },
    );
    let model = gtk::gio::Menu::new();
    // Keep the sole application title in the native window decorations.
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let queue = named(gtk::Button::new(), "queue_link");
    queue.set_child(Some(&label("0", None)));
    accessible(&queue, "0");
    queue.set_action_name(Some("win.changes"));
    toolbar.append(&menu);
    toolbar.append(&spacer);
    toolbar.append(&queue);
    let middle = named(gtk::Box::new(gtk::Orientation::Horizontal, 0), "middle");
    middle.set_hexpand(true);
    middle.set_vexpand(true);
    shell.append(&middle);
    let side = named(gtk::Box::new(gtk::Orientation::Vertical, 3), "sidebar");
    side.add_css_class("rail");
    let sidescroll = named(
        gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_width(220)
            .width_request(220)
            .child(&side)
            .build(),
        "side_scroll",
    );
    middle.append(&sidescroll);
    for r in ROUTES {
        let text = if en { r.en } else { r.ru };
        let action = format!("win.{}", r.key);
        model.append(Some(text), Some(&action));
        let b = named(gtk::Button::new(), &format!("nav-{}", r.key));
        b.set_halign(gtk::Align::Fill);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.append(&gtk::Image::from_icon_name(r.icon));
        let caption = gtk::Label::builder()
            .label(text)
            .xalign(0.0)
            .single_line_mode(true)
            .build();
        row.append(&caption);
        b.set_height_request(42);
        b.set_child(Some(&row));
        accessible(&b, text);
        b.set_action_name(Some(&action));
        side.append(&b);
    }
    menu.set_menu_model(Some(&model));
    let content = named(gtk::Box::new(gtk::Orientation::Vertical, 12), "content");
    content.set_margin_start(16);
    content.set_margin_end(16);
    content.set_margin_top(16);
    content.set_margin_bottom(16);
    let scroll = named(
        gtk::ScrolledWindow::builder()
            .hexpand(true)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .child(&content)
            .build(),
        "scroll",
    );
    middle.append(&scroll);
    let status = named(label("", Some("caption")), "status");
    status.add_css_class("chrome");
    shell.append(&status);
}
/// Called once on the GtkApplication's main thread, after GTK initialization. No
/// foreign pointers or project strings cross this ABI. The module must stay loaded.
#[no_mangle]
pub extern "C" fn mosaic_updater_register_shell_v1() -> i32 {
    std::panic::catch_unwind(|| {
        if gtk::init().is_err() {
            return 0;
        }
        changes_history::Changes::static_type();
        changes_history::History::static_type();
        changes_history::Events::static_type();
        changes_history::RecoveryPreview::static_type();
        groups::Groups::static_type();
        Shell::static_type();
        overview::Overview::static_type();
        settings::NativeSettings::static_type();
        sources_updates::NativeSources::static_type();
        sources_updates::NativeUpdates::static_type();
        catalog_inventory::Catalog::static_type();
        catalog_inventory::CatalogResults::static_type();
        catalog_inventory::Inventory::static_type();
        1
    })
    .unwrap_or(0)
}

// Pure Rust clients use the same GTK types and route set as the packaged UI.
pub use changes_history::Events as HistoryEvents;
pub use groups::Groups;
pub use overview::Overview;
pub use settings::NativeSettings;
pub use sources_updates::{NativeSources, NativeUpdates};
pub fn routes() -> impl Iterator<Item = (&'static str, &'static str)> {
    let en = english();
    ROUTES
        .iter()
        .map(move |r| (r.key, if en { r.en } else { r.ru }))
}

#[cfg(test)]
mod tests {
    use super::*;
    // A Rust String's GObject constructor default must be nonnull. Check
    // the precise production derive-generated specs and setters on plain
    // subclass state without constructing GtkWidgets (no display necessary).
    pub(super) fn assert_string_defaults<
        T: Default + glib::subclass::object::DerivedObjectProperties,
    >(
        expected: usize,
    ) {
        let data = T::default();
        let mut count = 0;
        for (i, p) in T::derived_properties().iter().enumerate() {
            if p.downcast_ref::<glib::ParamSpecString>().is_none() {
                continue;
            }
            assert!(p.flags().contains(glib::ParamFlags::CONSTRUCT_ONLY));
            count += 1;
            data.derived_set_property(i + 1, p.default_value(), p);
            assert_eq!(
                data.derived_property(i + 1, p).get::<String>().unwrap(),
                "",
                "{}",
                p.name()
            );
            let explicit = format!("fixture: {}", p.name());
            data.derived_set_property(i + 1, &explicit.to_value(), p);
            assert_eq!(
                data.derived_property(i + 1, p).get::<String>().unwrap(),
                explicit
            );
        }
        assert_eq!(count, expected);
    }
    #[test]
    fn all_nine_distinct_routes_have_names_and_icons() {
        let keys: std::collections::BTreeSet<_> = ROUTES.iter().map(|r| r.key).collect();
        assert_eq!(keys.len(), 9);
        for r in ROUTES {
            assert!(!r.ru.is_empty() && !r.en.is_empty() && r.icon.ends_with("-symbolic"));
        }
    }
}
