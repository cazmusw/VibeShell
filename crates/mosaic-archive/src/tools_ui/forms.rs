use super::*;
fn path_field(p: &Page, label: &str, save: bool) -> gtk::Entry {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 5);
    let x = gtk::Entry::new();
    x.set_hexpand(true);
    b.append(&x);
    let browse = button(&b, t("Выбрать…", "Choose…"));
    field(&p.box_, label, &b);
    x.update_property(&[gtk::accessible::Property::Label(label)]);
    let win = p.window.clone();
    let field = x.clone();
    browse.connect_clicked(move |_| {
        let dlg = gtk::FileDialog::new();
        let win = win.clone();
        let field = field.clone();
        glib::spawn_future_local(async move {
            let file = if save {
                dlg.save_future(Some(&win)).await
            } else {
                dlg.open_future(Some(&win)).await
            };
            if let Ok(f) = file
                && let Some(path) = f.path()
            {
                field.set_text(&path.to_string_lossy());
            }
        });
    });
    x
}
pub(super) fn search(p: &Page, a: PathBuf) {
    let name = entry(&p.box_, t("Имя содержит", "Name contains"));
    let extra = gtk::Box::new(gtk::Orientation::Vertical, 5);
    let ex = gtk::Expander::new(Some(t(
        "Путь и дополнительные фильтры",
        "Path and advanced filters",
    )));
    ex.set_child(Some(&extra));
    p.box_.append(&ex);
    let path = entry(&extra, t("Путь содержит", "Path contains"));
    let ext = entry(&extra, t("Расширение", "Extension"));
    let ty = gtk::DropDown::from_strings(&[
        t("Любой", "Any"),
        t("Файл", "File"),
        t("Каталог", "Directory"),
        t("Ссылка", "Symlink"),
    ]);
    field(&extra, t("Тип", "Type"), &ty);
    let pat = entry(&extra, t("Выражение для имени", "Name expression"));
    let glob = gtk::CheckButton::with_label(t(
        "Маска (* и ?) вместо регулярного выражения",
        "Wildcard (* and ?) instead of a regular expression",
    ));
    extra.append(&glob);
    let min = entry(&extra, t("Минимальный размер в байтах", "Minimum bytes"));
    let max = entry(&extra, t("Максимальный размер в байтах", "Maximum bytes"));
    let date1 = entry(
        &extra,
        t(
            "Изменён после (ГГГГ-ММ-ДД)",
            "Modified on/after (YYYY-MM-DD)",
        ),
    );
    let date2 = entry(
        &extra,
        t("Изменён до (ГГГГ-ММ-ДД)", "Modified through (YYYY-MM-DD)"),
    );
    let content = entry(
        &p.box_,
        t(
            "Текст UTF-8 внутри файлов (необязательно)",
            "UTF-8 text in files (optional)",
        ),
    );
    p.box_.append(&note(t("Для solid-архивов чтение может занять время. До 1024 файлов по 256 КиБ и 32 МиБ за поиск. Пропущенные файлы отмечаются.","Solid archives may take longer. Up to 1024 files, 256 KiB per file and 32 MiB per search. Skipped files are reported.")));
    let go = button(&p.buttons, t("Найти", "Find"));
    let q = p.clone();
    go.connect_clicked(move |_| {
        fn number<T: std::str::FromStr>(w: &gtk::Entry) -> io::Result<Option<T>> {
            let s = w.text();
            if s.trim().is_empty() {
                Ok(None)
            } else {
                s.trim()
                    .parse()
                    .map(Some)
                    .map_err(|_| io::Error::other(t("Неверное число", "Invalid number")))
            }
        }
        fn date(w: &gtk::Entry, end: bool) -> io::Result<Option<i64>> {
            let s = w.text();
            if s.trim().is_empty() {
                return Ok(None);
            }
            let d = glib::DateTime::from_iso8601(
                &format!(
                    "{}T{}Z",
                    s.trim(),
                    if end { "23:59:59" } else { "00:00:00" }
                ),
                None,
            )
            .map_err(io::Error::other)?;
            Ok(Some(d.to_unix()))
        }
        let s = (|| {
            Ok::<_, io::Error>(w::Search {
                name: name.text().into(),
                path: path.text().into(),
                extension: ext.text().into(),
                kind: ["", "file", "directory", "symlink"][ty.selected() as usize].into(),
                pattern: pat.text().into(),
                glob: glob.is_active(),
                content: content.text().into(),
                min_size: number(&min)?,
                max_size: number(&max)?,
                after: date(&date1, false)?,
                before: date(&date2, true)?,
            })
        })();
        let s = match s {
            Ok(s) => s,
            Err(e) => {
                q.status.set_label(&e.to_string());
                return;
            }
        };
        let pass = secret(&q.password);
        let a = a.clone();
        let buff = q.text.clone();
        q.run(
            move |c| w::search(&a, &s, pw(&pass), c),
            move |r| {
                report(
                    &buff,
                    &format!(
                        "{}: {} · {}: {} · {}: {}{}\n\n{}",
                        t("Совпадения", "Matches"),
                        r.paths.len(),
                        t("По метаданным", "Metadata candidates"),
                        r.eligible,
                        t("Пропущено", "Skipped"),
                        r.skipped,
                        if r.incomplete {
                            t(" · неполный результат", " · partial result")
                        } else {
                            ""
                        },
                        r.paths.join("\n")
                    ),
                );
            },
        );
    });
}
pub(super) fn sum(p: &Page, a: PathBuf, m: Option<PathBuf>) {
    let kind =
        gtk::DropDown::from_strings(&["SHA-256", "SHA-512", "BLAKE3", "CRC32", "MD5", "SHA-1"]);
    field(&p.box_, t("Алгоритм", "Algorithm"), &kind);
    let member = gtk::CheckButton::with_label(t("Только выбранный файл", "Selected member only"));
    member.set_active(m.is_some());
    member.set_sensitive(m.is_some());
    p.box_.append(&member);
    p.box_.append(&note(t("MD5 и SHA-1 только для совместимости. Контрольная сумма сама по себе не подтверждает авторство.","MD5 and SHA-1 are for legacy compatibility only. A checksum alone does not authenticate the author.")));
    let verification = path_field(
        p,
        t(
            "Проверить по файлу сумм (необязательно)",
            "Check against a checksum file (optional)",
        ),
        false,
    );
    let go = button(&p.buttons, t("Вычислить", "Calculate"));
    let export = button(&p.buttons, t("Экспорт…", "Export…"));
    export.set_sensitive(false);
    let result = Rc::new(RefCell::new(None::<String>));
    let file = result.clone();
    let win = p.window.clone();
    let st = p.status.clone();
    export.connect_clicked(move |_| {
        let Some(text) = file.borrow().clone() else {
            return;
        };
        let win = win.clone();
        let st = st.clone();
        glib::spawn_future_local(async move {
            if let Ok(f) = gtk::FileDialog::new().save_future(Some(&win)).await
                && let Some(path) = f.path()
            {
                use std::io::Write;
                let r =
                    std::fs::File::create_new(path).and_then(|mut f| f.write_all(text.as_bytes()));
                if let Err(e) = r {
                    st.set_label(&e.to_string())
                } else {
                    st.set_label(t("Сумма сохранена.", "Checksum saved."));
                }
            }
        });
    });
    let q = p.clone();
    go.connect_clicked(move |_| {
        let kinds = [
            w::DigestKind::Sha256,
            w::DigestKind::Sha512,
            w::DigestKind::Blake3,
            w::DigestKind::Crc32,
            w::DigestKind::Md5,
            w::DigestKind::Sha1,
        ];
        let kind = kinds[kind.selected() as usize];
        let use_m = if member.is_active() { m.clone() } else { None };
        let a = a.clone();
        let pass = secret(&q.password);
        let verify = verification.text().to_string();
        let buf = q.text.clone();
        let result = result.clone();
        let export = export.clone();
        export.set_sensitive(false);
        result.borrow_mut().take();
        q.run(
            move |c| {
                let e = use_m
                    .as_ref()
                    .map(|m| w::selected(&a, m, pw(&pass), c))
                    .transpose()?;
                let label = e
                    .as_ref()
                    .map(|e| e.path.clone())
                    .unwrap_or_else(|| a.file_name().unwrap_or_default().to_string_lossy().into());
                if label.contains(['\n', '\r', '\\']) {
                    return Err(io::Error::other(
                        "Filename cannot be exported unambiguously in checksum format",
                    ));
                }
                let hash = w::checksum(&a, e.as_ref(), kind, pw(&pass), c)?;
                let check = if verify.is_empty() {
                    ""
                } else if w::verify_checksum_file(Path::new(&verify), &label, &hash)? {
                    t("Совпадает", "Match")
                } else {
                    t("НЕ СОВПАДАЕТ", "MISMATCH")
                };
                Ok((
                    format!("{hash}  {label}\n"),
                    format!("{}: {hash}\n{label}\n{check}", kind.label()),
                ))
            },
            move |(line, value)| {
                result.replace(Some(line));
                report(&buf, &value);
                export.set_sensitive(true)
            },
        );
    });
}
pub(super) fn operation(p: &Page, a: PathBuf, action: &str) {
    let dst = match action {
        "compare" => Some(path_field(
            p,
            t("Второй архив", "Archive to compare"),
            false,
        )),
        "repair" | "convert" => Some(path_field(
            p,
            t(
                "Новый выходной файл (без перезаписи)",
                "New destination file (no overwrite)",
            ),
            true,
        )),
        _ => None,
    };
    let formats = gtk::DropDown::from_strings(&[
        "ZIP", "7z", "TAR.ZST", "TAR.GZ", "TAR.XZ", "TAR.BZ2", "TAR.LZ4", "TAR",
    ]);
    let level = gtk::SpinButton::with_range(1., 9., 1.);
    level.set_value(3.);
    let pass_new = gtk::PasswordEntry::new();
    pass_new.set_show_peek_icon(true);
    if action == "convert" {
        batch_convert_button(p, &formats, &level, &pass_new);
        field(&p.box_, t("Формат результата", "Target format"), &formats);
        field(&p.box_, t("Уровень сжатия", "Compression level"), &level);
        field(
            &p.box_,
            t(
                "Новый пароль для ZIP/7z (необязательно)",
                "New ZIP/7z password (optional)",
            ),
            &pass_new,
        );
        p.box_.append(&note(t("Имена и SHA-256 файлов сверяются перед публикацией. Ссылки не переносятся. Метаданные ОС, ACL, комментарии, исходные методы сжатия и параметры шифрования могут быть утрачены. Используется временная копия распакованных данных (до 4 ГиБ).","File names and SHA-256 are verified before publication. Links are rejected. OS metadata, ACLs, comments, original methods and encryption settings may be lost. Up to 4 GiB of temporary extracted data is needed.")));
    }
    if action == "repair" {
        p.box_.append(&note(t("Используется реальный Info-ZIP -F. Если структуру нельзя восстановить или выход не прошёл проверку, копия не публикуется.","Uses Info-ZIP -F. If structural recovery or output verification fails, no copy is published.")))
    }
    if action == "benchmark" {
        p.box_.append(&note(t("Используется временный синтетический набор: код, текст, PNG, видео, бинарные данные, образ и мелкие файлы. Ваши архивы не читаются.","Uses a temporary synthetic corpus: code, text, PNG, video, binary data, a disk image and small files. No personal archives are read.")))
    }
    let go = button(&p.buttons, t("Запустить", "Run"));
    let q = p.clone();
    let action = action.to_owned();
    go.connect_clicked(move |_|{
 let a=a.clone();let dst=dst.as_ref().map(|x|PathBuf::from(x.text().as_str())).unwrap_or_default();
 let options=convert_options(&formats,&level);
 let pass=secret(&q.password);let new_secret=secret(&pass_new);let action=action.clone();let buff=q.text.clone();q.run(move|c|match action.as_str(){
 "benchmark"=>w::benchmark(c),"test"=>w::integrity(&a,pw(&pass),c).map(|r|format!("{}: {} · {} · {} ms\n{}",t("Проверено файлов","Files verified"),r.checked,r.format,r.elapsed_ms,t("Данные полностью прочитаны. Проверены контрольные суммы, если они предусмотрены форматом.","Data fully read; checksums verified where supported by the format."))),
 "compare"=>w::compare(&a,&dst,pw(&pass),c).map(|r|format!("{}: {} · {}: {} · +{} · −{}\n{}",t("Без изменений","Unchanged"),r.equal,t("Изменено","Changed"),r.changed,r.added,r.removed,r.examples.join("\n"))),
 "repair"=>w::repair_archive(&a,&dst,c),"convert"=>w::convert(&a,&dst,&options,pw(&pass),pw(&new_secret),c).map(|n|format!("{}: {}\n{}",t("Файлов проверено","Files verified"),n,dst.display())),_=>Err(io::Error::other("Unsupported tool"))},move|s|report(&buff,&s));});
}

