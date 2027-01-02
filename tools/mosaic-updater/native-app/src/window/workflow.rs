use super::*;
use crate::{model::Recovery, project_workflow as file};
use mosaic_updater_core::project::{Change, Project};
use std::path::Path;
impl Window {
    /// Move the model (never a GTK object) to one worker. While it is there the
    /// owner cannot close, replace, or edit the project. Completion puts it back
    /// even if validation or persistence failed.
    pub(super) fn project_job<T: Send + 'static>(
        self: &Rc<Self>,
        action: impl FnOnce(&mut Loaded, &Path) -> Result<T, String> + Send + 'static,
        finish: impl FnOnce(&Rc<Self>, T) + 'static,
    ) {
        if self.project_busy.get() {
            return;
        }
        let state = match model::state_home() {
            Ok(p) => p,
            Err(e) => {
                self.say(&e);
                return;
            }
        };
        let Some(mut loaded) = self.data.borrow_mut().loaded.take() else {
            return;
        };
        self.project_busy.set(true);
        self.shell.set_sensitive(false);
        self.say(t("Проверяю проект…", "Checking project…"));
        let owner = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                let r = action(&mut loaded, &state);
                (loaded, r)
            })
            .await;
            if let Some(w) = owner.upgrade() {
                w.project_busy.set(false);
                w.shell.set_sensitive(true);
                match result {
                    Ok((l, r)) => {
                        w.data.borrow_mut().loaded = Some(l);
                        match r {
                            Ok(receipt) => {
                                w.render();
                                finish(&w, receipt)
                            }
                            Err(e) => w.say(&e),
                        }
                    }
                    Err(_) => {
                        w.render();
                        w.say(t("Фоновая операция прервана. Заново откройте проект и проверьте его состояние.","The project worker stopped. Reopen the project and check its state."));
                    }
                }
            }
        });
    }
    pub(super) fn edit(
        self: &Rc<Self>,
        f: impl FnOnce(&mut Project) -> Result<(), String> + Send + 'static,
    ) {
        self.inventory_ticket.set(self.inventory_ticket.get() + 1);
        self.data.borrow_mut().inventory = None;
        self.project_job(
            move |l, state| {
                if !matches!(l.recovery, Recovery::None) {
                    return Err(t(
                        "Сначала решите, что сделать с предыдущим черновиком.",
                        "Resolve the previous draft first.",
                    )
                    .into());
                }
                f(&mut l.project)?;
                l.checked = None;
                let r = if l.project.changes().is_empty() {
                    file::clear_draft(&l.root, state)
                } else {
                    file::persist_draft(&l.root, state, &l.project)
                };
                Ok(r)
            },
            |w, result| {
                for view in gtk::Window::list_toplevels()
                    .into_iter()
                    .filter_map(|v| v.downcast::<gtk::Window>().ok())
                {
                    if view.widget_name() == "mosaic-apps-project-editor"
                        && view.transient_for().is_some_and(|p| p == w.window)
                    {
                        view.close()
                    }
                }
                match result {
                    Ok(()) => w.say(t(
                        "Очередь обновлена. Файл проекта не изменён.",
                        "Queue updated. The project file has not changed.",
                    )),
                    Err(e) => w.say(&format!(
                        "{}: {e}",
                        t(
                            "Очередь изменена в памяти, но сохранить черновик не удалось",
                            "Queue changed in memory, but the draft could not be persisted"
                        )
                    )),
                }
            },
        );
    }
    pub(super) fn recovery_banner(self: &Rc<Self>, r: &Recovery) {
        match r {
            Recovery::None => return,
            Recovery::Pending(_) => {
                self.body.append(&text(t(
                    "Найден черновик для этой версии проекта. Файл проекта не изменён.",
                    "A draft matches this version of the project. The project file is unchanged.",
                )));
                self.button(
                    &self.body,
                    t("Восстановить очередь", "Recover queue"),
                    |w| {
                        if let Some(l) = w.data.borrow_mut().loaded.as_mut() {
                            if let Recovery::Pending(p) =
                                std::mem::replace(&mut l.recovery, Recovery::None)
                            {
                                l.project = p;
                            }
                        }
                        w.navigate("changes");
                    },
                );
            }
            Recovery::Blocked(e) => self.body.append(&text(&format!(
                "{}: {e}",
                t(
                    "Предыдущий черновик не применён",
                    "Previous draft not applied"
                )
            ))),
        }
        self.button(
            &self.body,
            t("Удалить предыдущий черновик…", "Delete previous draft…"),
            |w| {
                w.ask(
                    t(
                        "Удалить только личный черновик этого проекта?",
                        "Delete the private draft for this project?",
                    ),
                    |w| {
                        w.project_job(
                            |l, state| {
                                file::clear_draft(&l.root, state)?;
                                l.recovery = Recovery::None;
                                Ok(())
                            },
                            |w, ()| w.say(t("Черновик удалён.", "Draft deleted.")),
                        )
                    },
                )
            },
        );
    }
    fn review_sheet(
        self: &Rc<Self>,
        title: &str,
        hashes: &str,
        changes: &[Change],
        confirm: impl FnOnce(&Rc<Self>) + 'static,
    ) {
        let dlg = gtk::Window::builder()
            .transient_for(&self.window)
            .modal(true)
            .title(title)
            .default_width(620)
            .default_height(440)
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let shell = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .child(&body)
            .build();
        shell.append(&scroll);
        let hash = text(hashes);
        hash.set_selectable(true);
        body.append(&hash);
        body.append(&text(t("Будет изменён только settings/package-sources.json. Сборка и активация не запускаются.","Only settings/package-sources.json will change. No build or activation will run.")));
        for c in changes {
            let path = model::safe(&c.path.join(" / "));
            let exp = gtk::Expander::new(Some(&path));
            let fmt = |v: &Option<Value>| {
                v.as_ref()
                    .map(|v| format!("{v:#}"))
                    .unwrap_or_else(|| "∅".into())
            };
            let label = text(&format!("{}\n→\n{}", fmt(&c.before), fmt(&c.after)));
            label.set_selectable(true);
            exp.set_child(Some(&label));
            body.append(&exp);
        }
        let cancel = gtk::Button::with_label(t("Отмена", "Cancel"));
        let weak = dlg.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(d) = weak.upgrade() {
                d.close()
            }
        });
        actions.append(&cancel);
        let go = gtk::Button::with_label(t("Подтвердить изменение файла", "Confirm file change"));
        go.set_widget_name("mosaic-apps-confirm-file");
        cancel.set_widget_name("mosaic-apps-cancel-file");
        let cb = RefCell::new(Some(confirm));
        let live = self.live();
        let weak = dlg.downgrade();
        go.connect_clicked(move |_| {
            if let Some(d) = weak.upgrade() {
                d.close()
            }
            if let (Some(w), Some(f)) = (live(), cb.take()) {
                f(&w)
            }
        });
        actions.append(&go);
        shell.append(&actions);
        dlg.set_child(Some(&shell));
        dlg.set_default_widget(Some(&cancel));
        dlg.present();
        cancel.grab_focus();
    }
    pub(super) fn save_review(self: &Rc<Self>) {
        self.project_job(|l,_|{
            if !matches!(l.recovery,Recovery::None){return Err(t("Сначала проверьте черновик.","Review the draft first.").into())}
            file::preview_save(&l.root,&l.project)
        },|w,r|{
            let hashes=format!("SHA-256: {} → {}",r.before_sha,r.after_sha);
            let r=Rc::new(r);let confirm=r.clone();
            w.review_sheet(t("Сохранение файла проекта","Save project file"),&hashes,&r.changes,move|w|{
                let Ok(review)=Rc::try_unwrap(confirm)else{return};
                w.project_job(move|l,state|{
                    file::confirm_save(&l.root,state,&l.project,&review)?;
                    let cleanup=file::clear_draft_if_matches(&l.root,state,&l.project);
                    let root=l.root.clone();
                    *l=model::load(&root).map_err(|e|format!("{}: {e}",t("Запись завершена, но перечитать проект не удалось","Saved, but rereading the project failed")))?;
                    cleanup.map(|_|()).map_err(|e|format!("{}: {e}",t("Файл сохранён, но очистка личного черновика не удалась","Saved, but private draft cleanup failed")))
                },|w,()|w.say(t("Файл проекта сохранён. Система не изменена.","Project file saved. The running system was not changed.")));
            });
        });
    }
    pub(super) fn history_page(self: &Rc<Self>, l: &Loaded) {
        if let Some(result) = &l.history {
            match result {
                Ok(rows) => {
                    let vals = rows
                        .iter()
                        .flat_map(|r| {
                            ["time", "stage", "plan_id"]
                                .map(|k| r[k].as_str().unwrap_or("").to_string())
                        })
                        .collect::<Vec<_>>();
                    let events: mosaic_updater_shell::HistoryEvents = glib::Object::builder()
                        .property("records", glib::StrV::from(vals))
                        .build();
                    self.body.append(&events);
                }
                Err(e) => self.body.append(&text(e)),
            }
        }
        self.button(
            &self.body,
            t("Прочитать журнал операций", "Read operation history"),
            |w| {
                w.project_job(
                    |l, state| {
                        l.history = Some(crate::events::read(&l.root, state));
                        Ok(())
                    },
                    |w, ()| {
                        w.say(t(
                            "Чтение журнала завершено.",
                            "Finished reading the operation history.",
                        ))
                    },
                )
            },
        );
        self.body.append(&text(t(
            "Можно проверить и восстановить последнюю локальную редакцию файла проекта.",
            "Review and restore the last saved project-file revision.",
        )));
        self.button(
            &self.body,
            t("Посмотреть восстановление…", "Review recovery…"),
            |w| w.restore_review(),
        );
    }
    pub(super) fn restore_review(self: &Rc<Self>) {
        if self.dirty() {
            self.say(t(
                "Сначала сохраните или отмените очередь.",
                "Save or discard the current queue first.",
            ));
            return;
        }
        self.project_job(
            |l, state| file::preview_restore(&l.root, state),
            |w, r| {
                let Some(r) = r else {
                    w.say(t(
                        "Подходящей резервной копии нет.",
                        "No matching recovery receipt.",
                    ));
                    return;
                };
                let hashes = format!("{} · SHA-256: {} → {}", r.when, r.after_sha, r.before_sha);
                let r = Rc::new(r);
                let confirm = r.clone();
                w.review_sheet(
                    t("Восстановление файла проекта", "Restore project file"),
                    &hashes,
                    &r.changes,
                    move |w| {
                        let Ok(review) = Rc::try_unwrap(confirm) else {
                            return;
                        };
                        w.project_job(
                            move |l, state| {
                                file::confirm_restore(&l.root, state, &review)?;
                                let root = l.root.clone();
                                *l = model::load(&root).map_err(|e| {
                                    format!(
                                        "{}: {e}",
                                        t(
                                            "Файл восстановлен, но перечитать проект не удалось",
                                            "Restored, but rereading the project failed"
                                        )
                                    )
                                })?;
                                Ok(())
                            },
                            |w, ()| {
                                w.say(t(
                                    "Файл проекта восстановлен. Система не изменена.",
                                    "Project file restored. The running system was not changed.",
                                ))
                            },
                        );
                    },
                );
            },
        );
    }
    pub(super) fn start_inventory(self: &Rc<Self>) {
        if self.project_busy.get() {
            return;
        }
        let (root, saved, draft) = {
            let d = self.data.borrow();
            let Some(l) = &d.loaded else { return };
            (
                l.root.clone(),
                l.project.baseline().to_vec(),
                l.project.document().clone(),
            )
        };
        if self.inventory_busy.replace(true) {
            self.say(t(
                "Проверка уже выполняется.",
                "A generation check is already running.",
            ));
            return;
        }
        let io = self.io;
        let ticket = self.inventory_ticket.get() + 1;
        self.inventory_ticket.set(ticket);
        let epoch = self.generation.get();
        let owner = Rc::downgrade(self);
        self.say(t(
            "Проверяю активное поколение…",
            "Checking active generation…",
        ));
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(move || {
                let base = Project::parse(&saved)?;
                (io.inventory)(&root, base.document(), &draft)
            })
            .await
            .unwrap_or_else(|_| Err(t("Ошибка фоновой задачи", "Background task failed").into()));
            if let Some(w) = owner.upgrade() {
                w.inventory_busy.set(false);
            }
            if let Some(w) = owner.upgrade().filter(|w| {
                !w.closing.get()
                    && w.inventory_ticket.get() == ticket
                    && w.generation.get() == epoch
            }) {
                w.data.borrow_mut().inventory = Some(r);
                if w.data.borrow().route == "mine" {
                    w.render();
                    w.say(t(
                        "Проверка поколений завершена; см. результаты и диагностику.",
                        "Generation check finished. See results and diagnostics.",
                    ));
                }
            }
        });
    }
}
