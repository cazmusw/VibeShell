use super::*;
fn choice(d: &gtk::DropDown) -> String {
    d.selected_item()
        .and_downcast::<gtk::StringObject>()
        .map(|v| v.string().to_string())
        .unwrap_or_default()
}
fn pos(d: &gtk::DropDown, arr: &[&str], v: &str) {
    d.set_selected(arr.iter().position(|k| *k == v).unwrap_or(0) as u32);
}
fn generated_secret() -> io::Result<Zeroizing<String>> {
    use std::io::Read;
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut random = Zeroizing::new([0u8; 24]);
    std::fs::File::open("/dev/urandom")?.read_exact(random.as_mut())?;
    let mut result = Zeroizing::new(String::with_capacity(random.len()));
    for byte in random.iter() {
        result.push(ALPHABET[usize::from(byte & 63)] as char);
    }
    Ok(result)
}
fn name_template(pattern: &str, p: &Path, n: usize, format: &str) -> io::Result<String> {
    let result = pattern
        .replace("{name}", &display_name(p))
        .replace("{n}", &n.to_string())
        .replace("{ext}", format);
    if result.is_empty()
        || result == "."
        || result == ".."
        || result.contains(['{', '}', '/', '\\'])
        || result.chars().any(char::is_control)
        || result.len() > 245
    {
        return Err(io::Error::other(t(
            "Недопустимый шаблон имени.",
            "Invalid filename template.",
        )));
    }
    Ok(result)
}
impl Dialogs {
    pub fn create_preset(
        self: &Rc<Self>,
        parent: &gtk::Window,
        inputs: Vec<PathBuf>,
        initial: &str,
    ) {
        let share_after = initial == "share";
        let preferences = self.prefs.borrow().clone();
        let edit = initial
            .strip_prefix("profile:")
            .filter(|k| preferences.presets.contains_key(*k));
        let mut saved = edit
            .and_then(|k| preferences.presets.get(k).cloned())
            .unwrap_or_else(|| preferences.active());
        let initial = match initial {
            "wizard:encrypt" => {
                saved.encrypt = true;
                "zip"
            }
            "wizard:split" => {
                saved.volume_bytes = Some(64 * 1024 * 1024);
                "7z"
            }
            "share" | "wizard:transfer" => {
                saved.intent = "transfer".into();
                "zip"
            }
            "wizard:backup" => {
                saved.intent = "backup".into();
                "tar.zst"
            }
            other => other,
        };

        let (win, root) = dialog(
            parent,
            t("Имя архива и параметры", "Archive name and parameters"),
        );
        let tabs = gtk::Notebook::new();
        tabs.set_scrollable(true);
        root.append(&tabs);
        tabs.set_vexpand(true);
        let general_page = page(&tabs, t("Основные", "General"));
        let advanced_page = page(&tabs, t("Дополнительно", "Advanced"));
        let options_page = page(&tabs, t("Параметры", "Options"));
        let files = page(&tabs, t("Файлы", "Files"));
        let backup = page(&tabs, t("Резервирование", "Backup"));
        let comment_page = page(&tabs, t("Комментарий", "Comment"));
        let time_page = page(&tabs, t("Время", "Time"));
        let selection = super::selection::SelectionForm::new(&files, &time_page);
        let memory = gtk::SpinButton::with_range(64., 16384., 64.);
        memory.set_value(f64::from(preferences.memory_mib));
        field(
            &advanced_page,
            t("Предел памяти процесса, МиБ", "Worker memory limit, MiB"),
            &memory,
        );
        advanced_page.append(&note(t("Символические ссылки при добавлении не разыменовываются; небезопасные входные данные прекращают создание.", "Symbolic links are never followed when adding files; unsupported input stops creation.")));
        let recovery = gtk::SpinButton::with_range(0., 10., 1.);
        field(
            &advanced_page,
            t(
                "RAR: запись восстановления, % (0: нет)",
                "RAR recovery record, % (0: off)",
            ),
            &recovery,
        );
        if !backend::rar_writer_enabled() {
            advanced_page.append(&note(t("RAR/RAR5 можно читать. Для создания нужен отдельно подключённый официальный RARLAB CLI; он не входит в Mosaic.", "RAR/RAR5 can be read. Creation requires a separately configured official RARLAB CLI; Mosaic does not bundle it.")));
        }
        let general = group(&general_page, t("Имя и формат", "Name and format"));
        let compression = group(&general_page, t("Сжатие", "Compression"));
        let extra = group(
            &advanced_page,
            t("Дополнительные параметры", "Advanced parameters"),
        );
        let protection = group(
            &options_page,
            t("Пароль и шифрование", "Password and encryption"),
        );
        let profiles_box = group(
            &backup,
            t(
                "Профили и пакетное архивирование",
                "Presets and batch creation",
            ),
        );
        let options = group(&general_page, t("Параметры архивации", "Archiving options"));
        let password = action(t("Установить пароль…", "Set password…"));
        general.append(&password);
        let n = tabs.clone();
        password.connect_clicked(move |_| n.set_current_page(Some(2)));
        let preset_button = action(t("Профили…", "Profiles…"));
        general.append(&preset_button);
        let owner = self.clone();
        let top = win.clone();
        preset_button.connect_clicked(move |_| owner.profiles(&top));
        let formats = profiles::FORMATS
            .iter()
            .copied()
            .filter(|id| key(id).is_some_and(|f| backend::capabilities(f).create))
            .collect::<Vec<_>>();
        if formats.is_empty() {
            notify_error(
                parent,
                t(
                    "Нет доступного средства записи архивов.",
                    "No archive writer is available.",
                ),
            );
            return;
        }
        let format = gtk::DropDown::from_strings(&formats);
        let prefer = if formats.contains(&initial) {
            initial
        } else {
            &saved.format
        };
        pos(&format, &formats, prefer);
        let name = gtk::Entry::new();
        let outdir = gtk::Entry::new();
        let base = inputs
            .first()
            .and_then(|p| p.parent())
            .unwrap_or_else(|| Path::new("."));
        outdir.set_text(base.to_str().unwrap_or("."));
        let default_stem = if inputs.len() == 1 {
            display_name(&inputs[0])
        } else {
            t("Архив", "Archive").into()
        };
        name.set_text(&format!("{default_stem}.{}", choice(&format)));
        field(&general, t("Имя нового архива", "New archive name"), &name);
        field(
            &general,
            t("Папка назначения", "Destination folder"),
            &outdir,
        );
        let browse = action(t("Обзор…", "Browse…"));
        general.append(&browse);
        let w = win.clone();
        let e = outdir.clone();
        browse.connect_clicked(move |_| browse_dir(&w, &e));
        field(&general, t("Формат", "Format"), &format);
        let mode = gtk::DropDown::from_strings(&[
            t("Один архив для всех", "One archive for all inputs"),
            t("Отдельный архив на каждый вход", "One archive per input"),
            t("Отдельный архив на каждую папку", "One archive per folder"),
        ]);
        field(&profiles_box, t("Группировка", "Grouping"), &mode);
        mode.set_sensitive(!share_after);
        if initial == "batch" {
            mode.set_selected(1);
        }
        let pattern = gtk::Entry::new();
        pattern.set_text("{name}.{ext}");
        field(
            &profiles_box,
            t(
                "Шаблон пакетного имени: {name}, {n}, {ext}",
                "Batch name template: {name}, {n}, {ext}",
            ),
            &pattern,
        );
        pattern.set_sensitive(mode.selected() != 0);
        let x = pattern.clone();
        let n = name.clone();
        mode.connect_selected_notify(move |d| {
            x.set_sensitive(d.selected() != 0);
            n.set_sensitive(d.selected() == 0);
        });
        let profile_names = profiles::PRESETS
            .iter()
            .map(|(_, r, e)| t(r, e))
            .collect::<Vec<_>>();
        let profile = gtk::DropDown::from_strings(&profile_names);
        profile.set_selected(
            profiles::PRESETS
                .iter()
                .position(|v| v.0 == saved.intent)
                .unwrap_or(4) as u32,
        );
        field(
            &compression,
            t("Профиль сжатия", "Compression profile"),
            &profile,
        );
        let method = gtk::DropDown::from_strings(&[]);
        field(&compression, t("Алгоритм", "Method"), &method);
        let dictionary = gtk::DropDown::from_strings(&[
            t("По умолчанию", "Default"),
            "1 MiB",
            "4 MiB",
            "8 MiB",
            "16 MiB",
            "32 MiB",
        ]);
        dictionary.set_selected(
            saved
                .dictionary_bytes
                .and_then(|n| [1, 4, 8, 16, 32].iter().position(|m| n == m * 1048576))
                .map_or(0, |i| i as u32 + 1),
        );
        field(
            &compression,
            t("Размер словаря", "Dictionary size"),
            &dictionary,
        );
        let level = gtk::SpinButton::with_range(0., 22., 1.);
        field(
            &compression,
            t("Уровень сжатия", "Compression level"),
            &level,
        );
        let thread = gtk::SpinButton::with_range(0., 128., 1.);
        field(
            &compression,
            t(
                "Потоки (0: выбирает backend)",
                "Threads (0: backend default)",
            ),
            &thread,
        );
        thread.set_value(saved.threads.unwrap_or(0) as f64);
        let solid = gtk::CheckButton::with_label(t("Непрерывное сжатие", "Solid compression"));
        solid.set_active(saved.solid.unwrap_or(true));
        options.append(&solid);
        let verify = gtk::CheckButton::with_label(t(
            "Проверить архив после создания",
            "Test archived files",
        ));
        options.append(&verify);
        let reason = note("");
        compression.append(&reason);
        let inputs = Rc::new(RefCell::new(inputs));
        let ls = gtk::ListBox::new();
        ls.set_selection_mode(gtk::SelectionMode::Single);
        let add = action(t("Добавить файлы…", "Add files…"));
        let dirs = action(t("Добавить папки…", "Add folders…"));
        let rem = action(t("Убрать", "Remove"));
        let controls = boxrow();
        for b in [&add, &dirs, &rem] {
            controls.append(b);
        }
        files.append(&controls);
        files.append(&ls);
        let redraw = {
            let xs = inputs.clone();
            let list = ls.clone();
            Rc::new(move || {
                while let Some(w) = list.first_child() {
                    list.remove(&w);
                }
                for p in xs.borrow().iter().take(4096) {
                    list.append(&note(&p.to_string_lossy()));
                }
            })
        };
        redraw();
        for (button, is_dir) in [(add, false), (dirs, true)] {
            let w = win.clone();
            let xs = inputs.clone();
            let refresh = redraw.clone();
            button.connect_clicked(move |_| {
                let xx = xs.clone();
                let rr = refresh.clone();
                picks(&w, is_dir, move |new| {
                    let mut all = xx.borrow_mut();
                    for p in new {
                        if all.len() >= 4096 {
                            break;
                        }
                        if !all.contains(&p) {
                            all.push(p);
                        }
                    }
                    drop(all);
                    rr();
                });
            });
        }
        let xx = inputs.clone();
        let refresh = redraw.clone();
        rem.connect_clicked(move |_| {
            if let Some(row) = ls.selected_row() {
                let i = row.index() as usize;
                if i < xx.borrow().len() {
                    xx.borrow_mut().remove(i);
                    refresh();
                }
            }
        });
        let encrypt = gtk::CheckButton::with_label(t("Защитить паролем", "Encrypt with password"));
        protection.append(&encrypt);
        encrypt.set_active(saved.encrypt);
        let pass = passentry();
        let confirm = passentry();
        field(&protection, t("Пароль", "Password"), &pass);
        field(
            &protection,
            t("Повторите пароль", "Confirm password"),
            &confirm,
        );
        let indicator = note(t(
            "Оценка: пароль не введён.",
            "Estimate: no password entered.",
        ));
        let strength = indicator.clone();
        pass.connect_changed(move |p| {
            let value = p.text();
            let n = value.chars().count();
            let repeated = value
                .chars()
                .next()
                .is_some_and(|c| value.chars().all(|other| other == c));
            strength.set_text(match n {
                0 => t("Оценка: пароль не введён.", "Estimate: no password entered."),
                _ if repeated || n < 12 => t("Простая проверка: короткий или повторяющийся пароль.", "Basic check: short or repetitive password."),
                12..=15 => t("Простая проверка: умеренная длина. Используйте уникальную фразу.", "Basic check: moderate length. Use a unique passphrase."),
                _ => t("Простая проверка: достаточная длина. Повторное использование и утечки не проверяются.", "Basic check: sufficient length. Reuse and breaches are not checked."),
            });
        });
        protection.append(&indicator);
        let generate = action(t("Создать случайный пароль", "Generate random password"));
        protection.append(&generate);
        let first = pass.clone();
        let second = confirm.clone();
        let top = win.clone();
        generate.connect_clicked(move |_| match generated_secret() {
            Ok(value) => {
                first.set_text(&value);
                second.set_text(&value);
            }
            Err(e) => notify_error(&top, &e.to_string()),
        });
        let names = gtk::CheckButton::with_label(t("Шифровать имена", "Encrypt filenames"));
        names.set_active(saved.encrypt_names);
        protection.append(&names);
        protection.append(&note(t("Секрет не записывается в профиль или журнал. Шифрование предоставляется выбранным backend.", "Credentials are never written to profiles or logs. Encryption is supplied by the selected backend.")));
        let volume = gtk::SpinButton::with_range(0., 65536., 1.);
        let unit = gtk::DropDown::from_strings(&["KiB", "MiB", "GiB"]);
        unit.set_selected(1);
        field(
            &compression,
            t("Размер тома (0: один файл)", "Volume size (0: single file)"),
            &volume,
        );
        compression.append(&unit);
        if let Some(n) = saved.volume_bytes {
            if n % 1048576 == 0 {
                volume.set_value((n / 1048576) as f64)
            } else {
                unit.set_selected(0);
                volume.set_value((n / 1024) as f64);
            }
        }
        let comment = super::comments::form(&comment_page, &win);
        let bind = {
            let f = format.clone();
            let d = method.clone();
            let lv = level.clone();
            let prof = profile.clone();
            let why = reason.clone();
            let dict = dictionary.clone();
            Rc::new(move || {
                let Some(id) = key(&choice(&f)) else { return };
                let m = choice(&d);
                dict.set_sensitive(backend::supports_dictionary(id, Some(&m)));
                let intent = profiles::PRESETS
                    .get(prof.selected() as usize)
                    .map_or("balanced", |p| p.0);
                if let Some((lo, hi)) =
                    backend::level_range(id, (!m.is_empty()).then_some(m.as_str()))
                {
                    lv.set_sensitive(true);
                    lv.set_range(f64::from(lo), f64::from(hi));
                    lv.set_value(f64::from(profiles::bounds_level(intent, lo, hi)));
                } else {
                    lv.set_sensitive(false);
                }
                why.set_text(if intent == "smart" {
                    t("Для уже сжатых входных файлов будет выбран Store, если формат его поддерживает. Иначе используется сбалансированный уровень.", "Already-compressed input files use Store when this format supports it. Otherwise a balanced level is used.")
                } else {
                    t("Диапазон определяется форматом и методом. Размер результата зависит от данных.", "The level range is constrained by the format and method. Output size depends on the data.")
                });
            })
        };
        let refresh = {
            let f = format.clone();
            let m = method.clone();
            let v = volume.clone();
            let u = unit.clone();
            let e = encrypt.clone();
            let nm = names.clone();
            let so = solid.clone();
            let th = thread.clone();
            let cm = comment_page.clone();
            let verify = verify.clone();
            let rr = recovery.clone();
            let b = bind.clone();
            Rc::new(move || {
                let id = choice(&f);
                let Some(fmt) = key(&id) else { return };
                let cap = backend::capabilities(fmt);
                let opts = backend::methods(fmt);
                m.set_model(Some(&gtk::StringList::new(&opts)));
                m.set_selected(0);
                m.set_sensitive(!opts.is_empty());
                v.set_sensitive(cap.volumes && !share_after);
                u.set_sensitive(cap.volumes && !share_after);
                e.set_sensitive(cap.encrypt);
                nm.set_sensitive(cap.encrypt_names && e.is_active());
                so.set_sensitive((id == "7z" && cap.encrypt_names) || id == "rar");
                th.set_sensitive(so.is_sensitive());
                th.set_range(0., if id == "rar" { 64. } else { 128. });
                rr.set_sensitive(id == "rar");
                cm.set_sensitive(backend::supports_comment(fmt));
                verify.set_sensitive(!cap.volumes || v.value_as_int() == 0);
                b();
            })
        };
        refresh();
        let verify_choice = verify.clone();
        volume.connect_value_changed(move |spin| {
            verify_choice.set_sensitive(!spin.is_sensitive() || spin.value_as_int() == 0)
        });
        if let Some(m) = &saved.method {
            let vals = backend::methods(key(&choice(&format)).unwrap());
            pos(&method, &vals, m);
        }
        if let Some(n) = saved.level {
            level.set_value(f64::from(n));
        }
        let b = bind.clone();
        profile.connect_selected_notify(move |_| b());
        let b = bind.clone();
        method.connect_selected_notify(move |_| b());
        let old = Rc::new(RefCell::new(choice(&format)));
        let n = name.clone();
        let b = refresh.clone();
        format.connect_selected_notify(move |f| {
            let now = choice(f);
            let ext = old.replace(now.clone());
            let text = n.text();
            if let Some(stem) = text.strip_suffix(&format!(".{ext}")) {
                n.set_text(&format!("{stem}.{now}"));
            }
            b();
        });
        let f = format.clone();
        let na = names.clone();
        let p = pass.clone();
        let c = confirm.clone();
        let redraw_pass = Rc::new(move |e: &gtk::CheckButton| {
            let active = e.is_sensitive() && e.is_active();
            generate.set_sensitive(active);
            p.set_sensitive(active);
            c.set_sensitive(active);
            if !active {
                p.set_text("");
                c.set_text("");
            }
            na.set_sensitive(
                active && key(&choice(&f)).is_some_and(|f| backend::capabilities(f).encrypt_names),
            );
        });
        redraw_pass(&encrypt);
        let ep = redraw_pass.clone();
        encrypt.connect_toggled(move |e| ep(e));
        encrypt.connect_sensitive_notify(move |e| redraw_pass(e));
        let gather = {
            let f = format.clone();
            let m = method.clone();
            let p = profile.clone();
            let l = level.clone();
            let v = volume.clone();
            let unit = unit.clone();
            let n = names.clone();
            let en = encrypt.clone();
            let th = thread.clone();
            let so = solid.clone();
            let dict = dictionary.clone();
            Rc::new(move || {
                let fmt = choice(&f);
                let meth = choice(&m);
                let vbytes = (v.value_as_int() as u64).saturating_mul(
                    [1024, 1048576, 1073741824]
                        .get(unit.selected() as usize)
                        .copied()
                        .unwrap_or(1048576),
                );
                let enc = en.is_active() && en.is_sensitive();
                Preset {
                    format: fmt,
                    intent: profiles::PRESETS
                        .get(p.selected() as usize)
                        .map_or("balanced", |v| v.0)
                        .into(),
                    method: (!meth.is_empty() && m.is_sensitive()).then_some(meth),
                    level: l.is_sensitive().then(|| l.value_as_int() as u8),
                    dictionary_bytes: if dict.is_sensitive() {
                        dict.selected().checked_sub(1).and_then(|i| {
                            [1_u64, 4, 8, 16, 32].get(i as usize).map(|m| m * 1048576)
                        })
                    } else {
                        None
                    },
                    threads: (th.is_sensitive() && th.value_as_int() > 0)
                        .then(|| th.value_as_int() as u16),
                    volume_bytes: (v.is_sensitive() && vbytes > 0).then_some(vbytes),
                    solid: so.is_sensitive().then(|| so.is_active()),
                    encrypt: enc,
                    encrypt_names: enc && n.is_sensitive() && n.is_active(),
                }
            })
        };
        let goal = gtk::DropDown::from_strings(&[
            t("Совместимость", "Compatibility"),
            t("Скорость", "Speed"),
            t("Размер", "Smaller output"),
        ]);
        field(
            &compression,
            t("Приоритет автоподбора", "Automatic selection goal"),
            &goal,
        );
        let auto = action(t("Подобрать формат по файлам", "Suggest format from files"));
        compression.append(&auto);
        let explanation = note(t(
            "Автоподбор не обязателен. Выбранные параметры можно изменить.",
            "Suggestions are optional. You can change all proposed settings.",
        ));
        compression.append(&explanation);
        let f = format.clone();
        let d = method.clone();
        let pr = profile.clone();
        let th = thread.clone();
        let xs = inputs.clone();
        let locked = encrypt.clone();
        let vs = volume.clone();
        let names_locked = names.clone();
        auto.connect_clicked(move |button| {
            let goal = goal.selected();
            let entries = xs.borrow().clone();
            let need_encryption = locked.is_active() && locked.is_sensitive();
            let need_header = names_locked.is_active() && names_locked.is_sensitive();
            let need_volume = vs.is_sensitive() && vs.value_as_int() > 0;
            let allowed = formats
                .iter()
                .copied()
                .filter(|v| {
                    key(v).is_some_and(|k| {
                        let c = backend::capabilities(k);
                        (!need_encryption || c.encrypt)
                            && (!need_header || c.encrypt_names)
                            && (!need_volume || c.volumes)
                    })
                })
                .collect::<Vec<_>>();
            let formats = formats.clone();
            let button = button.clone();
            button.set_sensitive(false);
            let f = f.clone();
            let d = d.clone();
            let pr = pr.clone();
            let th = th.clone();
            let result = explanation.clone();
            glib::spawn_future_local(async move {
                let sample = gio::spawn_blocking(move || profiles::sample(&entries)).await;
                button.set_sensitive(true);
                let Ok(sample) = sample else {
                    result.set_text(t("Не удалось прочитать метаданные.", "Could not read the file metadata."));
                    return;
                };
                let Some((format, method, intent)) = profiles::recommend(&sample, goal, &allowed)
                else {
                    result.set_text(t("Нет доступного сочетания. Добавьте обычные файлы или проверьте параметры защиты.", "No suitable choice. Add regular files or review protection options."));
                    return;
                };
                pos(&f, &formats, &format);
                if let Some(fmt) = key(&format) {
                    pos(&d, &backend::methods(fmt), method);
                }
                pr.set_selected(
                    profiles::PRESETS
                        .iter()
                        .position(|x| x.0 == intent)
                        .unwrap_or(4) as u32,
                );
                if th.is_sensitive() {
                    th.set_value(sample.cores.clamp(1, 128) as f64);
                }
                let priority = match goal {
                    0 => t("совместимость", "compatibility"),
                    1 => t("скорость", "speed"),
                    _ => t("размер", "smaller output"),
                };
                let memory = sample
                    .available_mib
                    .map_or_else(|| t("нет данных", "unavailable").into(), |v| format!("{v} MiB"));
                result.set_text(&format!(
                    "{} · {method} · {}: {priority}. {}: {} ({}: {}), {} B. CPU: {}; RAM: {}. {}",
                    format.to_uppercase(),
                    t("приоритет", "priority"),
                    t("Проверено файлов", "Files sampled"),
                    sample.files,
                    t("уже сжатых по расширению", "compressed extensions"),
                    sample.compressed,
                    sample.bytes,
                    sample.cores,
                    memory,
                    if sample.truncated {
                        t("Выборка ограничена.", "Sample is bounded.")
                    } else {
                        t("Размер результата не гарантирован.", "Output size is not guaranteed.")
                    }
                ));
            });
        });
        let sizes = gtk::DropDown::from_strings(&[
            t("Свой размер", "Custom size"),
            "64 MiB",
            "512 MiB",
            "2 GiB",
            "4 GiB",
        ]);
        field(
            &extra,
            t("Готовый размер тома", "Volume size preset"),
            &sizes,
        );
        let v = volume.clone();
        let units = unit.clone();
        sizes.set_sensitive(volume.is_sensitive());
        let ss = sizes.clone();
        volume.connect_sensitive_notify(move |v| ss.set_sensitive(v.is_sensitive()));
        sizes.connect_selected_notify(move |s| {
            if let Some((value, u)) = match s.selected() {
                1 => Some((64., 1)),
                2 => Some((512., 1)),
                3 => Some((2., 2)),
                4 => Some((4., 2)),
                _ => None,
            } {
                units.set_selected(u);
                v.set_value(value);
            }
        });
        let pres_name = gtk::Entry::new();
        pres_name.set_max_length(96);
        field(
            &profiles_box,
            t("Название пользовательского профиля", "Custom profile name"),
            &pres_name,
        );
        if let Some(k) = edit {
            pres_name.set_text(k);
        }
        let save = action(t("Сохранить профиль…", "Save preset…"));
        profiles_box.append(&save);
        let s = self.clone();
        let w = win.clone();
        let g = gather.clone();
        save.connect_clicked(move |_| {
            let key = pres_name.text().to_string();
            if let Err(e) = profiles::valid_name(&key) {
                notify_error(&w, &e.to_string());
                return;
            }
            let updated = g();
            if let Err(e) = updated.validate() {
                notify_error(&w, &e.to_string());
                return;
            }
            let old = s.prefs.borrow().presets.get(&key).cloned();
            let s = s.clone();
            let w = w.clone();
            glib::spawn_future_local(async move {
                if old.is_some() {
                    let ask = gtk::AlertDialog::builder()
                        .message(t(
                            "Заменить сохранённый профиль?",
                            "Replace this saved preset?",
                        ))
                        .detail(&key)
                        .buttons([t("Отмена", "Cancel"), t("Заменить", "Replace")])
                        .cancel_button(0)
                        .default_button(0)
                        .build();
                    if ask.choose_future(Some(&w)).await != Ok(1) {
                        return;
                    }
                }
                let mut cfg = s.prefs.borrow().clone();
                if cfg.presets.get(&key) != old.as_ref() {
                    notify_error(
                        &w,
                        t(
                            "Профиль изменился. Проверьте его и повторите сохранение.",
                            "This preset changed. Review it before saving again.",
                        ),
                    );
                    return;
                }
                cfg.presets.insert(key, updated);
                if let Err(e) = s.save(cfg) {
                    notify_error(&w, &e.to_string());
                }
            });
        });
        let ok = footer(
            &root,
            &win,
            t(
                "Укажите имя, формат и файлы. Поддерживаемые параметры зависят от движка; существующий архив не перезаписывается.",
                "Choose a name, format and files. Supported parameters depend on the engine; existing archives are never overwritten here.",
            ),
        );
        let s = self.clone();
        let w = win.clone();
        let parent = parent.clone();
        ok.connect_clicked(move |_| {
            let run = || -> io::Result<()> {
                let mut src = inputs.borrow().clone();
                if mode.selected() == 2 {
                    src.retain(|p| p.is_dir());
                }

                if src.is_empty() {
                    return Err(io::Error::other(t("Добавьте входные файлы или папки на вкладке «Файлы».", "Add input files or folders in Files.")));
                }

                let dir = PathBuf::from(outdir.text().as_str());
                if !dir.is_dir() {
                    return Err(io::Error::other(t("Выберите существующую папку назначения.", "Choose an existing destination folder.")));
                }

                let recovery_percent = (recovery.is_sensitive() && recovery.value_as_int() > 0).then(|| recovery.value_as_int() as u8);
                let memory_mib=Some(memory.value_as_int() as u32);
                let selection = selection.get()?;
                let preset = gather();
                preset.validate()?;
                let format = key(&preset.format).ok_or_else(|| io::Error::other("Format"))?;

                let single = mode.selected() == 0;
                if !single && src.len() > 128 {
                    return Err(io::Error::other(t("В пакете не более 128 задач.", "At most 128 batch tasks.")));
                }

                let secret = if preset.encrypt {
                    Some(guarded_secret(&pass, Some(&confirm))?)
                } else {
                    None
                };

                let groups: Vec<_> = if single {
                    vec![src]
                } else {
                    src.into_iter().map(|p| vec![p]).collect()
                };
                let mut planned = Vec::new();
                let mut names = std::collections::BTreeSet::new();

                for (i, files) in groups.into_iter().enumerate() {
                    let n = if single {
                        let n = name.text();
                        if n.is_empty()
                            || n == "."
                            || n == ".."
                            || n.contains(['/', '\\'])
                            || n.chars().any(char::is_control)
                        {
                            return Err(io::Error::other(t("Некорректное имя архива.", "Invalid archive filename.")));
                        }
                        n.to_string()
                    } else {
                        name_template(&pattern.text(), &files[0], i + 1, &preset.format)?
                    };
                    let dst = dir.join(n);
                    if !names.insert(dst.clone()) || dst.exists() {
                        return Err(io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            t("Архив назначения уже существует или имя повторяется.", "Destination already exists or two outputs have the same name."),
                        ));
                    }
                    planned.push((files, dst));
                }

                if planned.len() > s.scheduler.available_slots() {
                    return Err(io::Error::other(t("Не хватает мест в очереди для всего пакета.", "Not enough free queue slots for the batch.")));
                }
                for (files, dst) in planned {
                    let pass = Mutex::new(secret.clone());
                    let retryable = !preset.encrypt;
                    let data = preset.clone();
                    let selection = selection.clone();
                    let label = display_name(&dst);
                    let comment = if comment_page.is_sensitive() {super::comments::value(&comment)?} else {String::new()};
                    let test_after = verify.is_active() && verify.is_sensitive();
                    s.submit(
                        Kind::Create,
                        &label,
                        Arc::new(move |c: &Context| {
                            c.archive_path(&dst);
                            let secret = pass.lock().map_err(|_| io::Error::other("Password unavailable"))?.take();
                            let mut method = data.method.clone();
                            let mut level = data.level;

                            if (matches!(data.intent.as_str(), "media" | "store")
                                || data.intent == "smart" && profiles::compressed_inputs(&files))
                                && let Some(store) =
                                    backend::methods(format).into_iter().find(|m| {
                                        m.eq_ignore_ascii_case("store")
                                            || m.eq_ignore_ascii_case("copy")
                                    })
                            {
                                method = Some(store.to_string());
                                level =
                                    backend::level_range(format, Some(store)).map(|(low, _)| low);
                            }

                            let opts = backend::CreateOptions {
                                selection: selection.clone(),
                                recovery_percent,
                                memory_mib,
                                format,
                                method: method.clone(),
                                level,
                                solid: data.solid,
                                threads: data.threads,
                                dictionary_bytes: data.dictionary_bytes.filter(|_| backend::supports_dictionary(format, method.as_deref())),
                                volume_bytes: data.volume_bytes,
                                encrypt_names: data.encrypt_names,
                                comment: (!comment.is_empty() && data.format == "zip")
                                    .then(|| comment.clone()),
                            };

                            let total = files.iter().try_fold(0u64, |sum, f| {
                                let md = f.symlink_metadata().ok()?;
                                if !md.is_file() {
                                    return None;
                                }
                                sum.checked_add(md.len())
                            });

                            let r = backend::create(
                                &files,
                                &dst,
                                &opts,
                                secret.as_ref().map(|p| p.as_str()),
                                &c.cancel,
                                &mut |bytes| c.progress(bytes, total, 0, None),
                            );

                            let r = r.and_then(|()| {
                                if opts.volume_bytes.is_none()
                                    && let Ok(cat) = backend::inspect(&dst, secret.as_ref().map(|p| p.as_str()), &c.cancel) {
                                    c.compression_sizes(Some(cat.archive_size), cat.total_size);
                                }
                                if test_after || share_after {
                                    let verified_path = if opts.volume_bytes.is_some() {dst.with_extension("7z.001")} else {dst.clone()};
                                    backend::test(&verified_path, secret.as_ref().map(|p| p.as_str()), &c.cancel)?;
                                    if share_after {super::share::ready(verified_path);}
                                }
                                Ok(())
                            });
                            if data.encrypt && r.is_err() {
                                Err(io::Error::other(t("Защищённая операция не завершена. Проверьте пароль, возможности формата и доступ к файлам.", "Encrypted operation did not complete. Check the credential, format capabilities and file access.")))
                            } else {
                                r
                            }
                        }),
                        retryable,
                    )?;
                }
                Ok(())
            };

            match run() {
                Ok(()) => {
                    pass.set_text("");
                    confirm.set_text("");
                    w.close();
                    s.show_jobs(&parent);
                }
                Err(e) => notify_error(&w, &e.to_string()),
            }
        });

        win.present();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safe_names() {
        assert_eq!(
            name_template("{n}-{name}.{ext}", Path::new("x.txt"), 2, "zip").unwrap(),
            "2-x.txt.zip"
        );
        assert!(name_template("../{name}", Path::new("x"), 1, "zip").is_err());
    }
}
