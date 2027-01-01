use super::*;
use crate::security::{self, Conflict, ExtractOptions, Limits, UpdateMode};
use std::sync::{atomic::Ordering, mpsc};
type SourceStamp = Vec<(PathBuf, u64, u64, u64, i64, i64, i64, i64)>;
fn source_stamp(path: &Path) -> Option<SourceStamp> {
    use std::os::unix::fs::MetadataExt;
    backend::source_parts(path)
        .ok()?
        .into_iter()
        .map(|p| {
            let m = p.symlink_metadata().ok()?;
            m.is_file().then_some((
                p,
                m.dev(),
                m.ino(),
                m.len(),
                m.mtime(),
                m.mtime_nsec(),
                m.ctime(),
                m.ctime_nsec(),
            ))
        })
        .collect()
}
fn extraction_total(cat: &backend::Catalog, selected: Option<&[u64]>) -> Option<u64> {
    let ids = selected.map(|ids| {
        ids.iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
    });
    cat.entries
        .iter()
        .filter(|e| e.kind == "file" && ids.as_ref().is_none_or(|ids| ids.contains(&e.id)))
        .try_fold(0_u64, |sum, e| sum.checked_add(e.size?))
}
fn observed_catalog(
    path: &Path,
    password: Option<&str>,
    c: &Context,
) -> Option<(backend::Catalog, SourceStamp)> {
    let before = source_stamp(path)?;
    let catalog = backend::inspect(path, password, &c.cancel).ok()?;
    (source_stamp(path).as_ref() == Some(&before)).then_some((catalog, before))
}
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
    reply: mpsc::SyncSender<Option<(Conflict, bool)>>,
}
async fn conflict_dialog(parent: &gtk::Window, name: &str) -> Option<(Conflict, bool)> {
    let (win, root) = dialog(parent, t("Конфликт имён", "Name conflict"));
    root.append(&note(&format!(
        "{}: {}",
        t(
            "В папке назначения уже есть файл",
            "Destination already contains this file"
        ),
        name
    )));
    let all = gtk::CheckButton::with_label(t(
        "Применить к оставшимся конфликтам этого архива",
        "Apply to remaining conflicts in this archive",
    ));
    root.append(&all);
    let buttons = boxrow();
    root.append(&buttons);
    let (tx, rx) = async_channel::bounded(1);
    for (label, policy) in [
        (t("Отмена", "Cancel"), None),
        (t("Пропустить", "Skip"), Some(Conflict::Skip)),
        (
            t("Переименовать входящий", "Rename incoming"),
            Some(Conflict::RenameIncoming),
        ),
        (t("Заменить", "Replace"), Some(Conflict::Replace)),
    ] {
        let b = action(label);
        buttons.append(&b);
        if policy.is_none() {
            win.set_default_widget(Some(&b));
        }
        let tx = tx.clone();
        let all = all.clone();
        b.connect_clicked(move |_| {
            let _ = tx.try_send(policy.map(|p| (p, all.is_active())));
        });
    }
    let esc = gtk::EventControllerKey::new();
    let dismiss = tx.clone();
    esc.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Escape {
            let _ = dismiss.try_send(None);
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    win.add_controller(esc);
    win.connect_close_request(move |_| {
        let _ = tx.try_send(None);
        glib::Propagation::Proceed
    });
    win.present();
    let result = rx.recv().await.ok().flatten();
    win.close();
    result
}
// Directory branches are enumerated only when expanded, off the GTK thread.
fn directory_branch(path: PathBuf, destination: &gtk::Entry) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let exp = gtk::Expander::new(Some(&display_name(&path)));
    let child = gtk::Box::new(gtk::Orientation::Vertical, 2);
    child.set_margin_start(12);
    exp.set_child(Some(&child));
    let select = action(t("Выбрать эту папку", "Select this folder"));
    child.append(&select);
    let selection = path.clone();
    let dest = destination.clone();
    select.connect_clicked(move |_| {
        if let Some(p) = selection.to_str() {
            dest.set_text(p);
        }
    });
    let loaded = Cell::new(false);
    let dest = destination.clone();
    exp.connect_expanded_notify(move |e| {
        if !e.is_expanded() || loaded.replace(true) {
            return;
        }
        let path = path.clone();
        let child = child.clone();
        let dest = dest.clone();
        glib::spawn_future_local(async move {
            let listing = gio::spawn_blocking(move || {
                std::fs::read_dir(path).map(|items| {
                    let mut paths = items
                        .take(1025)
                        .flatten()
                        .filter(|e| e.file_type().is_ok_and(|f| f.is_dir() && !f.is_symlink()))
                        .map(|e| e.path())
                        .collect::<Vec<_>>();
                    paths.sort();
                    paths
                })
            })
            .await;
            if let Ok(Ok(paths)) = listing {
                let more = paths.len() > 1024;
                for path in paths.into_iter().take(1024) {
                    child.append(&directory_branch(path, &dest));
                }
                if more {
                    child.append(&note(t(
                        "Список ограничен. Укажите путь вручную.",
                        "List is limited. Enter a path manually.",
                    )));
                }
            } else {
                child.append(&note(t("Каталог недоступен", "Directory unavailable")));
            }
        });
    });
    b.append(&exp);
    b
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
        let (win, root) = dialog(
            parent,
            t("Путь и параметры извлечения", "Extraction path and options"),
        );
        let dest = gtk::Entry::new();
        let dir = archives[0].parent().unwrap_or_else(|| Path::new("."));
        let cfg = self.prefs.borrow().clone();
        dest.set_text(
            cfg.extraction_destination
                .as_deref()
                .filter(|p| p.is_dir())
                .unwrap_or(dir)
                .to_str()
                .unwrap_or("."),
        );
        let dest_row = boxrow();
        root.append(&dest_row);
        field(
            &dest_row,
            t("Каталог назначения", "Destination directory"),
            &dest,
        );
        let browse = action(t("Обзор…", "Browse…"));
        dest_row.append(&browse);
        let w = win.clone();
        let d = dest.clone();
        browse.connect_clicked(move |_| browse_dir(&w, &d));
        let panes = gtk::Paned::new(gtk::Orientation::Horizontal);
        panes.set_vexpand(true);
        panes.set_position(340);
        let opts = panel();
        let left = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&opts)
            .build();
        panes.set_start_child(Some(&left));
        let tree = panel();
        tree.append(&note(t("Диски и каталоги", "Drives and directories")));
        tree.append(&directory_branch(PathBuf::from("/"), &dest));
        if dir.is_absolute() && dir != Path::new("/") {
            tree.append(&directory_branch(dir.to_path_buf(), &dest));
        }
        for mount in gio::VolumeMonitor::get().mounts() {
            if let Some(path) = mount
                .root()
                .path()
                .filter(|p| p != Path::new("/") && p != dir)
            {
                tree.append(&directory_branch(path, &dest));
            }
        }
        let right = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .child(&tree)
            .build();
        panes.set_end_child(Some(&right));
        root.append(&panes);
        let misc = group(&opts, t("Разное", "Miscellaneous"));

        let separate = gtk::CheckButton::with_label(t(
            "Создавать отдельную папку для каждого архива",
            "Create a separate folder for each archive",
        ));
        separate.set_active(!matches!(mode, "here" | "flat"));
        misc.append(&separate);
        let selected =
            gtk::CheckButton::with_label(t("Только выбранные записи", "Only selected entries"));
        selected.set_active(!members.is_empty() && archives.len() == 1);
        selected.set_sensitive(!members.is_empty() && archives.len() == 1);
        misc.append(&selected);
        let flat =
            gtk::CheckButton::with_label(t("Без структуры каталогов", "Flatten directories"));
        flat.set_active(mode == "flat");
        misc.append(&flat);
        let times = gtk::CheckButton::with_label(t(
            "Сохранять поддерживаемые временные метки",
            "Preserve supported timestamps",
        ));
        times.set_active(true);
        misc.append(&times);
        let perms = gtk::CheckButton::with_label(t(
            "Сохранять разрешённые пользовательские права",
            "Preserve safe owner permissions",
        ));
        misc.append(&perms);
        let update_group = group(&opts, t("Режим обновления", "Update mode"));
        let update = gtk::DropDown::from_strings(&[
            t("Извлечь с заменой", "Extract and replace files"),
            t("Извлечь и обновить", "Extract and update files"),
            t("Обновить только существующие", "Fresh existing files only"),
        ]);
        field(
            &update_group,
            t("Обновление файлов", "Update files"),
            &update,
        );
        let sep = separate.clone();
        update.connect_selected_notify(move |d| {
            if d.selected() != 0 {
                sep.set_active(false);
            }
            sep.set_sensitive(d.selected() == 0);
        });
        let broken = gtk::CheckButton::with_label(t(
            "Сохранить повреждённые данные отдельно",
            "Keep broken files separately",
        ));
        let plain_zip_candidate = archives.len() == 1
            && archives[0]
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"));
        broken.set_sensitive(plain_zip_candidate);
        broken.set_tooltip_text(Some(t("Только незашифрованный ZIP: непроверенные данные сохраняются отдельно, операция остаётся ошибкой.", "Plain ZIP only: unverified bytes are kept separately; the operation remains failed.")));
        misc.append(&broken);
        let overwrite = group(&opts, t("Режим перезаписи", "Overwrite mode"));
        let conflicts = gtk::DropDown::from_strings(&[
            t("Спросить", "Ask"),
            t("Заменить", "Replace"),
            t("Пропустить", "Skip"),
            t("Переименовать входящий", "Rename incoming"),
            t("Переименовать существующий", "Rename existing"),
            t("Заменить только старые", "Replace only older files"),
        ]);
        field(
            &overwrite,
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
        can_open.set_active(mode == "open" || cfg.open_after_extract);
        misc.append(&can_open);
        let pass = passentry();
        field(
            &opts,
            t("Пароль, если требуется", "Password, if required"),
            &pass,
        );
        let br = broken.clone();
        pass.connect_changed(move |p| br.set_sensitive(plain_zip_candidate && p.text().is_empty()));
        opts.append(&note(&format!(
            "{}: {}",
            t("Архивы", "Archives"),
            archives.len()
        )));
        let go = footer(
            &root,
            &win,
            t(
                "Выберите каталог назначения. При конфликте выберите правило; данные извлекаются через защищённую временную область.",
                "Choose a destination and conflict rule. Files are staged in a protected temporary area.",
            ),
        );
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
                let update = match update.selected() { 1 => UpdateMode::Update, 2 => UpdateMode::Fresh, _ => UpdateMode::Replace };
                let keep_broken = broken.is_sensitive() && broken.is_active();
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

                        let result = conflict_dialog(&w, &ask.msg).await;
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
                            c.archive_path(&src);
                            let key = secret.lock().map_err(|_| io::Error::other("Password unavailable"))?.take();

                            let opt = ExtractOptions {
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
                                update,
                                keep_broken,
                            };

                            let extract = |o: &ExtractOptions| {
                                let observation = observed_catalog(&src, key.as_ref().map(|p| p.as_str()), c);
                                let mut total = observation.as_ref().and_then(|(cat, _)| extraction_total(cat, o.selected.as_deref()));
                                let stamp = observation.as_ref().map(|(_, stamp)| stamp);
                                if let Some((cat, _)) = &observation { c.compression_sizes(Some(cat.archive_size), cat.total_size); }
                                else { c.compression_sizes(None, None); }
                                let mut checked = std::time::Instant::now();
                                let mut remaining=None;
                                let mut resolve=|relative:&Path| -> io::Result<Conflict> {
                                    if let Some(policy)=remaining {return Ok(policy);}
                                    let (reply, rx) = mpsc::sync_channel(1);
                                    tx.send_blocking(Ask {
                                        msg: relative.display().to_string(),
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

                                    let (policy,apply) = choice.ok_or_else(||io::Error::from(io::ErrorKind::Interrupted))?;
                                    if apply {remaining=Some(policy);}
                                    Ok(policy)
                                };
                                let result = security::extract_with_conflicts(
                                    &src,
                                    &path,
                                    o,
                                    key.as_ref().map(|p| p.as_str()),
                                    &c.cancel,
                                    &mut |p| {
                                        if checked.elapsed() >= Duration::from_secs(1) {
                                            if stamp.is_some_and(|expected| source_stamp(&src).as_ref() != Some(expected)) {
                                                total = None;
                                                c.compression_sizes(None,None);
                                            }
                                            checked = std::time::Instant::now();
                                        }
                                        c.progress_detail(p.bytes, total, p.processed, p.current.as_deref(), p.current_bytes, p.current_total)
                                    },
                                    &mut resolve,
                                ).map(drop);
                                if stamp.is_some_and(|expected| source_stamp(&src).as_ref() != Some(expected)) {
                                    c.compression_sizes(None,None);
                                }
                                result
                            };

                            let r = extract(&opt);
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
                t("Восстановить копию архива", "Repair archive copy")
            } else {
                t("Проверить целостность", "Test archive integrity")
            },
        );
        let pass = passentry();
        let target = gtk::Entry::new();
        if repair {
            let src = &archives[0];
            target.set_text(
                &src.with_file_name(format!(
                    "{}.repaired.{}",
                    base_name(src),
                    if src
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("rar"))
                    {
                        "rar"
                    } else {
                        "zip"
                    }
                ))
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
            root.append(&note(t("ZIP: Info-ZIP; одиночный RAR: отдельно подключённый RARLAB CLI. При восстановлении создаётся и проверяется отдельная копия. Полнота не гарантируется.", "ZIP: Info-ZIP; single RAR: separately configured RARLAB CLI. A distinct output is tested before publication. Completeness is not guaranteed.")));
        } else {
            field(
                &root,
                t("Пароль, если требуется", "Password, if required"),
                &pass,
            );
        }
        let ok = footer(
            &root,
            &win,
            t(
                "Проверка читает данные архива; восстановление создаёт отдельную копию.",
                "Integrity testing reads the archive; repair creates a separate copy.",
            ),
        );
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
                            c.archive_path(&src);
                            if repair {
                                crate::workflows::repair_archive(&src, &dst, &c.cancel)
                                    .map(|report| c.report(&report))
                            } else {
                                let sec = secret
                                    .lock()
                                    .map_err(|_| io::Error::other("Password unavailable"))?
                                    .take();
                                if let Some((cat, _)) =
                                    observed_catalog(&src, sec.as_ref().map(|v| v.as_str()), c)
                                {
                                    c.compression_sizes(Some(cat.archive_size), cat.total_size);
                                }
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

#[cfg(test)]
mod progress_tests {
    use super::*;
    #[test]
    fn totals_count_only_selected_files_and_never_guess_unknown() {
        let c = backend::Catalog {
            entries: vec![
                backend::Entry {
                    id: 1,
                    kind: "file".into(),
                    size: Some(12),
                    ..Default::default()
                },
                backend::Entry {
                    id: 2,
                    kind: "directory".into(),
                    size: None,
                    ..Default::default()
                },
                backend::Entry {
                    id: 3,
                    kind: "file".into(),
                    size: None,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(extraction_total(&c, Some(&[1, 2])), Some(12));
        assert_eq!(extraction_total(&c, Some(&[2])), Some(0));
        assert_eq!(extraction_total(&c, None), None);
    }
}