pub(super) fn copy_member(p: &Page, a: PathBuf, m: Option<PathBuf>) {
    let Some(m) = m else {
        p.status
            .set_label(t("Выберите один файл.", "Select one file."));
        return;
    };
    let dst = path_field(p, t("Другой архив ZIP", "Another ZIP archive"), false);
    p.box_.append(&note(t("Один файл будет скопирован в корень другого ZIP. Существующие имена не заменяются; архив пересобирается и проверяется до сохранения.","One file will be copied into the root of another ZIP. Existing names are not overwritten. The rewritten archive is verified before saving.")));
    let go = button(&p.buttons, t("Скопировать в ZIP…", "Copy into ZIP…"));
    let q = p.clone();
    go.connect_clicked(move |_| {
        let target = PathBuf::from(dst.text().as_str());
        if !target.is_absolute() {
            q.status.set_label(t(
                "Выберите архив назначения.",
                "Choose a destination archive.",
            ));
            return;
        }
        let dlg = gtk::AlertDialog::builder()
            .message(t(
                "Добавить файл в выбранный ZIP?",
                "Add this member to the selected ZIP?",
            ))
            .detail(target.display().to_string())
            .buttons([t("Отмена", "Cancel"), t("Добавить", "Add")])
            .cancel_button(0)
            .default_button(0)
            .build();
        let page = q.clone();
        let a = a.clone();
        let m = m.clone();
        let pwstr = secret(&q.password);
        glib::spawn_future_local(async move {
            if dlg.choose_future(Some(&page.window)).await == Ok(1) {
                let buf = page.text.clone();
                page.run(
                    move |c| {
                        let e = w::selected(&a, &m, pw(&pwstr), c)?;
                        w::copy_member(&a, &e, &target, pw(&pwstr), c)?;
                        Ok(target)
                    },
                    move |p| {
                        report(
                            &buf,
                            &format!("{}: {}", t("Скопировано", "Copied"), p.display()),
                        )
                    },
                );
            }
        });
    });
}

