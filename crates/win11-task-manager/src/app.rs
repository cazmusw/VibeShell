//! Application shell: Win11 title bar, navigation rail, command bar and sampling loop.

use crate::actions;
use crate::i18n::{self, tr};
use crate::metrics::Worker;
use crate::model::{Page, Settings, UpdateSpeed};
use crate::pages::{
    AppState, Shared, app_history, details, performance, processes, services, settings, startup,
    users,
};
use crate::theme::Palette;
use crate::widgets::dialogs::{MenuEntry, error_dialog, run_task_dialog, show_menu};
use crate::widgets::glyph::glyph;
use gtk::glib;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NavTarget {
    Page(Page),
    Settings,
}

struct NavEntry {
    target: NavTarget,
    wrapper: gtk::Box,
    indicator: gtk::Box,
    button: gtk::Button,
    icon: gtk::DrawingArea,
    label: gtk::Label,
}

struct App {
    window: gtk::ApplicationWindow,
    state: Shared,
    monitor: RefCell<Option<Worker>>,
    palette: RefCell<Palette>,
    css: RefCell<Option<gtk::CssProvider>>,
    stack: gtk::Stack,
    header_bar: gtk::Box,
    heading: gtk::Label,
    title_label: gtk::Label,
    nav_pane: gtk::Box,
    nav_list: gtk::Box,
    nav_entries: RefCell<Vec<NavEntry>>,
    nav_expanded: Cell<bool>,
    cmd_bars: RefCell<Vec<(Page, gtk::Box)>>,
    search: gtk::SearchEntry,

    // Processes commands
    run_btn: gtk::Button,
    run_more_btn: gtk::Button,
    end_btn: gtk::Button,
    eff_btn: gtk::ToggleButton,
    view_btn: gtk::Button,
    // Performance commands
    perf_more_btn: gtk::Button,
    // App history commands
    hist_delete_btn: gtk::Button,
    hist_more_btn: gtk::Button,
    // Startup commands
    startup_toggle_btn: gtk::Button,
    startup_props_btn: gtk::Button,
    startup_loc_btn: gtk::Button,
    startup_more_btn: gtk::Button,
    // Users commands
    users_run_btn: gtk::Button,
    users_run_more_btn: gtk::Button,
    users_disc_btn: gtk::Button,
    users_manage_btn: gtk::Button,
    users_more_btn: gtk::Button,
    // Details commands
    details_end_btn: gtk::Button,
    details_props_btn: gtk::Button,
    details_more_btn: gtk::Button,
    // Services commands
    services_start_btn: gtk::Button,
    services_stop_btn: gtk::Button,
    services_restart_btn: gtk::Button,
    services_open_btn: gtk::Button,
    services_more_btn: gtk::Button,

    processes: processes::ProcessesPage,
    performance: performance::PerformancePage,
    app_history: app_history::AppHistoryPage,
    startup: startup::StartupPage,
    users: users::UsersPage,
    details: details::DetailsPage,
    services: services::ServicesPage,
    settings_page: settings::SettingsPage,

    last_sample: Cell<Instant>,
    paused: Cell<bool>,
    prev_speed: Cell<UpdateSpeed>,
    eff_suppress: Cell<bool>,
}

pub fn run() -> gtk::glib::ExitCode {
    let application = gtk::Application::builder()
        .application_id("org.win11.TaskManager")
        .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    application.connect_activate(|app| {
        let a = build(app);
        APP.with(|slot| *slot.borrow_mut() = Some(a.clone()));
        let weak = Rc::downgrade(&a);
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let Some(app) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            app.collect();
            let speed = app.state.borrow().settings.speed;
            if speed != UpdateSpeed::Paused
                && app.last_sample.get().elapsed().as_millis() >= speed.millis() as u128
            {
                if app.monitor.borrow().as_ref().is_some_and(|m| m.is_busy()) {
                    return glib::ControlFlow::Continue;
                }
                app.tick();
                if app.active_page() == Some(Page::Services) {
                    app.services.refresh();
                }
            }
            glib::ControlFlow::Continue
        });
    });
    let code = application.run();
    APP.with(|slot| {
        if let Some(app) = slot.take()
            && let Some(worker) = app.monitor.take()
        {
            worker.finish();
        }
    });
    code
}

fn install_css(settings: &Settings) -> gtk::CssProvider {
    let palette = Palette::from(settings);
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&palette.css(settings.transparency));
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 5,
        );
    }
    provider
}

// ---------------------------------------------------------------------------
// Small widget builders
// ---------------------------------------------------------------------------

fn cmd_bar() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    b.set_valign(gtk::Align::Center);
    b
}

fn cmd_sep() -> gtk::Box {
    let s = gtk::Box::new(gtk::Orientation::Vertical, 0);
    s.add_css_class("cmd-sep");
    s.set_valign(gtk::Align::Center);
    s.set_size_request(1, 20);
    s
}

fn cmd_btn(icon: &'static str, label: &str) -> (gtk::Button, gtk::Label) {
    let btn = gtk::Button::new();
    btn.add_css_class("cmd-flat");
    let inner = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    inner.set_halign(gtk::Align::Center);
    inner.set_valign(gtk::Align::Center);
    inner.append(&glyph(icon, 16));
    let l = gtk::Label::new(Some(label));
    l.add_css_class("cmd-label");
    inner.append(&l);
    btn.set_child(Some(&inner));
    btn.set_tooltip_text(Some(label));
    (btn, l)
}

fn cmd_icon(icon: &'static str, tip: &str) -> gtk::Button {
    let btn = gtk::Button::new();
    btn.add_css_class("cmd-flat");
    if !tip.is_empty() {
        btn.set_tooltip_text(Some(tip));
    }
    btn.set_child(Some(&glyph(icon, 16)));
    btn
}

fn cmd_toggle(icon: &'static str, label: &str) -> (gtk::ToggleButton, gtk::Label) {
    let btn = gtk::ToggleButton::new();
    btn.add_css_class("cmd-flat");
    let inner = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    inner.set_halign(gtk::Align::Center);
    inner.set_valign(gtk::Align::Center);
    inner.append(&glyph(icon, 16));
    let l = gtk::Label::new(Some(label));
    l.add_css_class("cmd-label");
    inner.append(&l);
    btn.set_child(Some(&inner));
    btn.set_tooltip_text(Some(label));
    (btn, l)
}

