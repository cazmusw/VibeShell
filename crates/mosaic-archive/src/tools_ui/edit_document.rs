//! The chooser receives a fixed document MIME type and a private copy. Nothing is launched
//! by activating a row; editor changes are proposed, never committed by the file monitor.
use super::*;
use std::cell::Cell;
use std::time::Duration;

#[allow(deprecated)] // GTK's MIME-specific chooser restricts dispatch to an explicitly selected app.
async fn choose(page: &Page, session: &w::EditSession) -> Result<bool, glib::Error> {
    let Some(kind) = session.document else {
        return Ok(false);
    };
    let dlg = gtk::AppChooserDialog::for_content_type(
        Some(&page.window),
        gtk::DialogFlags::MODAL,
        kind.mime,
    );
    dlg.set_title(Some(t(
        "Выберите редактор приватной копии",
        "Choose an editor for the private copy",
    )));
    let response = dlg.run_future().await;
    let app = dlg.app_info();
    dlg.close();
    if response != gtk::ResponseType::Ok {
        return Ok(false);
    }
    let Some(app) = app else { return Ok(false) };
    let uri = gio::File::for_path(&session.file).uri();
    app.launch_uris_future(&[uri.as_str()], None::<&gio::AppLaunchContext>)
        .await?;
    Ok(true)
}

fn propose(page: &Page, session: Arc<w::EditSession>, asking: Rc<Cell<bool>>, save: gtk::Button) {
    if asking.replace(true) {
        return;
    }
    let page = page.clone();
    glib::spawn_future_local(async move {
        let copy = session.clone();
        let changed = gio::spawn_blocking(move || copy.changed()).await;
        if !page.window.is_visible() {
            asking.set(false);
            return;
        }
        match changed {
            Ok(Ok(true)) => {}
            Ok(Ok(false)) => {
                page.status
                    .set_label(t("Файл не изменён.", "File unchanged."));
                asking.set(false);
                return;
            }
            Ok(Err(e)) => {
                page.status.set_label(&e.to_string());
                asking.set(false);
                return;
            }
            Err(_) => {
                page.status.set_label(t(
                    "Не удалось прочитать копию.",
                    "Could not read the working copy.",
                ));
                asking.set(false);
                return;
            }
        }
        let dialog = gtk::AlertDialog::builder()
            .message(t(
                "Обновить изменённый файл в архиве?",
                "Update the changed member in the archive?",
            ))
            .detail(format!("{}\n{}", session.member, session.source.display()))
            .buttons([t("Не сейчас", "Not now"), t("Обновить", "Update")])
            .default_button(0)
            .cancel_button(0)
            .modal(true)
            .build();
        if dialog.choose_future(Some(&page.window)).await == Ok(1) {
            let commit = session.clone();
            let done = gio::spawn_blocking(move || commit.save(&AtomicBool::new(false))).await;
            match done {
                Ok(Ok(())) => {
                    save.set_sensitive(false);
                    report(
                        &page.text,
                        t(
                            "Архив обновлён и проверен. Для следующего изменения откройте файл из архива заново.",
                            "Archive updated and verified. Reopen the member for another edit.",
                        ),
                    );
                    return;
                }
                Ok(Err(e)) => report(
                    &page.text,
                    &format!(
                        "{}\n{}: {}",
                        e,
                        t("Копия сохранена", "Working copy retained"),
                        session.file.display()
                    ),
                ),
                Err(_) => page
                    .status
                    .set_label(t("Обновление не завершено.", "Update did not complete.")),
            }
        }
        asking.set(false);
    });
}

fn watch(page: &Page, s: Arc<w::EditSession>, save: &gtk::Button) {
    let asking = Rc::new(Cell::new(false));
    let q = page.clone();
    let a = asking.clone();
    let session = s.clone();
    save.connect_clicked(move |b| propose(&q, session.clone(), a.clone(), b.clone()));
    let Some(folder) = s.file.parent() else {
        return;
    };
    let Ok(monitor) = gio::File::for_path(folder)
        .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
    else {
        return;
    };
    let epoch = Rc::new(Cell::new(0_u64));
    let q = page.clone();
    let b = save.clone();
    let signal = monitor.connect_changed(move |_, f, other, _| {
        if f.path().as_deref() != Some(s.file.as_path())
            && other.is_none_or(|o| o.path().as_deref() != Some(s.file.as_path()))
        {
            return;
        }
        let n = epoch.get().wrapping_add(1);
        epoch.set(n);
        let epoch = epoch.clone();
        let q = q.clone();
        let b = b.clone();
        let s = s.clone();
        let a = asking.clone();
        glib::timeout_add_local_once(Duration::from_millis(650), move || {
            if n == epoch.get() && q.window.is_visible() && b.is_sensitive() {
                propose(&q, s, a, b);
            }
        });
    });
    let signal = RefCell::new(Some(signal));
    page.window.connect_close_request(move |_| {
        if let Some(id) = signal.borrow_mut().take() {
            monitor.disconnect(id);
        }
        monitor.cancel();
        glib::Propagation::Proceed
    });
}

pub(super) fn form(page: &Page, archive: PathBuf, member: PathBuf) {
    page.box_.append(&note(t("Открывается приватная неисполняемая копия, не исходный архив. Изменения можно вернуть только в поддерживаемый незашифрованный ZIP. После запуска редактора копия сохраняется для восстановления.", "An editor opens a private non-executable copy, never the source archive. Changes can be returned only to a supported unencrypted ZIP. Once an editor is launched, the working file is retained for recovery.")));
    let open = button(&page.buttons, t("Выбрать редактор…", "Choose editor…"));
    let save = button(&page.buttons, t("Проверить изменения…", "Check for edits…"));
    save.set_sensitive(false);
    let p = page.clone();
    open.connect_clicked(move |b| {
        let a=archive.clone();let m=member.clone();let pass=secret(&p.password);
        let root=std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p|p.is_absolute()).unwrap_or_else(||glib::home_dir().join(".local/state")).join("mosaic-archive/working-copies");
        let p2=p.clone();let save=save.clone();let b=b.clone();
        p.run(move |c| {
            let e=w::selected(&a,&m,pw(&pass),c)?;
            w::EditSession::start_document(&a,&e,pw(&pass),c,&root)
        },move |s| {
            let session=Arc::new(s);
            glib::spawn_future_local(async move {
                match choose(&p2,&session).await {
                    Ok(true) => {
                        session.external.store(true,Ordering::Relaxed);
                        b.set_sensitive(false);
                        let message=if session.writable { t("Сохраните изменения в редакторе. Архив обновится только после подтверждения.", "Save in the editor. The archive is updated only after confirmation.") } else { t("Архив доступен только для чтения. Отредактированную копию можно сохранить отдельно.", "This archive is read-only. You can save the edited copy separately.") };
                        report(&p2.text, &format!("{}\n{}: {}",message,t("Рабочая копия","Working copy"),session.file.display()));
                        if session.writable {save.set_sensitive(true);watch(&p2,session,&save);}
                    }
                    Ok(false)=>{},
                    Err(e)=>p2.status.set_label(&e.to_string()),
                }
            });
        });
    });
}
