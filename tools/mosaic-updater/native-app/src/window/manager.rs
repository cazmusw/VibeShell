use super::{clear, t, text, Window};
use crate::{
    system_bus::{Bus, Request},
    system_model::{self as m, Tab},
    system_pending::Pending,
};
use gtk::{glib, prelude::*};
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::{Rc, Weak},
    time::Duration,
};
const TABS: [Tab; 3] = [Tab::Catalog, Tab::Installed, Tab::Updates];
fn tabs() -> [&'static str; 3] {
    [
        t("Каталог", "Catalog"),
        t("Установленные", "Installed"),
        t("Обновления", "Updates"),
    ]
}
fn name(a: &str) -> &'static str {
    match a {
        "install" => t("Установить", "Install"),
        "remove" => t("Удалить", "Remove"),
        "update" => t("Обновить", "Update"),
        "update-source" => t("Обновить источник", "Update source"),
        _ => t("Неизвестно", "Unknown"),
    }
}
fn stage_name(s: &str) -> &'static str {
    match s {
        "prepared" => t("План подготовлен", "Plan prepared"),
        "building" => t("Сборка", "Building"),
        "committing" => t(
            "Переключение; отмена недоступна",
            "Switching; cancellation unavailable",
        ),
        "verifying" => t("Проверка активной системы", "Verifying the active system"),
        "completed" => t("Изменения применены и проверены", "Applied and verified"),
        "cancelled" => t("Отменено", "Cancelled"),
        "build-failed" => t("Ошибка сборки", "Build failed"),
        "rolled-back" => t("Восстановлено прежнее состояние", "Rolled back"),
        "recovery-required" => t(
            "Требуется восстановление администратором",
            "Administrator recovery required",
        ),
        _ => t("Состояние не подтверждено", "State not verified"),
    }
}
fn err(code: &str) -> String {
    let hint = match code {
        "offline" | "no-network" => t(
            "Нет сети. Восстановите соединение и повторите.",
            "Offline. Reconnect and retry.",
        ),
        "stale-cache" => t(
            "Данные устарели. Обновите список перед изменением.",
            "Cached data is stale. Refresh before making changes.",
        ),
        "trust-unavailable" => t(
            "Активное поколение не подтверждено. Изменения заблокированы.",
            "Active generation not verified. Changes are blocked.",
        ),
        "service-unavailable"
        | "org.freedesktop.DBus.Error.ServiceUnknown"
        | "org.freedesktop.DBus.Error.NameHasNoOwner" => t(
            "Системная служба недоступна. Установленные приложения не проверены.",
            "System service unavailable. Installed applications have not been verified.",
        ),
        "read-failed" => t(
            "Не удалось прочитать данные. Повторите проверку.",
            "Data could not be read. Retry the check.",
        ),
        _ => t(
            "Проверка не удалась. Повторите или откройте диагностику.",
            "Verification failed. Retry or open diagnostics.",
        ),
    };
    format!("{hint} [{code}]")
}
fn field<'a>(c: &'a Value, k: &str) -> &'a str {
    c[k].as_str().unwrap_or("")
}
fn display(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}
fn button(label: &str, f: impl Fn() + 'static) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.connect_clicked(move |_| f());
    b
}
fn add_item(panel: &gtk::Box, label: &str, f: impl Fn() + 'static) {
    panel.append(&button(label, f))
}
fn scrolled(widget: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .child(widget)
        .vexpand(true)
        .hexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build()
}
fn trim_margin(b: &gtk::Box) {
    b.set_margin_top(10);
    b.set_margin_bottom(10);
    b.set_margin_start(12);
    b.set_margin_end(12)
}
type Reply = Result<Value, String>;
pub(super) struct Manager {
    owner: Weak<Window>,
    pub root: gtk::Box,
    pub search: gtk::SearchEntry,
    book: gtk::Notebook,
    queue: gtk::Button,
    badge: gtk::Label,
    loading: gtk::Spinner,
    source: gtk::ComboBoxText,
    group: gtk::ComboBoxText,
    kind: gtk::ComboBoxText,
    pages: Vec<gtk::Box>,
    bus: Bus,
    summary: RefCell<Option<Reply>>,
    pending: RefCell<Pending>,
    storage_block: RefCell<Option<String>>,
    serial: Cell<u64>,
    editing: Cell<bool>,
    busy: Cell<bool>,
    tracking: RefCell<Option<(String, bool)>>,
    previous: RefCell<Option<String>>,
    limit: Cell<usize>,
    status_poll: Cell<bool>,
}
impl Manager {
    pub(super) fn new(w: &Rc<Window>) -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.add_css_class("system-manager");
        trim_margin(&root);
        let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        root.append(&top);
        let menu = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .tooltip_text(t("Меню", "Menu"))
            .build();
        menu.update_property(&[gtk::accessible::Property::Label(t("Меню", "Menu"))]);
        top.append(&menu);
        let search = gtk::SearchEntry::builder()
            .hexpand(true)
            .placeholder_text(t("Поиск приложений", "Search applications"))
            .build();
        top.append(&search);
        let queue = gtk::Button::new();
        top.append(&queue);
        let loading = gtk::Spinner::new();
        top.append(&loading);
        let filters = gtk::MenuButton::builder()
            .icon_name("view-filter-symbolic")
            .tooltip_text(t("Фильтры", "Filters"))
            .build();
        filters.update_property(&[gtk::accessible::Property::Label(t("Фильтры", "Filters"))]);
        top.append(&filters);
        let fp = gtk::Popover::new();
        let fb = gtk::Box::new(gtk::Orientation::Vertical, 6);
        trim_margin(&fb);
        let combo = |label: &str| {
            let b = gtk::ComboBoxText::new();
            b.update_property(&[gtk::accessible::Property::Label(label)]);
            fb.append(&text(label));
            fb.append(&b);
            b
        };
        let source = combo(t("Источник", "Source"));
        let group = combo(t("Группа", "Group"));
        let kind = combo(t("Показать", "Show"));
        for (k, v) in [
            ("all", t("Все приложения", "All applications")),
            ("external", t("Внешние установки", "External installations")),
            ("system", t("Системные компоненты", "System components")),
        ] {
            kind.append(Some(k), v)
        }
        kind.set_active_id(Some("all"));
        fp.set_child(Some(&fb));
        filters.set_popover(Some(&fp));
        let book = gtk::Notebook::new();
        book.set_tab_pos(gtk::PositionType::Top);
        book.set_hexpand(true);
        book.set_vexpand(true);
        let mut pages = Vec::new();
        for name in tabs() {
            let page = gtk::Box::new(gtk::Orientation::Vertical, 7);
            trim_margin(&page);
            let caption = gtk::Label::new(Some(name));
            caption.set_single_line_mode(true);
            caption.set_wrap(false);
            book.append_page(&scrolled(&page), Some(&caption));
            pages.push(page)
        }
        root.append(&book);
        let badge = text("");
        badge.set_selectable(true);
        root.append(&badge);
        let loaded = Pending::load();
        let storage_block = loaded.as_ref().err().cloned();
        let s = Rc::new(Self {
            owner: Rc::downgrade(w),
            root,
            search,
            book,
            queue,
            badge,
            loading,
            source,
            group,
            kind,
            pages,
            bus: Bus::default(),
            summary: RefCell::new(None),
            pending: RefCell::new(loaded.unwrap_or_default()),
            storage_block: RefCell::new(storage_block),
            serial: Cell::new(0),
            editing: Cell::new(false),
            busy: Cell::new(false),
            tracking: RefCell::new(None),
            previous: RefCell::new(None),
            limit: Cell::new(60),
            status_poll: Cell::new(false),
        });
        let weak = Rc::downgrade(&s);
        s.queue.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.queue_dialog()
            }
        });
        let weak = Rc::downgrade(&s);
        s.search.connect_search_changed(move |_| {
            if let Some(s) = weak.upgrade() {
                s.limit.set(60);
                s.render()
            }
        });
        for widget in [&s.source, &s.group, &s.kind] {
            let weak = Rc::downgrade(&s);
            widget.connect_changed(move |_| {
                if let Some(s) = weak.upgrade().filter(|s| !s.editing.get()) {
                    s.limit.set(60);
                    s.render()
                }
            });
        }
        let pop = gtk::Popover::new();
        let b = gtk::Box::new(gtk::Orientation::Vertical, 4);
        trim_margin(&b);
        for (label, route) in [
            (t("История", "History"), "history"),
            (t("Настройки", "Settings"), "settings"),
            (t("Диагностика", "Diagnostics"), "diagnostics"),
            (t("Редактор проекта…", "Project editor…"), "overview"),
        ] {
            let weak = Rc::downgrade(&s);
            let p = pop.downgrade();
            add_item(&b, label, move || {
                if let Some(s) = weak.upgrade() {
                    if let Some(p) = p.upgrade() {
                        p.popdown()
                    }
                    if route == "diagnostics" {
                        s.diagnostics()
                    } else if route == "history" {
                        s.history()
                    } else if let Some(w) = s.owner.upgrade() {
                        w.show_project(route)
                    }
                }
            });
        }
        pop.set_child(Some(&b));
        menu.set_popover(Some(&pop));
        let weak = Rc::downgrade(&s);
        let fp = fp.downgrade();
        add_item(
            &fb,
            t("Сбросить фильтры", "Reset filters"),
            move || {
                if let Some(s) = weak.upgrade() {
                    s.reset();
                    if let Some(p) = fp.upgrade() {
                        p.popdown()
                    }
                }
            },
        );
        s.render();
        s
    }
    fn reset(self: &Rc<Self>) {
        self.editing.set(true);
        self.source.set_active_id(Some("*"));
        self.group.set_active_id(Some("*"));
        self.kind.set_active_id(Some("all"));
        self.search.set_text("");
        self.editing.set(false);
        self.limit.set(60);
        self.render()
    }
    fn msg(&self, s: &str) {
        self.badge.set_text(s);
        self.badge
            .announce(s, gtk::AccessibleAnnouncementPriority::Medium)
    }
    pub(super) fn select(&self, n: u32) {
        self.book.set_current_page(Some(n))
    }
    pub(super) fn start(self: &Rc<Self>) {
        self.refresh();
        if self.pending.borrow().active.is_some() {
            self.status()
        }
    }
    fn call(self: &Rc<Self>, req: Request, cb: impl FnOnce(&Rc<Self>, Reply) + 'static) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Some(s) = weak.upgrade() else { return };
            let res = s.bus.call(req).await;
            if s.owner.upgrade().is_some_and(|w| !w.closing.get()) {
                cb(&s, res)
            }
        });
    }
    fn refresh(self: &Rc<Self>) {
        let seq = self.serial.get() + 1;
        self.serial.set(seq);
        *self.summary.borrow_mut() = None;
        self.render();
        self.call(Request::Summary, move |s, r| {
            if s.serial.get() != seq {
                return;
            }
            let r = r.and_then(|v| {
                if v["available"] != true {
                    return Err(v["code"].as_str().unwrap_or("trust-unavailable").into());
                }
                if !v["canApply"].is_boolean() {
                    return Err("invalid-reply".into());
                }
                m::cards(&v)?;
                Ok(v)
            });
            *s.summary.borrow_mut() = Some(r);
            s.repopulate();
            s.render()
        })
    }
    fn repopulate(&self) {
        self.editing.set(true);
        let data = self.summary.borrow();
        let cards = data
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|v| v["cards"].as_array());
        for (widget, k) in [(&self.source, "source"), (&self.group, "group")] {
            let old = widget.active_id();
            widget.remove_all();
            widget.append(Some("*"), t("Все", "All"));
            let set: BTreeSet<_> = cards
                .into_iter()
                .flatten()
                .filter_map(|c| c[k].as_str())
                .filter(|s| !s.is_empty() && *s != "*")
                .collect();
            for value in set {
                widget.append(Some(value), &display(value));
            }
            if !widget.set_active_id(old.as_deref()) {
                widget.set_active_id(Some("*"));
            }
            if widget.active_id().is_none() {
                widget.set_active_id(Some("*"));
            }
        }
        self.editing.set(false)
    }
    fn locked(&self) -> bool {
        self.busy.get()
            || self.pending.borrow().active.is_some()
            || self.storage_block.borrow().is_some()
    }
    fn filtered(&self, c: &Value) -> bool {
        for (b, k) in [(&self.source, "source"), (&self.group, "group")] {
            if let Some(v) = b.active_id().filter(|v| v.as_str() != "*") {
                if c[k].as_str() != Some(v.as_str()) {
                    return false;
                }
            }
        }
        match self.kind.active_id().as_deref() {
            Some("external")
                if !c["externalProviders"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty()) =>
            {
                return false
            }
            Some("system")
                if c["actual"] != "module"
                    && !c["requiredBy"].as_array().is_some_and(|v| !v.is_empty()) =>
            {
                return false
            }
            _ => {}
        }
        let q = self.search.text().trim().to_lowercase();
        q.is_empty()
            || ["title", "description", "attribute", "id"]
                .iter()
                .any(|k| field(c, k).to_lowercase().contains(&q))
    }
    fn render(self: &Rc<Self>) {
        let selection = self.pending.borrow();
        self.queue.set_label(&format!(
            "{} · {}",
            t("Очередь", "Queue"),
            selection.queue.len()
        ));
        drop(selection);
        let data = self.summary.borrow();
        let loading = data.is_none() || self.busy.get();
        self.loading.set_spinning(loading);
        self.loading.set_visible(loading);
        for (i, p) in self.pages.iter().enumerate() {
            clear(p);
            match data.as_ref() {
                None => p.append(&text(t("Загрузка данных службы…", "Loading service data…"))),
                Some(Err(e)) => {
                    p.append(&text(&err(e)));
                    self.link(p, t("Повторить", "Retry"), |s| s.refresh());
                }
                Some(Ok(v)) => {
                    if v["canApply"] != true {
                        p.append(&text(&format!(
                            "{}: {}",
                            t("Только просмотр", "Read only"),
                            v["code"]
                                .as_str()
                                .unwrap_or(t("применение недоступно", "apply unavailable"))
                        )))
                    }
                    let rows = v["cards"].as_array().unwrap();
                    let subset: Vec<_> = rows
                        .iter()
                        .filter(|c| m::matches_tab(c, TABS[i]) && self.filtered(c))
                        .collect();
                    if subset.is_empty() {
                        let msg = if TABS[i] == Tab::Installed {
                            t(
                                "Нет подтверждённых установок для этих фильтров.",
                                "No verified installations match these filters.",
                            )
                        } else if TABS[i] == Tab::Updates {
                            t("Нет известных обновлений для этих фильтров. Это не подтверждает, что все проверки прошли.","No known updates match these filters. This does not confirm that all checks succeeded.")
                        } else {
                            t("Нет подходящих приложений.", "No matching applications.")
                        };
                        p.append(&text(msg));
                        self.link(p, t("Сбросить фильтры", "Reset filters"), |s| s.reset())
                    }
                    if TABS[i] == Tab::Updates && !subset.is_empty() {
                        let permitted = subset
                            .iter()
                            .filter(|c| {
                                c["actions"]
                                    .as_array()
                                    .is_some_and(|v| v.iter().any(|a| a == "update"))
                            })
                            .map(|c| (*c).clone())
                            .collect::<Vec<_>>();
                        if !permitted.is_empty() && !self.locked() && v["canApply"] == true {
                            self.link(
                                p,
                                t(
                                    "Обновить все доступные приложения…",
                                    "Update all available applications…",
                                ),
                                move |s| s.batch(&permitted),
                            );
                        }
                    }
                    for shared in [false, true] {
                        let rs = subset.iter().take(self.limit.get()).filter(|c| {
                            c["actions"]
                                .as_array()
                                .is_some_and(|arr| arr.iter().any(|a| a == "update-source"))
                                == shared
                        });
                        let mut heading = false;
                        for c in rs {
                            if TABS[i] == Tab::Updates && !heading {
                                p.append(&text(if shared {
                                    t("Общие системные источники", "Shared system sources")
                                } else {
                                    t("Приложения", "Applications")
                                }));
                                heading = true
                            }
                            self.row(p, c, v["canApply"] == true && !self.locked())
                        }
                    }
                    if subset.len() > self.limit.get() {
                        self.link(p, t("Показать ещё", "Show more"), |s| {
                            s.limit.set(s.limit.get() + 60);
                            s.render()
                        })
                    }
                }
            }
        }
        if let Some(e) = self.storage_block.borrow().as_ref() {
            self.msg(&format!(
                "{}: {e}",
                t(
                    "Очередь недоступна; изменения запрещены",
                    "Queue unavailable; changes blocked"
                )
            ))
        }
    }
    fn link(self: &Rc<Self>, p: &gtk::Box, label: &str, f: impl Fn(&Rc<Self>) + 'static) {
        let weak = Rc::downgrade(self);
        add_item(p, label, move || {
            if let Some(s) = weak.upgrade() {
                f(&s)
            }
        })
    }
    fn row(self: &Rc<Self>, p: &gtk::Box, c: &Value, can: bool) {
        let outer = gtk::Box::new(gtk::Orientation::Vertical, 4);
        outer.add_css_class("manager-card");
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.append(&gtk::Image::from_icon_name(
            "application-x-executable-symbolic",
        ));
        let title = field(c, "title");
        let title = if title.is_empty() {
            field(c, "id")
        } else {
            title
        };
        let caption = text(&display(title));
        caption.add_css_class("heading");
        head.append(&caption);
        outer.append(&head);
        if !field(c, "description").is_empty() {
            outer.append(&text(&display(field(c, "description"))))
        }
        let unknown = t("не подтверждено", "unverified");
        let actual = match field(c, "actual") {
            "direct" => t("прямая установка", "direct installation"),
            "module" => t("системный модуль", "system module"),
            "absent" => t("управляемой установки нет", "no managed installation"),
            _ => unknown,
        };
        let flag = if c["declared"] == true {
            t("есть декларация", "declared")
        } else {
            t("нет декларации", "not declared")
        };
        outer.append(&text(&display(&format!(
            "{}: {} · {} · {}\n{}: {}  →  {}: {}\n{}: {}",
            t("Система", "System"),
            actual,
            flag,
            field(c, "source"),
            t("Активная версия", "Active version"),
            c["actualVersion"].as_str().unwrap_or(unknown),
            t("Доступна", "Available"),
            c["availableVersion"].as_str().unwrap_or(unknown),
            t("Ожидается", "Pending"),
            self.pending
                .borrow()
                .queue
                .get(field(c, "id"))
                .map(|a| name(a))
                .or_else(|| c["expected"].as_str().map(name))
                .unwrap_or(t("нет", "none"))
        ))));
        let detail = gtk::Expander::new(Some(t("Подробности", "Details")));
        let l = text(&display(
            &serde_json::to_string_pretty(c).unwrap_or_default(),
        ));
        l.set_selectable(true);
        detail.set_child(Some(&l));
        outer.append(&detail);
        if can {
            for a in c["actions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|a| m::action(a))
            {
                let record = c.clone();
                let act = a.to_owned();
                self.link(&outer, name(a), move |s| s.add(&record, &act, true));
                let record = c.clone();
                let act = a.to_owned();
                let title = format!("{}: {}", t("В очередь", "Add to queue"), name(a));
                self.link(&outer, &title, move |s| s.add(&record, &act, false));
            }
        }
        p.append(&outer);
        p.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    }

    fn commit_local(&self, p: Pending) -> bool {
        match p.save() {
            Ok(()) => {
                self.pending.replace(p);
                true
            }
            Err(e) => {
                self.storage_block.replace(Some(e));
                false
            }
        }
    }
    fn add(self: &Rc<Self>, c: &Value, a: &str, review: bool) {
        if self.locked() {
            return;
        }
        let mut p = self.pending.borrow().clone();
        match m::requested(&mut p.queue, c, a) {
            Ok(()) => {
                let ok = self.commit_local(p);
                self.render();
                if ok && review {
                    self.prepare()
                }
            }
            Err(e) => self.msg(&err(&e)),
        }
    }
    fn batch(self: &Rc<Self>, rows: &[Value]) {
        if self.locked() {
            return;
        }
        let mut p = self.pending.borrow().clone();
        for c in rows {
            if let Err(e) = m::requested(&mut p.queue, c, "update") {
                self.msg(&err(&e));
                return;
            }
        }
        let ok = self.commit_local(p);
        self.render();
        if ok {
            self.prepare()
        }
    }
    fn dialog(&self, title: &str) -> Option<(gtk::Dialog, gtk::Box)> {
        let w = self.owner.upgrade()?;
        let d = gtk::Dialog::builder()
            .transient_for(&w.window)
            .modal(true)
            .title(title)
            .default_width(520)
            .default_height(420)
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        trim_margin(&body);
        d.content_area().append(&scrolled(&body));
        Some((d, body))
    }
    fn close_only(d: &gtk::Dialog) {
        d.add_button(t("Закрыть", "Close"), gtk::ResponseType::Close);
        d.connect_response(|d, _| d.close());
        d.present();
    }
    fn queue_dialog(self: &Rc<Self>) {
        let Some((d, b)) = self.dialog(t("Очередь операций", "Operation queue"))
        else {
            return;
        };
        let p = self.pending.borrow().clone();
        if p.queue.is_empty() {
            b.append(&text(t("Очередь пуста.", "The queue is empty.")))
        } else {
            for (k, a) in &p.queue {
                b.append(&text(&format!("{}: {}", name(a), display(k))));
            }
        }
        if let Some(id) = p.active {
            b.append(&text(&format!("{}: {}", t("План", "Plan"), display(&id))));
            let state = self.tracking.borrow().clone();
            b.append(&text(state.as_ref().map(|(s, _)| stage_name(s)).unwrap_or(
                t("Состояние ещё не подтверждено", "State not yet verified"),
            )));
            let dd = d.downgrade();
            self.link(
                &b,
                t("Проверить статус", "Check status"),
                move |s| {
                    if let Some(d) = dd.upgrade() {
                        d.close()
                    }
                    s.status()
                },
            );
            if let Some((stage, can)) = state {
                if can {
                    let k = id.clone();
                    let dd = d.downgrade();
                    self.link(
                        &b,
                        t("Отменить план", "Cancel plan"),
                        move |s| {
                            if let Some(d) = dd.upgrade() {
                                d.close()
                            }
                            s.cancel(k.clone())
                        },
                    )
                }
                if matches!(
                    stage.as_str(),
                    "completed" | "cancelled" | "rolled-back" | "build-failed"
                ) {
                    let dd = d.downgrade();
                    self.link(
                        &b,
                        t("Закрыть этот план", "Dismiss this plan"),
                        move |s| {
                            if let Some(d) = dd.upgrade() {
                                d.close()
                            }
                            let mut p = s.pending.borrow().clone();
                            p.active = None;
                            if s.commit_local(p) {
                                s.tracking.take();
                            }
                            s.render()
                        },
                    )
                }
            }
        } else if !p.queue.is_empty() && !self.locked() {
            let dd = d.downgrade();
            self.link(
                &b,
                t("Просмотреть план…", "Review plan…"),
                move |s| {
                    if let Some(d) = dd.upgrade() {
                        d.close()
                    }
                    s.prepare()
                },
            );
            let dd = d.downgrade();
            self.link(
                &b,
                t("Очистить очередь", "Clear queue"),
                move |s| {
                    if let Some(d) = dd.upgrade() {
                        d.close()
                    }
                    let mut p = s.pending.borrow().clone();
                    p.queue.clear();
                    s.commit_local(p);
                    s.render()
                },
            );
        }
        Self::close_only(&d)
    }
    fn history(self: &Rc<Self>) {
        let Some((d, b)) = self.dialog(t("История", "History")) else {
            return;
        };
        if let Some((s, _)) = self.tracking.borrow().as_ref() {
            b.append(&text(stage_name(s)))
        } else if let Some(s) = self.previous.borrow().as_ref() {
            b.append(&text(stage_name(s)))
        } else {
            b.append(&text(t(
                "Подтверждённых результатов в этом окне пока нет.",
                "No verified result in this window yet.",
            )))
        }
        let dd = d.downgrade();
        self.link(
            &b,
            t("История редактора проекта…", "Project editor history…"),
            move |s| {
                if let Some(d) = dd.upgrade() {
                    d.close()
                }
                if let Some(w) = s.owner.upgrade() {
                    w.show_project("history")
                }
            },
        );
        Self::close_only(&d)
    }
    fn diagnostics(self: &Rc<Self>) {
        let Some((d, b)) = self.dialog(t("Диагностика", "Diagnostics")) else {
            return;
        };
        b.append(&text("org.mosaic.Updater1 · /org/mosaic/Updater1"));
        match self.summary.borrow().as_ref() {
            Some(Ok(v)) => {
                let mut summary = v.clone();
                if let Some(o) = summary.as_object_mut() {
                    o.shift_remove("cards");
                }
                let lab = text(&display(&format!("{summary:#}")));
                lab.set_selectable(true);
                b.append(&lab)
            }
            Some(Err(e)) => b.append(&text(&err(e))),
            None => b.append(&text(t("Загрузка…", "Loading…"))),
        }
        let dd = d.downgrade();
        self.link(
            &b,
            t("Обновить данные", "Refresh data"),
            move |s| {
                if let Some(d) = dd.upgrade() {
                    d.close()
                }
                s.refresh()
            },
        );
        Self::close_only(&d)
    }
    fn prepare(self: &Rc<Self>) {
        if self.locked() || self.pending.borrow().queue.is_empty() {
            return;
        }
        if !self
            .summary
            .borrow()
            .as_ref()
            .is_some_and(|r| r.as_ref().is_ok_and(|v| v["canApply"] == true))
        {
            self.msg(&err("trust-unavailable"));
            return;
        }
        let p = self.pending.borrow();
        let shared = p.queue.values().any(|a| a == "update-source");
        let pairs = p
            .queue
            .iter()
            .map(|(k, a)| (a.clone(), k.clone()))
            .collect::<Vec<_>>();
        drop(p);
        self.busy.set(true);
        self.render();
        self.msg(t("Служба готовит план…", "Preparing plan…"));
        self.call(Request::Prepare(pairs), move |s, r| {
            match r.and_then(|v| {
                m::review(&v)?;
                Ok(v)
            }) {
                Ok(v) => s.preview(v, shared),
                Err(e) => {
                    s.busy.set(false);
                    s.msg(&err(&e));
                    s.render()
                }
            }
        })
    }
    fn preview(self: &Rc<Self>, v: Value, shared: bool) {
        let Some((d, b)) = self.dialog(t("Проверить план", "Review plan")) else {
            self.busy.set(false);
            return;
        };
        let k = m::review(&v).unwrap().to_owned();
        for (label, f) in [
            (t("Изменения", "Changes"), "changes"),
            (
                t("Затронутые пакеты", "Affected packages"),
                "affectedPackages",
            ),
            (t("Исходное поколение", "Base generation"), "baseGeneration"),
            (t("Инициатор (UID)", "Initiator (UID)"), "initiator"),
            (
                t("Действителен до (Unix)", "Expires at (Unix)"),
                "expiresAt",
            ),
            (
                t("Объём загрузки, байт", "Download size, bytes"),
                "downloadBytes",
            ),
            (t("Перезапуск", "Restart required"), "restartRequired"),
            (t("Исходные хеши", "Input hashes"), "inputHashes"),
            (t("Хеши результата", "Result hashes"), "resultHashes"),
        ] {
            let val = if v[f].is_null() {
                t("неизвестно", "unknown").to_string()
            } else {
                display(&format!("{:#}", v[f]))
            };
            let l = text(&format!("{label}: {val}"));
            l.set_selectable(true);
            b.append(&l)
        }
        let yes = d.add_button(
            t("Подтвердить и авторизоваться", "Confirm and authorize"),
            gtk::ResponseType::Accept,
        );
        d.add_button(t("Отказаться", "Decline"), gtk::ResponseType::Cancel);
        d.set_default_response(gtk::ResponseType::Cancel);
        if shared || v["sharedSource"] == true {
            let consent = gtk::CheckButton::with_label(t(
                "Согласен на изменения общего источника и затронутых пакетов",
                "I agree to change the shared source and affected packages",
            ));
            yes.set_sensitive(false);
            consent.connect_toggled(move |c| yes.set_sensitive(c.is_active()));
            b.append(&consent)
        }
        let weak = Rc::downgrade(self);
        let handled = Rc::new(Cell::new(false));
        let hr = handled.clone();
        let id = k.clone();
        d.connect_response(move |d, r| {
            if hr.replace(true) {
                return;
            }
            d.close();
            if let Some(s) = weak.upgrade() {
                if r == gtk::ResponseType::Accept {
                    s.apply(id.clone())
                } else {
                    s.refuse(id.clone())
                }
            }
        });
        let weak = Rc::downgrade(self);
        d.connect_close_request(move |_| {
            if !handled.replace(true) {
                if let Some(s) = weak.upgrade() {
                    s.refuse(k.clone())
                }
            }
            glib::Propagation::Proceed
        });
        d.present()
    }
    fn refuse(self: &Rc<Self>, k: String) {
        self.call(Request::Cancel(k.clone()), move |s, r| {
            s.busy.set(false);
            match r.and_then(|v| m::stage(&v, &k)) {
                Ok((stage, _)) => s.msg(stage_name(&stage)),
                Err(e) => s.msg(&err(&e)),
            }
            s.render()
        })
    }
    fn apply(self: &Rc<Self>, k: String) {
        let mut p = self.pending.borrow().clone();
        p.active = Some(k.clone());
        if !self.commit_local(p) {
            self.busy.set(false);
            self.render();
            return;
        }
        self.call(Request::Apply(k.clone()), move |s, r| {
            s.busy.set(false);
            match r.and_then(|v| m::stage(&v, &k)) {
                Ok((stage, can)) => s.observed(&stage, can),
                Err(e) => {
                    s.msg(&format!(
                        "{} {}",
                        err(&e),
                        t(
                            "Проверьте статус плана; применение не будет повторено автоматически.",
                            "Check plan status; apply will not be replayed automatically."
                        )
                    ));
                    s.render();
                    s.later()
                }
            }
        })
    }
    fn cancel(self: &Rc<Self>, k: String) {
        if self.busy.replace(true) {
            return;
        }
        self.call(Request::Cancel(k.clone()), move |s, r| {
            s.busy.set(false);
            match r.and_then(|v| m::stage(&v, &k)) {
                Ok((st, can)) => s.observed(&st, can),
                Err(e) => {
                    s.msg(&err(&e));
                    s.render();
                    s.status()
                }
            }
        })
    }
    fn status(self: &Rc<Self>) {
        let Some(k) = self.pending.borrow().active.clone() else {
            return;
        };
        self.call(Request::Status(k.clone()), move |s, r| {
            if s.pending.borrow().active.as_deref() != Some(&k) {
                return;
            }
            match r.and_then(|v| m::stage(&v, &k)) {
                Ok((st, can)) => s.observed(&st, can),
                Err(e) => {
                    s.msg(&err(&e));
                    s.render()
                }
            }
        })
    }
    fn later(self: &Rc<Self>) {
        if self.status_poll.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_secs(2), move || {
            if let Some(s) = weak.upgrade() {
                s.status_poll.set(false);
                if s.owner.upgrade().is_some_and(|w| !w.closing.get()) {
                    s.status()
                }
            }
        });
    }
    fn observed(self: &Rc<Self>, st: &str, can: bool) {
        let before = self.tracking.replace(Some((st.into(), can)));
        self.msg(stage_name(st));
        if st == "completed" && !self.pending.borrow().queue.is_empty() {
            let mut p = self.pending.borrow().clone();
            p.queue.clear();
            self.commit_local(p);
        }
        let transient = matches!(st, "building" | "committing" | "verifying");
        if !transient {
            self.previous.replace(Some(st.to_owned()));
        }
        if transient {
            self.later()
        } else if st == "completed" && !before.is_some_and(|(s, _)| s == st) {
            self.refresh()
        }
        self.render()
    }
}