fn run_split_widget(label: &str, tip: &str) -> (gtk::Box, gtk::Button, gtk::Button) {
    let (btn, _) = cmd_btn("run", label);
    let more = gtk::Button::new();
    more.add_css_class("cmd-flat");
    more.set_tooltip_text(Some(tip));
    more.set_child(Some(&glyph("chevron_down", 12)));
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    b.add_css_class("cmd-split");
    b.set_valign(gtk::Align::Center);
    b.append(&btn);
    b.append(&more);
    (b, btn, more)
}

fn set_btn_text(btn: &impl IsA<gtk::Widget>, text: &str) {
    fn walk(w: &gtk::Widget, text: &str) -> bool {
        if let Some(l) = w.downcast_ref::<gtk::Label>()
            && l.has_css_class("cmd-label")
        {
            l.set_label(text);
            return true;
        }
        let mut c = w.first_child();
        while let Some(ch) = c {
            if walk(&ch, text) {
                return true;
            }
            c = ch.next_sibling();
        }
        false
    }
    if let Some(child) = btn.first_child() {
        walk(&child, text);
    }
}

fn app_tile_icon() -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .content_width(16)
        .content_height(16)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .build();
    area.set_draw_func(|_, c, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        let r = 3.0f64;
        c.new_sub_path();
        c.arc(w - r, r, r, -std::f64::consts::FRAC_PI_2, 0.0);
        c.arc(w - r, h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
        c.arc(
            r,
            h - r,
            r,
            std::f64::consts::FRAC_PI_2,
            std::f64::consts::PI,
        );
        c.arc(r, r, r, std::f64::consts::PI, 1.5 * std::f64::consts::PI);
        c.close_path();
        c.set_source_rgb(0.20, 0.60, 0.90);
        let _ = c.fill();
        c.set_source_rgb(1.0, 1.0, 1.0);
        c.set_line_width(1.5);
        c.set_line_cap(gtk::cairo::LineCap::Round);
        c.set_line_join(gtk::cairo::LineJoin::Round);
        c.move_to(2.5, 9.5);
        c.line_to(5.2, 9.5);
        c.line_to(6.8, 5.0);
        c.line_to(8.7, 11.5);
        c.line_to(10.2, 8.0);
        c.line_to(13.5, 8.0);
        let _ = c.stroke();
    });
    area
}

// ---------------------------------------------------------------------------
// Shell construction
// ---------------------------------------------------------------------------

