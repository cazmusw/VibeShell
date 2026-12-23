use super::*;
use std::collections::BTreeMap;
fn status(v: Status) -> &'static str {
    match v {
        Status::Queued => t("В очереди", "Queued"),
        Status::Running => t("Выполняется", "Running"),
        Status::Cancelling => t("Отмена…", "Cancelling…"),
        Status::Completed => t("Завершено", "Completed"),
        Status::Failed => t("Ошибка", "Failed"),
        Status::Cancelled => t("Отменено", "Cancelled"),
    }
}
fn kind(v: Kind) -> &'static str {
    match v {
        Kind::Create => t("Создание", "Create"),
        Kind::Extract => t("Извлечение", "Extract"),
        Kind::Test => t("Проверка", "Test"),
        Kind::Repair => t("Восстановление", "Repair"),
        Kind::Update => t("Изменение", "Update"),
        Kind::Search => t("Поиск", "Search"),
        Kind::Convert => t("Конвертация", "Convert"),
        Kind::Benchmark => t("Производительность", "Benchmark"),
        Kind::Checksum => t("Контрольная сумма", "Checksum"),
    }
}
struct Row {
    widget: gtk::Box,
    state: gtk::Label,
    bar: gtk::ProgressBar,
    detail: gtk::Label,
    cancel: gtk::Button,
    retry: gtk::Button,
    prio: gtk::Button,
}
impl Dialogs {
    pub fn show_job(self: &Rc<Self>, p: &gtk::Window, focus: u64) {
        if let Some(w) = self.jobs.borrow().as_ref() {
            w.present();
            if focus != 0 {
                find_focus(w.clone().upcast_ref(), &format!("job-{focus}"));
            }
            return;
        }
        let w = gtk::Window::builder()
            .application(&self.app)
            .title(t("Фоновые операции", "Background operations"))
            .default_width(620)
            .default_height(440)
            .build();
        w.add_css_class("mosaic-surface");
        if p.application().is_some() && self.app.windows().len() < 2 {
            w.set_transient_for(Some(p));
        }
        let root = panel();
        w.set_child(Some(&root));
        root.append(&note(t("Операции продолжаются после закрытия этого окна. Приоритет меняет порядок ожидающих задач.","Operations continue when this window is closed. Priority affects pending jobs.")));
        let area = panel();
        scroll(&root, &area);
        let empty = note(t("Пока нет операций.", "No operations yet."));
        area.append(&empty);
        let rows = RefCell::new(BTreeMap::<u64, Row>::new());
        let s = self.clone();
        let initial = Cell::new(Some(focus));
        let window = w.downgrade();
        let update = Rc::new(move || {
            let Some(window) = window.upgrade() else {
                return false;
            };
            if !window.is_visible() {
                return false;
            }
            let jobs = s.scheduler.list();
            empty.set_visible(jobs.is_empty());
            let mut items = rows.borrow_mut();
            items.retain(|id, row| {
                let keep = jobs.iter().any(|j| j.id == *id);
                if !keep {
                    area.remove(&row.widget);
                }
                keep
            });
            for job in jobs {
                let id = job.id;
                let row = items.entry(id).or_insert_with(|| {
                    let b = panel();
                    b.add_css_class("mosaic-card");
                    b.set_focusable(true);
                    b.set_widget_name(&format!("job-{id}"));
                    b.append(&note(&format!(
                        "#{} · {} · {}",
                        id,
                        kind(job.kind),
                        job.name
                    )));
                    let state = note("");
                    let bar = gtk::ProgressBar::new();
                    bar.update_property(&[gtk::accessible::Property::Label(t(
                        "Прогресс",
                        "Progress",
                    ))]);
                    let expand = gtk::Expander::new(Some(t("Подробности", "Details")));
                    let detail = note("");
                    detail.set_selectable(true);
                    expand.set_child(Some(&detail));
                    let buttons = boxrow();
                    let cancel = action(t("Отменить", "Cancel"));
                    let retry = action(t("Повторить", "Retry"));
                    let prio = action(t("В начало очереди", "Prioritize"));
                    buttons.append(&cancel);
                    buttons.append(&retry);
                    buttons.append(&prio);
                    b.append(&state);
                    b.append(&bar);
                    b.append(&expand);
                    b.append(&buttons);
                    area.append(&b);
                    let q = s.scheduler.clone();
                    cancel.connect_clicked(move |_| q.cancel(id));
                    let q = s.scheduler.clone();
                    prio.connect_clicked(move |_| q.priority(id, 2));
                    let ss = s.clone();
                    let win = window.downgrade();
                    retry.connect_clicked(move |_| match ss.scheduler.retry(id) {
                        Ok(_) => ss.watch(),
                        Err(e) => {
                            if let Some(w) = win.upgrade() {
                                notify_error(&w, &e.to_string());
                            }
                        }
                    });
                    Row {
                        widget: b,
                        state,
                        bar,
                        detail,
                        cancel,
                        retry,
                        prio,
                    }
                });
                row.state.set_text(status(job.status));
                row.bar.set_visible(job.status.active());
                if let Some(total) = job.total {
                    row.bar
                        .set_fraction((job.bytes as f64 / total as f64).clamp(0., 1.));
                } else if job.status == Status::Running {
                    row.bar.pulse();
                } else {
                    row.bar.set_fraction(0.);
                }
                row.cancel
                    .set_visible(matches!(job.status, Status::Queued | Status::Running));
                row.prio
                    .set_visible(job.status == Status::Queued && job.priority < 2);
                row.retry.set_visible(
                    job.can_retry && matches!(job.status, Status::Failed | Status::Cancelled),
                );
                let mut text = format!(
                    "{}: {:.1} s",
                    t("Время", "Elapsed"),
                    job.elapsed.as_secs_f64()
                );
                if job.bytes > 0 {
                    text.push_str(&format!(
                        "\n{}: {} B",
                        t("Обработано", "Processed"),
                        job.bytes
                    ));
                    if job.elapsed.as_millis() > 200 {
                        let bps = job.bytes as f64 / job.elapsed.as_secs_f64();
                        text.push_str(&format!(" · {:.2} MiB/s", bps / 1048576.));
                        if let Some(total) = job.total {
                            text.push_str(&format!(
                                " · {}: {:.0} s",
                                t("Осталось", "ETA"),
                                (total.saturating_sub(job.bytes)) as f64 / bps
                            ));
                        }
                    }
                }
                if job.processed > 0 {
                    text.push_str(&format!("\n{}: {}", t("Записи", "Entries"), job.processed));
                }
                if let Some(n) = &job.current {
                    text.push_str(&format!("\n{}: {n}", t("Файл", "File")));
                }
                if let Some(e) = &job.message {
                    text.push_str(&format!("\n{e}"));
                }
                if row.detail.text().as_str() != text {
                    row.detail.set_text(&text);
                }
            }
            if let Some(id) = initial.take()
                && let Some(row) = items.get(&id)
            {
                row.widget.grab_focus();
            }
            true
        });
        self.jobs.replace(Some(w.clone()));
        let weak = Rc::downgrade(self);
        w.connect_close_request(move |_| {
            if let Some(s) = weak.upgrade() {
                s.jobs.take();
            }
            glib::Propagation::Proceed
        });
        w.present();
        update();
        glib::timeout_add_local(Duration::from_millis(450), move || {
            if update() {
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
    }
    pub fn settings(self: &Rc<Self>, parent: &gtk::Window) {
        let (w, root) = dialog(parent, t("Параметры архиватора", "Archive preferences"));
        let p = panel();
        scroll(&root, &p);
        if let Some(e) = self.config_error.borrow().as_ref() {
            p.append(&note(&format!(
                "{}: {e}",
                t(
                    "Файл настроек повреждён; используются временные значения",
                    "Invalid preferences; temporary defaults are in use"
                )
            )));
        }
        let cfg = self.prefs.borrow().clone();
        let sp = |name: &str, min: f64, max: f64, n: f64| {
            let v = gtk::SpinButton::with_range(min, max, 1.);
            v.set_value(n);
            field(&p, name, &v);
            v
        };
        let performance = gtk::DropDown::from_strings(&[
            t("Пользовательский", "Custom"),
            t("Экономичный", "Economy"),
            t("Сбалансированный", "Balanced"),
            t("Высокая производительность", "High performance"),
            t("Максимум", "Maximum"),
        ]);
        field(
            &p,
            t("Шаблон ресурсных ограничений", "Resource preset"),
            &performance,
        );
        let par = sp(
            t("Параллельные архивные задачи", "Parallel archive jobs"),
            1.,
            8.,
            cfg.parallel as f64,
        );
        let threads = sp(
            t(
                "Потоки защищённого распаковщика",
                "Extractor worker threads",
            ),
            1.,
            64.,
            f64::from(cfg.threads),
        );
        let memory = sp(
            t(
                "Лимит адресного пространства рабочего процесса, MiB",
                "Worker address-space limit, MiB",
            ),
            64.,
            16384.,
            f64::from(cfg.memory_mib),
        );
        let bytes = sp(
            t(
                "Бюджет распакованных данных, MiB",
                "Extracted data quota, MiB",
            ),
            1.,
            1048576.,
            cfg.extract_limit_mib as f64,
        );
        let entries = sp(
            t("Максимальное число записей", "Maximum archive entries"),
            1.,
            5e6,
            cfg.entries as f64,
        );
        let reserve = sp(
            t("Резерв свободного места, MiB", "Disk space reserve, MiB"),
            0.,
            65536.,
            cfg.reserve_mib as f64,
        );
        let timeout = sp(
            t(
                "Таймаут извлечения, секунды",
                "Extraction timeout in seconds",
            ),
            5.,
            86400.,
            cfg.timeout_seconds as f64,
        );
        let nice = sp(
            t("Nice рабочего процесса (0–19)", "Worker niceness (0–19)"),
            0.,
            19.,
            cfg.nice as f64,
        );
        let idle = gtk::CheckButton::with_label(t(
            "Фоновый приоритет дискового ввода-вывода",
            "Idle disk I/O priority",
        ));
        idle.set_active(cfg.io_idle);
        p.append(&idle);
        let nt =
            gtk::CheckButton::with_label(t("Уведомления о завершении", "Completion notifications"));
        nt.set_active(cfg.notifications);
        p.append(&nt);
        let a = par.clone();
        let b = threads.clone();
        let c = memory.clone();
        let d = nice.clone();
        let i = idle.clone();
        performance.connect_selected_notify(move |s| {
            let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
            let Some((parallel, th, mem, ni, idle)) = (match s.selected() {
                1 => Some((1, 1, 256, 12, true)),
                2 => Some((1, 2.min(cpus), 512, 5, false)),
                3 => Some((2, cpus.min(8), 1024, 3, false)),
                4 => Some((cpus.clamp(1, 8), cpus.min(64), 2048, 0, false)),
                _ => None,
            }) else {
                return;
            };
            a.set_value(parallel as f64);
            b.set_value(th as f64);
            c.set_value(f64::from(mem));
            d.set_value(f64::from(ni));
            i.set_active(idle);
        });
        p.append(&note(t("Извлечение использует защищённую область рядом с назначением; права не повышаются. Потолки backend могут быть ниже пользовательских. Эти лимиты не являются глобальным лимитом RAM для всего приложения.","Extraction stages beside the destination without elevation. Backend ceilings may be lower than your settings. These are not a global memory limit for the application.")));
        let profiles = action(t("Профили архивирования…", "Archive presets…"));
        p.append(&profiles);
        let s = self.clone();
        let win = w.clone();
        profiles.connect_clicked(move |_| s.profiles(&win));
        let save = action(t("Сохранить", "Save"));
        root.append(&save);
        let s = self.clone();
        let win = w.clone();
        save.connect_clicked(move |_| {
            let mut p = s.prefs.borrow().clone();
            p.parallel = par.value_as_int() as usize;
            p.extract_limit_mib = bytes.value() as u64;
            p.entries = entries.value() as u64;
            p.memory_mib = memory.value_as_int() as u32;
            p.reserve_mib = reserve.value_as_int() as u64;
            p.threads = threads.value_as_int() as u16;
            p.nice = nice.value_as_int() as u8;
            p.io_idle = idle.is_active();
            p.timeout_seconds = timeout.value_as_int() as u64;
            p.notifications = nt.is_active();
            match s.save(p) {
                Ok(()) => win.close(),
                Err(e) => notify_error(&win, &e.to_string()),
            }
        });
        w.present();
    }
    pub fn profiles(self: &Rc<Self>, parent: &gtk::Window) {
        let (w, root) = dialog(parent, t("Профили архивирования", "Archive presets"));
        let body = panel();
        scroll(&root, &body);
        let d = gtk::DropDown::from_strings(&[]);
        field(&body, t("Сохранённые профили", "Saved presets"), &d);
        let name = gtk::Entry::new();
        field(
            &body,
            t(
                "Имя нового профиля или копии",
                "New or duplicate preset name",
            ),
            &name,
        );
        let summary = note("");
        body.append(&summary);
        let chosen = {
            let d = d.clone();
            move || {
                d.selected_item()
                    .and_downcast::<gtk::StringObject>()
                    .map(|v| v.string().to_string())
                    .unwrap_or_default()
            }
        };
        let choose = Rc::new(chosen);
        let fill = {
            let s = self.clone();
            let d = d.clone();
            Rc::new(move |select: &str| {
                let p = s.prefs.borrow();
                let keys = p.presets.keys().map(String::as_str).collect::<Vec<_>>();
                d.set_model(Some(&gtk::StringList::new(&keys)));
                d.set_selected(keys.iter().position(|k| *k == select).unwrap_or(0) as u32);
            })
        };
        let s = self.clone();
        let c = choose.clone();
        d.connect_selected_notify(move |_| {
            let p = s.prefs.borrow();
            if let Some(v) = p.presets.get(&c()) {
                summary.set_text(&format!(
                    "{} · {} · {}: {}",
                    v.format,
                    v.intent,
                    t("По умолчанию", "Default"),
                    p.default
                ));
            }
        });
        fill(&self.prefs.borrow().default.clone());
        let default = action(t("Использовать по умолчанию", "Set as default"));
        let edit = action(t("Изменить профиль…", "Edit preset…"));
        let duplicate = action(t("Создать копию", "Duplicate"));
        let remove = action(t("Удалить профиль…", "Delete preset…"));
        let import = action(t("Импортировать TOML…", "Import TOML…"));
        let export = action(t("Экспортировать TOML…", "Export TOML…"));
        for b in [&default, &edit, &duplicate, &remove, &import, &export] {
            body.append(b);
        }
        let owner = self.clone();
        let top = w.clone();
        let selected = choose.clone();
        edit.connect_clicked(move |_| {
            let key = selected();
            if !key.is_empty() {
                owner.create_preset(&top, vec![], &format!("profile:{key}"));
            }
        });
        for (op, btn) in [(0, default), (1, duplicate)] {
            let s = self.clone();
            let w = w.clone();
            let get = choose.clone();
            let name = name.clone();
            let render = fill.clone();
            btn.connect_clicked(move |_| {
                let mut p = s.prefs.borrow().clone();
                let current = get();
                let mut selected = current.clone();
                if op == 0 {
                    p.default = current;
                } else {
                    selected = name.text().to_string();
                    if p.presets.contains_key(&selected) {
                        notify_error(&w, t("Имя уже занято.", "Name already exists."));
                        return;
                    }
                    let Some(v) = p.presets.get(&current).cloned() else {
                        return;
                    };
                    p.presets.insert(selected.clone(), v);
                }
                match s.save(p) {
                    Ok(()) => render(&selected),
                    Err(e) => notify_error(&w, &e.to_string()),
                }
            });
        }
        let s = self.clone();
        let win = w.clone();
        let get = choose.clone();
        let render = fill.clone();
        remove.connect_clicked(move |_| {
            let k = get();
            if s.prefs.borrow().default == k {
                notify_error(
                    &win,
                    t(
                        "Сначала выберите другой профиль по умолчанию.",
                        "Select another default preset first.",
                    ),
                );
                return;
            }
            let s = s.clone();
            let w = win.clone();
            let render = render.clone();
            glib::spawn_future_local(async move {
                let q = gtk::AlertDialog::builder()
                    .message(t("Удалить этот профиль?", "Delete this preset?"))
                    .detail(&k)
                    .buttons([t("Отмена", "Cancel"), t("Удалить", "Delete")])
                    .default_button(0)
                    .cancel_button(0)
                    .build();
                if q.choose_future(Some(&w)).await == Ok(1) {
                    let mut p = s.prefs.borrow().clone();
                    p.presets.remove(&k);
                    let selected = p.default.clone();
                    match s.save(p) {
                        Ok(()) => render(&selected),
                        Err(e) => notify_error(&w, &e.to_string()),
                    }
                }
            });
        });
        let s = self.clone();
        let win = w.clone();
        let n = name.clone();
        let render = fill.clone();
        import.connect_clicked(move |_| {
            let s = s.clone();
            let w = win.clone();
            let name = n.text().to_string();
            if let Err(e) = profiles::valid_name(&name) {
                notify_error(&w, &e.to_string());
                return;
            }
            let render = render.clone();
            glib::spawn_future_local(async move {
                if let Ok(f) = gtk::FileDialog::new().open_future(Some(&w)).await
                    && let Some(path) = f.path()
                {
                    let mut p = s.prefs.borrow().clone();
                    if p.presets.contains_key(&name) {
                        notify_error(&w, t("Имя уже занято.", "Name already exists."));
                        return;
                    }
                    match profiles::import(&path).and_then(|v| {
                        p.presets.insert(name.clone(), v);
                        s.save(p)
                    }) {
                        Ok(()) => render(&name),
                        Err(e) => notify_error(&w, &e.to_string()),
                    }
                }
            });
        });
        let s = self.clone();
        let win = w.clone();
        let get = choose.clone();
        export.connect_clicked(move |_| {
            let Some(p) = s.prefs.borrow().presets.get(&get()).cloned() else {
                return;
            };
            let w = win.clone();
            glib::spawn_future_local(async move {
                let d = gtk::FileDialog::builder()
                    .initial_name("archive-preset.toml")
                    .build();
                if let Ok(f) = d.save_future(Some(&w)).await
                    && let Some(path) = f.path()
                    && let Err(e) = profiles::export(&path, &p)
                {
                    notify_error(&w, &e.to_string());
                }
            });
        });
        body.append(&note(t("Чтобы создать профиль с новыми параметрами, используйте вкладку «Дополнительно» в диалоге создания архива. Пароли не входят в профиль.","Create a preset from the Advanced tab in Create archive. Passwords are never part of a preset.")));
        w.present();
    }
    pub fn wizard(self: &Rc<Self>, p: &gtk::Window, inputs: Vec<PathBuf>) {
        let (w, root) = dialog(p, t("Мастер архивирования", "Archive wizard"));
        root.append(&note(t("1. Выберите цель. 2. Проверьте файлы и назначение. Запись начнётся только после подтверждения.","1. Choose a goal. 2. Review sources and destination. Nothing is written until you confirm.")));
        let choices = [
            t("Создать архив", "Create an archive"),
            t("Распаковать", "Extract an archive"),
            t("Защитить паролем", "Protect files with a password"),
            t("Разделить архив", "Split an archive"),
            t("Подготовить к отправке", "Prepare for sharing"),
            t("Резервная копия", "Create a backup"),
            t("Конвертировать архив", "Convert an archive"),
        ];
        let d = gtk::DropDown::from_strings(&choices);
        field(
            &root,
            t("Что вы хотите сделать?", "What would you like to do?"),
            &d,
        );
        let why = note("");
        let msg = [
            t(
                "Выберите формат и входные файлы.",
                "Choose a format and source files.",
            ),
            t("Исходный архив сохранится.", "The source archive is kept."),
            t(
                "На следующем шаге включите защиту и введите пароль дважды.",
                "Enable protection and enter your password twice in the next step.",
            ),
            t(
                "Выберите формат с томами и задайте размер тома.",
                "Choose a format that supports volumes and enter their size.",
            ),
            t(
                "ZIP удобно передавать между платформами.",
                "ZIP is widely readable across platforms.",
            ),
            t(
                "Новая копия никогда не перезаписывает существующий архив.",
                "Existing archives are never overwritten.",
            ),
            t(
                "Выберите формат нового архива. Оригинал не изменится.",
                "Choose the new archive format; the original is unchanged.",
            ),
        ];
        why.set_text(msg[0]);
        root.append(&why);
        let m = why.clone();
        d.connect_selected_notify(move |d| {
            if let Some(v) = msg.get(d.selected() as usize) {
                m.set_text(v);
            }
        });
        let next = action(t("Далее", "Next"));
        root.append(&next);
        let s = self.clone();
        let parent = p.clone();
        let win = w.clone();
        next.connect_clicked(move |_| {
            let n = d.selected();
            if n == 6 {
                let show = {
                    let parent = parent.clone();
                    move |paths: Vec<PathBuf>| {
                        if let Some(path) = paths.first() {
                            crate::tools_ui::show(&parent, path, None, "convert", 0, |_, _, _| {});
                        }
                    }
                };
                if inputs.is_empty() {
                    picks(&parent, false, show)
                } else {
                    show(inputs.clone())
                }
                win.close();
                return;
            }
            if n == 1 {
                s.extract(&parent, inputs.clone(), vec![])
            } else {
                let requested = match n {
                    2 => "zip",
                    3 => "7z",
                    4 => "zip",
                    5 => "tar.zst",
                    _ => "",
                };
                if n == 2 || n == 3 {
                    let Some(f) = key(requested) else { return };
                    let cap = backend::capabilities(f);
                    if n == 2 && !cap.encrypt || n == 3 && !cap.volumes {
                        notify_error(
                            &win,
                            t(
                                "Этот backend не поддерживает выбранную возможность.",
                                "Installed backend does not support this operation.",
                            ),
                        );
                        return;
                    }
                }
                s.create_preset(
                    &parent,
                    inputs.clone(),
                    match n {
                        2 => "wizard:encrypt",
                        3 => "wizard:split",
                        4 => "wizard:transfer",
                        5 => "wizard:backup",
                        _ => requested,
                    },
                );
            }
            win.close();
        });
        w.present();
    }
}
fn find_focus(w: &gtk::Widget, name: &str) -> bool {
    if w.widget_name() == name {
        w.grab_focus();
        return true;
    }
    let mut child = w.first_child();
    while let Some(v) = child {
        if find_focus(&v, name) {
            return true;
        }
        child = v.next_sibling();
    }
    false
}
