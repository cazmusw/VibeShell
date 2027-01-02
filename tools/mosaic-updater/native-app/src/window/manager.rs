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
fn blocked_reason(code: &str) -> String {
    let s = match code {
        "required-component" => t(
            "От компонента зависят другие записи.",
            "Other records require this component.",
        ),
        "not-a-managed-direct-installation" | "not-a-managed-installation" => t(
            "Нет отдельной управляемой установки.",
            "There is no separately managed installation.",
        ),
        "multiple-declarative-owners" => t(
            "У этой установки несколько владельцев.",
            "Multiple declarations own this installation.",
        ),
        "attached-source-not-an-application" => t(
            "Это источник, связанный с программой.",
            "This is a source attached to another application.",
        ),
        "ownership-unverified" | "unverified-state" => t(
            "Происхождение активной установки не подтверждено.",
            "The active installation has no verified owner.",
        ),
        "unsupported-type" | "unsupported-record" => t(
            "Для этого типа удаление не поддерживается.",
            "This record type cannot be removed.",
        ),
        _ => t(
            "Политика не разрешает удаление.",
            "Removal is blocked by policy.",
        ),
    };
    format!("{s} [{code}]")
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
        "protected-policy-unavailable"=>t("Политика системного применения не настроена.","System application policy is not configured."),
        "recovery-required"=>t("Служба заблокировала изменения до проверки восстановления администратором.","Changes are blocked pending administrator recovery."),

        "shared-source-separate-plan"=>t("Общему источнику нужен отдельный план. Сначала завершите или очистите очередь.","A shared source needs its own plan. Finish or clear the current queue first."),
        "not-authorized"=>t("Авторизация не получена. Снова проверьте статус плана, прежде чем отменять или готовить новый.","Authorization was not granted. Check the plan status before cancelling or preparing a new one."),
        "unknown-plan"=>t("Служба не нашла план. Это не подтверждает отмену: сверьте активную систему перед повторной попыткой.","Plan not found. This does not confirm cancellation; reconcile the active system before retrying."),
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
fn selected(w: &gtk::DropDown) -> Option<String> {
    if w.selected() == 0 {
        return None;
    }
    w.selected_item()
        .and_downcast::<gtk::StringObject>()
        .map(|o| o.string().to_string())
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
    source: gtk::DropDown,
    group: gtk::DropDown,
    kind: gtk::DropDown,
    pages: Vec<gtk::Box>,
    bus: Bus,
    summary: RefCell<Option<Reply>>,
    pending: RefCell<Pending>,
    storage_block: RefCell<Option<String>>,
    serial: Cell<u64>,
    editing: Cell<bool>,
    busy: Cell<bool>,
    tracking: RefCell<Option<(String, bool)>>,
    launchers: RefCell<std::collections::BTreeMap<String, crate::system_launch::Entry>>,
    limit: Cell<usize>,
    status_poll: Cell<bool>,
    submitted_here: Cell<bool>,
    status_epoch: Cell<u64>,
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
            let b = gtk::DropDown::from_strings(&[]);
            b.update_property(&[gtk::accessible::Property::Label(label)]);
            fb.append(&text(label));
            fb.append(&b);
            b
        };
        let source = combo(t("Источник", "Source"));
        let group = combo(t("Группа", "Group"));
        let kind = combo(t("Показать", "Show"));
        kind.set_model(Some(&gtk::StringList::new(&[
            t("Все приложения", "All applications"),
            t("Внешние установки", "External installations"),
            t("Системные компоненты", "System components"),
        ])));
        kind.set_selected(0);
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
            launchers: Default::default(),
            limit: Cell::new(60),
            status_poll: Cell::new(false),
            submitted_here: Cell::new(false),
            status_epoch: Cell::new(0),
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
            widget.connect_selected_notify(move |_| {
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
        self.source.set_selected(0);
        self.group.set_selected(0);
        self.kind.set_selected(0);
        self.search.set_text("");
        self.editing.set(false);
        self.limit.set(60);
        self.render()
    }
    fn msg(&self, s: &str) {
        if self.badge.text() == s {
            return;
        }
        self.badge.set_text(s);
        self.badge
            .announce(s, gtk::AccessibleAnnouncementPriority::Medium)
    }
    #[cfg(test)]
    pub(super) fn assert_progress_focus(self: &Rc<Self>) {
        // Exercise real GTK widgets with a labeled projection fixture, not a
        // synthetic daemon operation or an assertion about host installation.
        self.serial.set(self.serial.get() + 1);
        let sample = serde_json::json!({"sample":{"title":"Sample","source":"test","version":"1"}});
        self.summary.replace(Some(Ok(
            m::read_only_cards(&sample, "trust-unavailable").unwrap()
        )));
        self.repopulate();
        self.select(0);
        self.render();
        fn retry(w: &gtk::Widget) -> Option<gtk::Button> {
            if let Some(b) = w.downcast_ref::<gtk::Button>().filter(|b| {
                b.label().as_deref() == Some(t("Проверить службу снова", "Retry service"))
            }) {
                return Some(b.clone());
            }
            let mut child = w.first_child();
            while let Some(c) = child {
                if let Some(b) = retry(&c) {
                    return Some(b);
                }
                child = c.next_sibling()
            }
            None
        }
        let first = retry(self.pages[0].upcast_ref()).expect("read-only retry control");
        assert!(first.grab_focus());
        self.observed("building", true);
        let focused = retry(self.pages[0].upcast_ref()).unwrap();
        assert!(focused.has_focus());
        assert!(self.loading.is_visible() && self.loading.is_spinning());
        let message = self.badge.text();
        self.observed("building", true);
        assert!(focused.has_focus() && focused.is_mapped());
        assert_eq!(self.badge.text(), message);
        assert_eq!(
            focused,
            retry(self.pages[0].upcast_ref()).unwrap(),
            "unchanged poll rebuilt the focused control"
        );
    }
    #[cfg(test)]
    pub(super) fn test_notebook(&self) -> gtk::Notebook {
        self.book.clone()
    }
    pub(super) fn show_queue(self: &Rc<Self>) {
        self.queue_dialog()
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
        self.launchers.borrow_mut().clear();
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
            match r {
                Ok(v) => {
                    let outputs = v["cards"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|c| matches!(c["actual"].as_str(), Some("direct" | "module")))
                        .filter_map(|c| {
                            Some((
                                c["id"].as_str()?.to_owned(),
                                c["storePath"].as_str()?.to_owned(),
                            ))
                        })
                        .take(3000)
                        .collect::<Vec<_>>();
                    let weak = Rc::downgrade(s);
                    glib::spawn_future_local(async move {
                        let result = gtk::gio::spawn_blocking(move || {
                            outputs
                                .into_iter()
                                .map(|(k, out)| (k, crate::system_launch::inspect(&out)))
                                .collect::<std::collections::BTreeMap<_, _>>()
                        })
                        .await;
                        if let (Ok(result), Some(s)) =
                            (result, weak.upgrade().filter(|s| s.serial.get() == seq))
                        {
                            s.launchers.replace(result);
                            s.render()
                        }
                    });
                    s.summary.replace(Some(Ok(v)));
                    s.repopulate();
                    s.render()
                }
                Err(e) => {
                    let weak = Rc::downgrade(s);
                    glib::spawn_future_local(async move {
                        let fallback = gtk::gio::spawn_blocking({
                            let reason = e.clone();
                            move || -> Result<Value, String> {
                                use std::io::Read;
                                let f = std::fs::File::open(
                                    "/run/current-system/etc/mosaic-updater/catalog.json",
                                )
                                .map_err(|_| "catalog-unavailable")?;
                                let meta = f.metadata().map_err(|_| "read-failed")?;
                                if !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
                                    return Err("invalid-catalog".into());
                                }
                                let mut raw = Vec::new();
                                f.take(8 * 1024 * 1024 + 1)
                                    .read_to_end(&mut raw)
                                    .map_err(|_| "read-failed")?;
                                if raw.len() > 8 * 1024 * 1024 {
                                    return Err("invalid-catalog".into());
                                }
                                let v =
                                    serde_json::from_slice(&raw).map_err(|_| "invalid-catalog")?;
                                m::read_only_cards(&v, &reason)
                            }
                        })
                        .await
                        .ok()
                        .and_then(Result::ok);
                        if let Some(s) = weak.upgrade().filter(|s| s.serial.get() == seq) {
                            s.summary.replace(Some(fallback.ok_or(e)));
                            s.repopulate();
                            s.render();
                        }
                    });
                }
            }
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
            let old = selected(widget);
            let mut list = vec![t("Все", "All")];
            let set: BTreeSet<_> = cards
                .into_iter()
                .flatten()
                .filter_map(|c| c[k].as_str())
                .filter(|s| !s.is_empty())
                .collect();
            list.extend(set);
            let n = old
                .as_deref()
                .and_then(|v| list.iter().skip(1).position(|k| *k == v))
                .map_or(0, |n| n as u32 + 1);
            widget.set_model(Some(&gtk::StringList::new(&list)));
            widget.set_selected(n);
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
            if let Some(v) = selected(b) {
                if c[k].as_str() != Some(v.as_str()) {
                    return false;
                }
            }
        }
        match self.kind.selected() {
            1 if c["externalProviders"]
                .as_array()
                .is_none_or(|v| v.is_empty()) =>
            {
                return false
            }
            2 if c["actual"] != "module"
                && c["requiredBy"].as_array().is_none_or(|v| v.is_empty()) =>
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
        let focus = self
            .owner
            .upgrade()
            .and_then(|w| gtk::prelude::GtkWindowExt::focus(&w.window))
            .and_then(|f| {
                let page = self.pages.iter().position(|p| f.is_ancestor(p))?;
                let mut cur = Some(f);
                let mut key = String::new();
                while let Some(w) = cur {
                    if w.widget_name().starts_with("manager-focus:") {
                        key = w.widget_name().to_string();
                        break;
                    }
                    cur = w.parent()
                }
                Some((page, key))
            });
        let selection = self.pending.borrow();
        self.queue.set_label(&format!(
            "{} · {}",
            t("Очередь", "Queue"),
            selection.queue.len()
        ));
        drop(selection);
        let data = self.summary.borrow();
        let tracking = self.tracking.borrow();
        let working = tracking.as_ref().map(|(st, _)| st.as_str());
        let loading = data.is_none() || self.busy.get() || m::progress(working);
        if let Some(st) = working.filter(|s| m::progress(Some(s))) {
            self.loading
                .update_property(&[gtk::accessible::Property::Label(stage_name(st))]);
            self.loading.set_tooltip_text(Some(stage_name(st)));
        }
        drop(tracking);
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
                            v["code"].as_str().map(err).unwrap_or_else(|| t(
                                "применение недоступно",
                                "apply unavailable"
                            )
                            .into())
                        )))
                    }
                    if v["catalogSnapshot"] == true {
                        p.append(&text(t("Показан снимок каталога поколения, не перечень установленных приложений.","Showing the generation catalog snapshot, not an installed-app inventory.")));
                        self.link(
                            p,
                            t("Проверить службу снова", "Retry service"),
                            |s| s.refresh(),
                        )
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
        if let Some((n, key)) = focus {
            fn match_widget(w: &gtk::Widget, key: &str) -> Option<gtk::Widget> {
                if w.widget_name() == key {
                    return Some(w.clone());
                }
                let mut child = w.first_child();
                while let Some(c) = child {
                    if let Some(found) = match_widget(&c, key) {
                        return Some(found);
                    }
                    child = c.next_sibling()
                }
                None
            }
            let restored = !key.is_empty()
                && match_widget(self.pages[n].upcast_ref(), &key).is_some_and(|w| {
                    w.grab_focus() || w.child_focus(gtk::DirectionType::TabForward)
                });
            if !restored {
                self.queue.grab_focus();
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
        let btn = button(label, move || {
            if let Some(s) = weak.upgrade() {
                f(&s)
            }
        });
        btn.set_widget_name(&format!("manager-focus:{}:{}", p.widget_name(), label));
        p.append(&btn);
    }
    fn row(self: &Rc<Self>, p: &gtk::Box, c: &Value, can: bool) {
        let outer = gtk::Box::new(gtk::Orientation::Vertical, 4);
        outer.add_css_class("manager-card");
        outer.set_widget_name(&format!("manager-card:{}", field(c, "id")));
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
        let flag = match c["declared"].as_bool() {
            Some(true) => t("есть декларация", "declared"),
            Some(false) => t("нет декларации", "not declared"),
            None => t("декларация не проверена", "declaration unverified"),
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
        if let Some(version) = c["catalogVersion"].as_str().filter(|s| !s.is_empty()) {
            outer.append(&text(&format!(
                "{}: {}",
                t("Версия в снимке каталога", "Catalog snapshot version"),
                display(version)
            )))
        }
        if let Some(reasons) = c["blocked"].as_array() {
            for reason in reasons.iter().filter(|r| r["action"] == "remove") {
                outer.append(&text(&format!(
                    "{}: {}",
                    t("Почему нельзя удалить", "Why removal is unavailable"),
                    blocked_reason(field(reason, "reason"))
                )))
            }
        }
        if let Some(app) = self.launchers.borrow().get(field(c, "id")) {
            for (title, path) in &app.apps {
                let label = format!("{}: {}", t("Открыть", "Open"), display(title));
                let key = field(c, "id").to_owned();
                let out = field(c, "storePath").to_owned();
                let file = path.clone();
                self.link(&outer, &label, move |s| {
                    s.launch(key.clone(), out.clone(), file.clone())
                });
            }
            if app.apps.is_empty() && !app.commands.is_empty() {
                outer.append(&text(&format!(
                    "{}: {}",
                    t("Команды в терминале", "Terminal commands"),
                    app.commands.join(", ")
                )))
            }
        }
        let providers = c["externalProviders"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>();
        if !providers.is_empty() {
            outer.append(&text(&format!(
                "{}: {}",
                t("Внешние установки", "External installations"),
                display(&providers.join(", "))
            )))
        }
        let detail = gtk::Expander::new(Some(t("Подробности", "Details")));
        detail.set_widget_name(&format!("manager-focus:details:{}", field(c, "id")));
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

    fn launch(self: &Rc<Self>, id: String, out: String, path: std::path::PathBuf) {
        self.call(Request::Summary, move |s, r| {
            let result = r.and_then(|v| {
                if v["available"] != true
                    || !m::cards(&v)?.iter().any(|c| {
                        c["id"] == id
                            && c["storePath"] == out
                            && matches!(c["actual"].as_str(), Some("direct" | "module"))
                    })
                {
                    return Err("active-launcher-changed".into());
                }
                let w = s.owner.upgrade().ok_or("window-closed")?;
                if !(w.io.recheck_desktop)(&path)
                    || path.parent()
                        != Some(
                            std::path::Path::new(&out)
                                .join("share/applications")
                                .as_path(),
                        )
                {
                    return Err("active-launcher-changed".into());
                }
                let a = gio_unix::DesktopAppInfo::from_filename(&path)
                    .filter(|a| a.should_show())
                    .ok_or("launcher-unavailable")?;
                a.launch(&[], gtk::gio::AppLaunchContext::NONE)
                    .map_err(|_| "launch-failed".into())
            });
            match result {
                Ok(()) => s.msg(t("Запрос запуска отправлен.", "Launch request sent.")),
                Err(e) => s.msg(&err(&e)),
            }
        })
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
    fn dialog(&self, title: &str) -> Option<(gtk::Window, gtk::Box)> {
        let w = self.owner.upgrade()?;
        let d = gtk::Window::builder()
            .transient_for(&w.window)
            .modal(true)
            .title(title)
            .default_width(520)
            .default_height(420)
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        trim_margin(&body);
        d.set_child(Some(&scrolled(&body)));
        Some((d, body))
    }
    fn close_only(d: &gtk::Window, b: &gtk::Box) {
        let weak = d.downgrade();
        let close = button(t("Закрыть", "Close"), move || {
            if let Some(d) = weak.upgrade() {
                d.close()
            }
        });
        b.append(&close);
        d.set_default_widget(Some(&close));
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
                if m::can_detach(&Ok((stage.clone(), can)), self.submitted_here.get()) {
                    let dd = d.downgrade();
                    let plan = id.clone();
                    let lbl = if stage == "prepared" {
                        t(
                            "Отвязать неподтверждённый план и просмотреть новый…",
                            "Detach unsubmitted plan and review a new one…",
                        )
                    } else {
                        t("Закрыть этот план", "Dismiss this plan")
                    };
                    self.link(&b, lbl, move |s| {
                        if let Some(d) = dd.upgrade() {
                            d.close()
                        }
                        s.detach(plan.clone())
                    });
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
        Self::close_only(&d, &b)
    }
    fn history(self: &Rc<Self>) {
        let Some((d, b)) = self.dialog(t("История", "History")) else {
            return;
        };
        let p = self.pending.borrow();
        if p.history.is_empty() {
            b.append(&text(t(
                "Нет сохранённых проверенных итогов.",
                "No saved verified results.",
            )))
        } else {
            for (id, st, when) in p.history.iter().rev() {
                b.append(&text(&format!(
                    "{} · {} · {} (Unix)",
                    stage_name(st),
                    display(id),
                    when
                )))
            }
        }
        drop(p);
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
        Self::close_only(&d, &b)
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
        Self::close_only(&d, &b)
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
        let yes =
            gtk::Button::with_label(t("Подтвердить и авторизоваться", "Confirm and authorize"));
        let decline = gtk::Button::with_label(t("Отказаться", "Decline"));
        d.set_default_widget(Some(&decline));
        b.append(&decline);
        b.append(&yes);
        if shared || v["sharedSource"] == true {
            let consent = gtk::CheckButton::with_label(t(
                "Согласен на изменения общего источника и затронутых пакетов",
                "I agree to change the shared source and affected packages",
            ));
            yes.set_sensitive(false);
            let approve = yes.clone();
            consent.connect_toggled(move |c| approve.set_sensitive(c.is_active()));
            b.append(&consent)
        }
        let weak = Rc::downgrade(self);
        let handled = Rc::new(Cell::new(false));
        let hr = handled.clone();
        let id = k.clone();
        let dialog = d.downgrade();
        yes.connect_clicked(move |btn| {
            if !btn.is_sensitive() || hr.replace(true) {
                return;
            }
            if let Some(d) = dialog.upgrade() {
                d.close()
            }
            if let Some(s) = weak.upgrade() {
                s.apply(id.clone())
            }
        });
        let dialog = d.downgrade();
        decline.connect_clicked(move |_| {
            if let Some(d) = dialog.upgrade() {
                d.close()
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
        self.submitted_here.set(true);
        self.call(Request::Apply(k.clone()), move |s, r| {
            s.busy.set(false);
            s.status_epoch.set(s.status_epoch.get() + 1);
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
        self.status_epoch.set(self.status_epoch.get() + 1);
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
    fn detach(self: &Rc<Self>, id: String) {
        if self.busy.replace(true) {
            return;
        }
        self.status_epoch.set(self.status_epoch.get() + 1);
        self.call(Request::Status(id.clone()),move|s,r|{s.busy.set(false);if s.pending.borrow().active.as_deref()!=Some(&id){return}
          let status=r.and_then(|v|m::stage(&v,&id));
          if m::can_detach(&status,s.submitted_here.get()) {let mut p=s.pending.borrow().clone();p.active=None;if s.commit_local(p){s.tracking.take();s.submitted_here.set(false);s.msg(t("Ссылка на план удалена. Система не изменена этой командой; новый план требует просмотра.","Tracking link cleared. This command made no system change; a new plan requires review."));}s.render();}
          else {match status{Ok((st,can))=>s.observed(&st,can),Err(e)=>s.msg(&err(&e))}}
        });
    }
    fn status(self: &Rc<Self>) {
        let Some(k) = self.pending.borrow().active.clone() else {
            return;
        };
        let epoch = self.status_epoch.get() + 1;
        self.status_epoch.set(epoch);
        self.call(Request::Status(k.clone()), move |s, r| {
            if s.status_epoch.get() != epoch || s.pending.borrow().active.as_deref() != Some(&k) {
                return;
            }
            match r.and_then(|v| m::stage(&v, &k)) {
                Ok((st, can)) => s.observed(&st, can),
                Err(e) => {
                    s.tracking.take();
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
        let transient = m::progress(Some(st));
        if !m::changed(before.as_ref().map(|(s, c)| (s.as_str(), *c)), st, can) {
            if transient {
                self.later()
            }
            return;
        }
        self.msg(stage_name(st));
        if !transient && st != "prepared" {
            let mut p = self.pending.borrow().clone();
            if let Some(id) = p.active.clone() {
                if !p.history.iter().any(|(k, s, _)| *k == id && s == st) {
                    if p.history.len() == 50 {
                        p.history.remove(0);
                    }
                    let when = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |t| t.as_secs());
                    p.history.push((id, st.to_owned(), when));
                    if st == "completed" {
                        p.queue.clear();
                    }
                    self.commit_local(p);
                }
            }
        }
        if transient {
            self.later()
        } else if st == "completed" && before.is_none_or(|(s, _)| s != st) {
            self.refresh()
        }
        self.render()
    }
}
