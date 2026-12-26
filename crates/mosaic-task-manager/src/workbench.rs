mod archive;
pub mod catalog;
pub mod glyph;
pub mod history;
pub mod model;
pub mod navigation;
pub mod performance;
pub mod preferences;
pub mod quick;
pub mod translate;
use crate::{locale::t, metrics::Telemetry, processes::Process};
use catalog::{Catalog, Source};
use gtk::prelude::*;
use navigation::Page;
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
};
#[derive(Clone)]
pub struct Workspace {
    pub stack: gtk::Stack,
    pub title: gtk::Label,
    pub page: Rc<Cell<Page>>,
    pub charts: performance::Charts,
    pub record: gtk::CheckButton,
    pub tcp: gtk::CheckButton,
    pub drm: gtk::CheckButton,
    pub repaint: gtk::DropDown,
    pub days: gtk::DropDown,
    pub epoch: Rc<Cell<u64>>,
    history: gtk::Label,
    archive: Rc<archive::ArchivePanel>,
    last_history: Rc<RefCell<String>>,
    sections: BTreeMap<&'static str, gtk::Label>,
    user_summary: gtk::Label,
    pub services: Catalog,
    pub startup: Catalog,
    pub sessions: Catalog,
    pub query: Rc<RefCell<String>>,
    latest: Rc<RefCell<BTreeMap<&'static str, String>>>,
}
pub fn text_view() -> (gtk::ScrolledWindow, gtk::Label) {
    let label = gtk::Label::builder()
        .xalign(0.)
        .yalign(0.)
        .selectable(true)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .margin_start(12)
        .margin_end(12)
        .margin_top(12)
        .margin_bottom(12)
        .build();
    let scroll = gtk::ScrolledWindow::builder()
        .hexpand(true)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&label)
        .build();
    (scroll, label)
}
pub fn show_text(win: &gtk::ApplicationWindow, title: &str, text: &str) {
    let dialog = gtk::Window::builder()
        .transient_for(win)
        .modal(true)
        .title(title)
        .default_width(620)
        .default_height(420)
        .build();
    dialog.add_css_class("mosaic-surface");
    let (scroll, label) = text_view();
    label.set_text(text);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    body.append(&scroll);
    let close = gtk::Button::with_label(t("Закрыть", "Close"));
    close.set_halign(gtk::Align::End);
    let weak = dialog.downgrade();
    close.connect_clicked(move |_| {
        if let Some(w) = weak.upgrade() {
            w.close();
        }
    });
    body.append(&close);
    dialog.set_child(Some(&body));
    dialog.present();
}
fn open_settings(w: &gtk::ApplicationWindow, section: &'static str) {
    let w = w.downgrade();
    gtk::glib::spawn_future_local(async move {
        let res = gtk::gio::spawn_blocking(move || {
            let exe = std::env::current_exe()?.with_file_name("mosaic-settings");
            let mut child = std::process::Command::new(exe)
                .args(["--page", section])
                .spawn()?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok::<(), std::io::Error>(())
        })
        .await;
        if let (Ok(Err(e)), Some(w)) = (res, w.upgrade()) {
            show_text(
                &w,
                t("Настройки недоступны", "Settings unavailable"),
                &e.to_string(),
            );
        }
    });
}
pub fn caption(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.)
        .wrap(true)
        .css_classes(["mosaic-muted"])
        .build()
}
impl Workspace {
    pub fn new(
        win: &gtk::ApplicationWindow,
        process: &gtk::Box,
        prefs: preferences::Prefs,
        interval: &gtk::DropDown,
        compact: &gtk::ToggleButton,
        controls: &crate::sampling::Controls,
    ) -> Self {
        let title = gtk::Label::builder()
            .xalign(0.)
            .label(Page::Processes.meta().1)
            .css_classes(["mosaic-page-title"])
            .build();
        let stack = gtk::Stack::builder()
            .hhomogeneous(false)
            .vhomogeneous(false)
            .hexpand(true)
            .vexpand(true)
            .build();
        stack.add_named(process, Some("processes"));
        let charts = performance::Charts::new(win);
        stack.add_named(&charts.root, Some("performance"));
        let services = Catalog::new(Source::Services, win);
        let startup = Catalog::new(Source::Startup, win);
        let sessions = Catalog::new(Source::Sessions, win);
        stack.add_named(&services.root, Some("services"));
        stack.add_named(&startup.root, Some("startup"));
        let users = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let users_text = caption(t(
            "Ресурсы процессов по пользователям",
            "Process resources by user",
        ));
        users_text.set_margin_start(12);
        users.append(&users_text);
        let user_summary = gtk::Label::builder()
            .xalign(0.)
            .selectable(true)
            .margin_start(12)
            .wrap(true)
            .build();
        users.append(&user_summary);
        users.append(&sessions.root);
        stack.add_named(&users, Some("users"));
        let archive = archive::ArchivePanel::new(win);
        let mut sections = BTreeMap::new();
        for (page, section) in [
            (Page::Network, "network"),
            (Page::Storage, "storage"),
            (Page::Gpu, "gpu"),
            (Page::Power, "power"),
            (Page::System, "system"),
        ] {
            let box_ = gtk::Box::new(gtk::Orientation::Vertical, 8);
            box_.add_css_class("task-body");
            let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let copy = gtk::Button::with_label(t("Копировать показатели", "Copy measurements"));
            copy.set_halign(gtk::Align::Start);
            bar.append(&copy);
            let graph = gtk::Button::with_label(t("Показать графики", "View charts"));
            bar.append(&graph);
            let route = match section {
                "network" => Some("network"),
                "power" => Some("power"),
                "storage" => Some("storage"),
                "system" => Some("about"),
                _ => None,
            };
            if let Some(route) = route {
                let b = gtk::Button::with_label(t("Настройки…", "Settings…"));
                let w = win.downgrade();
                b.connect_clicked(move |_| {
                    if let Some(w) = w.upgrade() {
                        open_settings(&w, route);
                    }
                });
                bar.append(&b);
            }
            if section == "storage" {
                let smart =
                    gtk::Button::with_label(t("SMART (кэш UDisks2)", "SMART (UDisks2 cache)"));
                let w = win.downgrade();
                smart.connect_clicked(move |b| {
                    let weak = b.downgrade();
                    b.set_sensitive(false);
                    let w = w.clone();
                    gtk::glib::spawn_future_local(async move {
                        let result =
                            gtk::gio::spawn_blocking(crate::metrics::catalog::disk_health).await;
                        if let Some(b) = weak.upgrade() {
                            b.set_sensitive(true);
                        }
                        if let Some(w) = w.upgrade() {
                            let s = match result {
                                Ok(Ok(s)) => s,
                                Ok(Err(e)) => e.to_string(),
                                Err(_) => t(
                                    "Не удалось прочитать состояние накопителя",
                                    "Could not read disk health",
                                )
                                .to_owned(),
                            };
                            show_text(&w, "SMART", &s);
                        }
                    });
                });
                bar.append(&smart);
            }
            let ch = charts.clone();
            let weak = win.downgrade();
            graph.connect_clicked(move |_| {
                if let Some(w) = weak.upgrade() {
                    gtk::gio::prelude::ActionGroupExt::activate_action(
                        &w,
                        "page",
                        Some(&"performance".to_variant()),
                    );
                    ch.select_section(section);
                }
            });
            box_.append(&bar);
            if section == "storage" {
                box_.append(&archive.root);
            }
            let (scroll, label) = text_view();
            label.set_text(t("Сбор показателей…", "Collecting readings…"));
            box_.append(&scroll);
            stack.add_named(&box_, Some(page.meta().0));
            let l = label.downgrade();
            copy.connect_clicked(move |b| {
                if let Some(l) = l.upgrade() {
                    b.clipboard().set_text(&l.text());
                }
            });
            sections.insert(section, label);
        }
        let history_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
        history_box.add_css_class("task-body");
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let days = gtk::DropDown::from_strings(&[
            t("Сегодня (UTC)", "Today (UTC)"),
            t("7 дней", "7 days"),
        ]);
        days.update_property(&[gtk::accessible::Property::Label(t("Период", "Period"))]);
        tools.append(&days);
        let clear = gtk::Button::with_label(t("Очистить историю…", "Clear history…"));
        tools.append(&clear);
        history_box.append(&tools);
        let record = gtk::CheckButton::with_label(t(
            "Записывать статистику приложений",
            "Record app statistics",
        ));
        record.set_active(prefs.remember);
        history_box.append(&record);
        history_box.append(&caption(t("Только свои процессы, сгруппированные по имени. Локальное хранение до 7 дней. Аргументы и содержимое файлов не записываются.","Own processes, grouped by name. Kept locally for up to 7 days. Arguments and file contents are never recorded.")));
        let (scr, history) = text_view();
        history_box.append(&scr);
        stack.add_named(&history_box, Some("history"));
        let epoch = Rc::new(Cell::new(0u64));
        let epoch2 = epoch.clone();
        let weak = win.downgrade();
        let refresh2 = controls.clone();
        clear.connect_clicked(move |_| {
            let Some(win) = weak.upgrade() else { return };
            let epoch = epoch2.clone();
            let b = refresh2.clone();
            gtk::glib::spawn_future_local(async move {
                let q = gtk::AlertDialog::builder()
                    .modal(true)
                    .message(t(
                        "Удалить всю локальную историю?",
                        "Clear all local history?",
                    ))
                    .detail(t(
                        "Это действие нельзя отменить.",
                        "This action cannot be undone.",
                    ))
                    .build();
                q.set_buttons(&[t("Отмена", "Cancel"), t("Очистить", "Clear")]);
                q.set_cancel_button(0);
                q.set_default_button(0);
                if q.choose_future(Some(&win)).await == Ok(1) {
                    epoch.set(epoch.get().wrapping_add(1));
                    b.changed();
                }
            });
        });
        let settings = gtk::Box::new(gtk::Orientation::Vertical, 12);
        settings.add_css_class("task-body");
        settings.append(&caption(t(
            "Настройки сохраняются для этого пользователя.",
            "Preferences apply to this user.",
        )));
        let options = [
            t("250 мс", "250 ms"),
            t("500 мс", "500 ms"),
            t("1 с", "1 s"),
            t("2 с", "2 s"),
            t("5 с", "5 s"),
            t("Вручную", "Manual"),
        ];
        let rate = gtk::DropDown::from_strings(&options);
        interval
            .bind_property("selected", &rate, "selected")
            .bidirectional()
            .sync_create()
            .build();
        settings.append(&caption(t("Интервал измерений", "Sampling interval")));
        settings.append(&rate);
        let repaint = gtk::DropDown::from_strings(&[
            t("250 мс", "250 ms"),
            t("500 мс", "500 ms"),
            t("1 с", "1 s"),
            t("2 с", "2 s"),
        ]);
        repaint.set_selected(prefs.repaint);
        let label = t("Интервал перерисовки", "Display refresh interval");
        repaint.update_property(&[gtk::accessible::Property::Label(label)]);
        settings.append(&caption(label));
        settings.append(&repaint);
        let tcp = gtk::CheckButton::with_label(t(
            "Измерять TCP своих процессов",
            "Measure own processes’ TCP traffic",
        ));
        tcp.set_active(prefs.tcp);
        settings.append(&tcp);
        settings.append(&caption(t("Только однозначно связанные TCP-сокеты. UDP, короткие и общие соединения не учитываются. Адреса и аргументы в историю не записываются.","Only attributable TCP sockets. UDP, short-lived and shared sockets are excluded. Addresses and arguments are never saved.")));
        let drm = gtk::CheckButton::with_label(t(
            "Измерять DRM-клиенты GPU своих процессов",
            "Measure own processes’ DRM GPU clients",
        ));
        drm.set_active(prefs.drm);
        settings.append(&drm);
        settings.append(&caption(t(
            "Если драйвер не предоставляет счётчики, вместо значения будет прочерк.",
            "If the driver does not expose a counter, its value is shown as unavailable.",
        )));
        let nav =
            gtk::CheckButton::with_label(t("Компактная боковая панель", "Compact navigation"));
        compact
            .bind_property("active", &nav, "active")
            .bidirectional()
            .sync_create()
            .build();
        settings.append(&nav);
        let log =
            gtk::CheckButton::with_label(t("Локальная история приложений", "Local app history"));
        record
            .bind_property("active", &log, "active")
            .bidirectional()
            .sync_create()
            .build();
        settings.append(&log);
        let open = gtk::Button::with_label(t("Открыть настройки Mosaic", "Open Mosaic Settings"));
        open.set_halign(gtk::Align::Start);
        let weak = win.downgrade();
        open.connect_clicked(move |_| {
            let weak = weak.clone();
            gtk::glib::spawn_future_local(async move {
                let result = gtk::gio::spawn_blocking(|| {
                    let exe = std::env::current_exe()?.with_file_name("shellctl");
                    std::process::Command::new(exe).arg("settings").status()
                })
                .await;
                if !matches!(result,Ok(Ok(s))if s.success())
                    && let Some(w) = weak.upgrade()
                {
                    show_text(
                        &w,
                        t("Настройки недоступны", "Settings unavailable"),
                        t(
                            "Проверьте, запущена ли оболочка Mosaic.",
                            "Check whether Mosaic Shell is running.",
                        ),
                    );
                }
            });
        });
        settings.append(&open);
        settings.append(&caption(t("Клавиатура: Ctrl+F — поиск; Ctrl+Page Up/Down — предыдущий/следующий раздел; F5 — обновить; F8 — пауза; F9 — боковая панель. На графике стрелки перемещают курсор по измерениям.","Keyboard: Ctrl+F searches; Ctrl+Page Up/Down changes page; F5 refreshes; F8 pauses; F9 switches navigation. Focus the chart and use arrow keys to inspect readings.")));
        let page_scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&settings)
            .build();
        stack.add_named(&page_scroll, Some("settings"));
        Self {
            stack,
            title,
            page: Rc::new(Cell::new(Page::Processes)),
            charts,
            record,
            tcp,
            drm,
            repaint,
            days,
            epoch,
            history,
            archive,
            last_history: Default::default(),
            sections,
            user_summary,
            services,
            startup,
            sessions,
            query: Default::default(),
            latest: Default::default(),
        }
    }
    pub fn navigate(&self, page: Page) {
        self.page.set(page);
        self.title.set_text(page.meta().1);
        self.stack.set_visible_child_name(if page == Page::Details {
            "processes"
        } else {
            page.meta().0
        });
        match page {
            Page::Services => self.services.reload(),
            Page::Startup => self.startup.reload(),
            Page::Users => self.sessions.reload(),
            _ => {}
        }
        self.apply_search();
    }
    pub fn search(&self, query: &str) {
        *self.query.borrow_mut() = query.trim().to_lowercase();
        self.apply_search();
    }
    fn apply_search(&self) {
        let q = self.query.borrow();
        match self.page.get() {
            Page::Performance => self.charts.search(&q),
            Page::History => {
                let src = self.last_history.borrow();
                let text = src
                    .lines()
                    .filter(|l| q.is_empty() || l.to_lowercase().contains(q.as_str()))
                    .collect::<Vec<_>>()
                    .join("\n");
                if self.history.text().as_str() != text {
                    self.history.set_text(&text);
                }
            }
            Page::Services => self.services.search(&q),
            Page::Startup => self.startup.search(&q),
            Page::Users => self.sessions.search(&q),
            page => {
                let k = page.meta().0;
                if let Some(l) = self.sections.get(k)
                    && let Some(body) = self.latest.borrow().get(k)
                {
                    let s = body
                        .lines()
                        .filter(|line| q.is_empty() || line.to_lowercase().contains(q.as_str()))
                        .collect::<Vec<_>>()
                        .join("\n");
                    if l.text().as_str() != s {
                        l.set_text(&s);
                    }
                }
            }
        }
    }
    pub fn update(&self, tel: &Telemetry, rows: &[Process], history: Option<&str>) {
        self.archive.sample(rows);
        let mut sections: BTreeMap<&'static str, String> = BTreeMap::new();
        for d in &tel.details {
            let section = if matches!(d.section, "cpu" | "memory") {
                "system"
            } else {
                d.section
            };
            let s = sections.entry(section).or_default();
            s.push_str(&format!("{}: {}\n", translate::field(&d.name), d.value));
        }
        for series in &tel.series {
            let section = series.id.split(':').next().unwrap_or("");
            let key = match section {
                "gpu" => "gpu",
                "storage" => "storage",
                "power" => "power",
                "network" => "network",
                _ => continue,
            };
            if let Some(v) = series.value {
                sections.entry(key).or_default().push_str(&format!(
                    "{}: {:.2} {}\n",
                    translate::field(&series.label),
                    v,
                    series.unit
                ));
            }
        }
        let gpu: Vec<_> = rows
            .iter()
            .filter(|p| {
                p.gpu_busy_pct.is_some_and(|x| x > 0) || p.gpu_vram_bytes.is_some_and(|x| x > 0)
            })
            .collect();
        if !gpu.is_empty() {
            let section = sections.entry("gpu").or_default();
            section.push_str(t("\nПроцессы GPU:\n", "\nGPU processes:\n"));
            for p in gpu {
                section.push_str(&format!(
                    "{} · PID {} · GPU {} · VRAM {}\n",
                    p.name,
                    p.identity.pid,
                    p.gpu_busy_pct
                        .map_or_else(|| "—".into(), |x| format!("{x}%")),
                    crate::display_values::mem(p.gpu_vram_bytes.map(|v| v / 1024))
                ));
            }
        }
        for (k, label) in &self.sections {
            let s = sections.entry(k).or_insert_with(|| {
                t(
                    "Система не предоставляет показатели для этого раздела.",
                    "No measurements are available from the system.",
                )
                .into()
            });
            if label.is_mapped()
                && self.query.borrow().is_empty()
                && label.text().as_str() != s.trim_end()
            {
                label.set_text(s.trim_end());
            }
        }
        *self.latest.borrow_mut() = sections;
        self.apply_search();
        if self.page.get() == Page::Users {
            let mut grouped: BTreeMap<&str, (usize, Option<u32>, Option<u64>)> = BTreeMap::new();
            for p in rows {
                let e = grouped.entry(&p.user).or_default();
                e.0 += 1;
                if let Some(v) = p.cpu {
                    e.1 = Some(e.1.unwrap_or(0).saturating_add(v));
                }
                if let Some(v) = p.rss_kib {
                    e.2 = Some(e.2.unwrap_or(0).saturating_add(v));
                }
            }
            let q = self.query.borrow();
            let summary = grouped
                .into_iter()
                .filter(|(k, _)| q.is_empty() || k.to_lowercase().contains(q.as_str()))
                .map(|(n, (c, cpu, ram))| {
                    format!(
                        "{n}  ·  {c} {}  ·  CPU {}  ·  RAM {}",
                        t("проц.", "proc."),
                        crate::display_values::pct(cpu),
                        crate::display_values::mem(ram)
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            self.user_summary.set_text(&summary);
        }
        self.update_history(history);
    }
    pub fn update_history(&self, history: Option<&str>) {
        if let Some(s) = history
            && self.last_history.borrow().as_str() != s
        {
            s.clone_into(&mut self.last_history.borrow_mut());
            self.apply_search();
        }
    }
}