fn build(application: &gtk::Application) -> Rc<App> {
    let state = Shared::new(RefCell::new(AppState::new()));
    i18n::set_pref(state.borrow().settings.language);
    let palette = Palette::from(&state.borrow().settings);
    let css = install_css(&state.borrow().settings);

    let window = gtk::ApplicationWindow::builder()
        .application(application)
        .title(tr("app_name"))
        .default_width(1180)
        .default_height(690)
        .build();
    window.add_css_class("win11");

    // ---- Windows 11 title bar -------------------------------------------
    let titlebar = gtk::HeaderBar::new();
    titlebar.add_css_class("main-titlebar");
    titlebar.set_show_title_buttons(true);
    titlebar.set_title_widget(Some(&gtk::Box::new(gtk::Orientation::Horizontal, 0)));
    titlebar.set_decoration_layout(Some(":minimize,maximize,close"));
    let hamburger = gtk::Button::new();
    hamburger.add_css_class("title-hamburger");
    hamburger.set_child(Some(&glyph("menu", 16)));
    hamburger.set_tooltip_text(Some(tr("settings")));
    titlebar.pack_start(&hamburger);
    let title_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    title_box.set_margin_start(24);
    title_box.append(&app_tile_icon());
    let title_label = gtk::Label::new(Some(tr("app_name")));
    title_label.add_css_class("app-title");
    title_box.append(&title_label);
    titlebar.pack_start(&title_box);
    window.set_titlebar(Some(&titlebar));

    // ---- Navigation rail ------------------------------------------------
    let nav_pane = gtk::Box::new(gtk::Orientation::Vertical, 0);
    nav_pane.add_css_class("nav-pane");
    nav_pane.add_css_class("nav-compact");
    nav_pane.set_width_request(48);
    nav_pane.set_hexpand(false);
    let nav_list = gtk::Box::new(gtk::Orientation::Vertical, 0);
    nav_list.set_margin_top(4);
    nav_pane.append(&nav_list);
    let nav_spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    nav_spacer.set_vexpand(true);
    nav_pane.append(&nav_spacer);

    // ---- Pages ----------------------------------------------------------
    let stack = gtk::Stack::new();
    stack.set_vexpand(true);
    stack.set_hexpand(true);
    stack.set_hhomogeneous(false);
    stack.set_vhomogeneous(false);
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);

    let win = window.upcast_ref::<gtk::Window>();
    let processes = processes::ProcessesPage::new(state.clone(), win);
    let performance = performance::PerformancePage::new(state.clone(), palette.clone());
    let app_history = app_history::AppHistoryPage::new(state.clone());
    let startup = startup::StartupPage::new(state.clone(), win);
    let users = users::UsersPage::new(state.clone(), win);
    let details = details::DetailsPage::new(state.clone(), win);
    let services = services::ServicesPage::new(state.clone(), win);
    let settings_page =
        settings::SettingsPage::new(state.clone(), |new| apply_settings_from_ui(new));

    stack.add_named(&processes.widget, Some(Page::Processes.key()));
    stack.add_named(&performance.widget, Some(Page::Performance.key()));
    stack.add_named(&app_history.widget, Some(Page::AppHistory.key()));
    stack.add_named(&startup.widget, Some(Page::Startup.key()));
    stack.add_named(&users.widget, Some(Page::Users.key()));
    stack.add_named(&details.widget, Some(Page::Details.key()));
    stack.add_named(&services.widget, Some(Page::Services.key()));
    stack.add_named(&settings_page.widget, Some("settings"));

    // ---- Page header bar with per-page command bars ---------------------
    let heading = gtk::Label::new(Some(tr("processes")));
    heading.add_css_class("page-title");
    heading.set_xalign(0.0);
    let header_spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    header_spacer.set_hexpand(true);
    let cmd_area = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    cmd_area.set_valign(gtk::Align::Center);
    let search = gtk::SearchEntry::new();
    search.add_css_class("search-entry");
    search.set_placeholder_text(Some(tr("search")));
    search.set_width_request(200);
    search.set_valign(gtk::Align::Center);
    search.set_margin_start(10);
    search.set_margin_end(4);
    let header_bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    header_bar.add_css_class("page-header-bar");
    header_bar.append(&heading);
    header_bar.append(&header_spacer);
    header_bar.append(&cmd_area);
    header_bar.append(&search);

    // Processes commands
    let mut cmd_bars: Vec<(Page, gtk::Box)> = Vec::new();
    let p_bar = cmd_bar();
    let (run_split, run_btn, run_more_btn) = run_split_widget(tr("run_new_task"), tr("as_admin"));
    p_bar.append(&run_split);
    p_bar.append(&cmd_sep());
    let (end_btn, _) = cmd_btn("stop", tr("end_task"));
    p_bar.append(&end_btn);
    let (eff_btn, _) = cmd_toggle("leaf", tr("efficiency_mode"));
    p_bar.append(&eff_btn);
    let view_btn = gtk::Button::new();
    view_btn.add_css_class("cmd-flat");
    let vb = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    vb.set_halign(gtk::Align::Center);
    vb.set_valign(gtk::Align::Center);
    let vl = gtk::Label::new(Some(tr("view")));
    vl.add_css_class("cmd-label");
    vb.append(&vl);
    vb.append(&glyph("chevron_down", 12));
    view_btn.set_child(Some(&vb));
    p_bar.append(&view_btn);
    cmd_bars.push((Page::Processes, p_bar));

    // Performance commands
    let perf_bar = cmd_bar();
    let perf_more_btn = cmd_icon("more", tr("more"));
    perf_bar.append(&perf_more_btn);
    cmd_bars.push((Page::Performance, perf_bar));

    // App history commands
    let hist_bar = cmd_bar();
    let (hist_delete_btn, _) = cmd_btn("delete", tr("delete_usage_history"));
    hist_bar.append(&hist_delete_btn);
    hist_bar.append(&cmd_sep());
    let hist_more_btn = cmd_icon("more", tr("more"));
    hist_bar.append(&hist_more_btn);
    cmd_bars.push((Page::AppHistory, hist_bar));

    // Startup commands
    let startup_bar = cmd_bar();
    let (startup_toggle_btn, _) = cmd_btn("stop", tr("enable"));
    startup_bar.append(&startup_toggle_btn);
    let (startup_props_btn, _) = cmd_btn("properties", tr("properties"));
    startup_bar.append(&startup_props_btn);
    let (startup_loc_btn, _) = cmd_btn("location", tr("open_file_location"));
    startup_bar.append(&startup_loc_btn);
    startup_bar.append(&cmd_sep());
    let startup_more_btn = cmd_icon("more", tr("more"));
    startup_bar.append(&startup_more_btn);
    cmd_bars.push((Page::Startup, startup_bar));

    // Users commands
    let users_bar = cmd_bar();
    let (users_run_split, users_run_btn, users_run_more_btn) =
        run_split_widget(tr("run_new_task"), tr("as_admin"));
    users_bar.append(&users_run_split);
    users_bar.append(&cmd_sep());
    let (users_disc_btn, _) = cmd_btn("disconnect", tr("disconnect"));
    users_bar.append(&users_disc_btn);
    let (users_manage_btn, _) = cmd_btn("manage_users", tr("manage_accounts"));
    users_bar.append(&users_manage_btn);
    users_bar.append(&cmd_sep());
    let users_more_btn = cmd_icon("more", tr("more"));
    users_bar.append(&users_more_btn);
    cmd_bars.push((Page::Users, users_bar));

    // Details commands
    let details_bar = cmd_bar();
    let (details_end_btn, _) = cmd_btn("stop", tr("end_task"));
    details_bar.append(&details_end_btn);
    let (details_props_btn, _) = cmd_btn("properties", tr("properties"));
    details_bar.append(&details_props_btn);
    details_bar.append(&cmd_sep());
    let details_more_btn = cmd_icon("more", tr("more"));
    details_bar.append(&details_more_btn);
    cmd_bars.push((Page::Details, details_bar));

    // Services commands
    let services_bar = cmd_bar();
    let (services_start_btn, _) = cmd_btn("start", tr("start"));
    services_bar.append(&services_start_btn);
    let (services_stop_btn, _) = cmd_btn("square_stop", tr("stop"));
    services_bar.append(&services_stop_btn);
    let (services_restart_btn, _) = cmd_btn("restart", tr("restart"));
    services_bar.append(&services_restart_btn);
    services_bar.append(&cmd_sep());
    let (services_open_btn, _) = cmd_btn("open_services", tr("open_services"));
    services_bar.append(&services_open_btn);
    services_bar.append(&cmd_sep());
    let services_more_btn = cmd_icon("more", tr("more"));
    services_bar.append(&services_more_btn);
    cmd_bars.push((Page::Services, services_bar));

    for (_, b) in &cmd_bars {
        b.set_visible(false);
        cmd_area.append(b);
    }

    // ---- Content pane ---------------------------------------------------
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.add_css_class("content-pane");
    content.set_hexpand(true);
    content.append(&header_bar);
    content.append(&stack);

    let main = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    main.append(&nav_pane);
    main.append(&content);
    window.set_child(Some(&main));

    let app = Rc::new(App {
        window: window.clone(),
        monitor: RefCell::new(Some(Worker::new())),
        state,
        palette: RefCell::new(palette),
        css: RefCell::new(Some(css)),
        stack,
        header_bar,
        heading,
        title_label,
        nav_pane,
        nav_list,
        nav_entries: RefCell::new(Vec::new()),
        nav_expanded: Cell::new(false),
        cmd_bars: RefCell::new(cmd_bars),
        search,
        run_btn,
        run_more_btn,
        end_btn,
        eff_btn,
        view_btn,
        perf_more_btn,
        hist_delete_btn,
        hist_more_btn,
        startup_toggle_btn,
        startup_props_btn,
        startup_loc_btn,
        startup_more_btn,
        users_run_btn,
        users_run_more_btn,
        users_disc_btn,
        users_manage_btn,
        users_more_btn,
        details_end_btn,
        details_props_btn,
        details_more_btn,
        services_start_btn,
        services_stop_btn,
        services_restart_btn,
        services_open_btn,
        services_more_btn,
        processes,
        performance,
        app_history,
        startup,
        users,
        details,
        services,
        settings_page,
        last_sample: Cell::new(Instant::now() - Duration::from_secs(10)),
        paused: Cell::new(false),
        prev_speed: Cell::new(UpdateSpeed::Normal),
        eff_suppress: Cell::new(false),
    });

    app.build_nav();
    app.wire_events(&hamburger);

    let default_page = app.state.borrow().settings.default_page;
    app.rebuild_nav_layout();
    app.paused
        .set(app.state.borrow().settings.speed == UpdateSpeed::Paused);
    app.navigate(default_page);
    app.tick();
    window.present();
    app
}

