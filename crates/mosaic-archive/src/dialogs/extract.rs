use super::*;
use crate::security::{self, Conflict, ExtractOptions, Limits};
use std::sync::{atomic::Ordering, mpsc};
fn base_name(p: &Path) -> String {
    let name = display_name(p);
    for ext in [
        ".tar.gz", ".tar.xz", ".tar.zst", ".tar.bz2", ".tar.lz4", ".tar", ".zip", ".7z", ".rar",
        ".gz", ".xz", ".zst", ".bz2", ".lz4",
    ] {
        if name.to_ascii_lowercase().ends_with(ext) && name.len() > ext.len() {
            return name[..name.len() - ext.len()].to_owned();
        }
    }
    format!("{name}-files")
}
struct Ask {
    msg: String,
    reply: mpsc::SyncSender<Option<usize>>,
}
impl Dialogs {
    pub fn extract_preset(
        self: &Rc<Self>,
        parent: &gtk::Window,
        archives: Vec<PathBuf>,
        members: Vec<u64>,
        mode: &str,
    ) {
        if archives.is_empty() {
            let s = self.clone();
            let p = parent.clone();
            let mode = mode.to_owned();
            picks(parent, false, move |a| {
                if !a.is_empty() {
                    s.extract_preset(&p, a, members, &mode)
                }
            });
            return;
        }
        let (win, root) = dialog(parent, t("Извлечение файлов", "Extract files"));
        let opts = panel();
        scroll(&root, &opts);
        let dest = gtk::Entry::new();
        let dir = archives[0].parent().unwrap_or_else(|| Path::new("."));
        dest.set_text(dir.to_str().unwrap_or("."));
        field(
            &opts,
            t("Каталог назначения", "Destination directory"),
            &dest,
        );
        let browse = action(t("Обзор…", "Browse…"));
        opts.append(&browse);
        let w = win.clone();
        let d = dest.clone();
        browse.connect_clicked(move |_| browse_dir(&w, &d));
        let separate = gtk::CheckButton::with_label(t(
            "Создавать отдельную папку для каждого архива",
            "Create a separate folder for each archive",
        ));
        separate.set_active(!matches!(mode, "here" | "flat"));
        opts.append(&separate);
        let selected =
            gtk::CheckButton::with_label(t("Только выбранные записи", "Only selected entries"));
        selected.set_active(!members.is_empty() && archives.len() == 1);
        selected.set_sensitive(!members.is_empty() && archives.len() == 1);
        opts.append(&selected);
        let flat =
            gtk::CheckButton::with_label(t("Без структуры каталогов", "Flatten directories"));
        flat.set_active(mode == "flat");
        opts.append(&flat);
        let times = gtk::CheckButton::with_label(t(
            "Сохранять поддерживаемые временные метки",
            "Preserve supported timestamps",
        ));
        times.set_active(true);
        opts.append(&times);
        let perms = gtk::CheckButton::with_label(t(
            "Сохранять разрешённые пользовательские права",
            "Preserve safe owner permissions",
        ));
        opts.append(&perms);
        let conflicts = gtk::DropDown::from_strings(&[
            t("Спросить", "Ask"),
            t("Заменить", "Replace"),
            t("Пропустить", "Skip"),
            t("Переименовать входящий", "Rename incoming"),
            t("Переименовать существующий", "Rename existing"),
            t("Заменить только старые", "Replace only older files"),
        ]);
        field(
            &opts,
            t(
                "Конфликты при извлечении в существующую папку",
                "Conflicts when merging into an existing directory",
            ),
            &conflicts,
        );
        let sensitive = conflicts.clone();
        conflicts.set_sensitive(!separate.is_active());
        separate.connect_toggled(move |b| sensitive.set_sensitive(!b.is_active()));
        let can_open = gtk::CheckButton::with_label(t(
            "Открыть папку после успешного завершения",
            "Open folder after success",
        ));
        can_open.set_active(mode == "open");
        opts.append(&can_open);
        let pass = passentry();
        field(
            &opts,
            t("Пароль, если требуется", "Password, if required"),
            &pass,
        );
        opts.append(&note(&format!(
            "{}: {}",
            t("Архивы", "Archives"),
            archives.len()
        )));
        let go = action(t("Извлечь", "Extract"));
        root.append(&go);
        let w = win.clone();
        let s = self.clone();
        let p = parent.clone();
        go.connect_clicked(move |_| {
            let run = || -> io::Result<()> {
                let path = PathBuf::from(dest.text().as_str());
                if !path.is_dir() {
                    return Err(io::Error::other(t("Укажите существующий каталог.", "Choose an existing directory.")));
                }

                let canonical_dir = std::fs::canonicalize(&path)?;

                let sec = if pass.text().is_empty() {
                    None
                } else {
                    Some(guarded_secret(&pass, None)?)
                };
                let cfg = s.prefs.borrow().clone();
                let selected = selected.is_active().then(|| members.clone());
                let idx = conflicts.selected();
                if archives.len() > s.scheduler.available_slots() {
                    return Err(io::Error::other(t("Недостаточно свободных мест в очереди для пакета.", "Not enough free queue slots for this batch.")));
                }

                let mut directories = std::collections::BTreeSet::new();
                let separate = separate.is_active();

                for src in &archives {
                    let folder = base_name(src);
                    if separate
                        && (!directories.insert(folder.clone()) || path.join(&folder).exists())
                    {
                        return Err(io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            t("Папка для архива уже существует или имя повторяется. Выберите другой каталог или режим объединения.", "An output folder already exists or two have the same name. Choose a different directory or turn off separate folders."),
                        ));
                    }
                }

                // Use a single bounded GTK channel; modal conflict decisions apply to the current job only.
                let (sender, receiver) = async_channel::bounded::<Ask>(8);
                let owner = p.downgrade();

                glib::spawn_future_local(async move {
                    while let Ok(ask) = receiver.recv().await {
                        let Some(w) = owner.upgrade() else {
                            let _ = ask.reply.send(None);
                            continue;
                        };

                        let dlg = gtk::AlertDialog::builder()
                            .modal(true)
                            .message(t("Обнаружен конфликт имён", "Name conflict"))
                            .detail(format!("{}\n{}", ask.msg, t("Повторить извлечение с выбранным правилом для всех конфликтов этого архива?", "Retry extraction using this rule for all conflicts in this archive?")))
                            .buttons([
                                t("Отмена", "Cancel"),
                                t("Пропустить", "Skip"),
                                t("Переименовать входящие", "Rename incoming"),
                                t("Заменить файлы", "Replace files"),
                            ])
                            .cancel_button(0)
                            .default_button(0)
                            .build();

                        let result = dlg
                            .choose_future(Some(&w))
                            .await
                            .ok()
                            .map(|n| n as usize)
                            .filter(|n| *n > 0);
                        let _ = ask.reply.send(result);
                    }
                });

                for src in &archives {
                    let src = src.clone();
                    let path = path.clone();
                    let folder = separate.then(|| base_name(&src));
                    let out = folder
                        .as_ref()
                        .map_or_else(|| path.clone(), |f| path.join(f));
                    let reservation = folder.as_ref().map_or_else(||canonical_dir.clone(),|f|canonical_dir.join(f));
                    let selected = selected.clone();

                    let limits = Limits {
                        max_bytes: cfg.extract_limit_mib * 1024 * 1024,
                        max_entries: cfg.entries,
                        max_file_bytes: cfg.extract_limit_mib * 1024 * 1024,
                        memory_mib: cfg.memory_mib,
                        threads: cfg.threads,
                        timeout_seconds: cfg.timeout_seconds,
                        reserve_bytes: cfg.reserve_mib * 1024 * 1024,
                        nice: cfg.nice,
                        io_idle: cfg.io_idle,
                        ..Default::default()
                    };

                    let secret = Mutex::new(sec.clone());
                    let no_secret = sec.is_none();
                    let tx = sender.clone();
                    let fl = flat.is_active();
                    let pt = times.is_active();
                    let pp = perms.is_active();

                    let label = display_name(&src);
                    let id = s.submit_serial(
                        Kind::Extract,
                        &label,
                        Arc::new(move |c: &Context| {
                            let key = secret.lock().map_err(|_| io::Error::other("Password unavailable"))?.take();

                            let mut opt = ExtractOptions {
                                folder: folder.clone(),
                                selected: selected.clone(),
                                flatten: fl,
                                preserve_times: pt,
                                preserve_permissions: pp,
                                conflict: match idx {
                                    1 => Conflict::Replace,
                                    2 => Conflict::Skip,
                                    3 => Conflict::RenameIncoming,
                                    4 => Conflict::RenameExisting,
                                    5 => Conflict::Newer,
                                    _ => Conflict::Ask,
                                },
                                limits: limits.clone(),
                            };

                            let extract = |o: &ExtractOptions| {
                                security::extract(
                                    &src,
                                    &path,
                                    o,
                                    key.as_ref().map(|p| p.as_str()),
                                    &c.cancel,
                                    &mut |bytes, n| c.progress(bytes, None, n, None),
                                )
                                .map(drop)
                            };

                            let r = match extract(&opt) {
                                Err(e)
                                    if idx == 0
                                        && !separate
                                        && e.kind() == io::ErrorKind::AlreadyExists =>
                                {
                                    let (reply, rx) = mpsc::sync_channel(1);
                                    tx.send_blocking(Ask {
                                        msg: e.to_string().chars().take(500).collect(),
                                        reply,
                                    })
                                    .map_err(|_| io::Error::other("Conflict prompt unavailable"))?;

                                    let choice = loop {
                                        if c.cancel.load(Ordering::Acquire) {
                                            return Err(io::Error::new(
                                                io::ErrorKind::Interrupted,
                                                "Cancelled",
                                            ));
                                        }
                                        match rx.recv_timeout(Duration::from_millis(100)) {
                                            Ok(v) => break v,
                                            Err(mpsc::RecvTimeoutError::Disconnected) => {
                                                break None;
                                            }
                                            Err(mpsc::RecvTimeoutError::Timeout) => {}
                                        }
                                    };

                                    opt.conflict = match choice {
                                        Some(1) => Conflict::Skip,
                                        Some(2) => Conflict::RenameIncoming,
                                        Some(3) => Conflict::Replace,
                                        _ => {
                                            return Err(io::Error::new(
                                                io::ErrorKind::Interrupted,
                                                "Cancelled",
                                            ));
                                        }
                                    };
                                    extract(&opt)
                                }
                                r => r,
                            };
                            if !no_secret && r.is_err() {
                                Err(io::Error::other(t("Не удалось извлечь защищённый архив.", "Encrypted extraction failed.")))
                            } else {
                                r
                            }
                        }),
                        no_secret,
                        Some(reservation),
                    )?;

                    if can_open.is_active() {
                        s.opened.borrow_mut().push((id, out));
                    }
                }

                Ok(())
            };

            match run() {
                Ok(()) => {
                    pass.set_text("");
                    w.close();
                    s.show_jobs(&p);
                }
                Err(e) => notify_error(&w, &e.to_string()),
            }
        });

