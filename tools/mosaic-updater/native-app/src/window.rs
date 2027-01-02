//! Single main-thread GTK owner. Project reads and Nix queries run off-thread.
mod forms;
mod inventory;
mod manager;
mod preflight;
mod rebase;
mod records;
mod updates;
mod workflow;
use crate::{
    model::{self, Loaded},
    Catalogue,
};
use gtk::{gio, glib, prelude::*};
use mosaic_updater_core::project::Edit;
use mosaic_updater_shell::{routes, Groups, NativeSettings, Overview, Shell};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};
const APP_CSS: &str = "
.system-manager, .system-manager notebook > stack, .system-manager notebook > header, .system-manager notebook tab { background-color:#162029; color:#f8fafc; }
.system-manager button, .system-manager entry, .system-manager searchentry { background-image:none; background-color:#273645; color:#f8fafc; }
.system-manager notebook tab:checked { border-bottom:3px solid #ffc975; }
.system-manager :focus-visible { outline:3px solid #ffc975; outline-offset:-3px; }
.system-manager .manager-card { padding:8px; }
.native-mosaic-apps .rail,.native-mosaic-apps .chrome { padding:8px; }
.native-mosaic-apps .rail button { border-left:3px solid transparent; }
.native-mosaic-apps .rail .current { border-left-color:currentColor; }
.native-mosaic-apps :focus-visible { outline:3px solid currentColor; outline-offset:-3px; }
.native-mosaic-apps .record { padding:8px; }
.native-mosaic-apps .page-title { font-size:1.4em; font-weight:bold; }
";
fn t(ru: &'static str, en: &'static str) -> &'static str {
    if ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_default()
        .to_ascii_lowercase()
        .starts_with("en")
    {
        en
    } else {
        ru
    }
}
fn text(s: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(model::safe(s))
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.)
        .build()
}
fn find<T: IsA<gtk::Widget> + glib::types::StaticType>(
    root: &impl IsA<gtk::Widget>,
    id: &str,
) -> Option<T> {
    let w = root.as_ref();
    if w.widget_name() == format!("mosaic-apps-{id}") {
        return w.clone().downcast::<T>().ok();
    }
    let mut child = w.first_child();
    while let Some(w) = child {
        if let Some(x) = find(&w, id) {
            return Some(x);
        }
        child = w.next_sibling()
    }
    None
}
fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c)
    }
}
struct Data {
    root: PathBuf,
    loaded: Option<Loaded>,
    route: &'static str,
    updates: std::collections::BTreeMap<String, Value>,
    query: String,
    source: Option<String>,
    group_filter: Option<String>,
    result: Option<Result<Value, String>>,
    page: usize,
    inventory_page: usize,
    inventory: Option<Result<Value, String>>,
    advanced: bool,
    theme: String,
}
pub struct Window {
    io: Catalogue,
    manager: RefCell<Option<Rc<manager::Manager>>>,
    modes: gtk::Stack,
    window: gtk::ApplicationWindow,
    shell: Shell,
    body: gtk::Box,
    menu: gtk::MenuButton,
    side: gtk::ScrolledWindow,
    queue: gtk::Button,
    status: gtk::Label,
    data: RefCell<Data>,
    generation: Cell<u64>,
    serial: Cell<u64>,
    view: Cell<u64>,
    closing: Cell<bool>,
    layout_pending: Cell<bool>,
    confirmed_close: Cell<bool>,
    project_busy: Cell<bool>,
    remote_cancel: RefCell<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>>,
    inventory_ticket: Cell<u64>,
    inventory_busy: Cell<bool>,
    query_busy: Cell<bool>,
    query_pending: Cell<bool>,
    debouncer: RefCell<Option<glib::SourceId>>,
}
impl Window {
    pub fn new(app: &gtk::Application, io: Catalogue) -> Rc<Self> {
        let shell: Shell = glib::Object::new();
        let modes = gtk::Stack::builder()
            .hhomogeneous(false)
            .vhomogeneous(false)
            .build();
        modes.add_named(&shell, Some("project"));
        let win = gtk::ApplicationWindow::builder()
            .application(app)
            .title(t("Приложения Mosaic", "Mosaic Applications"))
            .default_width(990)
            .default_height(700)
            .child(&modes)
            .build();
        let w = Rc::new(Self {
            io,
            manager: Default::default(),
            modes,
            body: find(&shell, "content").unwrap(),
            menu: find(&shell, "menu").unwrap(),
            side: find(&shell, "side_scroll").unwrap(),
            queue: find(&shell, "queue_link").unwrap(),
            status: find(&shell, "status").unwrap(),
            window: win,
            shell,
            data: RefCell::new(Data {
                root: PathBuf::new(),
                loaded: None,
                route: "overview",
                updates: Default::default(),
                query: String::new(),
                source: None,
                group_filter: None,
                result: None,
                page: 0,
                inventory_page: 0,
                inventory: None,
                advanced: false,
                theme: "system".into(),
            }),
            generation: Cell::new(0),
            serial: Cell::new(0),
            view: Cell::new(0),
            closing: Cell::new(false),
            layout_pending: Cell::new(false),
            confirmed_close: Cell::new(false),
            project_busy: Cell::new(false),
            remote_cancel: Default::default(),
            inventory_ticket: Cell::new(0),
            inventory_busy: Cell::new(false),
            query_busy: Cell::new(false),
            query_pending: Cell::new(false),
            debouncer: Default::default(),
        });
        let back = gtk::Button::with_label(t("К приложениям", "Applications"));
        back.update_property(&[gtk::accessible::Property::Label(t(
            "Вернуться к системным приложениям",
            "Return to system applications",
        ))]);
        if let Some(toolbar) = w.queue.parent().and_downcast::<gtk::Box>() {
            toolbar.prepend(&back)
        }
        let weak = Rc::downgrade(&w);
        back.connect_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                w.show_system()
            }
        });
        for (i, key) in ["system-catalog", "system-installed", "system-updates"]
            .into_iter()
            .enumerate()
        {
            let a = gio::SimpleAction::new(key, None);
            let weak = Rc::downgrade(&w);
            a.connect_activate(move |_, _| {
                if let Some(w) = weak.upgrade() {
                    w.show_system();
                    if let Some(m) = w.manager.borrow().as_ref() {
                        m.select(i as u32)
                    }
                }
            });
            w.window.add_action(&a);
            app.set_accels_for_action(&format!("win.{key}"), &[&format!("<Alt>{}", i + 1)]);
        }
        w.window.add_css_class("native-mosaic-apps");
        let provider = gtk::CssProvider::new();
        provider.load_from_string(APP_CSS);
        gtk::style_context_add_provider_for_display(
            &gtk::prelude::WidgetExt::display(&w.window),
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        for (key, _) in routes() {
            let action = gio::SimpleAction::new(key, None);
            let owner = Rc::downgrade(&w);
            action.connect_activate(move |_, _| {
                if let Some(w) = owner.upgrade() {
                    if w.modes.visible_child_name().as_deref() == Some("system") {
                        if let Some(m) = w.manager.borrow().as_ref() {
                            match key {
                                "overview" => m.select(0),
                                "changes" => m.show_queue(),
                                _ => {}
                            }
                        }
                        return;
                    }
                    w.navigate(key)
                }
            });
            w.window.add_action(&action);
        }
        let a = gio::SimpleAction::new("search", None);
        let owner = Rc::downgrade(&w);
        a.connect_activate(move |_, _| {
            if let Some(w) = owner.upgrade() {
                if w.modes.visible_child_name().as_deref() == Some("system") {
                    if let Some(m) = w.manager.borrow().as_ref() {
                        m.search.grab_focus();
                    }
                    return;
                }
                w.navigate("catalog");
                if let Some(e) = find::<gtk::Entry>(&w.body, "search") {
                    e.grab_focus();
                }
            }
        });
        w.window.add_action(&a);
        for (name, accel) in [
            ("win.search", "<Primary>f"),
            ("win.changes", "<Primary>Return"),
            ("win.overview", "<Alt>Home"),
        ] {
            app.set_accels_for_action(name, &[accel]);
        }
        let owner = Rc::downgrade(&w);
        w.window.connect_realize(move |win| {
            if let Some(surface) = win.surface() {
                let weak = owner.clone();
                surface.connect_width_notify(move |_| {
                    if let Some(w) = weak.upgrade() {
                        w.queue_resize();
                    }
                });
                if let Some(w) = owner.upgrade() {
                    w.queue_resize();
                }
            }
        });
        let weak = Rc::downgrade(&w);
        let recalc = move || {
            if let Some(w) = weak.upgrade() {
                w.queue_resize();
            }
        };
        let rescale = recalc.clone();
        w.window.connect_scale_factor_notify(move |_| rescale());
        if let Some(settings) = gtk::Settings::default() {
            let font = recalc.clone();
            let f = settings.connect_gtk_font_name_notify(move |_| font());
            let dpi = settings.connect_gtk_xft_dpi_notify(move |_| recalc());
            let handlers = RefCell::new(Some((f, dpi)));
            w.window.connect_destroy(move |_| {
                if let Some((f, dpi)) = handlers.take() {
                    settings.disconnect(f);
                    settings.disconnect(dpi);
                }
            });
        }
        let owner = Rc::downgrade(&w);
        w.window.connect_close_request(move |_| {
            let Some(w) = owner.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if w.project_busy.get() {
                w.say(t(
                    "Дождитесь окончания операции с проектом.",
                    "Wait for the project operation to finish.",
                ));
                return glib::Propagation::Stop;
            }
            if !w.confirmed_close.get() && w.dirty() {
                w.ask(
                    t(
                        "Закрыть проект с несохранёнными изменениями?",
                        "Close the project with unsaved changes?",
                    ),
                    |w| {
                        w.confirmed_close.set(true);
                        w.window.close();
                    },
                );
                return glib::Propagation::Stop;
            }
            if let Some(t) = w.remote_cancel.take() {
                t.store(true, std::sync::atomic::Ordering::Release);
            }
            w.closing.set(true);
            w.generation.set(w.generation.get() + 1);
            glib::Propagation::Proceed
        });
        w.render();
        w
    }
    /// Default desktop launch uses the service, not an implicit writable home project.
    pub fn show_system(self: &Rc<Self>) {
        if self.project_busy.get() {
            return;
        }
        let create = self.manager.borrow().is_none();
        if create {
            let m = manager::Manager::new(self);
            self.modes.add_named(&m.root, Some("system"));
            self.manager.replace(Some(m.clone()));
            self.modes.set_visible_child_name("system");
            m.start();
        } else {
            self.modes.set_visible_child_name("system");
        }
    }
    pub fn show_project(self: &Rc<Self>, route: &'static str) {
        self.modes.set_visible_child_name("project");
        self.navigate(route)
    }
    pub fn present(&self) {
        self.window.present()
    }
    fn queue_resize(self: &Rc<Self>) {
        // Surface width and font changes can occur during GTK layout. Defer
        // changes to width requests/visibility and coalesce the latest state.
        if self.closing.get() || self.layout_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(w) = weak.upgrade() {
                w.layout_pending.set(false);
                if !w.closing.get() {
                    if let Some(surface) = w.window.surface() {
                        w.resize(surface.width());
                    }
                }
            }
        });
    }
    fn resize(&self, width: i32) {
        let sidebar: gtk::Box = find(&self.shell, "sidebar").unwrap();
        let rail = 220.max(
            sidebar.measure(gtk::Orientation::Horizontal, -1).1
                + self
                    .side
                    .vscrollbar()
                    .measure(gtk::Orientation::Horizontal, -1)
                    .1,
        );
        if self.side.min_content_width() != rail {
            self.side.set_min_content_width(rail);
        }
        // GTK_POLICY_NEVER skips min-content-width in horizontal measure.
        // Set the widget's real minimum as well, even after it was hidden.
        if self.side.width_request() != rail {
            self.side.set_width_request(rail);
        }
        let compact = width < rail + 540;
        let focus = gtk::prelude::GtkWindowExt::focus(&self.window);
        if self.side.is_visible() == compact {
            let nav = focus.as_ref().is_some_and(|f| f.is_ancestor(&sidebar));
            let menu = focus.as_ref().is_some_and(|f| {
                f == self.menu.upcast_ref::<gtk::Widget>() || f.is_ancestor(&self.menu)
            });
            self.side.set_visible(!compact);
            self.menu.set_visible(compact);
            if nav && compact {
                self.menu.grab_focus();
            } else if menu && !compact {
                if let Some(b) =
                    find::<gtk::Button>(&self.shell, &format!("nav-{}", self.data.borrow().route))
                {
                    b.grab_focus();
                }
            }
        } else {
            self.menu.set_visible(compact)
        }
    }
    fn dirty(&self) -> bool {
        self.data
            .borrow()
            .loaded
            .as_ref()
            .is_some_and(|l| !l.project.changes().is_empty())
    }
    fn say(&self, s: &str) {
        self.status.set_text(&model::safe(s));
        self.status
            .announce(&model::safe(s), gtk::AccessibleAnnouncementPriority::Medium);
    }
    fn ask(self: &Rc<Self>, title: &str, accept: impl FnOnce(&Rc<Self>) + 'static) {
        let view = self.view.get();
        let owner = Rc::downgrade(self);
        let dlg = gtk::AlertDialog::builder()
            .modal(true)
            .message(title)
            .buttons([t("Отмена", "Cancel"), t("Продолжить", "Continue")])
            .default_button(0)
            .cancel_button(0)
            .build();
        dlg.choose(Some(&self.window), gio::Cancellable::NONE, move |answer| {
            if matches!(answer, Ok(1)) {
                if let Some(w) = owner
                    .upgrade()
                    .filter(|w| !w.closing.get() && w.view.get() == view)
                {
                    accept(&w);
                }
            }
        });
    }
    fn button(self: &Rc<Self>, parent: &gtk::Box, title: &str, f: impl Fn(&Rc<Self>) + 'static) {
        let b = gtk::Button::with_label(title);
        let view = self.view.get();
        let weak = Rc::downgrade(self);
        b.connect_clicked(move |_| {
            if let Some(w) = weak
                .upgrade()
                .filter(|w| w.view.get() == view && !w.closing.get())
            {
                f(&w)
            }
        });
        parent.append(&b);
    }
    fn live(self: &Rc<Self>) -> impl Fn() -> Option<Rc<Self>> {
        let weak = Rc::downgrade(self);
        let view = self.view.get();
        move || {
            weak.upgrade()
                .filter(|w| !w.closing.get() && w.view.get() == view)
        }
    }
    pub fn open(self: &Rc<Self>, path: PathBuf) {
        if self.project_busy.get() {
            self.say(t(
                "Операция с проектом продолжается.",
                "A project operation is in progress.",
            ));
            return;
        }
        if self.dirty() {
            self.say(t(
                "Сначала отмените или сохраните очередь.",
                "Save or discard the current queue first.",
            ));
            return;
        }
        let root = path;
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        {
            let mut d = self.data.borrow_mut();
            d.root = root.clone();
            if let Some(t) = self.remote_cancel.take() {
                t.store(true, std::sync::atomic::Ordering::Release);
            }
            d.updates.clear();
            d.inventory_page = 0;
            d.inventory = None;
            d.loaded = None;
            d.query.clear();
            d.result = None;
            d.source = None;
            d.group_filter = None;
            d.page = 0;
        }
        self.serial.set(self.serial.get() + 1);
        self.query_pending.set(false);
        self.render();
        self.say(t("Открываю проект…", "Opening project…"));
        let owner = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                crate::location::project(&root).and_then(|resolved| model::load(&resolved))
            })
            .await;
            if let Some(w) = owner
                .upgrade()
                .filter(|w| w.generation.get() == generation && !w.closing.get())
            {
                match result {
                    Ok(Ok(load)) => {
                        {
                            let mut d = w.data.borrow_mut();
                            d.root = load.root.clone();
                            d.loaded = Some(load);
                        }
                        w.say(t(
                            "Проект открыт. Файлы не изменены.",
                            "Project open. No files changed.",
                        ));
                    }
                    Ok(Err(e)) => w.say(&e),
                    Err(_) => w.say(t("Ошибка фоновой задачи", "Background task failed")),
                };
                w.render();
            }
        });
    }
    fn navigate(self: &Rc<Self>, key: &'static str) {
        if self.project_busy.get() {
            return;
        }
        self.data.borrow_mut().route = key;
        self.render();
        let s: gtk::ScrolledWindow = find(&self.shell, "scroll").unwrap();
        s.vadjustment().set_value(0.0);
    }
    fn mutate(self: &Rc<Self>, edit: Edit) {
        self.edit(move |p| p.apply(edit).map(|_| ()));
    }
    fn render(self: &Rc<Self>) {
        self.view.set(self.view.get() + 1);
        clear(&self.body);
        let d = self.data.borrow();
        let route = d.route;
        for (key, caption) in routes() {
            let b: gtk::Button = find(&self.shell, &format!("nav-{key}")).unwrap();
            if key == route {
                b.add_css_class("current");
                let title = text(caption);
                title.add_css_class("page-title");
                self.body.append(&title);
            } else {
                b.remove_css_class("current");
            }
        }
        let n = d.loaded.as_ref().map_or(0, |l| l.project.changes().len());
        let caption = format!("{} · {n}", t("Изменения", "Changes"));
        self.queue.set_label(&caption);
        self.queue
            .update_property(&[gtk::accessible::Property::Label(&caption)]);
        let root = d.root.clone();
        let loaded = d.loaded.as_ref();
        if let Some(l) = loaded {
            self.recovery_banner(&l.recovery);
        }
        match route {
            "overview" => {
                let p: Overview = glib::Object::builder()
                    .property("project-folder", root.to_string_lossy().as_ref())
                    .build();
                for (intent, route) in [
                    ("find-application", "catalog"),
                    ("check-updates", "updates"),
                    ("open-history", "history"),
                ] {
                    let live = self.live();
                    p.connect_local(intent, false, move |_| {
                        if let Some(w) = live() {
                            w.navigate(route)
                        }
                        None
                    });
                }
                self.body.append(&p);
            }
            "settings" => {
                let channels: glib::StrV = loaded
                    .map(|l| l.channels.clone())
                    .unwrap_or_default()
                    .into();
                let p: NativeSettings = glib::Object::builder()
                    .property("project-folder", root.to_string_lossy().as_ref())
                    .property("has-model", loaded.is_some())
                    .property("source-options", channels)
                    .property("default-source", d.source.as_deref().unwrap_or("stable"))
                    .property("theme-mode", &d.theme)
                    .property("advanced", d.advanced)
                    .build();
                let live = self.live();
                p.connect_local("open-project", false, move |a| {
                    if let (Some(w), Ok(path)) = (live(), a[1].get::<String>()) {
                        w.open(path.into())
                    }
                    None
                });
                let live = self.live();
                p.connect_local("choose-directory", false, move |_| {
                    if let Some(w) = live() {
                        let cb = w.live();
                        gtk::FileDialog::new().select_folder(
                            Some(&w.window),
                            gio::Cancellable::NONE,
                            move |r| {
                                if let (Some(w), Ok(file)) = (cb(), r) {
                                    if let Some(path) = file.path() {
                                        w.open(path)
                                    }
                                }
                            },
                        );
                    }
                    None
                });
                let live = self.live();
                p.connect_local("use-preferences", false, move |a| {
                    if let Some(w) = live() {
                        if let (Ok(src), Ok(mode), Ok(adv)) = (
                            a[1].get::<String>(),
                            a[2].get::<String>(),
                            a[3].get::<bool>(),
                        ) {
                            if matches!(mode.as_str(), "system" | "light" | "dark")
                                && w.data.borrow().loaded.as_ref().is_some_and(|l| {
                                    l.channels.contains(&src)
                                        || l.channels.is_empty() && src.is_empty()
                                })
                            {
                                {
                                    let mut d = w.data.borrow_mut();
                                    d.source = (!src.is_empty()).then_some(src);
                                    d.theme = mode.clone();
                                    d.advanced = adv;
                                }
                                if let Some(settings) = gtk::Settings::default() {
                                    if mode == "system" {
                                        settings.reset_property("gtk-interface-color-scheme");
                                    } else {
                                        settings.set_gtk_interface_color_scheme(
                                            if mode == "dark" {
                                                gtk::InterfaceColorScheme::Dark
                                            } else {
                                                gtk::InterfaceColorScheme::Light
                                            },
                                        );
                                    }
                                }
                                w.say(t(
                                    "Параметры окна обновлены.",
                                    "Window preferences updated.",
                                ));
                            }
                        }
                    }
                    None
                });
                let live = self.live();
                p.connect_local("clear-search-cache", false, move |_| {
                    if let Some(w) = live() {
                        w.serial.set(w.serial.get() + 1);
                        w.data.borrow_mut().result = None;
                        w.say(t("Результаты поиска очищены.", "Search results cleared."));
                    }
                    None
                });
                self.body.append(&p);
            }
            _ if loaded.is_none() => self.body.append(&text(t(
                "Откройте проект в настройках.",
                "Open a project in Settings.",
            ))),
            "catalog" => self.catalog_page(&d),
            "mine" => self.mine_page(&d),
            "groups" => {
                let l = loaded.unwrap();
                match model::group_cells(l.project.document()) {
                    Ok(rows) => {
                        let cells: glib::StrV = rows.into();
                        let modules = |k: &str| {
                            l.project
                                .document()
                                .get(k)
                                .map(|v| format!("{v:#}"))
                                .unwrap_or_default()
                        };
                        let p: Groups = glib::Object::builder()
                            .property("records", cells)
                            .property("modules-text", modules("modules"))
                            .property("desktop-modules-text", modules("desktopModules"))
                            .build();
                        let live = self.live();
                        p.connect_local("rename-group", false, move |a| {
                            if let (Some(w), Ok(old), Ok(new)) = (live(), a[1].get(), a[2].get()) {
                                w.mutate(Edit::RenameGroup { old, new })
                            }
                            None
                        });
                        self.body.append(&p);
                    }
                    Err(e) => self.body.append(&text(&e)),
                }
            }
            "sources" => self.sources(loaded.unwrap()),
            "changes" => {
                let l = loaded.unwrap();
                for c in l.project.changes() {
                    let exp = gtk::Expander::new(Some(&model::safe(&c.path.join(" / "))));
                    let fmt = |v: Option<Value>| {
                        v.map(|v| format!("{v:#}")).unwrap_or_else(|| "∅".into())
                    };
                    exp.set_child(Some(&text(&format!(
                        "{}\n→\n{}",
                        fmt(c.before),
                        fmt(c.after)
                    ))));
                    self.body.append(&exp);
                }
                if n == 0 {
                    self.body
                        .append(&text(t("Очередь пуста.", "The queue is empty.")))
                } else {
                    self.button(
                        &self.body,
                        t("Отменить последнее изменение", "Undo last change"),
                        |w| {
                            w.edit(|p| {
                                p.undo();
                                Ok(())
                            })
                        },
                    );
                    self.button(
                        &self.body,
                        t("Отменить всю очередь", "Discard all changes"),
                        |w| {
                            w.ask(
                                t("Отменить всю очередь?", "Discard all changes?"),
                                |w| {
                                    w.edit(|p| {
                                        p.reset();
                                        Ok(())
                                    })
                                },
                            )
                        },
                    );
                    self.button(
                        &self.body,
                        t(
                            "Проверить и сохранить файл проекта…",
                            "Review and save project file…",
                        ),
                        |w| w.save_review(),
                    );
                }
                self.button(
                    &self.body,
                    t(
                        "Перечитать файл и согласовать очередь…",
                        "Reread file and reconcile queue…",
                    ),
                    |w| w.reload_queue(),
                );
                self.preflight_controls(l);
                self.body.append(&text(t(
                    "Сохранение меняет только файл проекта. Система не активируется.",
                    "Saving changes only the project file. The system is not activated.",
                )));
            }
            "updates" => self.updates_page(&d),
            "history" => self.history_page(loaded.unwrap()),
            _ => {}
        }
    }
}
impl Window {
    fn record(self: &Rc<Self>, key: String, v: Value) {
        self.record_evidence(key, v, None);
    }
    fn record_evidence(self: &Rc<Self>, key: String, v: Value, evidence: Option<(String, Value)>) {
        // A selected record, unlike an installation on this machine, has a stable
        // manifest key. Parent the sheet and invalidate it after any view change.
        let dlg = gtk::Window::builder()
            .transient_for(&self.window)
            .modal(true)
            .title(&key)
            .default_width(520)
            .default_height(420)
            .build();
        let scroll = gtk::ScrolledWindow::new();
        let box_ = gtk::Box::new(gtk::Orientation::Vertical, 8);
        scroll.set_child(Some(&box_));
        dlg.set_widget_name("mosaic-apps-project-editor");
        dlg.set_child(Some(&scroll));
        box_.append(&text(&format!("{v:#}")));
        let old = self
            .data
            .borrow()
            .loaded
            .as_ref()
            .and_then(|l| l.saved["applications"].get(&key).cloned());
        let meta = evidence.as_ref().map(|(_, r)| r);
        let unknown = t("неизвестно", "unknown");
        box_.prepend(&text(&format!(
            "{}: {}\n{}: {}",
            t("Активная версия", "Active version"),
            meta.and_then(|m| m["version"].as_str()).unwrap_or(unknown),
            t("В проекте", "In project"),
            meta.and_then(|m| m["configured_version"].as_str())
                .or_else(|| old.as_ref().and_then(|r| r["expectedVersion"]
                    .as_str()
                    .or_else(|| r["version"].as_str())))
                .unwrap_or(unknown)
        )));
        if let Some((_, r)) = &evidence {
            if r["active"] == true {
                if let Some((section, _)) = &evidence {
                    self.launch_controls(&box_, section, &key, r);
                }
            }
            if let Some(e) = r["diagnostic"].as_str() {
                box_.append(&text(e));
            }
            let info = gtk::Expander::new(Some(t("Подтверждение состояния", "Status evidence")));
            let label = text(&format!("{r:#}"));
            label.set_selectable(true);
            info.set_child(Some(&label));
            box_.append(&info);
        }
        if self.data.borrow().advanced {
            self.data_forms(&box_, &key, &v);
        }
        if model::is_package(&v) {
            self.package_controls(&box_, &key, &v);
        }
        if v["type"] == "selection" || v.get("channelOverride").is_some() {
            for channel in ["stable", "unstable"] {
                let k = key.clone();
                self.button(
                    &box_,
                    &format!("{} · {channel}", t("Выбор канала", "Channel override")),
                    move |w| {
                        w.mutate(Edit::SetChoice {
                            key: k.clone(),
                            source: channel.into(),
                        })
                    },
                );
            }
            let k = key.clone();
            self.button(
                &box_,
                t("Сбросить выбор канала", "Reset channel override"),
                move |w| w.mutate(Edit::ResetChoice { key: k.clone() }),
            );
            if v["type"] == "selection" {
                let group = gtk::Entry::new();
                group.update_property(&[gtk::accessible::Property::Label(t("Группа", "Group"))]);
                box_.append(&group);
                let k = key.clone();
                self.button(
                    &box_,
                    t("Преобразовать в пакет", "Promote to package"),
                    move |w| {
                        w.mutate(Edit::PromoteChoice {
                            key: k.clone(),
                            group: group.text().trim().to_owned(),
                        })
                    },
                );
            }
        }
        if matches!(
            v["type"].as_str(),
            Some(
                "package"
                    | "github"
                    | "appimageOverride"
                    | "archive"
                    | "fetchzip"
                    | "tarball"
                    | "sourceOverride"
                    | "binaryRecipe"
            )
        ) {
            let wdlg = dlg.downgrade();
            let k = key.clone();
            self.button(
                &box_,
                t("Удалить запись из проекта…", "Queue removal from project…"),
                move |w| {
                    if let Some(d) = wdlg.upgrade() {
                        d.close();
                    }
                    let k = k.clone();
                    w.ask(
                        &format!("{}: {}", t("В очередь на удаление", "Queue removal"), k),
                        move |w| w.mutate(Edit::RemovePackage { key: k.clone() }),
                    );
                },
            );
        }
        dlg.present();
    }
    fn catalog_page(self: &Rc<Self>, d: &Data) {
        let entry = gtk::Entry::builder()
            .placeholder_text(t("Поиск по закреплённым каналам", "Search pinned channels"))
            .text(&d.query)
            .build();
        entry.set_widget_name("mosaic-apps-search");
        entry.update_property(&[gtk::accessible::Property::Label(t(
            "Поиск приложений",
            "Application search",
        ))]);
        self.body.append(&entry);
        let owner = self.live();
        entry.connect_changed(move |e| {
            if let Some(w) = owner() {
                w.change_query(e.text().to_string())
            }
        });
        let live = self.live();
        entry.connect_activate(move |_| {
            if let Some(w) = live() {
                if let Some(t) = w.debouncer.borrow_mut().take() {
                    t.remove();
                }
                w.start_query();
            }
        });
        let l = d.loaded.as_ref().unwrap();
        let mut ids = vec![None, Some(String::new())];
        ids.extend(
            model::groups(l.project.document())
                .into_iter()
                .map(|g| Some(g.to_string())),
        );
        let captions = ids
            .iter()
            .map(|g| match g.as_deref() {
                None => t("Все группы", "All groups").into(),
                Some("") => t("Без группы", "Ungrouped").into(),
                Some(s) => model::safe(s),
            })
            .collect::<Vec<_>>();
        let names = captions.iter().map(String::as_str).collect::<Vec<_>>();
        let group = gtk::DropDown::from_strings(&names);
        group.set_widget_name("mosaic-apps-group-filter");
        group.update_property(&[gtk::accessible::Property::Label(t(
            "Группа результатов",
            "Result group",
        ))]);
        group.set_selected(ids.iter().position(|v| v == &d.group_filter).unwrap_or(0) as u32);
        let live = self.live();
        group.connect_selected_notify(move |g| {
            if let Some(w) = live() {
                if let Some(id) = ids.get(g.selected() as usize) {
                    w.data.borrow_mut().group_filter = id.clone();
                    w.refresh_results()
                }
            }
        });
        self.body.append(&group);
        let results = gtk::Box::new(gtk::Orientation::Vertical, 6);
        results.set_widget_name("mosaic-apps-results");
        self.body.append(&results);
        self.paint_results(&results, d);
    }
    fn change_query(self: &Rc<Self>, q: String) {
        {
            let mut d = self.data.borrow_mut();
            d.query = q;
            d.result = None;
            d.page = 0;
        }
        self.serial.set(self.serial.get() + 1);
        if let Some(id) = self.debouncer.borrow_mut().take() {
            id.remove();
        }
        self.refresh_results();
        if self.data.borrow().query.trim().is_empty() {
            self.query_pending.set(false);
            return;
        }
        let owner = Rc::downgrade(self);
        self.debouncer.replace(Some(glib::timeout_add_local_once(
            std::time::Duration::from_millis(250),
            move || {
                if let Some(w) = owner.upgrade() {
                    w.debouncer.borrow_mut().take();
                    w.start_query();
                }
            },
        )));
    }
    fn start_query(self: &Rc<Self>) {
        if self.closing.get()
            || self.data.borrow().route != "catalog"
            || self.data.borrow().query.trim().is_empty()
        {
            return;
        }
        if self.query_busy.replace(true) {
            self.query_pending.set(true);
            return;
        }
        let (root, q, source, offset) = {
            let d = self.data.borrow();
            (d.root.clone(), d.query.clone(), d.source.clone(), d.page)
        };
        let io = self.io;
        let seq = self.serial.get();
        let epoch = self.generation.get();
        self.refresh_results();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let r =
                gio::spawn_blocking(move || (io.page)(&root, &q, source.as_deref(), offset, 24))
                    .await;
            if let Some(w) = weak.upgrade().filter(|w| !w.closing.get()) {
                w.query_busy.set(false);
                if w.generation.get() == epoch && w.serial.get() == seq {
                    w.data.borrow_mut().result = Some(r.unwrap_or_else(|_| {
                        Err(t("Ошибка фоновой задачи", "Background task failed").to_string())
                    }));
                    w.refresh_results();
                }
                if w.query_pending.replace(false) {
                    w.start_query();
                }
            }
        });
    }
    fn refresh_results(self: &Rc<Self>) {
        if self.data.borrow().route == "catalog" {
            if let Some(b) = find::<gtk::Box>(&self.body, "results") {
                clear(&b);
                self.paint_results(&b, &self.data.borrow());
            }
        }
    }
    fn paint_results(self: &Rc<Self>, b: &gtk::Box, d: &Data) {
        if d.query.trim().is_empty() {
            b.append(&text(t(
                "Введите имя пакета, например vlc.",
                "Search for a package, for example vlc.",
            )));
            return;
        }
        let Some(r) = &d.result else {
            b.append(&text(t("Поиск…", "Searching…")));
            return;
        };
        let rows = match r {
            Ok(v) => v,
            Err(e) => {
                b.append(&text(&format!(
                    "{}: {e}",
                    t("Ошибка источника", "Source error")
                )));
                return;
            }
        };
        let Some(entries) = rows["rows"].as_array() else {
            b.append(&text(t(
                "Недопустимый ответ источника",
                "Invalid source response",
            )));
            return;
        };
        let visible = entries
            .iter()
            .filter(|r| {
                r["attribute"].as_str().is_some_and(|k| {
                    d.loaded.as_ref().is_some_and(|l| {
                        model::filter_allows(l.project.document(), k, d.group_filter.as_deref())
                    })
                })
            })
            .collect::<Vec<_>>();
        if visible.is_empty() {
            b.append(&text(t(
                "В этой группе на странице нет совпадений.",
                "No matches in this group on this page.",
            )));
        }
        for row in visible {
            let Some(key) = row["attribute"].as_str() else {
                continue;
            };
            let versions = row["versions"].as_object();
            let key = key.to_owned();
            let body = versions
                .into_iter()
                .flatten()
                .map(|(src, v)| format!("{src}: {}", v.as_str().unwrap_or("—")))
                .collect::<Vec<_>>()
                .join(" · ");
            let chosen = d
                .source
                .as_deref()
                .filter(|s| versions.is_some_and(|x| x.contains_key(*s)))
                .or_else(|| row["preferred"].as_str());
            if let Some(src) = chosen {
                let src = src.to_owned();
                let q = self.serial.get();
                self.button(b, &format!("{key} · {body}"), move |w| {
                    if w.serial.get() == q {
                        w.catalog_card(key.clone(), src.clone())
                    }
                });
            } else {
                b.append(&text(&format!("{key} · {body}")));
            }
        }
        if let Some(n) = rows["next_offset"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
        {
            let seq = self.serial.get();
            self.button(
                b,
                t("Следующая страница", "Next page"),
                move |w| {
                    if w.serial.get() == seq && !w.query_busy.get() {
                        w.serial.set(seq + 1);
                        let mut d = w.data.borrow_mut();
                        d.page = n;
                        d.result = None;
                        drop(d);
                        w.start_query();
                    }
                },
            );
        }
        if d.page > 0 {
            let seq = self.serial.get();
            self.button(b, t("Назад", "Previous"), move |w| {
                if w.serial.get() == seq && !w.query_busy.get() {
                    w.serial.set(seq + 1);
                    let mut d = w.data.borrow_mut();
                    d.page = d.page.saturating_sub(24);
                    d.result = None;
                    drop(d);
                    w.start_query();
                }
            });
        }
    }
    fn catalog_card(self: &Rc<Self>, key: String, source: String) {
        let io = self.io;
        let root = self.data.borrow().root.clone();
        let view = self.view.get();
        let seq = self.serial.get();
        let owner = Rc::downgrade(self);
        if self.query_busy.replace(true) {
            return;
        }
        let name = key.clone();
        let src = source.clone();
        glib::spawn_future_local(async move {
            let res = gio::spawn_blocking(move || (io.card)(&root, &name, &src)).await;
            if let Some(w) = owner.upgrade() {
                w.query_busy.set(false);
                if w.query_pending.replace(false) {
                    w.start_query();
                }
                if w.closing.get() || w.view.get() != view || w.serial.get() != seq {
                    return;
                }
                match res {
                    Ok(Ok(card)) => w.show_card(key, source, card),
                    Ok(Err(e)) => w.say(&e),
                    Err(_) => w.say(t("Ошибка фоновой задачи", "Background task failed")),
                }
            }
        });
    }
    fn show_card(self: &Rc<Self>, key: String, source: String, card: Value) {
        let dlg = gtk::Window::builder()
            .transient_for(&self.window)
            .modal(true)
            .title(&key)
            .default_width(480)
            .default_height(360)
            .build();
        let b = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&b));
        dlg.set_widget_name("mosaic-apps-project-editor");
        dlg.set_child(Some(&scroll));
        b.append(&text(&format!("{card:#}")));
        let records = self
            .data
            .borrow()
            .loaded
            .as_ref()
            .map(|l| {
                l.project.document()["applications"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, r)| {
                        k.as_str() == key
                            || (model::is_package(r)
                                && r["attribute"].as_str().unwrap_or(k.as_str()) == key)
                    })
                    .map(|(k, r)| (k.clone(), r.clone()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let channels = self
            .data
            .borrow()
            .loaded
            .as_ref()
            .map(|l| l.channels.clone())
            .unwrap_or_default();
        for other in channels.into_iter().filter(|s| s != &source) {
            let weak = dlg.downgrade();
            let k = key.clone();
            self.button(
                &b,
                &format!("{} · {other}", t("Сверить источник", "Check source")),
                move |w| {
                    if let Some(d) = weak.upgrade() {
                        d.close()
                    }
                    w.catalog_card(k.clone(), other.clone())
                },
            );
        }
        let missing = records.is_empty();
        for (k, v) in records {
            let weak = dlg.downgrade();
            self.button(
                &b,
                &format!("{}: {k}", t("Запись проекта", "Project entry")),
                move |w| {
                    if let Some(d) = weak.upgrade() {
                        d.close()
                    }
                    w.record(k.clone(), v.clone());
                },
            );
        }
        if card["protected"] == true {
            b.append(&text(t(
                "Закреплённая сборка: изменение через каталог запрещено.",
                "Protected assembly: changes through the catalog are disabled.",
            )));
        }
        if missing && card["available"] == true && card["protected"] == false {
            let entry = gtk::Entry::builder()
                .placeholder_text(t("Группа", "Group"))
                .build();
            entry.update_property(&[gtk::accessible::Property::Label(t("Группа", "Group"))]);
            b.append(&entry);
            let weak = dlg.downgrade();
            self.button(
                &b,
                t("Добавить в очередь", "Queue addition"),
                move |w| {
                    let group = entry.text().to_string();
                    if let Some(d) = weak.upgrade() {
                        d.close();
                    }
                    w.mutate(Edit::AddPackage {
                        key: key.clone(),
                        source: source.clone(),
                        group,
                    });
                },
            );
        }
        dlg.present();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::Path,
        sync::atomic::{AtomicUsize, Ordering},
        time::{Duration, Instant},
    };
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    fn page(_: &Path, q: &str, _: Option<&str>, _: usize, _: usize) -> Result<Value, String> {
        CALLS.fetch_add(1, Ordering::Relaxed);
        Ok(
            serde_json::json!({"next_offset":null,"rows":[{"attribute":q,"preferred":"stable","versions":{"stable":"1"}}]}),
        )
    }
    fn card(_: &Path, key: &str, src: &str) -> Result<Value, String> {
        Ok(serde_json::json!({"attribute":key,"source":src,"available":true}))
    }
    fn wait_for_gui(mut f: impl FnMut() -> bool) -> bool {
        let t = Instant::now();
        let c = glib::MainContext::default();
        while t.elapsed() < Duration::from_secs(8) {
            while c.pending() && t.elapsed() < Duration::from_secs(8) {
                c.iteration(false);
            }
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5))
        }
        false
    }
    fn spin(f: impl FnMut() -> bool) {
        assert!(wait_for_gui(f), "Timed out waiting for GUI state");
    }

    fn exact_image_node(
        image: &gtk::gdk::Paintable,
        intrinsic: (i32, i32),
        requested: (i32, i32),
    ) -> Option<gtk::gsk::RenderNode> {
        if (image.intrinsic_width(), image.intrinsic_height()) != intrinsic
            || intrinsic.0 <= 0
            || intrinsic.1 <= 0
        {
            return None;
        }
        // GtkSnapshot is a non-widget GObject. This constructor also allows
        // the actual GdkPaintable regression below to run without a display.
        let snapshot: gtk::Snapshot = glib::Object::new();
        image.snapshot(&snapshot, f64::from(requested.0), f64::from(requested.1));
        snapshot
            .to_node()
            .filter(|n| n.bounds().width() > 0. && n.bounds().height() > 0.)
    }

    fn fresh_window_frame(
        window: &gtk::ApplicationWindow,
        width: i32,
        height: i32,
        case: &str,
    ) -> gtk::gsk::RenderNode {
        let allocation = || (window.width(), window.height());
        let mapped = || {
            window.is_realized()
                && window.is_mapped()
                && window.surface().is_some_and(|s| s.is_mapped())
        };
        // A missing node by itself is not evidence that the window unmapped.
        // Fail explicitly on the actual lifecycle state, not on that guess.
        assert!(mapped() && window.renderer().is_some() && allocation()==(width,height),
            "Mosaic frame start {case}: mapped={} realized={} surface_mapped={} renderer={} allocation={:?}",
            window.is_mapped(),window.is_realized(),window.surface().is_some_and(|s|s.is_mapped()),
            window.renderer().is_some(),allocation());
        let clock = window
            .frame_clock()
            .expect("mapped window has no frame clock");
        let initial_frame = clock.frame_counter();
        let observer = gtk::WidgetPaintable::new(Some(window));
        let initial = observer.current_image();
        let paints = Rc::new(Cell::new(0u32));
        let contents = Rc::new(Cell::new(0u32));
        let unmapped = Rc::new(Cell::new(false));
        let p = paints.clone();
        let paint_id = clock.connect_after_paint(move |_| p.set(p.get().saturating_add(1)));
        let c = contents.clone();
        let contents_id =
            observer.connect_invalidate_contents(move |_| c.set(c.get().saturating_add(1)));
        let u = unmapped.clone();
        let unmap_id = window.connect_unmap(move |_| u.set(true));

        // GTK 4.22.5 clears the cached render_node on queue_draw. The
        // WidgetPaintable may then expose an EMPTY image with correct size
        // until a real draw and its pending high-priority-idle update.
        // Request one frame; retain the observer across that lifecycle.
        window.queue_draw();
        let mut matched = None;
        let ready = wait_for_gui(|| {
            if unmapped.get() || !mapped() {
                unmapped.set(true);
                return true;
            }
            if allocation() != (width, height)
                || window.renderer().is_none()
                || paints.get() == 0
                || contents.get() == 0
            {
                return false;
            }
            let current = observer.current_image();
            if current == initial {
                return false;
            }
            // GTK computes paintable intrinsic size from the border-box
            // compute_bounds(widget,widget), not necessarily the content box.
            let Some(b) = window.compute_bounds(window) else {
                return false;
            };
            let intrinsic = (b.width().ceil() as i32, b.height().ceil() as i32);
            matched =
                exact_image_node(&current, intrinsic, (width, height)).map(|n| (n, intrinsic));
            matched.is_some()
        });
        window.disconnect(unmap_id);
        observer.disconnect(contents_id);
        clock.disconnect(paint_id);
        let current = observer.current_image();
        let bounds = window
            .compute_bounds(window)
            .map(|b| (b.width().ceil() as i32, b.height().ceil() as i32));
        eprintln!("Mosaic native frame {case}: ready={} mapped={} realized={} surface_mapped={} renderer={} unmapped_during_wait={} allocation={:?} border={:?} intrinsic=({},{}) frame={}→{} after-paint={} invalidate-contents={} fresh_image={} node={}",
            ready,mapped(),window.is_realized(),window.surface().is_some_and(|s|s.is_mapped()),window.renderer().is_some(),
            unmapped.get(),allocation(),bounds,current.intrinsic_width(),current.intrinsic_height(),initial_frame,clock.frame_counter(),paints.get(),contents.get(),current!=initial,matched.is_some());
        assert!(ready && !unmapped.get() && mapped() && allocation()==(width,height)
                && window.renderer().is_some() && matched.as_ref().is_some_and(|(_,size)|Some(*size)==bounds),
            "Mosaic native frame {case} did not produce a fresh, mapped, exact-sized nonempty snapshot within the existing GUI deadline");
        matched.expect("verified render node").0
    }

    #[test]
    fn exact_image_node_rejects_empty_sized_paintable_and_wrong_bounds() {
        use gtk::glib::translate::{from_glib_full, IntoGlib, ToGlibPtr};
        let (w, h) = (640, 480);
        // Both are documented GDK C constructors that do not access a display.
        // Exercise their actual Paintable snapshot semantics headlessly; the
        // Rust convenience constructors require GTK main-thread initialization.
        let empty: gtk::gdk::Paintable =
            unsafe { from_glib_full(gtk::gdk::ffi::gdk_paintable_new_empty(w, h)) };
        assert_eq!((empty.intrinsic_width(), empty.intrinsic_height()), (w, h));
        assert!(exact_image_node(&empty, (w, h), (w, h)).is_none());
        let bytes = glib::Bytes::from_owned(vec![255u8; (w * h * 4) as usize]);
        let texture: gtk::gdk::MemoryTexture = unsafe {
            from_glib_full(gtk::gdk::ffi::gdk_memory_texture_new(
                w,
                h,
                gtk::gdk::MemoryFormat::R8g8b8a8.into_glib(),
                bytes.to_glib_none().0,
                (w * 4) as usize,
            ))
        };
        let image: gtk::gdk::Paintable = texture.upcast();
        let node =
            exact_image_node(&image, (w, h), (w, h)).expect("real texture paintable has a node");
        assert_eq!(
            (node.bounds().width(), node.bounds().height()),
            (w as f32, h as f32)
        );
        assert!(exact_image_node(&image, (w + 1, h), (w, h)).is_none());
    }
    #[test]
    fn standalone_application_css_parses_without_diagnostics() {
        // GtkCssProvider is a GObject, not a widget; its parser does not
        // require a display or a GtkApplication.
        let provider: gtk::CssProvider = glib::Object::new();
        let diagnostics = Rc::new(RefCell::new(Vec::new()));
        let sink = diagnostics.clone();
        provider
            .connect_parsing_error(move |_, _, error| sink.borrow_mut().push(error.to_string()));
        provider.load_from_string(APP_CSS);
        assert!(
            diagnostics.borrow().is_empty(),
            "{:?}",
            diagnostics.borrow()
        );
    }
    #[test]
    #[ignore = "requires a real GTK display; selected explicitly by the packaged NixOS VM"]
    fn installed_window() {
        gtk::init().unwrap();
        let app = gtk::Application::builder()
            .application_id("org.mosaic.Updater.TestNative")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let project = tempfile::tempdir().unwrap();
        fs::create_dir(project.path().join("settings")).unwrap();
        fs::write(project.path().join("flake.nix"), "{}").unwrap();
        let path = project.path().join("settings/package-sources.json");
        let raw = r#"{"formatVersion":2,"applications":{"fixture":{"type":"package","group":"Tools","source":"stable"}},"future":1.12345678901234567890123456789}"#;
        fs::write(&path, raw).unwrap();
        let (fixture_lock, proposal) = super::preflight::tests::fixture_lock();
        fs::write(project.path().join("flake.lock"), &fixture_lock).unwrap();
        let w = Window::new(
            &app,
            Catalogue {
                update: |_, _, _, _| {
                    Ok(serde_json::json!({"status":"current","changes":[],"affected":[]}))
                },
                stage_release: |_, _| Err("no proposal in test".into()),
                verify_desktop: |_, _, _, _, _, _| Err("No launch in test fixture".into()),
                recheck_desktop: |_| false,
                check: |_, _, _| Err("Disabled in GUI fixture".into()),
                check_prepared: super::preflight::tests::mock_check,
                page,
                card,
                inventory: |_, _, _| Ok(serde_json::json!([])),
            },
        );
        let page = w.body.last_child().unwrap().downcast::<Overview>().unwrap();
        assert_eq!(page.active_generation(), "");
        assert_eq!(page.last_error(), "");
        w.window.set_decorated(false);
        w.present();
        w.open(project.path().into());
        spin(|| w.data.borrow().loaded.is_some());
        for (route, _) in routes() {
            w.window.lookup_action(route).unwrap().activate(None);
            assert_eq!(w.data.borrow().route, route);
        }
        w.mutate(Edit::AddPackage {
            key: "temporary-layout-fixture".into(),
            group: "Tools".into(),
            source: "stable".into(),
        });
        spin(|| !w.project_busy.get() && w.dirty());
        w.window.lookup_action("catalog").unwrap().activate(None);
        let entry = find::<gtk::Entry>(&w.body, "search").unwrap();
        entry.set_text("fixture");
        spin(|| w.data.borrow().result.is_some());
        assert_eq!(CALLS.load(Ordering::Relaxed), 1);
        let group = find::<gtk::DropDown>(&w.body, "group-filter").unwrap();
        group.set_selected(2);
        assert_eq!(w.data.borrow().group_filter.as_deref(), Some("Tools"));
        let queue_before = w.queue.label().unwrap();
        let queue_content = w
            .data
            .borrow()
            .loaded
            .as_ref()
            .unwrap()
            .project
            .content()
            .unwrap();
        let settings = gtk::Settings::default().unwrap();
        let original = settings.gtk_font_name();
        assert!(entry.grab_focus());
        for font in ["Sans 10", "Sans 16"] {
            settings.set_gtk_font_name(Some(font));
            for (width, height) in [
                (640, 480),
                (759, 600),
                (760, 600),
                (761, 600),
                (990, 700),
                (1280, 800),
            ] {
                w.window.set_default_size(width, height);
                spin(|| {
                    w.window.width() == width
                        && w.window.height() == height
                        && w.menu.is_visible() == (width < w.side.min_content_width() + 540)
                        && (font != "Sans 10" || w.side.min_content_width() == 220)
                });
                if !w.menu.is_visible() {
                    let rail = w.side.min_content_width();
                    let measured = w.side.measure(gtk::Orientation::Horizontal, -1).0;
                    eprintln!("Mosaic native nav probe {} {font} {width}x{height}: target={rail}, measured={measured}, actual={}, requested={}", t("ru","en"), w.side.width(), w.side.width_request());
                    assert!(rail >= 220);
                    assert!(measured >= rail);
                    spin(|| w.side.width() >= rail);
                }
                let assert_state = || {
                    assert!(w.window.is_mapped());
                    assert_eq!((w.window.width(), w.window.height()), (width, height));
                    assert_eq!(settings.gtk_font_name().as_deref(), Some(font));
                    assert_eq!(
                        w.menu.is_visible(),
                        width < w.side.min_content_width() + 540
                    );
                    assert!(font != "Sans 10" || w.side.min_content_width() == 220);
                    assert_eq!(w.data.borrow().route, "catalog");
                    assert_eq!(entry.text(), "fixture");
                    assert!(
                        gtk::prelude::GtkWindowExt::focus(&w.window)
                            .is_some_and(|f| f == entry.clone().upcast::<gtk::Widget>()
                                || f.is_ancestor(&entry))
                    );
                    assert_eq!(group.selected(), 2);
                    assert_eq!(w.data.borrow().group_filter.as_deref(), Some("Tools"));
                    assert_eq!(
                        w.data
                            .borrow()
                            .loaded
                            .as_ref()
                            .unwrap()
                            .project
                            .content()
                            .unwrap(),
                        queue_content
                    );
                    assert_ne!(w.side.is_visible(), w.menu.is_visible());
                    assert_eq!(w.queue.label().as_ref(), Some(&queue_before));
                    assert!(w.dirty());
                    if !w.menu.is_visible() {
                        let rail = w.side.min_content_width();
                        let measured = w.side.measure(gtk::Orientation::Horizontal, -1).0;
                        assert!(rail >= 220);
                        assert!(measured >= rail);
                        assert!(w.side.width() >= 220);
                        assert!(w.side.width() >= rail);
                        for (key, _) in routes() {
                            let btn = find::<gtk::Button>(&w.shell, &format!("nav-{key}")).unwrap();
                            let cap = btn
                                .child()
                                .unwrap()
                                .last_child()
                                .unwrap()
                                .downcast::<gtk::Label>()
                                .unwrap();
                            assert!(!cap.wraps());
                            assert_eq!(cap.layout().line_count(), 1);
                            assert!(cap.layout().pixel_size().0 <= cap.width() + 1);
                        }
                    }
                };
                assert_state();
                if matches!(width, 640 | 990) {
                    if let Some(dir) = std::env::var_os("MOSAIC_VM_CAPTURES") {
                        let lang = if t("ru", "en") == "ru" { "ru" } else { "en" };
                        let case = format!("{lang} {font} {width}x{height}");
                        let node = fresh_window_frame(&w.window, width, height, &case);
                        // Waiting for the actual frame must not change any
                        // navigation, keyboard focus, query or queue state.
                        assert_state();
                        let viewport =
                            gtk::graphene::Rect::new(0., 0., width as f32, height as f32);
                        let texture = w
                            .window
                            .renderer()
                            .expect("verified frame renderer")
                            .render_texture(&node, Some(&viewport));
                        assert_eq!((texture.width(), texture.height()), (width, height));
                        texture
                            .save_to_png(Path::new(&dir).join(format!(
                                "{lang}-{}-{width}x{height}.png",
                                font.replace(' ', "")
                            )))
                            .unwrap();
                    }
                }
            }
        }
        settings.set_gtk_font_name(original.as_deref());
        w.edit(|p| {
            p.undo();
            Ok(())
        });
        spin(|| !w.project_busy.get());
        assert!(!w.dirty());
        w.mutate(Edit::RenameGroup {
            old: "Tools".into(),
            new: "Новая группа".into(),
        });
        spin(|| !w.project_busy.get());
        w.navigate("changes");
        assert!(w.dirty());
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        let inputs = |w: &Window| {
            w.data
                .borrow()
                .loaded
                .as_ref()
                .unwrap()
                .project
                .changes()
                .len()
        };
        let count = inputs(&w);
        w.open(project.path().into());
        assert_eq!(count, inputs(&w));
        assert!(w.status.text().contains(t("очередь", "queue")));
        w.data.borrow_mut().loaded.as_mut().unwrap().project.undo();
        assert!(!w.dirty());
        assert_eq!(
            w.data
                .borrow()
                .loaded
                .as_ref()
                .unwrap()
                .project
                .content()
                .unwrap(),
            raw.as_bytes()
        );
        w.mutate(Edit::AddPackage {
            key: "native-fixture".into(),
            source: "stable".into(),
            group: "apps".into(),
        });
        spin(|| !w.project_busy.get() && w.dirty());
        let activate_dialog = |name: &str| {
            let mut action = None;
            spin(|| {
                action = gtk::Window::list_toplevels()
                    .into_iter()
                    .filter_map(|v| v.downcast::<gtk::Window>().ok())
                    .filter(|v| {
                        v.is_visible() && v.transient_for().is_some_and(|parent| parent == w.window)
                    })
                    .find_map(|v| find::<gtk::Button>(&v, name));
                action.is_some()
            });
            action.unwrap().emit_clicked();
            spin(|| !w.project_busy.get());
        };
        w.review_preflight(None);
        activate_dialog("cancel-check");
        assert!(w.data.borrow().loaded.as_ref().unwrap().checked.is_none());
        assert_eq!(fs::read(&path).unwrap(), raw.as_bytes());
        w.review_preflight(None);
        activate_dialog("confirm-check");
        {
            let d = w.data.borrow();
            let l = d.loaded.as_ref().unwrap();
            let receipt = l
                .checked
                .as_ref()
                .expect("checked dry-run GUI fixture")
                .receipt()
                .unwrap();
            assert_ne!(receipt.manifest_before, receipt.manifest_after);
            assert_eq!(receipt.lock_before, receipt.lock_after);
        }
        // Exercise the real NativeUpdates intent, not arbitrary transaction code.
        // Backend is the explicitly injected no-Nix fixture; the Prepared snapshot is real.
        w.data.borrow_mut().updates.insert(
            "channel / stable".into(),
            serde_json::json!({"kind":"channel","status":"changed","changes":[proposal]}),
        );
        w.navigate("updates");
        let p = w
            .body
            .last_child()
            .unwrap()
            .downcast::<mosaic_updater_shell::NativeUpdates>()
            .unwrap();
        p.emit_by_name::<()>("stage-result", &[&0u32]);
        activate_dialog("confirm-check");
        {
            let d = w.data.borrow();
            let l = d.loaded.as_ref().unwrap();
            let receipt = l.checked.as_ref().unwrap().receipt().unwrap();
            assert!(receipt.pin.is_some());
            assert_ne!(receipt.lock_before, receipt.lock_after);
            assert_eq!(d.route, "changes");
        }
        assert!(w.dirty());
        assert_eq!(fs::read(&path).unwrap(), raw.as_bytes());
        assert_eq!(
            fs::read(project.path().join("flake.lock")).unwrap(),
            fixture_lock
        );
        w.save_review();
        activate_dialog("cancel-file");
        assert_eq!(fs::read(&path).unwrap(), raw.as_bytes());
        w.save_review();
        activate_dialog("confirm-file");
        assert!(!w.dirty(), "{}", w.status.text());
        let saved = fs::read(&path).unwrap();
        assert_ne!(saved, raw.as_bytes());
        assert_eq!(
            serde_json::from_slice::<Value>(&saved).unwrap()["applications"]["native-fixture"]
                ["group"],
            "apps"
        );
        w.navigate("history");
        w.restore_review();
        activate_dialog("cancel-file");
        assert_eq!(fs::read(&path).unwrap(), saved);
        w.restore_review();
        activate_dialog("confirm-file");
        assert_eq!(fs::read(&path).unwrap(), raw.as_bytes());
        // Exercise the new system landing page in the existing installed-package VM
        // gate, independently from the legacy project editor assertions above.
        w.show_system();
        let m = w.manager.borrow().as_ref().unwrap().clone();
        let book = m.test_notebook();
        assert_eq!(book.n_pages(), 3);
        assert_eq!(book.tab_pos(), gtk::PositionType::Top);
        let old_dpi = settings.gtk_xft_dpi();
        let lang = t("ru", "en");
        for pct in [100, 125, 150, 200] {
            let dpi = 96 * 1024 * pct / 100;
            settings.set_gtk_xft_dpi(dpi);
            for (width, height) in [(640, 480), (800, 600), (990, 700), (1280, 800)] {
                w.window.set_default_size(width, height);
                spin(|| {
                    w.window.width() == width
                        && w.window.height() == height
                        && m.root.is_mapped()
                        && book.is_mapped()
                });
                assert_eq!(settings.gtk_xft_dpi(), dpi);
                for (n, key) in ["system-catalog", "system-installed", "system-updates"]
                    .into_iter()
                    .enumerate()
                {
                    let detailed = format!("win.{key}");
                    assert!(!app.accels_for_action(&detailed).is_empty());
                    w.window.lookup_action(key).unwrap().activate(None);
                    spin(|| book.current_page() == Some(n as u32));
                    let page = book.nth_page(Some(n as u32)).unwrap();
                    let label = book
                        .tab_label(&page)
                        .unwrap()
                        .downcast::<gtk::Label>()
                        .unwrap();
                    spin(|| {
                        label.is_mapped()
                            && label.width() > 0
                            && label.layout().pixel_size().0 <= label.width() + 1
                    });
                    assert_eq!(label.layout().line_count(), 1);
                    assert!(!label.wraps());
                    let bounds = label.compute_bounds(&w.window).unwrap();
                    assert!(
                        bounds.x() >= 0.0 && bounds.x() + bounds.width() <= width as f32 + 1.0,
                        "tab clipped at {width}/{pct}/{lang}: {bounds:?}"
                    );
                }
                w.window.lookup_action("search").unwrap().activate(None);
                spin(|| {
                    gtk::prelude::GtkWindowExt::focus(&w.window).is_some_and(|f| {
                        f == m.search.clone().upcast::<gtk::Widget>() || f.is_ancestor(&m.search)
                    })
                });
                assert!(w.window.child_focus(gtk::DirectionType::TabForward));
                assert!(gtk::prelude::GtkWindowExt::focus(&w.window)
                    .is_some_and(|f| f.is_ancestor(&m.root)));
                if (width == 640 && pct == 200) || (width == 1280 && pct == 100) {
                    if let Some(dir) = std::env::var_os("MOSAIC_VM_CAPTURES") {
                        let case = format!("manager-{lang}-{width}-{pct}pct");
                        let node = fresh_window_frame(&w.window, width, height, &case);
                        let rect = gtk::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
                        let texture = w
                            .window
                            .renderer()
                            .unwrap()
                            .render_texture(&node, Some(&rect));
                        texture
                            .save_to_png(Path::new(&dir).join(format!("{case}.png")))
                            .unwrap();
                    }
                }
                eprintln!("system manager mapped: {lang} {width}x{height}, font DPI {pct}%, surface device scale {}, three tabs and keyboard focus",w.window.scale_factor());
            }
        }
        settings.set_gtk_xft_dpi(old_dpi);
        m.assert_progress_focus();
        w.window.close();
    }
}
