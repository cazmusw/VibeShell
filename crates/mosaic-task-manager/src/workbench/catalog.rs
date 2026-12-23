use crate::{
    locale::t,
    metrics::catalog::{self, ServiceAction},
};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
#[derive(Clone, Copy, PartialEq)]
pub enum Source {
    Startup,
    Services,
    Sessions,
}
#[derive(Clone)]
struct Entry {
    key: String,
    title: String,
    detail: String,
    enabled: bool,
    system_scope: bool,
}
#[derive(Clone)]
pub struct Catalog {
    pub root: gtk::Box,
    source: Source,
    entries: Rc<RefCell<Vec<Entry>>>,
    visible: Rc<RefCell<Vec<Entry>>>,
    list: gtk::StringList,
    select: gtk::SingleSelection,
    status: gtk::Label,
    system: gtk::CheckButton,
    window: glib::WeakRef<gtk::ApplicationWindow>,
    ticket: Rc<Cell<u64>>,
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
        let manage = gtk::MenuButton::builder()
            .label(t("Действия", "Actions"))
            .build();
        tools.append(&manage);
        root.append(&tools);
        let list = gtk::StringList::new(&[]);
        let select = gtk::SingleSelection::new(Some(list.clone()));
        select.set_autoselect(false);
        select.set_can_unselect(true);
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            let row = item.downcast_ref::<gtk::ListItem>().unwrap();
            let l = gtk::Label::builder()
                .xalign(0.)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .margin_top(7)
                .margin_bottom(7)
                .margin_start(8)
                .build();
            row.set_child(Some(&l));
        });
        factory.connect_bind(|_, item| {
            let row = item.downcast_ref::<gtk::ListItem>().unwrap();
            if let (Some(s), Some(l)) = (
                row.item().and_downcast::<gtk::StringObject>(),
                row.child().and_downcast::<gtk::Label>(),
            ) {
                l.set_text(&s.string());
                l.set_tooltip_text(Some(&s.string()));
            }
        });
        let view = gtk::ListView::new(Some(select.clone()), Some(factory));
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
            visible: Default::default(),
            list,
            select,
            status,
            system,
            window: win.downgrade(),
            ticket: Default::default(),
            query: Default::default(),
        };
        let this = obj.clone();
        refresh.connect_clicked(move |_| this.reload());
        let this = obj.clone();
        obj.system.connect_toggled(move |_| {
            this.entries.borrow_mut().clear();
            this.filter();
            this.reload();
        });
        let pop = gtk::Popover::new();
        let box_ = gtk::Box::new(gtk::Orientation::Vertical, 3);
        let mut actions = vec![(t("Свойства", "Properties"), "properties")];
        if source == Source::Services {
            actions.extend([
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
        } else if source == Source::Startup {
            actions.push((t("Переключить автозапуск", "Toggle autostart"), "toggle"));
        }
        for (text, key) in actions {
            let b = gtk::Button::with_label(text);
            box_.append(&b);
            let this = obj.clone();
            let popup = pop.downgrade();
            b.connect_clicked(move |_| {
                if let Some(p) = popup.upgrade() {
                    p.popdown();
                }
                this.act(key);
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
            this.act("properties");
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
            })
            .cloned()
            .collect::<Vec<_>>();
        let old = self.select.selected();
        let selected = self
            .visible
            .borrow()
            .get(old as usize)
            .map(|e| e.key.clone());
        let arr = v.iter().map(|e| e.title.as_str()).collect::<Vec<_>>();
        self.list.splice(0, self.list.n_items(), &arr);
        let sel = selected
            .and_then(|key| v.iter().position(|e| e.key == key))
            .map_or(gtk::INVALID_LIST_POSITION, |idx| idx as u32);
        self.select.set_selected(sel);
        *self.visible.borrow_mut() = v;
    }
    pub fn reload(&self) {
        let this = self.clone();
        let ticket = this.ticket.get().wrapping_add(1);
        this.ticket.set(ticket);
        let system = this.system.is_active();
        let source = this.source;
        this.status
            .set_text(t("Чтение системных данных…", "Reading system data…"));
        glib::spawn_future_local(async move {
            let query = gio::spawn_blocking(move || -> std::io::Result<Vec<Entry>> {
                Ok(match source {
                    Source::Services => catalog::services(system)?
                        .into_iter()
                        .map(|s| Entry {
                            title: format!(
                                "{}  ·  {} / {}  ·  {}",
                                s.unit, s.active, s.sub, s.description
                            ),
                            key: s.unit,
                            detail: s.description,
                            enabled: true,
                            system_scope: system,
                        })
                        .collect(),
                    Source::Startup => catalog::autostart()?
                        .into_iter()
                        .map(|s| Entry {
                            title: format!(
                                "{}  ·  {}",
                                s.name,
                                if s.enabled {
                                    t("Включено", "Enabled")
                                } else {
                                    t("Отключено", "Disabled")
                                }
                            ),
                            key: s.id,
                            detail: format!("{}\n{}", s.command, s.source.display()),
                            enabled: s.enabled,
                            system_scope: false,
                        })
                        .collect(),
                    Source::Sessions => catalog::sessions()?
                        .into_iter()
                        .map(|s| Entry {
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
    fn selected(&self) -> Option<Entry> {
        self.visible
            .borrow()
            .get(self.select.selected() as usize)
            .cloned()
    }
    fn act(&self, key: &'static str) {
        let Some(e) = self.selected() else { return };
        let Some(win) = self.window.upgrade() else {
            return;
        };
        let source = self.source;
        let system = e.system_scope;
        let this = self.clone();
        glib::spawn_future_local(async move {
            if key == "properties" {
                let detail = if source == Source::Services {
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
            let detail = if source == Source::Services {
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
                if source == Source::Startup {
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
