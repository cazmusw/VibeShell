#[path = "window/header.rs"]
mod header;
#[path = "window/toolbar.rs"]
mod toolbar;

use crate::{actions, dashboard, sampling, table::Table};
use gtk::{glib, prelude::*};

pub(super) fn build(app: &gtk::Application) -> gtk::ApplicationWindow {
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Диспетчер задач Mosaic")
        .default_width(1080)
        .default_height(622)
        .build();
    let display = gtk::prelude::WidgetExt::display(&window);
    gtk::Settings::for_display(&display).set_gtk_theme_name(Some("Adwaita-dark"));
    window.add_css_class("tasks");
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &gtk::prelude::WidgetExt::display(&window),
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let search = header::install(&window);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let dashboard = dashboard::Dashboard::new(&content);
    let toolbar::Toolbar {
        count,
        mine,
        speed,
        pause,
        refresh,
    } = toolbar::Toolbar::append_to(&content, &window);

    let table = Table::new(&mine, &search);
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&table.scroll));
    let empty = gtk::Label::new(Some("Загрузка процессов…"));
    empty.set_can_target(false);
    overlay.add_overlay(&empty);
    content.append(&overlay);
    content.append(&actions::footer(&window, &table));
    window.set_child(Some(&content));
    let update_count = {
        let count = count.clone();
        let store = table.store.clone();
        move |model: &gtk::FilterListModel| {
            let visible = model.n_items();
            let total = store.n_items();
            count.set_text(&if visible == total {
                format!("Процессы  ·  {total}")
            } else {
                format!("Процессы  ·  {visible} из {total}")
            });
            empty.set_visible(visible == 0);
            empty.set_text("Процессы не найдены");
        }
    };
    table.filtered.connect_items_changed({
        let update_count = update_count.clone();
        move |m, _, _, _| update_count(m)
    });

    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed({
        let refresh = refresh.clone();
        move |_, key, _, state| {
            if key == gtk::gdk::Key::F5 {
                refresh.emit_clicked();
            } else if state.contains(gtk::gdk::ModifierType::CONTROL_MASK)
                && key == gtk::gdk::Key::f
            {
                search.grab_focus();
                search.select_region(0, -1);
            } else {
                return glib::Propagation::Proceed;
            }
            glib::Propagation::Stop
        }
    });
    window.add_controller(keys);
    sampling::start(
        &window,
        table,
        dashboard,
        count,
        update_count,
        speed,
        pause,
        refresh,
    );
    window
}
