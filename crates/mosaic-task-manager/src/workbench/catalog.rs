use crate::{
    locale::t,
    metrics::catalog::{self, ServiceAction},
};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
#[path = "catalog_columns.rs"]
mod columns;
use columns::Field;
#[derive(Clone, Copy, PartialEq)]
pub enum Source {
    Startup,
    Services,
    Sessions,
}
#[derive(Clone)]
struct Entry {
    fields: Vec<Field>,
    key: String,
    icon: Option<String>,
    title: String,
    detail: String,
    enabled: bool,
    uid: Option<String>,
    unit_file_state: Option<String>,
    system_scope: bool,
}
#[derive(Clone)]
pub struct Catalog {
    pub root: gtk::Box,
    source: Source,
    entries: Rc<RefCell<Vec<Entry>>>,
    list: gio::ListStore,
    select: gtk::SingleSelection,
    status: gtk::Label,
    system: gtk::CheckButton,
    startup_kind: gtk::DropDown,
    window: glib::WeakRef<gtk::ApplicationWindow>,
    ticket: Rc<Cell<u64>>,
    target: Rc<RefCell<Option<String>>>,
    query: Rc<RefCell<String>>,
}
impl Catalog {
    pub fn new(source: Source, win: &gtk::ApplicationWindow) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        root.add_css_class("task-body");
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
        let label = t("Обновить список", "Refresh list");
        refresh.set_tooltip_text(Some(label));
        refresh.update_property(&[gtk::accessible::Property::Label(label)]);
        tools.append(&refresh);
        let system = gtk::CheckButton::with_label(t("Системные службы", "System services"));
        if source == Source::Services {
            tools.append(&system);
        }
        let startup_kind = gtk::DropDown::from_strings(&[
            "XDG Autostart",
            t("Службы пользователя", "User unit files"),
            t("Системные службы", "System unit files"),
            t("Службы Mosaic", "Mosaic units"),
        ]);
        startup_kind.update_property(&[gtk::accessible::Property::Label(t(
            "Источник автозагрузки",
            "Startup source",
        ))]);
        if source == Source::Startup {
            tools.append(&startup_kind);
        }
        let manage = gtk::MenuButton::builder()
            .label(t("Действия", "Actions"))
            .build();
        tools.append(&manage);
        root.append(&tools);
        let add = gtk::Button::from_icon_name("list-add-symbolic");
        let cap = t("Добавить программу в автозагрузку…", "Add startup program…");
        add.set_tooltip_text(Some(cap));
        add.update_property(&[gtk::accessible::Property::Label(cap)]);
        if source == Source::Startup {
            tools.append(&add);
        }
        let list = gio::ListStore::new::<glib::BoxedAnyObject>();
        let (view, select) = columns::build(source, &list);
        root.append(
            &gtk::ScrolledWindow::builder()
                .vexpand(true)
                .child(&view)
                .build(),
        );
        let status = gtk::Label::builder().xalign(0.).wrap(true).build();
        root.append(&status);
        let obj = Self {
            root,
            source,
            entries: Default::default(),
            list,
            select,
            status,
            system,
            startup_kind,
            window: win.downgrade(),
            ticket: Default::default(),
            target: Default::default(),
            query: Default::default(),
        };
        let this = obj.clone();
        add.connect_clicked(move |_| this.add_program());
        let this = obj.clone();
        refresh.connect_clicked(move |_| this.reload());
        let this = obj.clone();
        obj.system.connect_toggled(move |_| {
            this.entries.borrow_mut().clear();
            this.filter();
            this.reload();
        });
        let this = obj.clone();
        obj.startup_kind.connect_selected_notify(move |_| {
            this.entries.borrow_mut().clear();
            this.filter();
            this.reload();
        });
        let pop = gtk::Popover::new();
        let box_ = gtk::Box::new(gtk::Orientation::Vertical, 3);
        let mut actions = vec![(t("Свойства", "Properties"), "properties")];
        if source == Source::Services {
            actions.extend([
                (
                    t("Все процессы службы", "Show service processes"),
                    "processes",
                ),
                (t("Основной процесс", "Go to main process"), "main"),
                (t("Запустить", "Start"), "start"),
                (t("Остановить", "Stop"), "stop"),
                (t("Перезапустить", "Restart"), "restart"),
                (
                    t("Включить автозапуск", "Enable on login or boot"),
                    "enable",
                ),
                (
                    t("Отключить автозапуск", "Disable on login or boot"),
                    "disable",
                ),
            ]);
        } else if source == Source::Sessions {
            actions.push((t("Процессы пользователя", "Show user processes"), "user"));
        } else if source == Source::Startup {
            actions.push((t("Переключить автозапуск", "Toggle autostart"), "toggle"));
        }
        let pinned = Rc::new(RefCell::new(None::<Entry>));
        let capture = pinned.clone();
        let this = obj.clone();
        pop.connect_show(move |_| {
            *capture.borrow_mut() = this.selected();
        });
        for (text, key) in actions {
            let b = gtk::Button::with_label(text);
            box_.append(&b);
            let capture = pinned.clone();
            let btn = b.downgrade();
            pop.connect_show(move |_| {
                if let Some(b) = btn.upgrade() {
                    let allowed = capture
                        .borrow()
                        .as_ref()
                        .is_some_and(|e| available(source, e, key));
                    b.set_sensitive(allowed);
                    b.set_tooltip_text((!allowed).then(|| {
                        t(
                            "Для выбранной записи это действие недоступно",
                            "This action is unavailable for this entry",
                        )
                    }));
                }
            });
            let capture = pinned.clone();
            let this = obj.clone();
            let pop = pop.downgrade();
            b.connect_clicked(move |_| {
                let target = capture.borrow().clone();
                if let Some(p) = pop.upgrade() {
                    p.popdown();
                }
                if let Some(entry) = target
                    && available(source, &entry, key)
                {
                    this.act(key, entry);
                }
            });
        }
        pop.set_child(Some(&box_));
        manage.set_popover(Some(&pop));
        manage.set_sensitive(false);
        let weak = manage.downgrade();
        obj.select.connect_selected_notify(move |s| {
            if let Some(m) = weak.upgrade() {
                m.set_sensitive(s.selected() != gtk::INVALID_LIST_POSITION);
            }
        });
        let this = obj.clone();
        view.connect_activate(move |_, pos| {
            this.select.set_selected(pos);
            if let Some(e) = this.selected() {
                this.act("properties", e);
            }
        });
        obj
    }
    pub fn search(&self, q: &str) {
        *self.query.borrow_mut() = q.to_lowercase();
        self.filter();
    }
    fn filter(&self) {
        let q = self.query.borrow();
        let v = self
            .entries
            .borrow()
            .iter()
            .filter(|e| {
                q.is_empty()
                    || e.title.to_lowercase().contains(q.as_str())
                    || e.key.to_lowercase().contains(q.as_str())
                    || e.detail.to_lowercase().contains(q.as_str())
                    || e.fields
                        .iter()
                        .any(|f| f.text.to_lowercase().contains(q.as_str()))
            })
            .cloned()
            .collect::<Vec<_>>();
        let selected = self.selected().map(|e| (e.system_scope, e.key));
        let arr = v
            .iter()
            .cloned()
            .map(glib::BoxedAnyObject::new)
            .collect::<Vec<_>>();
        self.list.splice(0, self.list.n_items(), &arr);
        let target = self
            .target
            .borrow()
            .clone()
            .map(|key| (self.system.is_active(), key));
        let find = |id: &(bool, String)| {
            (0..self.select.n_items()).find(|&n| {
                self.select
                    .item(n)
                    .and_downcast::<glib::BoxedAnyObject>()
                    .is_some_and(|v| {
                        let e = v.borrow::<Entry>();
                        e.system_scope == id.0 && e.key == id.1
                    })
            })
        };
        let target_index = target.as_ref().and_then(find);
        self.select.set_selected(
            target_index
                .or_else(|| selected.as_ref().and_then(find))
                .unwrap_or(gtk::INVALID_LIST_POSITION),
        );
        if target_index.is_some() {
            self.target.borrow_mut().take();
        }
    }
    pub fn focus_service(&self, system: bool, unit: &str) {
        self.system.set_active(system);
        *self.target.borrow_mut() = Some(unit.to_owned());
        self.search(unit);
        self.reload();
    }
    pub fn reload(&self) {
        let this = self.clone();
        let ticket = this.ticket.get().wrapping_add(1);
        this.ticket.set(ticket);
        let kind = this.startup_kind.selected();
        let system = if this.source == Source::Startup {
            kind == 2
        } else {
            this.system.is_active()
        };
        let source = this.source;
        this.status
            .set_text(t("Чтение системных данных…", "Reading system data…"));
        glib::spawn_future_local(async move {
            let query = gio::spawn_blocking(move || -> std::io::Result<Vec<Entry>> {
                Ok(match source {
                    Source::Services => catalog::services(system)?
                        .into_iter()
                        .map(|s| {
                            let state = if s.sub.is_empty() {
                                s.active.clone()
                            } else {
                                format!("{}/{}", s.active, s.sub)
                            };
                            Entry {
                                fields: vec![
                                    s.unit.as_str().into(),
                                    Field::number(
                                        s.main_pid.and_then(|pid| u64::try_from(pid).ok()),
                                    ),
                                    s.description.as_str().into(),
                                    state.as_str().into(),
                                    s.file_state.as_deref().unwrap_or("").into(),
                                    manager_label(system).into(),
                                ],
                                title: format!("{} · {} · {}", s.unit, state, s.description),
                                uid: None,
                                unit_file_state: s.file_state,
                                icon: Some("system-run-symbolic".into()),
                                key: s.unit,
                                detail: s.description,
                                enabled: true,
                                system_scope: system,
                            }
                        })
                        .collect(),
                    Source::Startup if kind > 0 => {
                        let mut scoped = Vec::new();
                        let scopes = if kind == 3 {
                            vec![false, true]
                        } else {
                            vec![system]
                        };
                        let mut last_error = None;
                        let mut queried = false;
                        for manager in scopes {
                            match catalog::unit_files(manager) {
                                Ok(units) => {
                                    queried = true;
                                    scoped.extend(units.into_iter().map(|u| (manager, u)));
                                }
                                Err(e) => last_error = Some(e),
                            }
                        }
                        if !queried && let Some(e) = last_error {
                            return Err(e);
                        }
                        scoped
                            .into_iter()
                            .filter(|(_, u)| kind != 3 || u.unit.starts_with("mosaic-"))
                            .map(|(system, u)| Entry {
                                fields: vec![
                                    u.unit.as_str().into(),
                                    manager_label(system).into(),
                                    u.state.as_str().into(),
                                    Field::duration(u.activation_ms),
                                    u.unit.as_str().into(),
                                ],
                                key: u.unit.clone(),
                                icon: Some("system-run-symbolic".into()),
                                title: format!(
                                    "{}  ·  {}  ·  {}{}",
                                    u.unit,
                                    u.state,
                                    if system {
                                        t("Система", "System")
                                    } else {
                                        t("Пользователь", "User")
                                    },
                                    u.activation_ms.map_or_else(String::new, |v| if v == 0 {
                                        t(" · активация <1 мс", " · activation <1 ms").to_owned()
                                    } else {
                                        format!(
                                            " · {} {} {}",
                                            t("активация", "activation"),
                                            v,
                                            t("мс", "ms")
                                        )
                                    })
                                ),
                                detail: format!(
                                    "{}: {}\n{}: {}\n{}",
                                    t("Состояние файла", "Unit-file state"),
                                    u.state,
                                    t("Предустановка", "Preset"),
                                    u.preset.as_deref().unwrap_or("—"),
                                    if system {
                                        t("Системный менеджер systemd", "System systemd manager")
                                    } else {
                                        t(
                                            "Менеджер systemd текущего пользователя",
                                            "Current user's systemd manager",
                                        )
                                    }
                                ),
                                enabled: matches!(u.state.as_str(), "enabled" | "enabled-runtime"),
                                unit_file_state: Some(u.state),
                                uid: None,
                                system_scope: system,
                            })
                            .collect()
                    }
                    Source::Startup => catalog::autostart()?
                        .into_iter()
                        .map(|s| Entry {
                            fields: vec![
                                s.name.as_str().into(),
                                format!("XDG · {}", s.source.display()).as_str().into(),
                                (if s.enabled {
                                    t("Включено", "Enabled")
                                } else {
                                    t("Отключено", "Disabled")
                                })
                                .into(),
                                Field::duration(None),
                                s.command.as_str().into(),
                            ],
                            title: format!(
                                "{}  ·  {}",
                                s.name,
                                if s.enabled {
                                    t("Включено", "Enabled")
                                } else {
                                    t("Отключено", "Disabled")
                                }
                            ),
                            icon: s.icon,
                            key: s.id,
                            detail: format!(
                                "{}: {}\n{}: {}\n{}: {}",
                                t("Команда", "Command"),
                                s.command,
                                t("Источник", "Source"),
                                s.source.display(),
                                t("Пользователь", "User"),
                                t("Текущий пользователь", "Current user")
                            ),
                            enabled: s.enabled,
                            uid: None,
                            unit_file_state: None,
                            system_scope: false,
                        })
                        .collect(),
                    Source::Sessions => catalog::sessions()?
                        .into_iter()
                        .map(|s| Entry {
                            fields: vec![
                                s.user.as_str().into(),
                                Field::number(s.uid.parse().ok()),
                                s.id.as_str().into(),
                                s.seat.as_str().into(),
                            ],
                            uid: Some(s.uid.clone()),
                            unit_file_state: None,
                            icon: Some("system-users-symbolic".into()),
                            key: s.id.clone(),
                            title: format!(
                                "{}  ·  UID {}  ·  {} {}  ·  {}",
                                s.user,
                                s.uid,
                                t("сеанс", "session"),
                                s.id,
                                s.seat
                            ),
                            detail: format!(
                                "UID {}\n{} {}\n{}",
                                s.uid,
                                t("Сеанс", "Session"),
                                s.id,
                                s.seat
                            ),
                            enabled: true,
                            system_scope: system,
                        })
                        .collect(),
                })
            })
            .await;
            if this.ticket.get() != ticket {
                return;
            }
            match query {
                Ok(Ok(entries)) => {
                    let total = entries.len();
                    *this.entries.borrow_mut() = entries;
                    this.filter();
                    this.status
                        .set_text(&format!("{}: {total}", t("Записей", "Entries")));
                }
                err => {
                    this.entries.borrow_mut().clear();
                    this.filter();
                    this.status.set_text(&match err {
                        Ok(Err(e)) => e.to_string(),
                        _ => t("Источник недоступен", "Source unavailable").into(),
                    });
                }
            }
        });
    }
    fn add_program(&self) {
        let Some(win) = self.window.upgrade() else {
            return;
        };
        let this = self.clone();
        glib::spawn_future_local(async move {
            let pick = gtk::FileDialog::builder()
                .title(t(
                    "Исполняемый файл или сценарий",
                    "Choose an executable or script",
                ))
                .build();
            let Ok(file) = pick.open_future(Some(&win)).await else {
                return;
            };
            let Some(path) = file.path() else {
                super::show_text(
                    &win,
                    t("Нужен локальный файл", "A local file is required"),
                    t(
                        "Выберите исполняемый файл на компьютере.",
                        "Select an executable on this computer.",
                    ),
                );
                return;
            };
            let q=gtk::AlertDialog::builder().modal(true).message(t("Запускать при следующем входе?","Start this program at future logins?")).detail(format!("{}\n{}",path.display(),t("Будет создана запись XDG только для этого пользователя. Сейчас программа не запустится.","An XDG entry will be created only for this user. The program will not run now."))).build();
            q.set_buttons(&[t("Отмена", "Cancel"), t("Добавить", "Add")]);
            q.set_default_button(0);
            q.set_cancel_button(0);
            if q.choose_future(Some(&win)).await != Ok(1) {
                return;
            }
            match gio::spawn_blocking(move || catalog::add_startup_program(&path)).await {
                Ok(Ok(id)) => {
                    this.startup_kind.set_selected(0);
                    *this.target.borrow_mut() = Some(id);
                    this.reload();
                }
                Ok(Err(e)) => super::show_text(
                    &win,
                    t("Не удалось добавить программу", "Could not add program"),
                    &e.to_string(),
                ),
                Err(_) => super::show_text(
                    &win,
                    t("Операция прервана", "Operation interrupted"),
                    t(
                        "Запись не подтверждена.",
                        "The new entry was not confirmed.",
                    ),
                ),
            }
        });
    }
    fn selected(&self) -> Option<Entry> {
        let row = self
            .select
            .selected_item()
            .and_downcast::<glib::BoxedAnyObject>()?;
        Some(row.borrow::<Entry>().clone())
    }
    fn act(&self, key: &'static str, e: Entry) {
        let Some(win) = self.window.upgrade() else {
            return;
        };
        let source = self.source;
        let system = e.system_scope;
        if key == "user"
            && let Some(uid) = e.uid.as_deref()
        {
            gio::prelude::ActionGroupExt::activate_action(
                &win,
                "related-processes",
                Some(&format!("uid:{uid}").to_variant()),
            );
            return;
        }
        if key == "main" {
            gio::prelude::ActionGroupExt::activate_action(
                &win,
                "service-main",
                Some(&(system, e.key).to_variant()),
            );
            return;
        }
        if key == "processes" {
            let q = format!("unit:{}:{}", if system { "system" } else { "user" }, e.key);
            gio::prelude::ActionGroupExt::activate_action(
                &win,
                "related-processes",
                Some(&q.to_variant()),
            );
            return;
        }
        let this = self.clone();
        glib::spawn_future_local(async move {
            if key == "properties" {
                let detail = if source == Source::Services || e.unit_file_state.is_some() {
                    let id = e.key.clone();
                    match gio::spawn_blocking(move || catalog::service_detail(system, &id)).await {
                        Ok(Ok(s)) => s,
                        Ok(Err(e)) => e.to_string(),
                        _ => t("Недоступно", "Unavailable").into(),
                    }
                } else {
                    e.detail
                };
                super::show_text(&win, &e.key, &detail);
                return;
            }
            let readable = match key {
                "start" => t("Запустить службу", "Start service"),
                "stop" => t("Остановить службу", "Stop service"),
                "restart" => t("Перезапустить службу", "Restart service"),
                "enable" => t("Включить автозапуск", "Enable autostart"),
                "disable" => t("Отключить автозапуск", "Disable autostart"),
                "toggle" if e.enabled => t("Отключить автозагрузку", "Disable startup entry"),
                _ => t("Включить автозагрузку", "Enable startup entry"),
            };
            let detail = if source == Source::Services || e.unit_file_state.is_some() {
                format!(
                    "{}\n{}",
                    if system {
                        t("Системная служба", "System service")
                    } else {
                        t("Пользовательская служба", "User service")
                    },
                    e.title
                )
            } else {
                e.title.clone()
            };
            let prompt = gtk::AlertDialog::builder()
                .modal(true)
                .message(readable)
                .detail(detail)
                .build();
            prompt.set_buttons(&[t("Отмена", "Cancel"), readable]);
            prompt.set_default_button(0);
            prompt.set_cancel_button(0);
            if prompt.choose_future(Some(&win)).await != Ok(1) {
                return;
            }
            let result = gio::spawn_blocking(move || {
                if source == Source::Startup
                    && let Some(state) = e.unit_file_state.as_deref()
                {
                    if !matches!(state, "enabled" | "enabled-runtime" | "disabled") {
                        return Err(std::io::Error::other(t(
                            "У этой службы нет переключаемой автозагрузки",
                            "This unit cannot be toggled directly",
                        )));
                    }
                    catalog::service_action(
                        system,
                        &e.key,
                        if e.enabled {
                            ServiceAction::Disable
                        } else {
                            ServiceAction::Enable
                        },
                    )
                } else if source == Source::Startup {
                    catalog::set_autostart(&e.key, !e.enabled)
                } else {
                    let action = match key {
                        "start" => ServiceAction::Start,
                        "stop" => ServiceAction::Stop,
                        "restart" => ServiceAction::Restart,
                        "enable" => ServiceAction::Enable,
                        _ => ServiceAction::Disable,
                    };
                    catalog::service_action(system, &e.key, action)
                }
            })
            .await;
            match result {
                Ok(Ok(())) => this.reload(),
                Ok(Err(e)) => super::show_text(
                    &win,
                    t("Действие не выполнено", "Action failed"),
                    &e.to_string(),
                ),
                Err(_) => super::show_text(
                    &win,
                    t("Действие не выполнено", "Action failed"),
                    t(
                        "Системный вызов не завершён",
                        "The system request did not complete",
                    ),
                ),
            }
        });
    }
}

fn manager_label(system: bool) -> &'static str {
    if system {
        t("Система", "System")
    } else {
        t("Пользователь", "User")
    }
}
fn available(source: Source, e: &Entry, key: &str) -> bool {
    let state = e.unit_file_state.as_deref();
    match key {
        "main" => e.fields.get(1).is_some_and(|v| v.text != "—"),
        "enable" => matches!(state, Some("disabled")),
        "disable" => matches!(state, Some("enabled" | "enabled-runtime")),
        "toggle" => {
            source == Source::Startup
                && (state.is_none()
                    || matches!(state, Some("disabled" | "enabled" | "enabled-runtime")))
        }
        _ => true,
    }
}
