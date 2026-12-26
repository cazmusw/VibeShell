#[path = "settings_app/applications.rs"]
mod applications;
#[path = "settings_app/backend.rs"]
mod backend;
#[path = "settings_app/backup.rs"]
mod backup;
#[cfg(test)]
#[path = "settings_app/cached_settings_tests.rs"]
mod cached_settings_tests;
#[path = "settings_app/catalog.rs"]
mod catalog;
#[path = "settings_app/desktop.rs"]
mod desktop;
#[path = "settings_app/desktop_watch.rs"]
mod desktop_watch;
#[path = "settings_app/device_pages.rs"]
mod device_pages;
#[path = "settings_app/display.rs"]
mod display;
#[path = "settings_app/editor_client.rs"]
mod editor_client;
#[path = "settings_app/field_preview.rs"]
mod field_preview;
#[path = "settings_app/fields.rs"]
mod fields;
#[path = "settings_app/fluent_home.rs"]
mod fluent_home;
#[path = "settings_app/navigation.rs"]
mod navigation;
#[path = "settings_app/nixos_editor.rs"]
mod nixos_editor;
#[path = "settings_app/page_host.rs"]
mod page_host;
#[path = "settings_app/pages.rs"]
mod pages;
#[path = "settings_app/rail_mark.rs"]
mod rail_mark;
#[path = "settings_app/route_drafts.rs"]
mod route_drafts;
#[path = "settings_app/system.rs"]
mod system;
#[path = "settings_app/wallpaper_stats.rs"]
mod wallpaper_stats;
#[path = "settings_app/widgets.rs"]
mod widgets;
use backend::Snapshot;
use catalog::Text;
use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
type Binding = Box<dyn Fn(Option<&Snapshot>, bool)>;
struct Center {
    window: gtk::ApplicationWindow,
    nixos_editor: RefCell<std::rc::Weak<nixos_editor::Editor>>,
    nixos_panel: RefCell<Option<gtk::Box>>,
    apps_panel: RefCell<Option<gtk::Box>>,
    page_provider: RefCell<Option<mosaic_shell_tools::device_settings::DevicePage>>,
    output_hint: RefCell<String>,
    page_state: gio::SimpleAction,
    sidebar: gtk::Box,
    nav_search: gtk::Box,
    compact_search: gtk::Box,
    nav: Vec<(&'static str, gtk::Button, gtk::Label)>,
    search: gtk::SearchEntry,
    back: gtk::Button,
    compact_button: gtk::Button,
    window_title: gtk::Label,
    crumb: gtk::Button,
    crumb_home: gtk::Button,
    crumb_separator: gtk::Label,
    rail_mark: rail_mark::RailMark,
    heading: gtk::Label,
    heading_focus: gtk::Box,
    subheading: gtk::Label,
    items: page_host::Pages,
    forward: gtk::Button,
    visited: RefCell<std::collections::BTreeMap<String, u32>>,
    painted: Cell<bool>,
    painted_en: Cell<bool>,
    programmatic_query: Cell<bool>,
    before_search: Cell<f64>,
    navigation_token: Cell<u64>,
    scroll: gtk::ScrolledWindow,
    notice: gtk::Label,
    route: RefCell<String>,
    last_search: RefCell<String>,
    history: RefCell<navigation::History>,
    en: Cell<bool>,
    manual_compact: Cell<bool>,
    compact: Cell<bool>,
    bindings: RefCell<Vec<Binding>>,
    cfg: RefCell<Option<Snapshot>>,
    syncing: Cell<bool>,
    busy: Cell<bool>,
    queued: RefCell<Vec<(String, toml::Value)>>,
    in_flight: RefCell<Option<String>>,
    managed: bool,
    recent: RefCell<Vec<&'static str>>,
    epoch: Cell<u64>,
    bus: RefCell<Option<gio::DBusConnection>>,
    subs: RefCell<Vec<gio::SignalSubscription>>,
    _size: gtk::WidgetPaintable,
}
impl Center {
    fn t<'a>(&self, ru: &'a str, en: &'a str) -> &'a str {
        if self.en.get() { en } else { ru }
    }
    fn tr(&self, txt: Text) -> &'static str {
        self.t(txt.0, txt.1)
    }
    fn status(&self, msg: &str) {
        if self.notice.text() == msg {
            return;
        }
        self.notice.set_text(msg);
        self.notice
            .set_tooltip_text((!msg.is_empty()).then_some(msg));
        if !msg.is_empty() && self.window.is_mapped() {
            self.notice
                .announce(msg, gtk::AccessibleAnnouncementPriority::Medium);
        }
    }
    fn create(app: &gtk::Application) -> Rc<Self> {
        let en = system::english();
        mosaic_shell_tools::device_settings::set_language(en);
        let t = |a: &'static str, b: &'static str| if en { b } else { a };
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title(t("Настройки Mosaic", "Mosaic Settings"))
            .default_width(1030)
            .default_height(705)
            .build();
        window.add_css_class("mosaic-settings");
        window.add_css_class("mosaic-workbench");
        window.add_css_class("mosaic-surface");
        let header = gtk::HeaderBar::new();
        let back = widgets::icon_button(
            "go-previous-symbolic",
            t("Назад (Alt+←)", "Back (Alt+Left)"),
        );
        header.add_css_class("mosaic-toolbar");
        header.pack_start(&back);
        let forward = widgets::icon_button(
            "go-next-symbolic",
            t("Вперёд (Alt+→)", "Forward (Alt+Right)"),
        );
        header.pack_start(&forward);
        let compact = widgets::icon_button(
            "sidebar-show-symbolic",
            t(
                "Свернуть или развернуть меню",
                "Collapse or expand navigation",
            ),
        );
        header.pack_start(&compact);
        let title = gtk::Label::new(Some(t("Настройки Mosaic", "Mosaic Settings")));
        title.add_css_class("heading");
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_max_width_chars(24);
        header.set_title_widget(Some(&title));
        window.set_titlebar(Some(&header));
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let sidebar = gtk::Box::new(gtk::Orientation::Vertical, 4);
        sidebar.add_css_class("mosaic-sidebar");
        sidebar.add_css_class("settings-sidebar");
        sidebar.add_css_class("mosaic-nav");
        // Child labels may expand inside the rail; the rail itself never
        // competes with the content pane for the window’s spare width.
        sidebar.set_hexpand(false);
        sidebar.set_size_request(232, -1);
        let nav_search = gtk::Box::new(gtk::Orientation::Vertical, 0);
        nav_search.add_css_class("settings-search-slot");
        sidebar.append(&nav_search);
        let nav_sc = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let (rail_mark, rail_overlay) = rail_mark::RailMark::new(&list);
        nav_sc.set_child(Some(&rail_overlay));
        sidebar.append(&nav_sc);
        root.append(&sidebar);
        let mut nav = Vec::new();
        for c in catalog::CATEGORIES {
            if c.id == "system" || c.id == "accounts" {
                let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
                separator.add_css_class("settings-rail-divider");
                list.append(&separator);
            }
            let name = t(c.name.0, c.name.1);
            let btn = gtk::Button::new();
            btn.add_css_class("flat");
            btn.add_css_class("settings-nav");
            btn.set_tooltip_text(Some(name));
            btn.update_property(&[gtk::accessible::Property::Label(name)]);
            let r = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            r.set_hexpand(true);
            r.append(&gtk::Image::from_icon_name(c.icon));
            let l = gtk::Label::new(Some(name));
            l.set_hexpand(true);
            l.set_xalign(0.);
            l.set_wrap(true);
            l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            l.set_max_width_chars(23);
            r.append(&l);
            btn.set_child(Some(&r));
            list.append(&btn);
            nav.push((c.id, btn, l));
        }
        let column = gtk::Box::new(gtk::Orientation::Vertical, 8);
        column.add_css_class("settings-content");
        column.set_hexpand(true);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some(t(
            "Найти параметр (Ctrl+F)",
            "Find a setting (Ctrl+F)",
        )));
        search.update_property(&[gtk::accessible::Property::Label(t(
            "Поиск по настройкам",
            "Search settings",
        ))]);
        nav_search.append(&search);
        let compact_search = gtk::Box::new(gtk::Orientation::Vertical, 0);
        compact_search.set_visible(false);
        column.append(&compact_search);
        let crumb = widgets::button("");
        crumb.add_css_class("flat");
        crumb.add_css_class("settings-crumb");
        crumb.add_css_class("mosaic-muted");
        let crumbs = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let crumb_home = widgets::button(t("Настройки", "Settings"));
        crumb_home.add_css_class("settings-crumb");
        let crumb_separator = widgets::text("›", "mosaic-muted");
        crumbs.append(&crumb_home);
        crumbs.append(&crumb_separator);
        crumbs.append(&crumb);
        column.append(&crumbs);
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        let main = gtk::Box::new(gtk::Orientation::Vertical, 10);
        let heading = widgets::text("", "mosaic-page-title");
        let heading_focus = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        heading_focus.set_focusable(true);
        heading_focus.set_accessible_role(gtk::AccessibleRole::Heading);
        heading_focus.append(&heading);
        let subheading = widgets::text("", "mosaic-muted");
        main.append(&heading_focus);
        main.append(&subheading);
        let items = page_host::Pages::new();
        main.append(&items.stack);
        scroll.set_child(Some(&main));
        column.append(&scroll);
        let notice = widgets::text("", "settings-status");
        // Reserve a single line: async notifications must not resize the viewport.
        notice.set_single_line_mode(true);
        notice.set_wrap(false);
        notice.set_ellipsize(gtk::pango::EllipsizeMode::End);
        notice.set_selectable(true);
        column.append(&notice);
        root.append(&column);
        window.set_child(Some(&root));
        // An initial page is a reading destination, not a text-edit action.
        // Ctrl+F or Tab enters the live search field deliberately.
        gtk::prelude::GtkWindowExt::set_focus(&window, Some(&heading_focus));
        let size = gtk::WidgetPaintable::new(Some(&window));
        let page_state =
            gio::SimpleAction::new_stateful("page-state", None, &(false, "", "").to_variant());
        // Read-only observation; remote callers must not overwrite our actual window state.
        page_state.connect_change_state(|_, _| {});
        app.add_action(&page_state);
        let s = Rc::new(Self {
            window,
            page_state,
            nixos_editor: Default::default(),
            nixos_panel: Default::default(),
            apps_panel: Default::default(),
            page_provider: Default::default(),
            output_hint: Default::default(),
            sidebar,
            nav_search,
            compact_search,
            nav,
            search,
            back,
            compact_button: compact.clone(),
            window_title: title,
            crumb,
            crumb_home,
            crumb_separator,
            rail_mark,
            heading,
            heading_focus,
            subheading,
            items,
            forward,
            painted: Cell::new(false),
            painted_en: Cell::new(en),
            visited: Default::default(),
            programmatic_query: Cell::default(),
            before_search: Cell::default(),
            navigation_token: Cell::default(),
            scroll,
            notice,
            route: RefCell::new("home".into()),
            last_search: Default::default(),
            history: Default::default(),
            en: Cell::new(en),
            manual_compact: Cell::default(),
            compact: Cell::default(),
            bindings: Default::default(),
            cfg: Default::default(),
            syncing: Cell::default(),
            busy: Cell::default(),
            queued: Default::default(),
            in_flight: Default::default(),
            managed: glib::user_config_dir()
                .join("mosaic-shell/config.toml")
                .is_symlink(),
            recent: Default::default(),
            epoch: Cell::default(),
            bus: Default::default(),
            subs: Default::default(),
            _size: size.clone(),
        });
        let close = gio::SimpleAction::new("close-page", None);
        let win = s.window.downgrade();
        close.connect_activate(move |_, _| {
            if let Some(w) = win.upgrade() {
                w.close();
            }
        });
        app.add_action(&close);
        let weak = Rc::downgrade(&s);
        s.window.connect_map(move |w| {
            if let Some(s) = weak.upgrade() {
                s.publish_state();
                if let Some(surf) = w.surface() {
                    let weak = Rc::downgrade(&s);
                    surf.connect_enter_monitor(move |_, _| {
                        if let Some(s) = weak.upgrade() {
                            s.publish_state();
                        }
                    });
                }
            }
        });
        let weak = Rc::downgrade(&s);
        s.window.connect_unmap(move |_| {
            if let Some(s) = weak.upgrade() {
                s.publish_state();
            }
        });
        let weak = Rc::downgrade(&s);
        size.connect_invalidate_size(move |_| {
            if let Some(s) = weak.upgrade() {
                s.resize();
            }
        });
        for (id, btn, _) in &s.nav {
            let id = *id;
            let weak = Rc::downgrade(&s);
            btn.connect_clicked(move |_| {
                if let Some(s) = weak.upgrade() {
                    s.go(id, true, None);
                }
            });
        }
        let weak = Rc::downgrade(&s);
        s.crumb_home.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.go("home", true, None);
            }
        });
        let weak = Rc::downgrade(&s);
        s.crumb.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                let dest = {
                    let id = s.route.borrow();
                    if !s.search.text().is_empty() {
                        "home"
                    } else {
                        catalog::page(&id).map_or("home", |p| p.category)
                    }
                };
                s.go(dest, true, None);
            }
        });
        let weak = Rc::downgrade(&s);
        s.back.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.back();
            }
        });
        let weak = Rc::downgrade(&s);
        s.forward.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.step(true);
            }
        });
        let weak = Rc::downgrade(&s);
        compact.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.manual_compact.set(!s.manual_compact.get());
                s.resize();
            }
        });
        let weak = Rc::downgrade(&s);
        s.search.connect_search_changed(move |w| {
            if let Some(s) = weak.upgrade()
                && !s.programmatic_query.get()
                && *s.last_search.borrow() != w.text().as_str()
            {
                let old = s.last_search.borrow().is_empty();
                let clear = w.text().is_empty();
                if old && !clear {
                    s.before_search.set(s.scroll.vadjustment().value());
                }
                s.paint(None);
                s.restore_offset(if clear { s.before_search.get() } else { 0. });
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&s);
        keys.connect_key_pressed(move |_, k, _, mods| {
            if let Some(s) = weak.upgrade() {
                if mods.contains(gdk::ModifierType::CONTROL_MASK)
                    && matches!(k, gdk::Key::f | gdk::Key::F)
                {
                    s.window.set_focus_visible(true);
                    s.search.grab_focus();
                    return glib::Propagation::Stop;
                }
                if mods.contains(gdk::ModifierType::ALT_MASK) && k == gdk::Key::Left {
                    s.back();
                    return glib::Propagation::Stop;
                }
                if mods.contains(gdk::ModifierType::ALT_MASK) && k == gdk::Key::Right {
                    s.step(true);
                    return glib::Propagation::Stop;
                }
                if k == gdk::Key::Escape && !s.search.text().is_empty() {
                    s.search.set_text("");
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        s.window.add_controller(keys);
        let weak = Rc::downgrade(&s);
        mosaic_design::on_language_changed(move || {
            if let Some(s) = weak.upgrade() {
                s.retranslate();
            }
        });
        s.connect();
        s
    }
    /// Rebuild only the page contents; the window, route, history and search entry stay alive.
    fn retranslate(self: &Rc<Self>) {
        let en = system::english();
        mosaic_shell_tools::device_settings::set_language(en);
        if self.en.replace(en) == en {
            return;
        }
        let focus = gtk::prelude::GtkWindowExt::focus(&self.window);
        let mut path = Vec::new();
        let in_page = focus
            .as_ref()
            .is_some_and(|w| w.is_ancestor(&self.items.active()));
        if in_page && let Some(mut w) = focus {
            while let Some(p) = w.parent() {
                let mut i = 0;
                let mut c = p.first_child();
                while let Some(v) = c {
                    if v == w {
                        break;
                    }
                    i += 1;
                    c = v.next_sibling();
                }
                path.push(i);
                if p == self.items.active() {
                    break;
                }
                w = p;
            }
        }
        let offset = self.scroll.vadjustment().value();
        let title = self.t("Настройки Mosaic", "Mosaic Settings");
        self.window.set_title(Some(title));
        self.window_title.set_text(title);
        for (btn, name) in [
            (&self.back, self.t("Назад (Alt+←)", "Back (Alt+Left)")),
            (
                &self.forward,
                self.t("Вперёд (Alt+→)", "Forward (Alt+Right)"),
            ),
            (
                &self.compact_button,
                self.t(
                    "Свернуть или развернуть меню",
                    "Collapse or expand navigation",
                ),
            ),
        ] {
            btn.set_tooltip_text(Some(name));
            btn.update_property(&[gtk::accessible::Property::Label(name)]);
        }
        for (id, btn, label) in &self.nav {
            if let Some(c) = catalog::category(id) {
                let name = self.tr(c.name);
                label.set_text(name);
                btn.set_tooltip_text(Some(name));
                btn.update_property(&[gtk::accessible::Property::Label(name)]);
            }
        }
        self.crumb_home.set_label(self.t("Настройки", "Settings"));
        self.search.set_placeholder_text(Some(
            self.t("Найти параметр (Ctrl+F)", "Find a setting (Ctrl+F)"),
        ));
        self.search
            .update_property(&[gtk::accessible::Property::Label(
                self.t("Поиск по настройкам", "Search settings"),
            )]);
        self.status("");
        // Cached transaction editors retain the exact GTK subtree, including
        // text selection, pending confirmations, progress and draft. Each panel
        // handles its own captions; only the outer page chrome changes here.
        let mounted = match self.route.borrow().as_str() {
            "nixos" => self.nixos_panel.borrow().as_ref().is_some_and(|p| {
                p.is_visible() && p.parent().is_some_and(|w| w == self.items.active())
            }),
            "installed" => self.apps_panel.borrow().as_ref().is_some_and(|p| {
                p.is_visible() && p.parent().is_some_and(|w| w == self.items.active())
            }),
            _ => false,
        };
        if self.search.text().trim().is_empty()
            && mounted
            && let Some(pg) = catalog::page(&self.route.borrow())
            && let Some(cat) = catalog::category(pg.category)
        {
            self.heading.set_text(self.tr(pg.name));
            self.heading_focus
                .update_property(&[gtk::accessible::Property::Label(self.tr(pg.name))]);
            self.subheading.set_text(self.tr(pg.desc));
            self.crumb.set_label(self.tr(cat.name));
            // The installed-app diagnostic under the cached panel is stateless.
            // Refresh only that sibling; never unparent/reparent the transaction.
            if pg.id == "installed" {
                self.clear_transient_items();
                self.local("installed");
            }
            return;
        }
        self.paint(None);
        let route = self.route.borrow().clone();
        let query = self.search.text();
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            let Some(s) = weak.upgrade() else { return };
            if *s.route.borrow() != route || s.search.text() != query {
                return;
            }
            if in_page {
                let mut item = Some(s.items.active().upcast::<gtk::Widget>());
                for i in path.into_iter().rev() {
                    item = item.and_then(|w| {
                        let mut ch = w.first_child();
                        for _ in 0..i {
                            ch = ch.and_then(|v| v.next_sibling());
                        }
                        ch
                    });
                }
                if let Some(w) = item {
                    w.grab_focus();
                }
            }
            s.scroll.vadjustment().set_value(offset);
        });
    }
    fn resize(&self) {
        let width = self.window.width();
        let v = self.manual_compact.get() || (width > 0 && width < 800);
        self.fit_fields(width);
        if self.compact.replace(v) == v {
            return;
        }
        let had_search_focus = gtk::prelude::GtkWindowExt::focus(&self.window)
            .is_some_and(|w| w == self.search || w.is_ancestor(&self.search));
        let (from, to) = if v {
            (&self.nav_search, &self.compact_search)
        } else {
            (&self.compact_search, &self.nav_search)
        };
        from.remove(&self.search);
        to.append(&self.search);
        self.compact_search.set_visible(v);
        self.nav_search.set_visible(!v);
        self.sidebar.set_size_request(if v { 52 } else { 232 }, -1);
        if had_search_focus {
            self.search.grab_focus();
        }
        for (_, _, l) in &self.nav {
            l.set_visible(!v);
        }
        if v {
            self.window.add_css_class("narrow");
        } else {
            self.window.remove_css_class("narrow");
        }
    }
    fn back(self: &Rc<Self>) {
        if !self.search.text().is_empty() {
            self.search.set_text("");
            return;
        }
        self.step(false);
    }
    fn publish_state(&self) {
        let connector = self
            .window
            .surface()
            .and_then(|surface| surface.display().monitor_at_surface(&surface))
            .and_then(|m| m.connector())
            .map_or(String::new(), |n| n.to_string());
        self.page_state.set_state(
            &(
                self.window.is_mapped(),
                self.route.borrow().to_string(),
                connector,
            )
                .to_variant(),
        );
    }
    fn go(self: &Rc<Self>, id: &str, remember: bool, focus: Option<&'static str>) {
        let id = match mosaic_shell_tools::device_settings::canonical(id) {
            "updates" | "update-check" => "installed",
            other => other,
        };
        let id = if catalog::category(id).is_some() || catalog::page(id).is_some() {
            id
        } else {
            "home"
        };
        if remember
            && self.painted.get()
            && self.route.borrow().as_str() == id
            && self.search.text().is_empty()
            && focus.is_none()
        {
            return;
        }
        let place = self.place();
        if remember && (place.route != id || !place.query.is_empty()) {
            self.history.borrow_mut().push(place);
            if catalog::page(id).is_some() {
                let mut visits = self.visited.borrow_mut();
                let n = visits.entry(id.to_owned()).or_default();
                *n = n.saturating_add(1);
            }
        }
        self.route.replace(id.to_owned());
        self.set_query("");
        self.paint(focus);
        if remember && focus.is_none() {
            self.heading_focus.grab_focus();
        }
        if focus.is_none() {
            self.restore_offset(0.);
        }
    }
    fn place(&self) -> navigation::Place {
        navigation::Place {
            route: self.route.borrow().clone(),
            query: self.search.text().into(),
            top: self.scroll.vadjustment().value(),
        }
    }
    fn set_query(&self, q: &str) {
        self.programmatic_query.set(true);
        self.search.set_text(q);
        self.programmatic_query.set(false);
    }
    fn step(self: &Rc<Self>, forward: bool) {
        let next = if forward {
            self.history.borrow_mut().forward(self.place())
        } else {
            self.history.borrow_mut().back(self.place())
        };
        if let Some(next) = next {
            self.route.replace(next.route);
            self.set_query(&next.query);
            self.paint(None);
            if next.query.is_empty() {
                self.heading_focus.grab_focus();
            } else {
                self.search.grab_focus();
            }
            self.restore_offset(next.top);
        }
    }
    fn restore_offset(self: &Rc<Self>, top: f64) {
        let epoch = self.navigation_token.get();
        let weak = Rc::downgrade(self);
        // GtkStack recomputes the target allocation in the next layout phase.
        let frames = Cell::new(0);
        self.window.add_tick_callback(move |_, _| {
            let Some(s) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if epoch != s.navigation_token.get() {
                return glib::ControlFlow::Break;
            }
            frames.set(frames.get() + 1);
            if frames.get() < 2 {
                return glib::ControlFlow::Continue;
            }
            s.scroll.vadjustment().set_value(top);
            glib::ControlFlow::Break
        });
    }
    /// Transaction controls are constructed lazily, then rooted for their entire
    /// window lifetime. Reparenting an already-realized GtkExpander/Stack editor
    /// creates invalid accessibility-role updates in GTK. Hide cached pages only;
    /// do not remove them, even during search, locale change or dynamic refresh.
    fn clear_transient_items(&self) {
        let nixos = self.nixos_panel.borrow();
        let apps = self.apps_panel.borrow();
        let mut child = self.items.first_child();
        while let Some(w) = child {
            child = w.next_sibling();
            if nixos.as_ref().is_some_and(|p| w == *p) || apps.as_ref().is_some_and(|p| w == *p) {
                continue;
            }
            self.items.remove(&w);
        }
    }
    fn cached_visibility(&self, selected: Option<&str>) {
        for (id, slot) in [
            ("nixos", &self.nixos_panel),
            ("installed", &self.apps_panel),
        ] {
            if let Some(page) = slot.borrow().as_ref() {
                page.set_visible(selected == Some(id));
            }
        }
    }
    fn paint(self: &Rc<Self>, focus: Option<&'static str>) {
        // Move keyboard focus out of the departing widget subtree before unparenting it.
        if gtk::prelude::GtkWindowExt::focus(&self.window)
            .is_some_and(|w| w.is_ancestor(&self.items.active()))
        {
            self.heading_focus.grab_focus();
        }
        self.navigation_token
            .set(self.navigation_token.get().wrapping_add(1));
        self.page_provider.borrow_mut().take();
        self.publish_state();
        let id = self.route.borrow().clone();
        let pg = catalog::page(&id);
        let cat = catalog::category(pg.map_or(id.as_str(), |p| p.category))
            .unwrap_or(&catalog::CATEGORIES[0]);
        let q = self.search.text();
        let searching = !q.trim().is_empty();
        self.cached_visibility((!searching).then_some(id.as_str()));
        let page_id = if searching { ".search" } else { id.as_str() };
        let animate = gtk::Settings::default().is_some_and(|s| s.is_gtk_enable_animations())
            && !self.cfg.borrow().as_ref().is_some_and(|s| {
                fields::value(&s.cfg, "general.reduced_motion").and_then(toml::Value::as_bool)
                    == Some(true)
            });
        self.items
            .stack
            .set_transition_duration(if animate { 190 } else { 0 });
        let reused = self.items.select(
            page_id,
            self.en.get(),
            self.painted_en.replace(self.en.get()),
            &self.bindings,
            self.painted.replace(true),
        );
        let old_drafts = if !reused && !searching {
            route_drafts::collect(&self.items.active())
        } else {
            Vec::new()
        };
        if !reused {
            self.clear_transient_items();
        }
        self.last_search.replace(q.to_string());
        for (cid, btn, _) in &self.nav {
            let current = !searching && *cid == cat.id;
            if current {
                btn.add_css_class("mosaic-selected");
                btn.add_css_class("selected")
            } else {
                btn.remove_css_class("mosaic-selected");
                btn.remove_css_class("selected")
            };
            btn.update_state(&[gtk::accessible::State::Selected(Some(current))]);
        }
        self.rail_mark.select(
            (!searching)
                .then(|| self.nav.iter().find(|(cid, _, _)| *cid == cat.id))
                .flatten()
                .map(|(_, btn, _)| btn),
            animate,
        );
        self.crumb_home.set_visible(searching || id != "home");
        self.crumb.set_visible(!searching && pg.is_some());
        self.crumb_separator.set_visible(!searching && pg.is_some());
        self.back
            .set_sensitive(searching || self.history.borrow().can_back());
        self.forward
            .set_sensitive(self.history.borrow().can_forward());
        if searching {
            self.crumb.set_label(self.t("‹ Настройки", "‹ Settings"));
            self.crumb.set_sensitive(true);
            self.heading
                .set_text(self.t("Результаты поиска", "Search results"));
            self.heading_focus
                .update_property(&[gtk::accessible::Property::Label(
                    self.heading.text().as_str(),
                )]);
            self.subheading.set_text(q.trim());
            self.search_results(&q);
            return;
        }
        self.heading
            .set_text(self.tr(pg.map_or(cat.name, |p| p.name)));
        self.heading_focus
            .update_property(&[gtk::accessible::Property::Label(
                self.heading.text().as_str(),
            )]);
        self.subheading
            .set_text(self.tr(pg.map_or(cat.desc, |p| p.desc)));
        self.crumb.set_sensitive(id != "home");
        let parent_name = if pg.is_some() {
            self.tr(cat.name)
        } else {
            self.t("Настройки", "Settings")
        };
        self.crumb.set_label(parent_name);
        if !reused {
            if id == "home" {
                self.home();
            } else if let Some(pg) = pg {
                self.build_page(pg, None);
            } else {
                for p in catalog::PAGES.iter().filter(|p| p.category == cat.id) {
                    self.link(p.id, self.tr(p.name), self.tr(p.desc), None);
                }
            }
        }
        self.fit_fields(self.window.width());
        self.sync();
        if !reused && !matches!(id.as_str(), "nixos" | "installed") {
            route_drafts::restore(&self.items.active(), self, &old_drafts);
        }
        if let Some(key) = focus {
            self.reveal_setting(key);
        }
    }
    fn reveal_setting(self: &Rc<Self>, key: &'static str) {
        fn locate(node: &gtk::Widget, key: &str) -> Option<gtk::Widget> {
            if node.widget_name() == key {
                return Some(node.clone());
            }
            let mut child = node.first_child();
            while let Some(w) = child {
                if let Some(hit) = locate(&w, key) {
                    return Some(hit);
                }
                child = w.next_sibling();
            }
            None
        }
        let root = self.items.active().upcast::<gtk::Widget>();
        let Some(w) = locate(&root, key).or_else(|| locate(&root, &format!("{key}:fallback")))
        else {
            return;
        };
        let row = {
            let mut node = Some(w.clone());
            let mut found = w.clone();
            while let Some(n) = node {
                if n == root {
                    break;
                }
                if n.has_css_class("settings-field") || n.has_css_class("settings-card") {
                    found = n;
                    break;
                }
                node = n.parent();
            }
            found
        };
        let token = self.navigation_token.get();
        let weak = Rc::downgrade(self);
        let frames = Cell::new(0);
        self.window.add_tick_callback(move |_, _| {
            let Some(s) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if token != s.navigation_token.get() {
                return glib::ControlFlow::Break;
            }
            frames.set(frames.get() + 1);
            if frames.get() < 2 {
                return glib::ControlFlow::Continue;
            }
            if !w.grab_focus() {
                row.set_focusable(true);
                row.grab_focus();
            }
            if let Some(bounds) = row.compute_bounds(&s.scroll) {
                let a = s.scroll.vadjustment();
                a.set_value(a.value() + f64::from(bounds.y()) - 12.);
            }
            row.add_css_class("settings-hit");
            let r = row.downgrade();
            glib::timeout_add_local_once(std::time::Duration::from_millis(1250), move || {
                if let Some(r) = r.upgrade() {
                    r.remove_css_class("settings-hit");
                }
            });
            glib::ControlFlow::Break
        });
    }
    fn search_results(self: &Rc<Self>, q: &str) {
        let mut n = 0;
        for f in fields::FIELDS.iter() {
            let Some(p) = catalog::page(f.page) else {
                continue;
            };
            if catalog::matches(
                q,
                &[
                    f.name.0, f.name.1, f.key, f.desc.0, f.desc.1, p.name.0, p.name.1,
                ],
            ) {
                self.link(
                    f.page,
                    self.tr(f.name),
                    &format!(
                        "{} › {} · {}",
                        self.tr(catalog::category(p.category).unwrap().name),
                        self.tr(p.name),
                        self.tr(f.desc)
                    ),
                    Some(f.key),
                );
                n += 1;
            }
        }
        for f in catalog::DESKTOP_FIELDS {
            let Some(p) = catalog::page(f.page) else {
                continue;
            };
            if catalog::matches(
                q,
                &[
                    f.name.0, f.name.1, f.key, f.desc.0, f.desc.1, p.name.0, p.name.1,
                ],
            ) && catalog::available_schema(f.schema, f.key).is_some()
            {
                let cat = catalog::category(p.category).unwrap();
                self.link(
                    f.page,
                    self.tr(f.name),
                    &format!(
                        "{} › {} · {}",
                        self.tr(cat.name),
                        self.tr(p.name),
                        self.tr(f.desc)
                    ),
                    Some(f.widget),
                );
                n += 1;
            }
        }
        for (page, key, ru, en) in nixos_editor::searchable_options() {
            if catalog::matches(q, &[key, ru, en, "NixOS"]) {
                self.link(page, self.t(ru, en), &format!("NixOS · {key}"), Some(key));
                n += 1;
            }
        }
        for p in catalog::PAGES
            .iter()
            .filter(|p| catalog::page_matches(p, q))
        {
            self.link(
                p.id,
                self.tr(p.name),
                &format!(
                    "{} › {} · {}",
                    self.tr(catalog::category(p.category).unwrap().name),
                    self.tr(p.name),
                    self.tr(p.desc)
                ),
                None,
            );
            n += 1;
        }
        if n == 0 {
            self.items.append(&widgets::text(
                self.t(
                    "Ничего не найдено. Попробуйте другое слово.",
                    "No results. Try a different keyword.",
                ),
                "mosaic-muted",
            ));
        }
    }
    fn link(
        self: &Rc<Self>,
        dest: &'static str,
        name: &str,
        desc: &str,
        focus: Option<&'static str>,
    ) {
        self.items
            .append(&self.destination(dest, name, desc, focus));
    }
    fn destination(
        self: &Rc<Self>,
        dest: &'static str,
        name: &str,
        desc: &str,
        focus: Option<&'static str>,
    ) -> gtk::Button {
        let b = widgets::link(name, desc);
        let weak = Rc::downgrade(self);
        b.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.go(dest, true, focus)
            }
        });
        if let Some(cat) = catalog::page(dest)
            .and_then(|p| catalog::category(p.category))
            .or_else(|| catalog::category(dest))
            && let Some(row) = b.child().and_downcast::<gtk::Box>()
        {
            row.prepend(&gtk::Image::from_icon_name(cat.icon));
        }
        b
    }
}
fn main() -> glib::ExitCode {
    if let Some(code) = display::guard_entry() {
        return code;
    }
    let app = gtk::Application::builder()
        .application_id("org.mosaic.Settings")
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();
    app.add_main_option(
        "page",
        glib::Char::from(0),
        glib::OptionFlags::NONE,
        glib::OptionArg::String,
        "Open settings page",
        Some("ID"),
    );
    app.add_main_option(
        "output",
        glib::Char::from(0),
        glib::OptionFlags::NONE,
        glib::OptionArg::String,
        "Select a connected display for this page",
        Some("CONNECTOR"),
    );
    app.add_main_option(
        "preview-wallpaper",
        glib::Char::from(0),
        glib::OptionFlags::NONE,
        glib::OptionArg::String,
        "Preview a wallpaper without applying it",
        Some("FILE"),
    );
    let active: Rc<RefCell<Option<Rc<Center>>>> = Default::default();
    app.connect_startup(|app| {
        mosaic_design::install(app);
        if let (Some(d), Some(icons)) =
            (gdk::Display::default(), option_env!("MOSAIC_GTK_ICON_DIR"))
        {
            gtk::IconTheme::for_display(&d).add_search_path(icons);
        }
        let css = gtk::CssProvider::new();
        css.load_from_string(include_str!("settings_app/settings.css"));
        if let Some(d) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &d,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
        }
    });
    app.connect_command_line(move |app, cmd| {
        let page = cmd
            .options_dict()
            .lookup::<String>("page")
            .ok()
            .flatten()
            .unwrap_or_else(|| "home".into());
        let old = active.borrow().clone();
        let s = old.unwrap_or_else(|| {
            let s = Center::create(app);
            active.replace(Some(s.clone()));
            s
        });
        let output = cmd
            .options_dict()
            .lookup::<String>("output")
            .ok()
            .flatten()
            .unwrap_or_default();
        s.output_hint.replace(output.clone());
        s.go(&page, false, None);
        s.window.present();
        if let Some(path) = cmd
            .options_dict()
            .lookup::<String>("preview-wallpaper")
            .ok()
            .flatten()
            && let Err(e) = mosaic_shell_tools::wallpaper::preview_in_settings(
                s.window.upcast_ref(),
                &output,
                path.into(),
            )
        {
            s.status(&e);
            return glib::ExitCode::FAILURE;
        }
        glib::ExitCode::SUCCESS
    });
    app.run()
}