        win.present();
    }
    pub(super) fn test_or_repair(
        self: &Rc<Self>,
        parent: &gtk::Window,
        archives: Vec<PathBuf>,
        repair: bool,
    ) {
        if archives.is_empty() {
            let s = self.clone();
            let p = parent.clone();
            picks(parent, false, move |a| {
                if !a.is_empty() {
                    s.test_or_repair(&p, a, repair)
                }
            });
            return;
        }
        let (win, root) = dialog(
            parent,
            if repair {
                t("Восстановить копию ZIP", "Repair a ZIP copy")
            } else {
                t("Проверить целостность", "Test archive integrity")
            },
        );
        let pass = passentry();
        let target = gtk::Entry::new();
        if repair {
            let src = &archives[0];
            target.set_text(
                &src.with_file_name(format!("{}.repaired.zip", base_name(src)))
                    .to_string_lossy(),
            );
            field(
                &root,
                t(
                    "Новый файл (оригинал не изменится)",
                    "New file (original is not modified)",
                ),
                &target,
            );
            root.append(&note(t("Структурное восстановление применяется только к ZIP через доступный совместимый инструмент. Результат проверяется. Утраченные данные не реконструируются.", "ZIP structure repair requires an available compatible tool; the result is checked. Lost bytes cannot be reconstructed.")));
        } else {
            field(
                &root,
                t("Пароль, если требуется", "Password, if required"),
                &pass,
            );
        }
        let ok = action(if repair {
            t("Создать восстановленную копию", "Create repaired copy")
        } else {
            t("Проверить", "Test")
        });
        root.append(&ok);
        let s = self.clone();
        let w = win.clone();
        let p = parent.clone();
        ok.connect_clicked(move |_| {
            let r = || -> io::Result<()> {
                let key = if !repair && !pass.text().is_empty() {
                    Some(guarded_secret(&pass, None)?)
                } else {
                    None
                };
                for src in &archives {
                    let src = src.clone();
                    let dst = PathBuf::from(target.text().as_str());
                    if repair && (dst == src || dst.exists()) {
                        return Err(io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            t("Выберите новый файл.", "Choose a new file."),
                        ));
                    }
                    let secret = Mutex::new(key.clone());
                    let label = display_name(&src);
                    s.submit(
                        if repair { Kind::Repair } else { Kind::Test },
                        &label,
                        Arc::new(move |c| {
                            if repair {
                                crate::workflows::repair_zip(&src, &dst, &c.cancel)
                                    .map(|report| c.report(&report))
                            } else {
                                let sec = secret
                                    .lock()
                                    .map_err(|_| io::Error::other("Password unavailable"))?
                                    .take();
                                match crate::workflows::integrity(
                                    &src,
                                    sec.as_ref().map(|v| v.as_str()),
                                    &c.cancel,
                                ) {
                                    Ok(report) => {
                                        c.progress(0, None, report.checked, None);
                                        c.report(&format!(
                                            "{} · {}: {} · {} ms · {}",
                                            report.format,
                                            t("Полностью проверено", "Fully checked"),
                                            report.checked,
                                            report.elapsed_ms,
                                            t("Ошибок: 0", "Errors: 0")
                                        ));
                                        Ok(())
                                    }
                                    Err(_) if sec.is_some() => Err(io::Error::other(t(
                                        "Не удалось проверить защищённый архив.",
                                        "Encrypted integrity test failed.",
                                    ))),
                                    Err(e) => Err(e),
                                }
                            }
                        }),
                        key.is_none(),
                    )?;
                }
                Ok(())
            };
            match r() {
                Ok(()) => {
                    pass.set_text("");
                    w.close();
                    s.show_jobs(&p)
                }
                Err(e) => notify_error(&w, &e.to_string()),
            }
        });
        win.present();
    }
}
