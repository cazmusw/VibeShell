use super::*;

async fn conflict_choice(tab: &Weak<Tab>, source: &Path, group: bool) -> Option<i32> {
    let window = tab.upgrade()?.parent_window()?;
    let name = source.file_name().map(glib::filename_display_name);
    let detail = name.map_or_else(
        || tr("Можно вставить объект под новым именем.").to_owned(),
        |name| format!("«{name}» {}", tr("можно вставить под новым именем.")),
    );
    let buttons: &[&str] = if group {
        &[tr("Отмена"), tr("Сохранить оба"), tr("Пропустить")]
    } else {
        &[tr("Отмена"), tr("Сохранить оба")]
    };
    gtk::AlertDialog::builder()
        .message(tr("Объект с таким именем уже существует"))
        .detail(detail)
        .buttons(buttons)
        .cancel_button(0)
        .default_button(0)
        .modal(true)
        .build()
        .choose_future(Some(&window))
        .await
        .ok()
}

fn finish_paste(clipboard: &Clipboard, tab: &Weak<Tab>) {
    clipboard.busy.set(false);
    if let Some(tab) = tab.upgrade() {
        tab.mutating.set(false);
        tab.update_status();
    }
    clipboard.sync();
}

async fn transfer_job(
    source: PathBuf,
    directory: PathBuf,
    kind: Kind,
    keep_both: bool,
) -> Result<PathBuf, TransferError> {
    gio::spawn_blocking(move || transfer::transfer(&source, &directory, kind, keep_both))
        .await
        .unwrap_or_else(|_| {
            Err(std::io::Error::other(tr("Фоновая операция завершилась ошибкой")).into())
        })
}

impl Tab {
    pub(in crate::tab) fn transfer_batch(self: &Rc<Self>, dropped: Option<Batch>) {
        let Some(directory) = self.directory().path() else {
            return;
        };
        let system_clipboard = self.page.clipboard();
        let parent = self.parent_window();
        if self.clipboard.busy.replace(true) {
            return;
        }
        self.mutating.set(true);
        self.notice.set_visible(false);
        self.clipboard.sync();
        self.update_status();
        let tab = Rc::downgrade(self);
        let clipboard = self.clipboard.clone();
        let browser = self.browser.clone();
        let hold = self
            .parent_window()
            .and_then(|window| window.application())
            .map(|app| app.hold());
        glib::spawn_future_local(async move {
            let _hold = hold;
            let offer = dropped
                .is_none()
                .then(|| file_clipboard::Offer::watch(&system_clipboard, parent.as_ref()));
            let incoming = match dropped {
                Some(batch) => Ok(batch),
                None => file_clipboard::read(&system_clipboard).await,
            };
            let batch = match incoming {
                Ok(batch) => batch,
                Err(error) => {
                    finish_paste(&clipboard, &tab);
                    if let Some(tab) = tab.upgrade() {
                        tab.file_error("paste_failed", tr("Не удалось вставить объекты"), &error);
                    }
                    return;
                }
            };
            let total = batch.sources.len();
            let kind = batch.kind;
            let mut completed = HashSet::new();
            let mut errors = 0;
            let mut first_error = None;
            for source in &batch.sources {
                let mut result = transfer_job(source.clone(), directory.clone(), kind, false).await;
                if matches!(result, Err(TransferError::Conflict)) {
                    match conflict_choice(&tab, source, total > 1).await {
                        Some(1) => {
                            result =
                                transfer_job(source.clone(), directory.clone(), kind, true).await;
                        }
                        Some(2) => continue,
                        _ => break,
                    }
                }
                match result {
                    Ok(_) => {
                        completed.insert(source.clone());
                    }
                    Err(error) => {
                        errors += 1;
                        first_error.get_or_insert(error);
                    }
                }
            }
            let affected: HashSet<_> = completed.iter().filter_map(|path| path.parent()).collect();
            let inserted = completed.len();
            if let Some(offer) = offer
                && let Err(error) = offer.finish(batch, &completed)
                && let Some(tab) = tab.upgrade()
            {
                tab.file_error(
                    "clipboard_update_failed",
                    tr("Не удалось обновить буфер обмена"),
                    &error,
                );
            }
            finish_paste(&clipboard, &tab);
            if inserted > 0 {
                let browser = browser.upgrade();
                if let Some(browser) = &browser {
                    browser.folder_sizes.invalidate(
                        std::iter::once(directory.clone()).chain(
                            affected
                                .iter()
                                .filter(|_| kind == Kind::Move)
                                .map(|path| path.to_path_buf()),
                        ),
                    );
                }
                for open in clipboard.tabs() {
                    let current = open.directory().path();
                    if !open.loading()
                        && current.as_deref().is_some_and(|current| {
                            current == directory
                                || (kind == Kind::Move && affected.contains(current))
                        })
                    {
                        open.navigate(Navigation::Reload);
                    }
                }
                if let Some(browser) = browser {
                    browser.refresh_folder_sizes();
                }
            }
            if let Some(error) = first_error {
                let code = match &error {
                    TransferError::Conflict => -(gio::IOErrorEnum::Exists.into_glib()),
                    TransferError::Io(error) => -error.raw_os_error().unwrap_or(1),
                    TransferError::Gio(error) => error
                        .kind::<gio::IOErrorEnum>()
                        .map_or(-1, IntoGlib::into_glib),
                };
                mosaic_shell_tools::diagnostics::event("files", "paste_failed", code);
                if let Some(tab) = tab.upgrade() {
                    tab.show_error(
                        &format!(
                            "{}: {inserted}. {}: {errors}.",
                            tr("Вставлено"),
                            tr("Ошибок")
                        ),
                        &error,
                    );
                }
            } else if total > 1
                && inserted < total
                && let Some(tab) = tab.upgrade()
            {
                tab.notice.set_text(&format!(
                    "{}: {inserted} {} {total}.",
                    tr("Вставлено"),
                    tr("из")
                ));
                tab.notice.set_visible(true);
            }
        });
    }
}