fn convert_options(format: &gtk::DropDown, level: &gtk::SpinButton) -> backend::CreateOptions {
    let fmt = [
        backend::Format::Zip,
        backend::Format::SevenZip,
        backend::Format::TarZst,
        backend::Format::TarGz,
        backend::Format::TarXz,
        backend::Format::TarBz2,
        backend::Format::TarLz4,
        backend::Format::Tar,
    ][format.selected() as usize];
    backend::CreateOptions {
        format: fmt,
        level: (fmt != backend::Format::Tar).then_some(level.value_as_int() as u8),
        ..Default::default()
    }
}
fn batch_convert_button(
    p: &Page,
    formats: &gtk::DropDown,
    level: &gtk::SpinButton,
    pass_new: &gtk::PasswordEntry,
) {
    let batch = button(&p.buttons, t("Несколько архивов…", "Multiple archives…"));
    let q = p.clone();
    let format = formats.clone();
    let level = level.clone();
    let np = pass_new.clone();
    batch.connect_clicked(move |_| {
        let options = convert_options(&format, &level);
        let page = q.clone();
        let read = secret(&q.password);
        let new = secret(&np);
        glib::spawn_future_local(async move {
            let pick = gtk::FileDialog::builder()
                .title(t("Исходные архивы", "Source archives"))
                .build();
            let Ok(list) = pick.open_multiple_future(Some(&page.window)).await else {
                return;
            };
            let paths = list
                .iter::<gio::File>()
                .flatten()
                .filter_map(|f| f.path())
                .take(65)
                .collect::<Vec<_>>();
            if paths.is_empty() || paths.len() > 64 {
                page.status
                    .set_label(t("Выберите от 1 до 64 архивов.", "Select 1–64 archives."));
                return;
            }
            let dlg = gtk::FileDialog::builder()
                .title(t(
                    "Папка для проверенных архивов",
                    "Destination for verified archives",
                ))
                .build();
            let Ok(dir) = dlg.select_folder_future(Some(&page.window)).await else {
                return;
            };
            let Some(dir) = dir.path() else { return };
            let detail = format!(
                "{}: {}\n{}",
                t("Количество", "Count"),
                paths.len(),
                dir.display()
            );
            let confirm = gtk::AlertDialog::builder()
                .message(t(
                    "Конвертировать выбранные архивы?",
                    "Convert the selected archives?",
                ))
                .detail(detail)
                .buttons([t("Отмена", "Cancel"), t("Конвертировать", "Convert")])
                .cancel_button(0)
                .default_button(0)
                .build();
            if confirm.choose_future(Some(&page.window)).await != Ok(1) {
                return;
            }
            let buffer = page.text.clone();
            page.run(
                move |c| w::batch_convert(&paths, &dir, &options, pw(&read), pw(&new), c),
                move |outputs| {
                    let lines = outputs
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    report(
                        &buffer,
                        &format!(
                            "{}: {}\n{lines}",
                            t("Проверено архивов", "Verified archives"),
                            outputs.len()
                        ),
                    );
                },
            );
        });
    });
}