impl App {
    // ---- Navigation rail --------------------------------------------------
    fn make_nav_entry(
        target: NavTarget,
        text: String,
        icon: &'static str,
    ) -> (NavEntry, gtk::Button) {
        let wrapper = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        wrapper.set_margin_top(2);
        wrapper.set_margin_bottom(2);
        let indicator = gtk::Box::new(gtk::Orientation::Vertical, 0);
        indicator.add_css_class("nav-indicator");
        indicator.set_size_request(3, 16);
        indicator.set_valign(gtk::Align::Center);
        let button = gtk::Button::new();
        button.add_css_class("nav-item");
        let inner = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        inner.set_valign(gtk::Align::Center);
        let ic = glyph(icon, 18);
        let lab = gtk::Label::new(Some(&text));
        lab.add_css_class("nav-label");
        lab.set_xalign(0.0);
        lab.set_hexpand(true);
        lab.set_ellipsize(gtk::pango::EllipsizeMode::End);
        inner.append(&ic);
        inner.append(&lab);
        button.set_child(Some(&inner));
        wrapper.append(&indicator);
        wrapper.append(&button);
        let entry = NavEntry {
            target,
            wrapper,
            indicator,
            button: button.clone(),
            icon: ic,
            label: lab,
        };
        (entry, button)
    }

