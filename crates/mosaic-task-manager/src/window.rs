#[path = "window/header.rs"]
mod header;
#[path = "window/persistence.rs"]
mod persistence;
#[path = "window/related.rs"]
mod related;
#[path = "window/toolbar.rs"]
mod toolbar;
use crate::{
    actions,
    locale::t,
    sampling,
    table::Table,
    workbench::{
        Workspace,
        navigation::{Nav, Page},
        preferences::Prefs,
    },
};
use gtk::{glib, prelude::*};
pub(super) fn preload() {
    persistence::preload();
    crate::table::preload();
}
pub(super) fn install_style() {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("style.css"));
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
    );
}
pub(super) fn build(app: &gtk::Application) -> gtk::ApplicationWindow {
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title(t("Диспетчер задач Mosaic", "Mosaic Task Manager"))
        .default_width(1100)
        .default_height(720)
        .build();
    persistence::attach(&window);
    window.add_css_class("mosaic-workbench");
    window.add_css_class("tasks");
    window.add_css_class("mosaic-surface");

    let search = header::install(&window);
    let layout = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let prefs = persistence::prefs();
    let nav = Nav::new(prefs.full_navigation);
    nav.responsive(&window);
    layout.append(&nav.widget);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.set_hexpand(true);
    layout.append(&body);
    let process = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let opts = gtk::Box::new(gtk::Orientation::Vertical, 6);
    opts.add_css_class("task-tools");
    opts.add_css_class("task-filters");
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
        t("Активность TCP", "Active TCP traffic"),
        t("Фоновые процессы", "Background processes"),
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
    extra.connect_toggled(move |b| tab.index_search(b.is_active()));
    let index_toggle = extra.clone();
    opts.append(&extra);
    let reset = gtk::Button::new();
    reset.add_css_class("flat");
    reset.set_halign(gtk::Align::Start);
    let update_filters = {
        let mine = mine.downgrade();
        let filter = filter.downgrade();
        let extra = extra.downgrade();
        let reset = reset.downgrade();
        move || {
            let (Some(m), Some(f), Some(e), Some(r)) = (
                mine.upgrade(),
                filter.upgrade(),
                extra.upgrade(),
                reset.upgrade(),
            ) else {
                return;
            };
            let mut active = Vec::new();
            if m.is_active() {
                active.push(t("Только мои", "My processes").to_owned());
            }
            if f.selected() != 0
                && let Some(s) = f.selected_item().and_downcast::<gtk::StringObject>()
            {
                active.push(s.string().to_string());
            }
            if e.is_active() {
                active.push(t("Аргументы и пути", "Arguments and paths").to_owned());
            }
            r.set_visible(!active.is_empty());
            r.set_label(&format!(
                "{}: {} ×",
                t("Сбросить фильтры", "Clear filters"),
                active.join(" · ")
            ));
        }
    };
    let update = update_filters.clone();
    mine.connect_toggled(move |_| update());
    let update = update_filters.clone();
    filter.connect_selected_notify(move |_| update());
    let update = update_filters.clone();
    extra.connect_toggled(move |_| update());
    update_filters();
    let m = mine.clone();
    let f = filter.clone();
    let e = extra.clone();
    reset.connect_clicked(move |_| {
        m.set_active(false);
        f.set_selected(0);
        e.set_active(false);
    });
    process.append(&reset);
    process.append(&table.summary);
    process.append(&table.scroll);
    let global = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let toolbar::Toolbar {
        count,
        speed,
        pause,
        refresh,
        more,
        end,
    } = toolbar::Toolbar::append_to(&global, &window, &table);
    let group = gtk::Box::new(gtk::Orientation::Vertical, 4);
    group.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    group.append(&opts);
    let copy = gtk::Button::with_label(t("Копировать выделение (TSV)", "Copy selection (TSV)"));
    copy.set_sensitive(false);
    let weak = copy.downgrade();
    table.selection.connect_selection_changed(move |s, _, _| {
        if let Some(b) = weak.upgrade() {
            b.set_sensitive(!s.selection().is_empty());
        }
    });
    let tab = table.downgrade();
    copy.connect_clicked(move |_| {
        if let Some(t) = tab.upgrade() {
            t.copy_selection();
        }
    });
    group.append(&copy);
    let keys = gtk::EventControllerKey::new();
    let tab = table.downgrade();
    keys.connect_key_pressed(move |_, k, _, state| {
        if state == gtk::gdk::ModifierType::CONTROL_MASK
            && k == gtk::gdk::Key::c
            && let Some(t) = tab.upgrade()
        {
            t.copy_selection();
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    table.view.add_controller(keys);
    group.append(&actions::footer(&window, &table));
    more.append(&group);
    let feed = sampling::Feed::new(&refresh);
    let controls = feed.controls.clone();
    let wake = controls.clone();
    index_toggle.connect_toggled(move |b| wake.accounting_changed(sampling::INDEX, b.is_active()));
    let paused = gtk::gio::SimpleAction::new_stateful("paused", None, &false.to_variant());
    let p = pause.downgrade();
    paused.connect_activate(move |_, _| {
        if let Some(b) = p.upgrade() {
            b.set_active(!b.is_active());
        }
    });
    let a = paused.downgrade();
    pause.connect_toggled(move |b| {
        if let Some(a) = a.upgrade() {
            a.set_state(&b.is_active().to_variant());
        }
    });
    window.add_action(&paused);
    speed.set_selected(prefs.interval);
    nav.compact.set_active(prefs.compact);
    let work = Workspace::new(&window, &process, prefs, &speed, &nav, &controls);
    let band = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    band.add_css_class("task-workbench-head");
    band.add_css_class("mosaic-toolbar");
    work.title.set_ellipsize(gtk::pango::EllipsizeMode::End);
    work.title.set_hexpand(true);
    band.append(&work.title);
    band.append(&global);
    let weak = band.downgrade();
    window.connect_realize(move |w| {
        if let Some(surface) = w.surface() {
            let band = weak.clone();
            surface.connect_layout(move |_, width, _| {
                if let Some(band) = band.upgrade() {
                    let wide = width >= 900;
                    band.set_orientation(if wide {
                        gtk::Orientation::Horizontal
                    } else {
                        gtk::Orientation::Vertical
                    });
                    band.set_spacing(if wide { 12 } else { 4 });
                }
            });
        }
    });
    body.append(&band);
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
        let refresh = controls.clone();
        let end = end.downgrade();
        let group = group.downgrade();
        b.connect_toggled(move |b| {
            if b.is_active() {
                if let Some(s) = weak.upgrade() {
                    s.set_text("");
                }
                let processes = matches!(p, Page::Processes | Page::Details);
                if processes {
                    table.set_grouped(p != Page::Details);
                }
                if let Some(b) = end.upgrade() {
                    b.set_visible(processes);
                }
                if let Some(group) = group.upgrade() {
                    group.set_visible(processes);
                }
                workspace.navigate(p);
                if matches!(p, Page::History | Page::Users) {
                    refresh.changed();
                }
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
    related::install(&window, &work, &search, &table, &mine, &filter);
    let speed2 = speed.downgrade();
    let compact = nav.compact.downgrade();
    let record = work.record.downgrade();
    let tcp = work.tcp.downgrade();
    let drm = work.drm.downgrade();
    let repaint = work.repaint.downgrade();
    let full_nav = nav.full.downgrade();
    let writer = persistence::writer(&window);
    let persist = move || {
        if let (Some(s), Some(c), Some(r)) = (speed2.upgrade(), compact.upgrade(), record.upgrade())
        {
            let p = Prefs {
                interval: s.selected(),
                compact: c.is_active(),
                full_navigation: full_nav.upgrade().is_some_and(|b| b.is_active()),
                remember: r.is_active(),
                tcp: tcp.upgrade().is_some_and(|b| b.is_active()),
                drm: drm.upgrade().is_some_and(|b| b.is_active()),
                repaint: repaint.upgrade().map_or(1, |b| b.selected()),
            };
            writer(p);
        }
    };
    let save = persist.clone();
    nav.full.connect_toggled(move |_| save());
    let save = persist.clone();
    speed.connect_selected_notify(move |_| save());
    let save = persist.clone();
    nav.compact.connect_toggled(move |_| save());
    let wake = controls.clone();
    let save = persist.clone();
    work.tcp.connect_toggled(move |b| {
        save();
        wake.accounting_changed(sampling::TCP, b.is_active());
    });
    let wake = controls.clone();
    let save = persist.clone();
    work.drm.connect_toggled(move |b| {
        save();
        wake.accounting_changed(sampling::DRM, b.is_active());
    });
    let save = persist.clone();
    work.repaint.connect_selected_notify(move |_| save());
    let wake = controls.clone();
    work.record.connect_toggled(move |_| {
        persist();
        wake.invalidate();
    });
    let wake = controls.clone();
    work.days.connect_selected_notify(move |_| wake.changed());
    let workspace = work.clone();
    search.connect_search_changed(move |s| workspace.search(&s.text()));
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let weak = refresh.downgrade();
    let q = search.downgrade();
    let n = nav.compact.downgrade();
    let pause_key = pause.downgrade();
    let navigation = window.downgrade();
    let current = work.page.clone();
    keys.connect_key_pressed(move |_, k, _, state| {
        if k == gtk::gdk::Key::F8 {
            if let Some(b) = pause_key.upgrade() {
                b.set_active(!b.is_active());
            }
        } else if state.contains(gtk::gdk::ModifierType::CONTROL_MASK)
            && matches!(k, gtk::gdk::Key::Page_Up | gtk::gdk::Key::Page_Down)
        {
            if let (Some(w), Some(at)) = (
                navigation.upgrade(),
                Page::ALL.iter().position(|p| *p == current.get()),
            ) {
                let count = Page::ALL.len();
                let delta = if k == gtk::gdk::Key::Page_Up {
                    count - 1
                } else {
                    1
                };
                let key = Page::ALL[(at + delta) % count].meta().0;
                gtk::gio::prelude::ActionGroupExt::activate_action(
                    &w,
                    "page",
                    Some(&key.to_variant()),
                );
            }
        } else if k == gtk::gdk::Key::Escape
            && let Some(q) = q.upgrade()
            && q.root()
                .and_then(|r| r.focus())
                .is_some_and(|f| f == q.clone().upcast::<gtk::Widget>() || f.is_ancestor(&q))
            && !q.text().is_empty()
        {
            q.set_text("");
        } else if k == gtk::gdk::Key::F5 {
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
    sampling::start(&window, table, work, count, speed, pause, feed);
    window
}
