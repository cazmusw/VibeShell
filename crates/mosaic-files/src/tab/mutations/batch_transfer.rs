use super::*;

fn finish_paste(clipboard: &Clipboard, tab: &Weak<Tab>) {
    clipboard.busy.set(false);
    if let Some(tab) = tab.upgrade() {
        tab.mutating.set(false);
        tab.update_status();
    }
    clipboard.sync();
}

impl Tab {
    pub(in crate::tab) fn transfer_batch(self: &Rc<Self>, dropped: Option<Batch>) {
        let Some(directory) = self.directory().path() else {
            return;
        };
        self.transfer_batch_to(directory, dropped);
    }

    pub(in crate::tab) fn connect_folder_drop(
        widget: &impl IsA<gtk::Widget>,
        anchor: file_drag::HintAnchor<'_>,
        target: impl Fn() -> Option<(Rc<Tab>, gio::File)> + 'static,
    ) -> Rc<dyn Fn()> {
        let target = Rc::new(target);
        let local = file_drag::move_target(
            widget,
            anchor,
            {
                let target = target.clone();
                move || {
                    let (tab, folder) = target()?;
                    if !tab.loaded.get()
                        || !tab.page.is_mapped()
                        || tab.loading()
                        || tab.mutating.get()
                        || tab.clipboard.busy.get()
                        || !tab.directory().is_native()
                        || !folder.is_native()
                    {
                        return None;
                    }
                    Some((folder.path()?, tab))
                }
            },
            |tab, checked| match checked {
                Ok((directory, sources)) => tab.transfer_batch_to(
                    directory,
                    Some(Batch {
                        sources,
                        kind: Kind::Move,
                    }),
                ),
                Err(error) => {
                    tab.show_error(tr("Не удалось переместить объекты"), &error);
                    false
                }
            },
        );
        let external = file_drag::external_copy_target(
            widget,
            move |_, _| {
                let (tab, folder) = target()?;
                (tab.accepts_external_copy() && folder.is_native()).then_some((folder.path()?, tab))
            },
            Some(|tab: Rc<Tab>, path| {
                if tab.directory().path().as_deref() != Some(path) {
                    tab.open_directory(gio::File::for_path(path));
                }
            }),
            Self::receive_external_copy,
        );
        Rc::new(move || {
            local();
            external();
        })
    }

    pub(in crate::tab) fn accepts_external_copy(&self) -> bool {
        self.loaded.get()
            && self.page.is_mapped()
            && !self.loading()
            && !self.mutating.get()
            && !self.clipboard.busy.get()
            && self.directory().is_native()
            && self.create.is_sensitive()
    }

    pub(in crate::tab) fn receive_external_copy(
        tab: Rc<Self>,
        path: PathBuf,
        dir: transfer::DropDirectory,
        sources: Vec<PathBuf>,
        receipt: file_drag::CopyReceipt,
    ) {
        if tab.accepts_external_copy() {
            tab.transfer_job(
                path,
                Some(Batch {
                    sources,
                    kind: Kind::Copy,
                }),
                Some((dir, receipt)),
            );
        }
    }

    fn transfer_batch_to(self: &Rc<Self>, directory: PathBuf, dropped: Option<Batch>) -> bool {
        self.transfer_job(directory, dropped, None)
    }

    fn transfer_job(
        self: &Rc<Self>,
        directory: PathBuf,
        dropped: Option<Batch>,
        external: Option<(transfer::DropDirectory, file_drag::CopyReceipt)>,
    ) -> bool {
        let system_clipboard = self.page.clipboard();
        let Some(parent) = self.parent_window() else {
            return false;
        };
        if self.clipboard.busy.replace(true) {
            return false;
        }
        self.mutating.set(true);
        self.notice.set_visible(false);
        self.clipboard.sync();
        self.update_status();
        let tab = Rc::downgrade(self);
        let clipboard = self.clipboard.clone();
        let hold = self
            .parent_window()
            .and_then(|window| window.application())
            .map(|app| app.hold());
        glib::spawn_future_local(async move {
            let _hold = hold;
            let offer = dropped
                .is_none()
                .then(|| file_clipboard::Offer::watch(&system_clipboard, Some(&parent)));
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
            let sources = batch.sources.clone();
            let (guard, receipt) = external.unzip();
            let report =
                transfer::dialog::run_checked(&parent, batch.clone(), directory.clone(), guard)
                    .await;
            if let Some(receipt) = receipt {
                receipt.finish(
                    total > 0
                        && report.errors == 0
                        && !report.cancelled
                        && report.completed.len() == total,
                );
            }
            let inserted = report.completed.len();
            if let Some(offer) = offer
                && let Err(error) = offer.finish(batch, &report.completed)
                && let Some(tab) = tab.upgrade()
            {
                tab.file_error(
                    "clipboard_update_failed",
                    tr("Не удалось обновить буфер обмена"),
                    &error,
                );
            }
            finish_paste(&clipboard, &tab);
            if report.changed {
                for open in clipboard.tabs() {
                    if !open.loading()
                        && open.directory().path().is_some_and(|p| {
                            p.starts_with(&directory)
                                || (kind == Kind::Move
                                    && sources
                                        .iter()
                                        .any(|s| p.starts_with(s) || s.parent() == Some(&p)))
                        })
                    {
                        open.navigate(Navigation::Reload);
                    }
                }
            }
            if let Some(error) = report.first_error {
                let code = match &error {
                    TransferError::Io(e) => -e.raw_os_error().unwrap_or(1),
                    _ => -1,
                };
                mosaic_platform::diagnostics::event("files", "paste_failed", code);
                if let Some(tab) = tab.upgrade() {
                    tab.show_error(
                        &format!(
                            "{}: {inserted}. {}: {}.",
                            tr("Вставлено"),
                            tr("Ошибок"),
                            report.errors
                        ),
                        &error,
                    );
                }
            } else if inserted < total
                && let Some(tab) = tab.upgrade()
            {
                let state = if report.cancelled {
                    tr("Операция отменена")
                } else {
                    tr("Вставлено")
                };
                tab.notice
                    .set_text(&format!("{state}: {inserted} {} {total}.", tr("из")));
                tab.notice.set_visible(true);
            }
        });
        true
    }
}