    fn build_nav(self: &Rc<App>) {
        let mut entries = Vec::new();
        for p in Page::ALL {
            let (entry, button) =
                Self::make_nav_entry(NavTarget::Page(p), p.label().to_string(), p.icon());
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(a) = weak.upgrade() {
                    a.navigate(p);
                }
            });
            self.nav_list.append(&entry.wrapper);
            entries.push(entry);
        }
        let (entry, button) =
            Self::make_nav_entry(NavTarget::Settings, tr("settings").to_string(), "settings");
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.navigate_settings();
            }
        });
        entry.wrapper.set_margin_bottom(6);
        self.nav_pane.append(&entry.wrapper);
        entries.push(entry);
        *self.nav_entries.borrow_mut() = entries;
    }

    fn rebuild_nav_layout(&self) {
        let expanded = self.nav_expanded.get();
        self.nav_pane
            .set_width_request(if expanded { 236 } else { 48 });
        self.nav_pane.remove_css_class("nav-compact");
        self.nav_pane.remove_css_class("nav-expanded");
        self.nav_pane.add_css_class(if expanded {
            "nav-expanded"
        } else {
            "nav-compact"
        });
        for e in self.nav_entries.borrow().iter() {
            if expanded {
                e.indicator.set_margin_end(3);
                e.button.set_size_request(-1, 36);
                e.button.set_hexpand(true);
                e.button.set_halign(gtk::Align::Fill);
                e.button.set_margin_end(6);
                e.icon.set_margin_start(10);
                e.label.set_visible(true);
                e.label.set_margin_start(14);
            } else {
                e.indicator.set_margin_end(1);
                e.button.set_size_request(40, 36);
                e.button.set_hexpand(false);
                e.button.set_halign(gtk::Align::Start);
                e.button.set_margin_end(4);
                e.icon.set_margin_start(11);
                e.label.set_visible(false);
            }
        }
    }

    fn toggle_nav(&self) {
        let next = !self.nav_expanded.get();
        // Keep the window from growing past the screen: icon-only command bar
        // while the navigation rail is expanded.
        if next {
            self.set_cmd_labels_visible(false);
        }
        self.nav_expanded.set(next);
        self.rebuild_nav_layout();
        if !next {
            self.set_cmd_labels_visible(true);
        }
    }

    fn set_cmd_labels_visible(&self, visible: bool) {
        fn walk(w: &gtk::Widget, visible: bool) {
            if let Some(l) = w.downcast_ref::<gtk::Label>()
                && l.has_css_class("cmd-label")
            {
                l.set_visible(visible);
            }
            let mut c = w.first_child();
            while let Some(ch) = c {
                walk(&ch, visible);
                c = ch.next_sibling();
            }
        }
        for (_, b) in self.cmd_bars.borrow().iter() {
            walk(b.upcast_ref(), visible);
        }
    }

    fn set_active_nav(&self, target: NavTarget) {
        for e in self.nav_entries.borrow().iter() {
            if e.target == target {
                e.button.add_css_class("active");
                e.indicator.add_css_class("active");
            } else {
                e.button.remove_css_class("active");
                e.indicator.remove_css_class("active");
            }
        }
    }

    // ---- Signal wiring ----------------------------------------------------
    fn wire_events(self: &Rc<App>, hamburger: &gtk::Button) {
        let weak = Rc::downgrade(self);
        hamburger.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.toggle_nav();
            }
        });

        // Processes
        let weak = Rc::downgrade(self);
        self.run_btn.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.open_run(false);
            }
        });
        let weak = Rc::downgrade(self);
        self.run_more_btn.connect_clicked(move |btn| {
            let Some(a) = weak.upgrade() else { return };
            a.show_run_menu(btn, false);
        });
        let weak = Rc::downgrade(self);
        self.end_btn.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.end_selected();
            }
        });
        let weak = Rc::downgrade(self);
        self.eff_btn.connect_toggled(move |b| {
            if let Some(a) = weak.upgrade()
                && !a.eff_suppress.get()
            {
                a.toggle_efficiency(b.is_active());
            }
        });
        let weak = Rc::downgrade(self);
        self.view_btn.connect_clicked(move |btn| {
            if let Some(a) = weak.upgrade() {
                a.show_view_menu(btn);
            }
        });
        // Performance
        let weak = Rc::downgrade(self);
        self.perf_more_btn.connect_clicked(move |btn| {
            let Some(a) = weak.upgrade() else { return };
            let entries = vec![
                MenuEntry::tr("logical_processors", "logical"),
                MenuEntry::sep(),
                MenuEntry::tr("refresh", "refresh"),
            ];
            let w = weak.clone();
            show_menu(
                btn,
                0.0,
                f64::from(btn.height().max(32)) + 2.0,
                entries,
                move |id| {
                    let Some(a) = w.upgrade() else { return };
                    match id {
                        "logical" => a.performance.toggle_logical(),
                        "refresh" => a.refresh_page_now(),
                        _ => {}
                    }
                },
            );
            let _ = a;
        });
        // App history
        let weak = Rc::downgrade(self);
        self.hist_delete_btn.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.app_history.delete_all();
                a.update_active();
                a.tick();
            }
        });
        let weak = Rc::downgrade(self);
        self.hist_more_btn.connect_clicked(move |btn| {
            let Some(a) = weak.upgrade() else { return };
            let entries = vec![MenuEntry::tr("refresh", "refresh")];
            let w = weak.clone();
            show_menu(
                btn,
                0.0,
                f64::from(btn.height().max(32)) + 2.0,
                entries,
                move |_| {
                    if let Some(a) = w.upgrade() {
                        a.refresh_page_now();
                    }
                },
            );
            let _ = a;
        });
        // Startup
        let weak = Rc::downgrade(self);
        self.startup_toggle_btn.connect_clicked(move |_| {
            let Some(a) = weak.upgrade() else { return };
            if let Err(e) = a.startup.toggle_selected() {
                error_dialog(a.window.upcast_ref(), &e);
            }
            a.tick();
        });
        let weak = Rc::downgrade(self);
        self.startup_props_btn.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.startup.properties_selected();
            }
        });
        let weak = Rc::downgrade(self);
        self.startup_loc_btn.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.startup.open_location_selected();
            }
        });
        let weak = Rc::downgrade(self);
        self.startup_more_btn.connect_clicked(move |btn| {
            let Some(a) = weak.upgrade() else { return };
            let entries = vec![MenuEntry::tr("refresh", "refresh")];
            let w = weak.clone();
            show_menu(
                btn,
                0.0,
                f64::from(btn.height().max(32)) + 2.0,
                entries,
                move |_| {
                    if let Some(a) = w.upgrade() {
                        a.refresh_page_now();
                    }
                },
            );
            let _ = a;
        });
        // Users
        let weak = Rc::downgrade(self);
        self.users_run_btn.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.open_run(false);
            }
        });
        let weak = Rc::downgrade(self);
        self.users_run_more_btn.connect_clicked(move |btn| {
            let Some(a) = weak.upgrade() else { return };
            a.show_run_menu(btn, false);
        });
        let weak = Rc::downgrade(self);
        self.users_disc_btn.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.users.disconnect_selected();
            }
        });
        let weak = Rc::downgrade(self);
        self.users_manage_btn.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.users.manage_selected();
            }
        });
        let weak = Rc::downgrade(self);
        self.users_more_btn.connect_clicked(move |btn| {
            let Some(a) = weak.upgrade() else { return };
            let entries = vec![MenuEntry::tr("refresh", "refresh")];
            let w = weak.clone();
            show_menu(
                btn,
                0.0,
                f64::from(btn.height().max(32)) + 2.0,
                entries,
                move |_| {
                    if let Some(a) = w.upgrade() {
                        a.refresh_page_now();
                    }
                },
            );
            let _ = a;
        });
        // Details
        let weak = Rc::downgrade(self);
        self.details_end_btn.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.details.end_selected(false);
            }
        });
        let weak = Rc::downgrade(self);
        self.details_props_btn.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.details.properties_selected();
            }
        });
        let weak = Rc::downgrade(self);
        self.details_more_btn.connect_clicked(move |btn| {
            let Some(a) = weak.upgrade() else { return };
            let has_sel = a.details.table.selected_row().is_some();
            let entries = vec![
                MenuEntry::tr("select_columns", "columns"),
                MenuEntry::item_enabled(tr("search_online").to_string(), "online", has_sel),
                MenuEntry::sep(),
                MenuEntry::tr("refresh", "refresh"),
            ];
            let w = weak.clone();
            show_menu(
                btn,
                0.0,
                f64::from(btn.height().max(32)) + 2.0,
                entries,
                move |id| {
                    let Some(a) = w.upgrade() else { return };
                    match id {
                        "columns" => a.details.table.open_column_dialog(),
                        "online" => {
                            if let Some(row) = a.details.table.selected_row()
                                && let Err(e) = actions::search_online(&row.label)
                            {
                                error_dialog(a.window.upcast_ref(), &e);
                            }
                        }
                        "refresh" => a.refresh_page_now(),
                        _ => {}
                    }
                },
            );
        });
        // Services
        let weak = Rc::downgrade(self);
        self.services_start_btn.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.services.control_selected("start");
            }
        });
        let weak = Rc::downgrade(self);
        self.services_stop_btn.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.services.control_selected("stop");
            }
        });
        let weak = Rc::downgrade(self);
        self.services_restart_btn.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.services.control_selected("restart");
            }
        });
        let weak = Rc::downgrade(self);
        self.services_open_btn.connect_clicked(move |_| {
            if let Some(a) = weak.upgrade() {
                a.services.open_services();
            }
        });
        let weak = Rc::downgrade(self);
        self.services_more_btn.connect_clicked(move |btn| {
            let Some(a) = weak.upgrade() else { return };
            let has_sel = a.services.selected_row().is_some();
            let entries = vec![
                MenuEntry::item_enabled(tr("properties").to_string(), "properties", has_sel),
                MenuEntry::tr("refresh", "refresh"),
            ];
            let w = weak.clone();
            show_menu(
                btn,
                0.0,
                f64::from(btn.height().max(32)) + 2.0,
                entries,
                move |id| {
                    let Some(a) = w.upgrade() else { return };
                    match id {
                        "properties" => a.services.properties_selected(),
                        "refresh" => a.refresh_page_now(),
                        _ => {}
                    }
                },
            );
        });

        // Search
        let weak = Rc::downgrade(self);
        self.search.connect_search_changed(move |e| {
            if let Some(a) = weak.upgrade() {
                a.state.borrow_mut().search = e.text().to_string();
                a.update_active();
                a.update_selection_sensitivity();
            }
        });

        // Keyboard shortcuts
        let weak = Rc::downgrade(self);
        let key = gtk::EventControllerKey::new();
        key.connect_key_pressed(move |_, k, _, mod_| {
            let Some(a) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if mod_.contains(gtk::gdk::ModifierType::CONTROL_MASK) && k == gtk::gdk::Key::f {
                a.search.grab_focus();
                glib::Propagation::Stop
            } else if k == gtk::gdk::Key::F5 {
                a.refresh_page_now();
                glib::Propagation::Stop
            } else if k == gtk::gdk::Key::F8 {
                a.toggle_pause();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        self.window.add_controller(key);
    }

    fn show_run_menu(&self, btn: &gtk::Button, admin: bool) {
        let entries = vec![
            MenuEntry::tr("run_new_task", "run"),
            MenuEntry::tr("run_new_task_admin", "run_admin"),
        ];
        let weak = APP.with(|slot| slot.borrow().as_ref().map(Rc::downgrade));
        show_menu(
            btn,
            0.0,
            f64::from(btn.height().max(32)) + 2.0,
            entries,
            move |id| {
                if let Some(w) = &weak
                    && let Some(a) = w.upgrade()
                {
                    a.open_run(admin || id == "run_admin");
                }
            },
        );
    }

    fn show_view_menu(&self, btn: &gtk::Button) {
        let pause_label = if self.paused.get() {
            tr("resume_updates")
        } else {
            tr("pause_updates")
        };
        let entries = vec![
            MenuEntry::tr("refresh", "refresh"),
            MenuEntry::item(pause_label, "pause"),
            MenuEntry::sep(),
            MenuEntry::sub_tr(
                "update_speed",
                vec![
                    MenuEntry::tr("update_high", "speed:0"),
                    MenuEntry::tr("update_normal", "speed:1"),
                    MenuEntry::tr("update_low", "speed:2"),
                    MenuEntry::tr("update_paused", "speed:3"),
                ],
            ),
            MenuEntry::sep(),
            MenuEntry::tr("expand_all", "expand_all"),
            MenuEntry::tr("collapse_all", "collapse_all"),
        ];
        let weak = APP.with(|slot| slot.borrow().as_ref().map(Rc::downgrade));
        show_menu(
            btn,
            0.0,
            f64::from(btn.height().max(32)) + 2.0,
            entries,
            move |id| {
                let Some(w) = &weak else { return };
                let Some(a) = w.upgrade() else { return };
                match id {
                    "refresh" => a.refresh_page_now(),
                    "pause" => a.toggle_pause(),
                    "expand_all" => {
                        a.processes.expand_all();
                        a.update_active();
                    }
                    "collapse_all" => {
                        a.processes.collapse_all();
                        a.update_active();
                    }
                    _ => {
                        if let Some(n) = id.strip_prefix("speed:") {
                            let sp = match n {
                                "0" => UpdateSpeed::High,
                                "1" => UpdateSpeed::Normal,
                                "2" => UpdateSpeed::Low,
                                _ => UpdateSpeed::Paused,
                            };
                            a.set_speed(sp);
                        }
                    }
                }
            },
        );
    }

    // ---- State helpers ----------------------------------------------------
    fn toggle_pause(&self) {
        if self.paused.get() {
            self.paused.set(false);
            let sp = self.prev_speed.get();
            self.state.borrow_mut().settings.speed = sp;
        } else {
            let cur = self.state.borrow().settings.speed;
            if cur != UpdateSpeed::Paused {
                self.prev_speed.set(cur);
            }
            self.state.borrow_mut().settings.speed = UpdateSpeed::Paused;
            self.paused.set(true);
        }
        self.settings_page.rebuild();
    }

    fn set_speed(&self, sp: UpdateSpeed) {
        self.state.borrow_mut().settings.speed = sp;
        self.state.borrow().settings.save();
        match sp {
            UpdateSpeed::Paused => {
                self.paused.set(true);
            }
            other => {
                self.paused.set(false);
                self.prev_speed.set(other);
            }
        }
        self.settings_page.rebuild();
    }

    fn tick(&self) {
        self.last_sample.set(Instant::now());
        if let Some(worker) = self.monitor.borrow().as_ref() {
            worker.request();
        }
    }

    fn collect(&self) {
        let monitor = self.monitor.borrow();
        let Some(worker) = monitor.as_ref() else {
            return;
        };
        let Some((snap, groups, usage)) = worker.receive() else {
            return;
        };
        let again = worker.again.replace(false);
        {
            let mut st = self.state.borrow_mut();
            st.snapshot = Some(snap);
            if !again {
                st.usage = usage;
            }
            st.install_groups(groups);
        }
        if again {
            worker.request();
            self.last_sample.set(Instant::now());
        }
        drop(monitor);
        if !matches!(self.active_page(), Some(Page::Services | Page::Startup)) {
            self.update_active();
            self.update_selection_sensitivity();
        }
    }

    fn active_page(&self) -> Option<Page> {
        self.stack
            .visible_child_name()
            .and_then(|n| Page::ALL.iter().copied().find(|p| p.key() == n.as_str()))
    }

    fn update_active(&self) {
        match self.active_page() {
            Some(Page::Processes) => self.processes.update(),
            Some(Page::Performance) => self.performance.update(),
            Some(Page::AppHistory) => self.app_history.update(),
            Some(Page::Startup) => self.startup.update(),
            Some(Page::Users) => self.users.update(),
            Some(Page::Details) => self.details.update(),
            Some(Page::Services) => self.services.update(),
            None => {}
        }
    }

    fn refresh_page_now(&self) {
        match self.active_page() {
            Some(Page::Services) => self.services.refresh(),
            Some(Page::Startup) => self.startup.refresh_items(),
            _ => {}
        }
        self.tick();
    }

    fn update_selection_sensitivity(&self) {
        match self.active_page() {
            Some(Page::Processes) => {
                let row = self.processes.table.selected_row();
                let has = row
                    .as_ref()
                    .is_some_and(|r| r.pid > 1 && r.pid != std::process::id());
                self.end_btn.set_sensitive(has);
                self.eff_btn.set_sensitive(has);
                let eff = row.as_ref().map(|r| r.efficiency).unwrap_or(false);
                self.eff_suppress.set(true);
                self.eff_btn.set_active(eff);
                self.eff_suppress.set(false);
            }
            Some(Page::AppHistory) => {
                self.hist_delete_btn
                    .set_sensitive(!self.state.borrow().usage.apps.is_empty());
            }
            Some(Page::Startup) => {
                let row = self.startup.selected_row();
                let has = row.is_some();
                let enabled = row
                    .as_ref()
                    .map(|r| r.status == tr("enabled"))
                    .unwrap_or(false);
                set_btn_text(
                    &self.startup_toggle_btn,
                    if enabled { tr("disable") } else { tr("enable") },
                );
                self.startup_toggle_btn.set_sensitive(has);
                self.startup_props_btn.set_sensitive(has);
                self.startup_loc_btn.set_sensitive(has);
            }
            Some(Page::Users) => {
                let row = self.users.table.selected_row();
                let is_group = row
                    .as_ref()
                    .map(|r| matches!(r.kind, crate::model::RowKind::Group(_)))
                    .unwrap_or(false);
                self.users_disc_btn.set_sensitive(is_group);
                self.users_manage_btn.set_sensitive(is_group);
            }
            Some(Page::Details) => {
                let row = self.details.table.selected_row();
                let has = row.as_ref().map(|r| r.pid > 0).unwrap_or(false);
                self.details_end_btn.set_sensitive(has);
                self.details_props_btn.set_sensitive(has);
            }
            Some(Page::Services) => {
                let row = self.services.selected_row();
                let has = row.is_some();
                let running = row
                    .as_ref()
                    .and_then(|r| {
                        self.state
                            .borrow()
                            .services
                            .iter()
                            .find(|s| s.name == r.id)
                            .map(|s| s.active)
                    })
                    .unwrap_or(false);
                self.services_start_btn.set_sensitive(has && !running);
                self.services_stop_btn.set_sensitive(has && running);
                self.services_restart_btn.set_sensitive(has);
            }
            _ => {}
        }
    }

    fn show_cmd_bar(&self, page: Option<Page>) {
        for (p, b) in self.cmd_bars.borrow().iter() {
            b.set_visible(Some(*p) == page);
        }
    }

    fn navigate(&self, page: Page) {
        self.stack.set_visible_child_name(page.key());
        self.header_bar.set_visible(true);
        self.heading.set_label(page.label());
        self.show_cmd_bar(Some(page));
        self.set_active_nav(NavTarget::Page(page));
        self.search.set_text("");
        self.state.borrow_mut().search.clear();
        match page {
            Page::Startup => self.startup.refresh_items(),
            Page::Services => self.services.refresh(),
            _ => {}
        }
        self.update_active();
        self.update_selection_sensitivity();
    }

    fn navigate_settings(&self) {
        self.stack.set_visible_child_name("settings");
        self.header_bar.set_visible(false);
        self.show_cmd_bar(None);
        self.set_active_nav(NavTarget::Settings);
        if !self.state.borrow().search.is_empty() {
            self.state.borrow_mut().search.clear();
            self.search.set_text("");
        }
        self.settings_page.rebuild();
    }

    // ---- Settings ---------------------------------------------------------
    fn apply_settings(&self, new: Settings) {
        if let Some(display) = gtk::gdk::Display::default()
            && let Some(old) = self.css.borrow_mut().take()
        {
            gtk::style_context_remove_provider_for_display(&display, &old);
        }
        let provider = install_css(&new);
        *self.css.borrow_mut() = Some(provider);
        let palette = Palette::from(&new);
        *self.palette.borrow_mut() = palette.clone();
        self.performance.set_palette(&palette);
        self.state.borrow_mut().settings = new.clone();
        if new.speed == UpdateSpeed::Paused {
            self.paused.set(true);
        } else {
            self.paused.set(false);
            self.prev_speed.set(new.speed);
        }
        i18n::set_pref(new.language);
        new.save();
        self.relabel();
        self.processes.set_show_gpu(new.show_gpu);
        self.update_active();
        self.update_selection_sensitivity();
    }

    fn relabel(&self) {
        self.window.set_title(Some(tr("app_name")));
        self.title_label.set_label(tr("app_name"));
        self.search.set_placeholder_text(Some(tr("search")));
        for e in self.nav_entries.borrow().iter() {
            let text = match e.target {
                NavTarget::Page(p) => p.label(),
                NavTarget::Settings => tr("settings"),
            };
            e.label.set_label(text);
        }
        if let Some(page) = self.active_page() {
            self.heading.set_label(page.label());
        }
        set_btn_text(&self.run_btn, tr("run_new_task"));
        set_btn_text(&self.users_run_btn, tr("run_new_task"));
        set_btn_text(&self.end_btn, tr("end_task"));
        set_btn_text(&self.details_end_btn, tr("end_task"));
        set_btn_text(&self.eff_btn, tr("efficiency_mode"));
        set_btn_text(&self.view_btn, tr("view"));
        set_btn_text(&self.hist_delete_btn, tr("delete_usage_history"));
        set_btn_text(&self.startup_props_btn, tr("properties"));
        set_btn_text(&self.startup_loc_btn, tr("open_file_location"));
        set_btn_text(&self.users_disc_btn, tr("disconnect"));
        set_btn_text(&self.users_manage_btn, tr("manage_accounts"));
        set_btn_text(&self.details_props_btn, tr("properties"));
        set_btn_text(&self.services_start_btn, tr("start"));
        set_btn_text(&self.services_stop_btn, tr("stop"));
        set_btn_text(&self.services_restart_btn, tr("restart"));
        set_btn_text(&self.services_open_btn, tr("open_services"));
        self.processes.table.rebuild_header();
        self.app_history.table.rebuild_header();
        self.startup.table.rebuild_header();
        self.users.relabel_columns();
        self.users.table.rebuild_header();
        self.details.table.rebuild_header();
        self.services.table.rebuild_header();
        if matches!(self.active_page(), Some(Page::Startup)) {
            let row = self.startup.selected_row();
            let enabled = row
                .as_ref()
                .map(|r| r.status == tr("enabled"))
                .unwrap_or(false);
            set_btn_text(
                &self.startup_toggle_btn,
                if enabled { tr("disable") } else { tr("enable") },
            );
        } else {
            set_btn_text(&self.startup_toggle_btn, tr("enable"));
        }
    }

    fn open_run(&self, admin: bool) {
        let win = self.window.clone();
        run_task_dialog(self.window.upcast_ref(), admin, move |cmd, a| {
            if let Err(e) = actions::run_task(&cmd, a) {
                error_dialog(win.upcast_ref(), &e);
            }
        });
    }

    fn end_selected(&self) {
        match self.active_page() {
            Some(Page::Processes) => {
                if let Some(row) = self.processes.table.selected_row() {
                    self.processes.end_row(&row);
                }
            }
            Some(Page::Details) => self.details.end_selected(false),
            _ => {}
        }
    }

    fn toggle_efficiency(&self, active: bool) {
        if self.active_page() == Some(Page::Processes)
            && let Some(row) = self.processes.table.selected_row()
        {
            self.processes.set_row_efficiency(&row, active);
        }
    }
}

fn apply_settings_from_ui(new: Settings) {
    let Some(a) = APP.with(|slot| slot.borrow().clone()) else {
        return;
    };
    a.apply_settings(new);
    let weak = Rc::downgrade(&a);
    // Rebuild the settings controls after the current signal handler unwinds.
    glib::timeout_add_local_once(Duration::from_millis(0), move || {
        if let Some(a) = weak.upgrade() {
            a.settings_page.rebuild();
            a.update_selection_sensitivity();
        }
    });
}

/// Re-evaluate command-bar button states after a table selection changed.
pub(crate) fn refresh_selection_ui() {
    let a = APP.with(|slot| slot.borrow().clone());
    if let Some(a) = a {
        a.update_selection_sensitivity();
    }
}

/// Trigger an immediate UI refresh after a batch of actions.
pub(crate) fn refresh_now() {
    let a = APP.with(|slot| slot.borrow().clone());
    if let Some(a) = a {
        a.tick();
    }
}

/// Navigate to the Details page filtered by PID (used by "Go to details").
pub(crate) fn open_details_for(pid: u32) {
    let a = APP.with(|slot| slot.borrow().clone());
    if let Some(a) = a {
        a.navigate(Page::Details);
        a.search.set_text(&pid.to_string());
        a.state.borrow_mut().search = pid.to_string();
        a.update_active();
        if let Some(idx) = a.details.table.rows().iter().position(|r| r.pid == pid) {
            a.details.table.select_index(idx);
        }
    }
}

#[allow(dead_code)]
fn _keep_weak(_: Weak<App>) {}

pub(crate) fn redraw() {
    if let Some(a) = APP.with(|slot| slot.borrow().clone()) {
        a.update_active();
        a.update_selection_sensitivity();
    }
}

pub(crate) fn background<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(T) + 'static,
) {
    glib::spawn_future_local(async move {
        if let Ok(value) = gtk::gio::spawn_blocking(job).await {
            done(value);
        }
    });
}

