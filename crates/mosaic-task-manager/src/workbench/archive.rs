//! A read-only view of the archive application's live public action state.
//! Watching the bus name never starts an archiver or enumerates user paths.
use crate::{display_values as fmt, locale::t, processes::Process};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    rc::Rc,
};

const NAME: &str = "org.mosaic.Archive";
const OBJECT: &str = "/org/mosaic/Archive";
#[derive(Clone, Debug, Eq, PartialEq)]
struct Job {
    id: u64,
    kind: String,
    state: String,
    bytes: u64,
    count: u64,
    elapsed_ms: Option<u64>,
}
fn jobs(value: &str) -> Option<Vec<Job>> {
    if value.len() > 256 * 1024 {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(value).ok()?;
    if v["version"].as_u64() != Some(1) {
        return None;
    }
    let rows = v["jobs"].as_array()?;
    if rows.len() > 512 {
        return None;
    }
    rows.iter()
        .map(|r| {
            Some(Job {
                id: r["id"].as_u64()?,
                kind: r["kind"].as_str()?.to_owned(),
                state: r["state"].as_str()?.to_owned(),
                bytes: r["bytes"].as_u64().unwrap_or(0),
                count: r["processed"].as_u64().unwrap_or(0),
                elapsed_ms: r["elapsed_ms"].as_u64(),
            })
        })
        .collect()
}
fn kind(s: &str) -> &'static str {
    match s {
        "create" | "compress" => t("Создание", "Create"),
        "extract" => t("Извлечение", "Extract"),
        "test" | "verify" => t("Проверка", "Verify"),
        "convert" => t("Конвертация", "Convert"),
        "repair" | "recover" => t("Восстановление", "Repair"),
        "benchmark" => t("Производительность", "Benchmark"),
        "update" => t("Изменение", "Update"),
        "hash" | "checksum" => t("Контрольная сумма", "Checksum"),
        "search" => t("Поиск", "Search"),
        _ => t("Обработка архива", "Archive operation"),
    }
}
fn state(s: &str) -> &'static str {
    match s {
        "queued" => t("В очереди", "Queued"),
        "running" => t("Выполняется", "Running"),
        "cancelling" => t("Отменяется", "Cancelling"),
        "cancelled" => t("Отменена", "Cancelled"),
        "completed" | "done" => t("Завершена", "Completed"),
        "failed" => t("Ошибка", "Failed"),
        "paused" => t("Приостановлена", "Paused"),
        _ => t("Неизвестно", "Unknown"),
    }
}
#[derive(Default)]
struct Model {
    service: Option<gio::DBusActionGroup>,
    jobs: Vec<Job>,
    ids: Vec<u64>,
}
#[derive(Clone)]
pub struct ArchivePanel {
    pub root: gtk::Box,
    summary: gtk::Label,
    resources: gtk::Label,
    select: gtk::DropDown,
    jump: gtk::Button,
    model: Rc<RefCell<Model>>,
    pid: Rc<Cell<Option<i32>>>,
    generation: Rc<Cell<u64>>,
}
impl ArchivePanel {
    pub fn new(win: &gtk::ApplicationWindow) -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 4);
        root.add_css_class("mosaic-card");
        let title = gtk::Label::builder()
            .label(t("Архивные операции", "Archive operations"))
            .xalign(0.)
            .css_classes(["mosaic-section-title"])
            .build();
        root.append(&title);
        let summary = gtk::Label::builder()
            .xalign(0.)
            .wrap(true)
            .selectable(true)
            .build();
        root.append(&summary);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let select = gtk::DropDown::from_strings(&[]);
        select.set_hexpand(true);
        select.update_property(&[gtk::accessible::Property::Label(t(
            "Выберите архивную операцию",
            "Choose archive operation",
        ))]);
        let jump = gtk::Button::with_label(t("К операции", "Open operation"));
        bar.append(&select);
        bar.append(&jump);
        root.append(&bar);
        let resources = gtk::Label::builder()
            .xalign(0.)
            .wrap(true)
            .selectable(true)
            .build();
        root.append(&resources);
        let p = Rc::new(Self {
            root,
            summary,
            resources,
            select,
            jump,
            model: Default::default(),
            pid: Default::default(),
            generation: Default::default(),
        });
        let v = Rc::downgrade(&p);
        p.select.connect_selected_notify(move |_| {
            if let Some(v) = v.upgrade() {
                v.render(false);
            }
        });
        let v = Rc::downgrade(&p);
        p.jump.connect_clicked(move |_| {
            let Some(v) = v.upgrade() else { return };
            let m = v.model.borrow();
            if let Some(s) = m.service.as_ref()
                && let Some(id) = m.ids.get(v.select.selected() as usize)
            {
                if s.has_action("show-job") {
                    s.activate_action("show-job", Some(&id.to_variant()));
                } else if s.has_action("jobs") {
                    s.activate_action("jobs", None);
                }
            }
        });
        let a = Rc::downgrade(&p);
        let b = a.clone();
        let watch = gio::bus_watch_name(
            gio::BusType::Session,
            NAME,
            gio::BusNameWatcherFlags::NONE,
            move |conn, _, owner| {
                let Some(a) = a.upgrade() else { return };
                a.reset();
                let epoch = a.generation.get();
                let service = gio::DBusActionGroup::get(&conn, Some(owner), OBJECT);
                a.model.borrow_mut().service = Some(service.clone());
                let ps = Rc::downgrade(&a);
                service.connect_action_state_changed(Some("archive-jobs"), move |_, _, v| {
                    if let Some(ps) = ps.upgrade()
                        && ps.generation.get() == epoch
                    {
                        ps.model.borrow_mut().jobs = v.str().and_then(jobs).unwrap_or_default();
                        ps.render(true);
                    }
                });
                let pa = Rc::downgrade(&a);
                service.connect_action_added(None, move |s, _| {
                    if let Some(pa) = pa.upgrade()
                        && pa.generation.get() == epoch
                    {
                        pa.read(s);
                    }
                });
                let pr = Rc::downgrade(&a);
                service.connect_action_removed(Some("archive-jobs"), move |_, _| {
                    if let Some(pr) = pr.upgrade()
                        && pr.generation.get() == epoch
                    {
                        pr.model.borrow_mut().jobs.clear();
                        pr.render(true);
                    }
                });
                a.read(&service);
                let owner = owner.to_string();
                let pa = a.clone();
                glib::spawn_future_local(async move {
                    let got = conn
                        .call_future(
                            Some("org.freedesktop.DBus"),
                            "/org/freedesktop/DBus",
                            "org.freedesktop.DBus",
                            "GetConnectionUnixProcessID",
                            Some(&(owner,).to_variant()),
                            None,
                            gio::DBusCallFlags::NO_AUTO_START,
                            1000,
                        )
                        .await;
                    if pa.generation.get() == epoch {
                        pa.pid.set(
                            got.ok()
                                .and_then(|v| v.get::<(u32,)>())
                                .and_then(|(pid,)| i32::try_from(pid).ok()),
                        );
                    }
                });
            },
            move |_, _| {
                if let Some(b) = b.upgrade() {
                    b.reset();
                }
            },
        );
        let w = RefCell::new(Some(watch));
        let gone = Rc::downgrade(&p);
        win.connect_destroy(move |_| {
            if let Some(id) = w.take() {
                gio::bus_unwatch_name(id);
            }
            if let Some(gone) = gone.upgrade() {
                gone.reset();
            }
        });
        p.reset();
        p
    }
    fn reset(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.pid.set(None);
        let mut m = self.model.borrow_mut();
        m.service.take();
        m.jobs.clear();
        drop(m);
        self.resources.set_text("");
        self.render(true);
    }
    fn read(&self, s: &gio::DBusActionGroup) {
        let v = s.action_state("archive-jobs");
        self.model.borrow_mut().jobs = v
            .as_ref()
            .and_then(glib::Variant::str)
            .and_then(jobs)
            .unwrap_or_default();
        self.render(true);
    }
    fn render(&self, changed: bool) {
        if changed {
            let mut m = self.model.borrow_mut();
            let ids = m.jobs.iter().map(|j| j.id).collect::<Vec<_>>();
            if m.ids != ids {
                let sel = m.ids.get(self.select.selected() as usize).copied();
                let names = m
                    .jobs
                    .iter()
                    .map(|j| format!("#{} · {}", j.id, kind(&j.kind)))
                    .collect::<Vec<_>>();
                let list =
                    gtk::StringList::new(&names.iter().map(String::as_str).collect::<Vec<_>>());
                let i = sel
                    .and_then(|id| ids.iter().position(|v| *v == id))
                    .unwrap_or(0);
                m.ids = ids;
                drop(m);
                self.select.set_model(Some(&list));
                self.select.set_selected(i as u32);
            }
        }
        let m = self.model.borrow();
        self.select.set_sensitive(!m.jobs.is_empty());
        self.jump.set_sensitive(
            !m.jobs.is_empty()
                && m.service
                    .as_ref()
                    .is_some_and(|s| s.has_action("show-job") || s.has_action("jobs")),
        );
        let msg = if m.service.is_none() {
            t("Архиватор не запущен.", "Archive Manager is not running.").into()
        } else if let Some(j) = m.jobs.get(self.select.selected() as usize) {
            let mut line = format!(
                "{} · {}: {} · {}: {}",
                state(&j.state),
                t("файлов", "files"),
                j.count,
                t("байт обработано", "bytes processed"),
                j.bytes
            );
            if let Some(ms) = j.elapsed_ms {
                line.push_str(&format!(
                    " · {}: {}",
                    t("Прошло", "Elapsed"),
                    fmt::elapsed(Some(ms / 1000))
                ));
            }
            line
        } else {
            t("В архиваторе нет операций.", "The archive queue is empty.").into()
        };
        if self.summary.text() != msg.as_str() {
            self.summary.set_text(&msg);
        }
    }
    pub fn sample(&self, rows: &[Process]) {
        if !self.root.is_mapped() {
            return;
        }
        let Some(pid) = self.pid.get() else { return };
        if !rows
            .iter()
            .any(|r| r.own && r.identity.pid == pid && r.name == "mosaic-archive")
        {
            self.resources.set_text("");
            return;
        }
        let mut ids = BTreeSet::from([pid]);
        for _ in 0..12 {
            let before = ids.len();
            for p in rows.iter().filter(|p| p.own) {
                if ids.contains(&p.parent) {
                    ids.insert(p.identity.pid);
                }
            }
            if before == ids.len() {
                break;
            }
        }
        let mut out = String::new();
        for p in rows
            .iter()
            .filter(|p| ids.contains(&p.identity.pid))
            .take(12)
        {
            let disk = p.read_write_bps.map_or_else(
                || "—".into(),
                |(r, w)| format!("{} / {}", fmt::rate(r), fmt::rate(w)),
            );
            out.push_str(&format!(
                "PID {} · {} · CPU {} · RAM {} · I/O {}\\n",
                p.identity.pid,
                p.name,
                fmt::pct(p.cpu),
                fmt::mem(p.rss_kib),
                disk
            ));
        }
        if self.resources.text().as_str() != out.trim_end() {
            self.resources.set_text(out.trim_end());
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parsing_is_bounded_and_versioned() {
        assert!(jobs(r#"{"version":2,"jobs":[]}"#).is_none());
        assert!(jobs(r#"{"version":1,"jobs":[{"path":"private-name"}]}"#).is_none());
        let r=jobs(r#"{"version":1,"jobs":[{"id":2,"kind":"create","state":"running","bytes":42,"processed":1}]}"#).unwrap();
        assert_eq!((r[0].id, r[0].bytes), (2, 42));
        assert_eq!(r[0].elapsed_ms, None); // older v1 producer
        let recent=jobs(r#"{"version":1,"jobs":[{"id":2,"kind":"create","state":"completed","elapsed_ms":1234}]}"#).unwrap();
        assert_eq!(recent[0].elapsed_ms, Some(1234));
    }
}
