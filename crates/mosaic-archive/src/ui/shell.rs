use super::{
    actions, browser, commands, customize,
    data::{Index, Nav, Source},
    prefs::Prefs,
    table::{Table, label},
    tr,
};
use gtk::{glib, prelude::*};
use mosaic_archive::dialogs::Dialogs;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{Arc, atomic::AtomicBool},
};
pub struct App {
    pub gtk: gtk::Application,
    pub dialogs: Rc<Dialogs>,
    pub prefs: RefCell<Prefs>,
    pub windows: RefCell<Vec<Rc<Window>>>,
    pub restored: Cell<bool>,
}
pub struct Tab {
    pub marker: gtk::Box,
    pub source: RefCell<Option<Source>>,
    pub index: RefCell<Option<Arc<Index>>>,
    pub nav: RefCell<Nav>,
    pub query: RefCell<String>,
    pub loading: Cell<bool>,
    pub error: RefCell<String>,
    pub cancel: RefCell<Arc<AtomicBool>>,
    pub revision: Cell<u64>,
    pub expanded: RefCell<HashSet<String>>,
}
pub struct Window {
    pub app: Weak<App>,
    pub win: gtk::ApplicationWindow,
    pub notebook: gtk::Notebook,
    pub toolbar: gtk::Box,
    pub menu: gtk::PopoverMenuBar,
    pub address: gtk::Entry,
    pub address_icon: gtk::Image,
    pub history: gtk::MenuButton,
    pub search: gtk::SearchEntry,
    pub table: Table,
    pub right: gtk::Paned,
    pub side: gtk::ScrolledWindow,
    pub dirs: gtk::ListView,
    pub dir_names: gtk::StringList,
    pub info: gtk::ScrolledWindow,
    pub details: gtk::Box,
    pub jobs: gtk::Label,
    pub status: gtk::Label,
    pub status_parts: [gtk::Label; 5],
    pub message: gtk::Label,
    pub tabs: RefCell<Vec<Rc<Tab>>>,
    pub closed: RefCell<Vec<PathBuf>>,
    pub active: Cell<Option<u32>>,
    pub updating: Cell<bool>,
    pub generation: Cell<u64>,
    pub narrow: Cell<bool>,
    toolbar_width: Cell<i32>,
    pub mode: gtk::DropDown,
}
pub fn action_button(id: &str, text: bool) -> gtk::Button {
    let b = gtk::Button::new();
    let box_ = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    if id == "select-drive" {
        let image = gtk::Image::from_icon_name("mosaic-files-drive");
        image.set_pixel_size(18);
        box_.append(&image);
    } else {
        box_.append(&super::symbols::icon(id, 18));
    }
    if text {
        box_.append(&gtk::Label::new(Some(commands::title(id))))
    }
    b.set_child(Some(&box_));
    b.set_action_name(Some(&format!("win.{id}")));
    b.set_tooltip_text(Some(commands::title(id)));
    b.update_property(&[gtk::accessible::Property::Label(commands::title(id))]);
    b
}
pub fn wipe(b: &gtk::Box) {
    while let Some(w) = b.first_child() {
        b.remove(&w)
    }
}
impl App {
    pub fn new(gtk: &gtk::Application) -> Rc<Self> {
        let runtime = glib::user_runtime_dir();
        std::thread::spawn(move || super::drag::reap(&runtime));
        let prefs = Prefs::load();
        mosaic_archive::dialogs::set_language(prefs.language);
        let app = Rc::new(Self {
            gtk: gtk.clone(),
            dialogs: Dialogs::new(gtk),
            prefs: RefCell::new(prefs),
            windows: Default::default(),
            restored: Cell::new(false),
        });
        super::apply_theme(app.prefs.borrow().theme);
        app.accels();
        app
    }
    pub fn accels(&self) {
        let p = self.prefs.borrow();
        for c in commands::COMMANDS {
            let s = p.keys.get(c.0).map(String::as_str).unwrap_or(c.4);
            let v = (!s.is_empty()).then_some(s).into_iter().collect::<Vec<_>>();
            self.gtk.set_accels_for_action(&format!("win.{}", c.0), &v);
        }
    }
    pub fn window(self: &Rc<Self>, new: bool) -> Rc<Window> {
        if !new
            && let Some(w) = self.gtk.active_window()
            && let Some(s) = self.windows.borrow().iter().find(|s| s.win == w).cloned()
        {
            return s;
        }
        let w = Window::new(self);
        self.windows.borrow_mut().push(w.clone());
        w.new_tab(None);
        w.win.present();
        w
    }
    pub fn save(&self) {
        let result = self.prefs.borrow().save();
        if let Err(e) = result
            && let Some(w) = self.windows.borrow().last()
        {
            w.message.set_text(&e.to_string());
            w.message.set_visible(true)
        }
    }
    pub fn session(&self) {
        let files = self
            .windows
            .borrow()
            .iter()
            .flat_map(|w| {
                w.tabs
                    .borrow()
                    .iter()
                    .filter_map(|t| {
                        t.source
                            .borrow()
                            .as_ref()
                            .filter(|s| s.temp.is_none())
                            .map(|s| s.file.clone())
                    })
                    .collect::<Vec<_>>()
            })
            .take(40)
            .collect();
        let mut p = self.prefs.borrow_mut();
        p.session = if p.restore { files } else { vec![] };
        drop(p);
        self.save();
    }
    pub fn restore(self: &Rc<Self>, w: &Rc<Window>) {
        if self.restored.replace(true) {
            return;
        }
        let files = {
            let p = self.prefs.borrow();
            if !p.restore {
                return;
            }
            p.session.clone()
        };
        for f in files.into_iter().filter(|p| p.exists()).take(40) {
            w.open(Source::plain(f));
        }
    }
}
impl Window {
    pub fn app(&self) -> Rc<App> {
        self.app.upgrade().expect("application lifetime")
    }
    pub fn base(&self) -> &gtk::Window {
        self.win.upcast_ref()
    }
    pub fn current(&self) -> Option<Rc<Tab>> {
        self.active
            .get()
            .and_then(|idx| self.notebook.nth_page(Some(idx)))
            .and_then(|marker| {
                self.tabs
                    .borrow()
                    .iter()
                    .find(|t| t.marker == marker)
                    .cloned()
            })
    }
    pub fn toolbar(&self) {
        wipe(&self.toolbar);
        let app = self.app();
        let prefs = app.prefs.borrow();
        let mut items = Vec::new();
        let mut previous = None;
        let group = |id: &str| match id {
            "add" | "extract" | "test" | "preview" | "remove" => 0,
            "find" | "wizard" | "info" => 1,
            "repair" | "comment" | "sfx" => 2,
            _ => 3,
        };
        for id in &prefs.toolbar {
            if let Some(meta) = commands::meta(id) {
                let separator = previous.filter(|last| *last != group(id)).map(|_| {
                    let sep = gtk::Separator::new(gtk::Orientation::Vertical);
                    self.toolbar.append(&sep);
                    sep
                });
                previous = Some(group(id));
                let button = gtk::Button::new();
                button.add_css_class("archive-toolbar-button");
                let body = gtk::Box::new(gtk::Orientation::Vertical, 2);
                body.set_valign(gtk::Align::Center);
                body.set_halign(gtk::Align::Center);
                let image = super::symbols::toolbar_icon(id, meta.3, prefs.toolbar_icon_size);
                image.set_halign(gtk::Align::Center);
                body.append(&image);
                if !prefs.icons {
                    let label = gtk::Label::new(Some(commands::title(id)));
                    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    label.set_max_width_chars(10);
                    body.append(&label);
                }
                button.set_child(Some(&body));
                button.set_action_name(Some(&format!("win.{id}")));
                button.set_tooltip_text(Some(commands::title(id)));
                button.update_property(&[gtk::accessible::Property::Label(commands::title(id))]);
                self.toolbar.append(&button);
                items.push((id, button, separator));
            }
        }
        // Fit real translated controls in preference order; remaining actions retain a GMenu.
        let menu = gtk::gio::Menu::new();
        let name = tr("Другие команды панели", "More toolbar commands");
        let more = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .menu_model(&menu)
            .tooltip_text(name)
            .build();
        more.update_property(&[gtk::accessible::Property::Label(name)]);
        self.toolbar.append(&more);
        let budget = (self.win.width() - 12).max(0);
        let spacing = self.toolbar.spacing();
        let overflow_width = more.measure(gtk::Orientation::Horizontal, -1).1 + spacing;
        let widths = items
            .iter()
            .map(|(_, b, sep)| {
                b.measure(gtk::Orientation::Horizontal, -1).1
                    + spacing
                    + sep.as_ref().map_or(0, |s| {
                        s.measure(gtk::Orientation::Horizontal, -1).1 + spacing
                    })
            })
            .collect::<Vec<_>>();
        let needs_overflow = budget > 0 && widths.iter().sum::<i32>() > budget;
        let available = budget - overflow_width;
        let mut used = 0;
        for ((id, b, sep), width) in items.into_iter().zip(widths) {
            used += width;
            if needs_overflow && used > available {
                b.set_visible(false);
                if let Some(sep) = sep {
                    sep.set_visible(false);
                }
                menu.append(Some(commands::title(id)), Some(&format!("win.{id}")));
            }
        }
        more.set_visible(needs_overflow);
        self.menu.set_visible(true);
        drop(prefs);
        if let Some(tab) = self.current() {
            actions::sensitivity(
                self,
                &tab,
                tab.index.borrow().as_deref(),
                &self.table.selected(),
            );
        }
    }
    fn new(app: &Rc<App>) -> Rc<Self> {
        let p = app.prefs.borrow();
        let win = gtk::ApplicationWindow::builder()
            .application(&app.gtk)
            .title("Mosaic Archive Manager")
            .default_width(1090)
            .default_height(690)
            .build();
        win.set_size_request(360, 300);
        win.add_css_class("archive-frame");
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("archive-main");
        win.set_child(Some(&root));
        let menu = gtk::PopoverMenuBar::from_model(Some(&commands::menu()));
        root.append(&menu);
        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        toolbar.add_css_class("archive-toolbar");
        let sc = gtk::ScrolledWindow::builder()
            .child(&toolbar)
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .build();
        root.append(&sc);
        let notebook = gtk::Notebook::builder()
            .show_border(false)
            .scrollable(true)
            .build();
        notebook.set_action_widget(&action_button("new-tab", false), gtk::PackType::End);
        notebook.set_show_tabs(p.show_single_tab);
        let nav = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        nav.add_css_class("archive-nav");
        for k in ["back", "forward", "up", "select-drive"] {
            nav.append(&action_button(k, false));
        }
        let address_icon = gtk::Image::from_icon_name("mosaic-files-folder");
        address_icon.set_pixel_size(16);
        nav.append(&address_icon);
        let address = gtk::Entry::builder()
            .hexpand(true)
            .placeholder_text(tr("Путь", "Location"))
            .build();
        address.update_property(&[gtk::accessible::Property::Label(tr("Адрес", "Location"))]);
        nav.append(&address);
        let history = gtk::MenuButton::builder()
            .icon_name("pan-down-symbolic")
            .tooltip_text(tr("История переходов", "Navigation history"))
            .menu_model(&gtk::gio::Menu::new())
            .build();
        history.update_property(&[gtk::accessible::Property::Label(tr(
            "История переходов",
            "Navigation history",
        ))]);
        nav.append(&history);
        let location = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        location.add_css_class("archive-location");
        nav.set_hexpand(true);
        location.append(&nav);
        root.append(&location);
        let sb = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        sb.add_css_class("archive-filter");
        let search = gtk::SearchEntry::builder()
            .hexpand(false)
            .width_chars(17)
            .placeholder_text(tr("Поиск", "Find"))
            .build();
        search.update_property(&[gtk::accessible::Property::Label(tr(
            "Фильтр содержимого",
            "Filter archive contents",
        ))]);
        sb.append(&search);
        sb.append(&action_button("advanced", false));
        location.append(&sb);
        root.append(&notebook);
        let message = gtk::Label::builder()
            .xalign(0.)
            .wrap(true)
            .selectable(true)
            .build();
        message.set_margin_start(10);
        message.set_margin_end(10);
        root.append(&message);
        let left = gtk::Paned::new(gtk::Orientation::Horizontal);
        let right = gtk::Paned::new(gtk::Orientation::Horizontal);
        left.set_shrink_start_child(false);
        left.set_resize_start_child(false);
        left.set_resize_end_child(true);
        right.set_resize_end_child(false);
        right.set_shrink_end_child(false);
        right.set_shrink_start_child(true);
        left.set_vexpand(true);
        let dir_names = gtk::StringList::new(&[]);
        let select = gtk::SingleSelection::new(Some(dir_names.clone()));
        let df = gtk::SignalListItemFactory::new();
        df.connect_setup(|_, o| {
            o.downcast_ref::<gtk::ListItem>()
                .unwrap()
                .set_child(Some(&label("")))
        });
        df.connect_bind(|_, o| {
            let i = o.downcast_ref::<gtk::ListItem>().unwrap();
            if let (Some(s), Some(l)) = (
                i.item().and_downcast::<gtk::StringObject>(),
                i.child().and_downcast::<gtk::Label>(),
            ) {
                let s = s.string();
                let depth = s.matches('/').count();
                l.set_margin_start((depth.min(12) * 10) as i32);
                l.set_text(
                    s.rsplit('/')
                        .next()
                        .filter(|x| !x.is_empty())
                        .unwrap_or(tr("Корень", "Root")),
                );
                l.set_tooltip_text(Some(&s));
            }
        });
        let dirs = gtk::ListView::new(Some(select), Some(df));
        dirs.set_single_click_activate(true);
        dirs.update_property(&[gtk::accessible::Property::Label(tr(
            "Дерево каталогов",
            "Directory tree",
        ))]);
        let tree = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let section = label(tr("Папки архива", "Archive folders"));
        section.add_css_class("archive-section");
        tree.append(&section);
        tree.append(&dirs);
        let side = gtk::ScrolledWindow::builder()
            .child(&tree)
            .min_content_width(130)
            .visible(p.tree)
            .build();
        side.add_css_class("archive-side");
        left.set_start_child(Some(&side));
        left.set_end_child(Some(&right));
        left.set_position(180);
        let table = Table::new(&p);
        right.set_start_child(Some(&table.stack));
        let details = gtk::Box::new(gtk::Orientation::Vertical, 6);
        details.add_css_class("archive-side");
        details.add_css_class("archive-inspector");
        let info = gtk::ScrolledWindow::builder()
            .child(&details)
            .min_content_width(185)
            .visible(p.details)
            .build();
        right.set_end_child(Some(&info));
        right.set_position(800);
        root.append(&left);
        let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        bottom.add_css_class("archive-status");
        let status = label("");
        status.set_visible(false);
        bottom.append(&status);
        let status_parts = std::array::from_fn(|i| {
            if i > 0 {
                bottom.append(&gtk::Separator::new(gtk::Orientation::Vertical));
            }
            let part = label("");
            part.set_hexpand(i == 0);
            part.add_css_class("archive-status-part");
            bottom.append(&part);
            part
        });
        let jobs = label("");
        jobs.set_text(tr("Готово", "Ready"));
        jobs.add_css_class("archive-status-part");
        bottom.append(&jobs);
        let mode = gtk::DropDown::from_strings(&[
            tr("Таблица", "Details"),
            tr("Компактно", "Compact"),
            tr("Список", "List"),
            tr("Мелкие значки", "Small icons"),
            tr("Средние значки", "Medium icons"),
            tr("Крупные значки", "Large icons"),
            tr("Дерево", "Tree"),
        ]);
        mode.set_selected(p.mode.min(6));
        mode.update_property(&[gtk::accessible::Property::Label(tr(
            "Режим просмотра",
            "View mode",
        ))]);
        // View mode is configured from the Options menu, not the status bar.
        root.append(&bottom);
        drop(p);
        let w = Rc::new(Self {
            app: Rc::downgrade(app),
            win,
            notebook,
            toolbar,
            menu,
            address,
            address_icon,
            history,
            search,
            table,
            right,
            side,
            dirs,
            dir_names,
            info,
            details,
            status,
            status_parts,
            jobs,
            message,
            tabs: Default::default(),
            closed: Default::default(),
            active: Cell::new(None),
            updating: Cell::new(false),
            generation: Cell::new(0),
            narrow: Cell::new(false),
            toolbar_width: Cell::new(0),
            mode,
        });
        w.toolbar();
        actions::wire(&w);
        browser::wire(&w);
        customize::track_columns(&w);
        let weak = Rc::downgrade(&w);
        glib::timeout_add_local(std::time::Duration::from_millis(220), move || {
            let Some(w) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if w.win.is_mapped() {
                let small = w.win.width() < 780;
                if w.narrow.replace(small) != small {
                    location.set_orientation(if small {
                        gtk::Orientation::Vertical
                    } else {
                        gtk::Orientation::Horizontal
                    });
                    location.set_spacing(if small { 4 } else { 12 });
                    w.right.set_orientation(if small {
                        gtk::Orientation::Vertical
                    } else {
                        gtk::Orientation::Horizontal
                    });
                    w.right.set_position(if small {
                        (w.win.height() * 43 / 100).max(130)
                    } else {
                        (w.win.width() - 245).max(250)
                    });
                }
                if w.toolbar_width.replace(w.win.width()) != w.win.width() {
                    w.toolbar();
                }
            }
            glib::ControlFlow::Continue
        });
        let weak = Rc::downgrade(&w);
        w.win.connect_close_request(move |_| {
            if let Some(w) = weak.upgrade() {
                w.app().session();
                let app = w.app();
                app.windows.borrow_mut().retain(|v| !Rc::ptr_eq(v, &w));
            }
            glib::Propagation::Proceed
        });
        w
    }
    pub fn new_tab(self: &Rc<Self>, src: Option<Source>) -> Rc<Tab> {
        let mark = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let t = Rc::new(Tab {
            marker: mark,
            source: RefCell::new(src),
            index: Default::default(),
            nav: Default::default(),
            query: Default::default(),
            loading: Cell::new(false),
            error: Default::default(),
            cancel: Default::default(),
            revision: Cell::new(0),
            expanded: Default::default(),
        });
        let title = t
            .source
            .borrow()
            .as_ref()
            .map(|s| s.label.clone())
            .unwrap_or_else(|| tr("Новая вкладка", "New tab").into());
        let tag = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        let image = gtk::Image::from_icon_name("mosaic-files-archive");
        image.set_pixel_size(16);
        let name = label(&title);
        name.set_max_width_chars(23);
        name.set_tooltip_text(Some(&title));
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.add_css_class("archive-tab-close");
        close.set_tooltip_text(Some(tr("Закрыть вкладку", "Close tab")));
        close.update_property(&[gtk::accessible::Property::Label(tr(
            "Закрыть вкладку",
            "Close tab",
        ))]);
        let weak = Rc::downgrade(self);
        let tab = Rc::downgrade(&t);
        close.connect_clicked(move |_| {
            if let (Some(w), Some(t)) = (weak.upgrade(), tab.upgrade()) {
                w.close_specific(&t, true);
            }
        });
        tag.append(&image);
        tag.append(&name);
        tag.append(&close);
        self.tabs.borrow_mut().push(t.clone());
        let idx = self.notebook.append_page(&t.marker, Some(&tag));
        self.update_tab_visibility();
        self.notebook.set_tab_reorderable(&t.marker, true);
        self.notebook.set_current_page(Some(idx));
        self.active.set(Some(idx));
        self.render();
        if t.source.borrow().is_some() {
            self.load(&t);
        }
        t
    }
    pub fn open(self: &Rc<Self>, s: Source) {
        if let Some(t) = self.current()
            && t.source.borrow().is_none()
        {
            let title = s.label.clone();
            t.source.replace(Some(s));
            self.set_tab_title(&t, &title);
            self.load(&t);
            return;
        }
        self.new_tab(Some(s));
    }
    pub fn update_tab_visibility(&self) {
        self.notebook.set_show_tabs(
            self.notebook.n_pages() > 1 || self.app().prefs.borrow().show_single_tab,
        );
    }
    pub fn set_tab_title(&self, t: &Tab, title: &str) {
        if let Some(tag) = self
            .notebook
            .tab_label(&t.marker)
            .and_downcast::<gtk::Box>()
        {
            tag.set_tooltip_text(Some(title));
            if let Some(name) = tag
                .first_child()
                .and_then(|v| v.next_sibling())
                .and_downcast::<gtk::Label>()
            {
                name.set_text(title);
                name.set_tooltip_text(Some(title));
            }
            if let Some(image) = tag.first_child().and_downcast::<gtk::Image>() {
                image.set_icon_name(Some(
                    if t.index.borrow().as_ref().is_some_and(|i| i.directory) {
                        "mosaic-files-folder"
                    } else {
                        "mosaic-files-archive"
                    },
                ));
            }
        }
    }
    pub fn close_tab(self: &Rc<Self>, record: bool) {
        if let Some(t) = self.current() {
            self.close_specific(&t, record);
        }
    }
    fn close_specific(self: &Rc<Self>, t: &Rc<Tab>, record: bool) {
        if record && let Some(s) = t.source.borrow().as_ref().filter(|s| s.temp.is_none()) {
            let mut closed = self.closed.borrow_mut();
            closed.push(s.file.clone());
            if closed.len() > 20 {
                closed.remove(0);
            }
        }
        self.tabs.borrow_mut().retain(|v| !Rc::ptr_eq(v, t));
        t.cancel
            .borrow()
            .store(true, std::sync::atomic::Ordering::Release);
        self.notebook.remove_page(self.notebook.page_num(&t.marker));
        self.active.set(self.notebook.current_page());
        self.update_tab_visibility();
        if self.notebook.n_pages() == 0 {
            self.new_tab(None);
        } else {
            self.render();
        }
        self.app().session();
    }
    pub fn notice(&self, s: &str) {
        self.message.set_text(s);
        self.message.set_visible(!s.is_empty())
    }
    pub fn file(&self) -> Option<PathBuf> {
        self.current()?
            .source
            .borrow()
            .as_ref()
            .map(|s| s.file.clone())
    }
    pub fn keep_recent(&self, f: &Path) {
        let app = self.app();
        let mut p = app.prefs.borrow_mut();
        if p.recent_on {
            p.recent.retain(|v| v != f);
            p.recent.insert(0, f.into());
            p.recent.truncate(20);
            drop(p);
            app.save();
        }
    }
}