pub(crate) fn refresh_lists() {
    if let Some(a) = APP.with(|slot| slot.borrow().clone()) {
        match a.active_page() {
            Some(Page::Startup) => a.startup.refresh_items(),
            Some(Page::Services) => a.services.refresh(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "interactive GTK smoke test with temporary XDG directories"]
    fn gtk_pages() {
        assert!(std::env::var("XDG_DATA_HOME").unwrap().contains("tm-smoke"));
        gtk::init().unwrap();
        let application = gtk::Application::builder()
            .application_id("org.win11.TaskManager.Test")
            .flags(gtk::gio::ApplicationFlags::NON_UNIQUE)
            .build();
        application
            .register(None::<&gtk::gio::Cancellable>)
            .unwrap();
        let app = build(&application);
        APP.with(|slot| *slot.borrow_mut() = Some(app.clone()));
        let pump = |millis| {
            let ctx = glib::MainContext::default();
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(millis) {
                ctx.iteration(false);
                app.collect();
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        pump(2000);
        assert!(app.state.borrow().snapshot.is_some());
        for page in Page::ALL {
            app.navigate(page);
            pump(400);
            assert_eq!(app.active_page(), Some(page));
            if page == Page::Performance {
                app.performance.toggle_logical();
                pump(100);
                app.performance.toggle_logical();
                for selection in [
                    crate::pages::PerfSelection::Memory,
                    crate::pages::PerfSelection::Net(0),
                    crate::pages::PerfSelection::Disk(0),
                    crate::pages::PerfSelection::Gpu(0),
                ] {
                    app.state.borrow_mut().perf = selection;
                    app.update_active();
                    pump(80);
                }
            }
            if page == Page::Processes {
                app.processes.expand_all();
                app.update_active();
                pump(100);
                if std::env::var_os("TM_SORT_BENCH").is_some() {
                    let table = &app.processes.table;
                    let clock = app.window.frame_clock().unwrap();
                    let painted = Rc::new(Cell::new(false));
                    let flag = painted.clone();
                    let signal = clock.connect_after_paint(move |_| flag.set(true));
                    let ctx = glib::MainContext::default();
                    let mut times = Vec::new();
                    let mut frames = Vec::new();
                    let mut refresh = Vec::new();
                    let n = table.selection.n_items();
                    table.select_index(3);
                    let id = table.selected_row().unwrap().id;
                    for col in [3, 0, 2, 0, 0, 3, 3, 2, 2, 0, 3, 2] {
                        let mut w = table.header.first_child().unwrap();
                        for _ in 0..col {
                            w = w.next_sibling().unwrap();
                        }
                        let btn = w
                            .downcast::<gtk::Overlay>()
                            .unwrap()
                            .child()
                            .and_downcast::<gtk::Button>()
                            .unwrap();
                        painted.set(false);
                        let start = Instant::now();
                        btn.emit_clicked();
                        times.push(start.elapsed().as_micros());
                        while !painted.get() && start.elapsed() < Duration::from_secs(2) {
                            ctx.iteration(false);
                        }
                        assert!(painted.get());
                        frames.push(start.elapsed().as_micros());
                        assert_eq!(table.selected_row().unwrap().id, id);
                        let start = Instant::now();
                        app.update_active();
                        refresh.push(start.elapsed().as_micros());
                        pump(60);
                    }
                    clock.disconnect(signal);
                    let adj = table.view.vadjustment().unwrap();
                    for fraction in [0.0, 0.2, 0.5, 0.97, 1.0, 0.0] {
                        adj.set_value((adj.upper() - adj.page_size()) * fraction);
                        pump(180);
                        table.check_viewport();
                        if fraction == 0.5 {
                            table.set_sort(Some((crate::model::ColumnId::Gpu, false)));
                            app.tick();
                            pump(1100);
                            table.check_viewport();
                        }
                    }
                    for (name, t) in [
                        ("sort", &mut times),
                        ("paint", &mut frames),
                        ("refresh", &mut refresh),
                    ] {
                        t.sort();
                        println!("{name}: rows={n} median={}us samples={t:?}", t[t.len() / 2]);
                    }
                }
                app.processes.collapse_all();
                app.update_active();
            }
            if page == Page::Details {
                let t = &app.details.table;
                let me = std::process::id();
                t.select_index(t.rows().iter().position(|r| r.pid == me).unwrap());
                t.set_sort(Some((crate::model::ColumnId::Pid, false)));
                assert_eq!(t.selected_row().unwrap().pid, me);
                app.tick();
                pump(1200);
                assert_eq!(t.selected_row().unwrap().pid, me);
                app.state.borrow_mut().search = "no-such-process-1234".into();
                app.update_active();
                assert!(t.selected_row().is_none());
            }
            if page == Page::Services {
                for _ in 0..50 {
                    if !app.state.borrow().services.is_empty() {
                        break;
                    }
                    pump(100);
                }
                assert!(!app.services.table.rows().is_empty());
            }
        }
        app.navigate_settings();
        let mut settings = app.state.borrow().settings.clone();
        settings.language = Some(i18n::Lang::Ru);
        settings.show_gpu = !settings.show_gpu;
        app.apply_settings(settings.clone());
        assert_eq!(Settings::load().show_gpu, settings.show_gpu);
        assert_eq!(i18n::lang(), i18n::Lang::Ru);
        app.navigate(Page::AppHistory);
        app.app_history.delete_all();
        app.tick();
        pump(1500);
        assert!(app.state.borrow().usage.apps.is_empty());
        app.toggle_pause();
        assert!(app.paused.get());
        app.toggle_pause();
        app.navigate(Page::Processes);
        pump(200);
        app.window.close();
        app.monitor.take().unwrap().finish();
        APP.with(|slot| slot.take());
    }
}
