#[path = "window/header.rs"]
mod header;
#[path = "window/toolbar.rs"]
mod toolbar;
use crate::{
    actions,
    locale::t,
    sampling,
    table::Table,
    workbench::{
        self, Workspace,
        navigation::{Nav, Page},
        preferences::Prefs,
    },
};
use gtk::{glib, prelude::*};
pub(super) fn build(app: &gtk::Application) -> gtk::ApplicationWindow {
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title(t("Диспетчер задач Mosaic", "Mosaic Task Manager"))
        .default_width(1100)
        .default_height(720)
        .build();
    window.add_css_class("tasks");
    window.add_css_class("mosaic-surface");
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &gtk::prelude::WidgetExt::display(&window),
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
    );
    let search = header::install(&window);
    let layout = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let nav = Nav::new();
    nav.responsive(&window);
    layout.append(&nav.widget);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_hexpand(true);
    layout.append(&body);
    let process = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let opts = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    opts.add_css_class("task-tools");
    let mine = gtk::CheckButton::with_label(t("Только мои", "My processes"));
    opts.append(&mine);
    let filter = gtk::DropDown::from_strings(&[
        t("Все процессы", "All processes"),
        t("Приложения", "Applications"),
        t("Системные", "System processes"),
        t("Активные", "Running"),
        t("CPU ≥ 10%", "CPU ≥ 10%"),
        t("RAM ≥ 512 МиБ", "RAM ≥ 512 MiB"),
        t("Активность диска", "Active disk I/O"),
        t("Активность GPU", "GPU activity"),
    ]);
    filter.update_property(&[gtk::accessible::Property::Label(t(
        "Фильтр процессов",
        "Process filter",
    ))]);
    opts.append(&filter);
    let table = Table::new(&mine, &search, &filter);
    opts.append(&table.columns_menu());
    let extra = gtk::CheckButton::with_label(t("Аргументы и пути", "Arguments and paths"));
    extra.set_tooltip_text(Some(t("Индексировать аргументы, службу и путь своих процессов для поиска в памяти. Не сохраняется.","Index own processes’ arguments, unit and executable path in memory. Never saved.")));
    let tab = table.clone();
    extra.connect_toggled(move |b| tab.index_search(b.is_active(), b));
    opts.append(&extra);
    process.append(&opts);
    process.append(&table.scroll);
    process.append(&actions::footer(&window, &table));
    let prefs = Prefs::read();
    let global = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let toolbar::Toolbar {
        count,
        speed,
        pause,
        refresh,
    } = toolbar::Toolbar::append_to(&global, &window);
    speed.set_selected(prefs.interval);
    nav.compact.set_active(prefs.compact);
    let work = Workspace::new(&window, &process, prefs, &speed, &nav.compact, &refresh);
    work.title.set_margin_start(16);
    work.title.set_margin_top(12);
    work.title.set_margin_bottom(8);
    body.append(&work.title);
    body.append(&global);
    body.append(&work.stack);
    let action = gtk::gio::SimpleAction::new_stateful(
        "page",
        Some(glib::VariantTy::STRING),
        &"processes".to_variant(),
    );
    for (p, b) in &nav.buttons {
        let p = *p;
        let selected_action = action.downgrade();
        let workspace = work.clone();
        let table = table.clone();
        let weak = search.downgrade();
        b.connect_toggled(move |b| {
            if b.is_active() {
                if let Some(s) = weak.upgrade() {
                    s.set_text("");
                }
                table.set_grouped(p != Page::Details);
                workspace.navigate(p);
                if matches!(p, Page::Processes | Page::Details) {
                    table.rebuild();
                }
                if let Some(action) = selected_action.upgrade() {
                    action.set_state(&p.meta().0.to_variant());
                }
            }
        });
    }
    nav.buttons[0].1.set_active(true);
    let nav_buttons: Vec<_> = nav
        .buttons
        .iter()
        .map(|(p, b)| (*p, b.downgrade()))
        .collect();
    action.connect_activate(move |_, v| {
        if let Some(key) = v.and_then(|v| v.str())
            && let Some(b) = nav_buttons
                .iter()
                .find(|(p, _)| p.meta().0 == key)
                .and_then(|(_, b)| b.upgrade())
        {
            b.set_active(true);
            b.grab_focus();
        }
    });
    window.add_action(&action);
    let weak = window.downgrade();
    let speed2 = speed.downgrade();
    let compact = nav.compact.downgrade();
    let record = work.record.downgrade();
    let persist = move || {
        if let (Some(s), Some(c), Some(r)) = (speed2.upgrade(), compact.upgrade(), record.upgrade())
        {
            let p = Prefs {
                interval: s.selected(),
                compact: c.is_active(),
                remember: r.is_active(),
            };
            if let Err(err) = p.save()
                && let Some(win) = weak.upgrade()
            {
                workbench::show_text(
                    &win,
                    t("Настройки не сохранены", "Preferences were not saved"),
                    &err.to_string(),
                );
            }
        }
    };
    let save = persist.clone();
    speed.connect_selected_notify(move |_| save());
    let save = persist.clone();
    nav.compact.connect_toggled(move |_| save());
    let wake = refresh.downgrade();
    work.record.connect_toggled(move |_| {
        persist();
        if let Some(w) = wake.upgrade() {
            w.emit_clicked();
        }
    });
    let wake = refresh.downgrade();
    work.days.connect_selected_notify(move |_| {
        if let Some(b) = wake.upgrade() {
            b.emit_clicked();
        }
    });
    let workspace = work.clone();
    search.connect_search_changed(move |s| workspace.search(&s.text()));
    let keys = gtk::EventControllerKey::new();
    let weak = refresh.downgrade();
    let q = search.downgrade();
    let n = nav.compact.downgrade();
    keys.connect_key_pressed(move |_, k, _, state| {
        if k == gtk::gdk::Key::F5 {
            if let Some(r) = weak.upgrade() {
                r.emit_clicked();
            }
        } else if state.contains(gtk::gdk::ModifierType::CONTROL_MASK) && k == gtk::gdk::Key::f {
            if let Some(q) = q.upgrade() {
                q.grab_focus();
                q.select_region(0, -1);
            }
        } else if k == gtk::gdk::Key::F9 {
            if let Some(n) = n.upgrade() {
                n.set_active(!n.is_active());
            }
        } else {
            return glib::Propagation::Proceed;
        }
        glib::Propagation::Stop
    });
    window.add_controller(keys);
    window.set_child(Some(&layout));
    sampling::start(&window, table, work, count, speed, pause, refresh);
    window
}