impl Window {
    pub fn open_file(self: &Rc<Self>, p: PathBuf) {
        self.open(Source::plain(p));
    }
    pub fn convert(self: &Rc<Self>, path: &Path) {
        // External launch supplies the source directly; do not infer it from async catalog state.
        mosaic_archive::tools_ui::show(self.base(), path, None, "convert", 0, |_, _, _| {});
    }
    pub fn open_info(self: &Rc<Self>) {
        actions::run(self, "info")
    }
    pub fn jobs_state(&self, jobs: &[mosaic_archive::scheduler::Job]) {
        use mosaic_archive::scheduler::{Kind, Status};
        let active = jobs
            .iter()
            .filter(|j| j.status.active())
            .collect::<Vec<_>>();
        let status = match active.as_slice() {
            [] => tr("Готово", "Ready").into(),
            [j] => {
                let kind = match j.kind {
                    Kind::Create => tr("Архивация", "Archiving"),
                    Kind::Extract => tr("Извлечение", "Extracting"),
                    Kind::Test => tr("Проверка", "Testing"),
                    Kind::Repair => tr("Восстановление", "Repair"),
                    Kind::Convert => tr("Конвертация", "Converting"),
                    Kind::Checksum => tr("Контрольные суммы", "Checksums"),
                    Kind::Benchmark => tr("Тест скорости", "Benchmark"),
                    Kind::Update => tr("Обновление", "Updating"),
                    Kind::Search => tr("Поиск", "Searching"),
                };
                let state = if j.paused {
                    tr("приостановлено", "paused")
                } else if j.pause_requested && j.status == Status::Running {
                    tr("приостановка", "pausing")
                } else {
                    match j.status {
                        Status::Queued => tr("в очереди", "queued"),
                        Status::Cancelling => tr("отмена", "cancelling"),
                        _ => tr("в работе", "running"),
                    }
                };
                format!("{kind} — {state}")
            }
            _ => format!(
                "{}: {}",
                tr("Активные операции", "Active operations"),
                active.len()
            ),
        };
        if self.jobs.text().as_str() != status {
            self.jobs.set_text(&status);
            self.jobs.set_tooltip_text(Some(&status));
        }
    }
}
