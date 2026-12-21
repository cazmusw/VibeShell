use crate::{actions, dashboard, sampling, table::Table};
use gtk::{gio, glib, prelude::*};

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
    let header = gtk::HeaderBar::new();
    header.add_css_class("tasks-head");
    let mark = gtk::DrawingArea::builder()
        .content_width(20)
        .content_height(20)
        .valign(gtk::Align::Center)
        .build();
    mark.set_draw_func(|_, ctx, _, _| {
        ctx.set_source_rgb(0.44, 0.75, 1.);
        for (x, h) in [(1., 7.), (6., 16.), (11., 10.), (16., 13.)] {
            ctx.rectangle(x, 18. - h, 3., h);
        }
        let _ = ctx.fill();
    });
    header.pack_start(&mark);
    header.pack_start(&gtk::Label::new(Some("Диспетчер задач")));
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Поиск по имени, PID или пользователю")
        .width_chars(36)
        .build();
    search.add_css_class("tasks-search");
    header.set_title_widget(Some(&search));
    window.set_titlebar(Some(&header));
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let dashboard = dashboard::Dashboard::new(&content);
    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    toolbar.add_css_class("actions");
    let count = gtk::Label::builder()
        .label("Процессы")
        .xalign(0.)
        .hexpand(true)
        .build();
    count.add_css_class("heading");
    toolbar.append(&count);
    let mine = gtk::CheckButton::with_label("Только мои");
    toolbar.append(&mine);
    let speed = gtk::DropDown::from_strings(&["1 с", "2 с", "5 с", "10 с"]);
    speed.set_selected(1);
    speed.set_tooltip_text(Some("Интервал обновления"));
    toolbar.append(&speed);
    let pause = gtk::ToggleButton::new();
    pause.set_icon_name("media-playback-pause-symbolic");
    pause.set_tooltip_text(Some("Приостановить обновление"));
    toolbar.append(&pause);
    let refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
    refresh.set_tooltip_text(Some("Обновить (F5)"));
    toolbar.append(&refresh);
    let launch = gtk::Button::with_label("＋ Новая задача");
    launch.connect_clicked({
        let weak = window.downgrade();
        move |_| {
            let weak = weak.clone();
            glib::spawn_future_local(async move {
                let ok = gio::spawn_blocking(|| {
                    let exe = std::env::current_exe()?.with_file_name("shellctl");
                    std::process::Command::new(exe)
                        .arg("launcher")
                        .status()
                        .map(|s| s.success())
                })
                .await;
                if !matches!(ok, Ok(Ok(true)))
                    && let Some(win) = weak.upgrade()
                {
                    gtk::AlertDialog::builder()
                        .message("Не удалось открыть список приложений")
                        .build()
                        .show(Some(&win));
                }
            });
        }
    });
    toolbar.append(&launch);
    content.append(&toolbar);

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
