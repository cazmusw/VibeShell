//! Native history widgets. Project state, authorization and confirmation stay with the controller.
use super::{accessible, english, label};
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use std::cell::RefCell;
use std::sync::OnceLock;

fn tr(en: bool, ru: &'static str, english: &'static str) -> &'static str {
    if en {
        english
    } else {
        ru
    }
}
fn card(title: &str, body: &str) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
    card.add_css_class("record");
    card.append(&label(title, Some("section-title")));
    if !body.is_empty() {
        card.append(&label(body, Some("caption")));
    }
    card
}
fn action(owner: &impl IsA<glib::Object>, caption: &str, signal: &'static str) -> gtk::Button {
    let button = gtk::Button::new();
    button.set_child(Some(&label(caption, None)));
    accessible(&button, caption);
    let owner = owner.as_ref().downgrade();
    button.connect_clicked(move |_| {
        if let Some(owner) = owner.upgrade() {
            owner.emit_by_name::<()>(signal, &[]);
        }
    });
    button
}
fn disclosure(title: &str, body: &str) -> gtk::Expander {
    let exp = gtk::Expander::new(Some(title));
    let text = label(body, Some("code"));
    text.set_selectable(true);
    exp.set_child(Some(&text));
    exp
}

mod history {
    use super::*;
    #[derive(Default)]
    pub struct History;
    #[glib::object_subclass]
    impl ObjectSubclass for History {
        const NAME: &'static str = "MosaicUpdaterNativeHistory";
        type Type = super::History;
        type ParentType = gtk::Box;
    }
    impl ObjectImpl for History {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![glib::subclass::Signal::builder("preview-project-restore").build()]
            })
        }
        fn constructed(&self) {
            self.parent_constructed();
            let page = self.obj();
            page.set_orientation(gtk::Orientation::Vertical);
            page.set_spacing(12);
            let en = english();
            let operations = card(
                tr(en, "Операции проекта", "Project operations"),
                tr(
                    en,
                    "Этапы перечислены отдельно. Сборка не означает активацию.",
                    "Stages are recorded separately. A build does not imply activation.",
                ),
            );
            let events = gtk::Box::new(gtk::Orientation::Vertical, 6);
            events.set_widget_name("mosaic-history-events");
            operations.append(&events);
            page.append(&operations);
            let recovery=card(tr(en,"Восстановление файлов проекта","Restore project files"),
                tr(en,"Доступна одна локальная копия package-sources.json перед последним сохранением в этом окне программы. Другие файлы, документы и поколения не меняются.",
                        "The editor retains one private copy of package-sources.json from before its last save. No other files, documents or generations are restored."));
            recovery.append(&action(
                &*page,
                tr(en, "Предпросмотр восстановления", "Preview project restore"),
                "preview-project-restore",
            ));
            page.append(&recovery);
            page.append(&card(tr(en,"Возврат к поколению","Generation rollback"),
                tr(en,"Недоступен без проверенной системной службы. Восстановление файла не переключает поколение.",
                       "Unavailable without a verified system service. Restoring the project file does not switch generations.")));
        }
    }
    impl WidgetImpl for History {}
    impl BoxImpl for History {}
}
glib::wrapper! {
    pub struct History(ObjectSubclass<history::History>)
        @extends gtk::Box,gtk::Widget,
        @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::Orientable;
}
fn event_rows(en: bool, cells: &[&str]) -> Option<Vec<(String, String)>> {
    let chunks = cells.chunks_exact(3);
    if !chunks.remainder().is_empty() {
        return None;
    }
    Some(
        chunks
            .map(|e| {
                (
                    format!("{} · {}", e[0], e[1]),
                    format!("{}{}", tr(en, "План: ", "Plan: "), e[2]),
                )
            })
            .collect(),
    )
}
mod events {
    use super::*;
    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type=super::Events)]
    pub struct Events {
        #[property(get, construct_only)]
        records: RefCell<glib::StrV>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Events {
        const NAME: &'static str = "MosaicUpdaterNativeHistoryEvents";
        type Type = super::Events;
        type ParentType = gtk::Box;
    }
    #[glib::derived_properties]
    impl ObjectImpl for Events {
        fn constructed(&self) {
            self.parent_constructed();
            let page = self.obj();
            page.set_orientation(gtk::Orientation::Vertical);
            page.set_spacing(6);
            let en = english();
            let records = self.records.borrow();
            let cells: Vec<_> = records.iter().map(|s| s.as_str()).collect();
            if let Some(rows) = event_rows(en, &cells) {
                if rows.is_empty() {
                    page.append(&label(
                        tr(
                            en,
                            "Записанных операций пока нет.",
                            "No operations recorded yet.",
                        ),
                        None,
                    ));
                }
                for (title, body) in rows {
                    page.append(&disclosure(&title, &body));
                }
            } else {
                page.append(&label(
                    tr(
                        en,
                        "Не удалось отобразить журнал.",
                        "Cannot display operation history.",
                    ),
                    None,
                ));
            }
        }
    }
    impl WidgetImpl for Events {}
    impl BoxImpl for Events {}
}
glib::wrapper! {
    pub struct Events(ObjectSubclass<events::Events>)
        @extends gtk::Box,gtk::Widget,
        @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::Orientable;
}
fn review_summary(en: bool, when: &str, current: &str, restored: &str) -> String {
    format!(
        "{when}\n{}{current}\n{}{restored}",
        tr(en, "Сейчас: ", "Current: "),
        tr(en, "Будет: ", "Restored: ")
    )
}
mod preview {
    use super::*;
    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type=super::RecoveryPreview)]
    pub struct RecoveryPreview {
        #[property(get, construct_only, default = "")]
        when: RefCell<String>,
        #[property(get, construct_only, default = "")]
        current_sha: RefCell<String>,
        #[property(get, construct_only, default = "")]
        restored_sha: RefCell<String>,
        #[property(get, construct_only, default = "")]
        diff_text: RefCell<String>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for RecoveryPreview {
        const NAME: &'static str = "MosaicUpdaterNativeRecoveryPreview";
        type Type = super::RecoveryPreview;
        type ParentType = gtk::Box;
    }
    #[glib::derived_properties]
    impl ObjectImpl for RecoveryPreview {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![glib::subclass::Signal::builder("confirm-project-restore").build()]
            })
        }
        fn constructed(&self) {
            self.parent_constructed();
            let page = self.obj();
            page.set_orientation(gtk::Orientation::Vertical);
            let en = english();
            let heading = tr(
                en,
                "Предпросмотр: settings/package-sources.json",
                "Preview: settings/package-sources.json",
            );
            let body = review_summary(
                en,
                &self.when.borrow(),
                &self.current_sha.borrow(),
                &self.restored_sha.borrow(),
            );
            let review = card(heading, &body);
            let diff = self.diff_text.borrow();
            let text = label(
                if diff.is_empty() {
                    tr(
                        en,
                        "Меняется только формат JSON.",
                        "Only JSON formatting differs.",
                    )
                } else {
                    &diff
                },
                Some("code"),
            );
            text.set_selectable(true);
            review.append(&text);
            review.append(&action(
                &*page,
                tr(
                    en,
                    "Восстановить только этот файл…",
                    "Restore this file only…",
                ),
                "confirm-project-restore",
            ));
            page.append(&review);
        }
    }
    impl WidgetImpl for RecoveryPreview {}
    impl BoxImpl for RecoveryPreview {}
}
glib::wrapper! {
    pub struct RecoveryPreview(ObjectSubclass<preview::RecoveryPreview>)
        @extends gtk::Box,gtk::Widget,
        @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::Orientable;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_text_construct_defaults_and_explicit_values_reach_real_setters() {
        crate::tests::assert_string_defaults::<preview::RecoveryPreview>(4);
    }
    #[test]
    fn history_keeps_stage_order_and_exact_plan_ids() {
        let records = [
            "2027-01-01T10:00:00+00:00",
            "built",
            "plan-A",
            "2027-01-01T09:00:00+00:00",
            "checked",
            "plan-A",
        ];
        assert_eq!(
            event_rows(true, &records).unwrap(),
            vec![
                (
                    "2027-01-01T10:00:00+00:00 · built".into(),
                    "Plan: plan-A".into()
                ),
                (
                    "2027-01-01T09:00:00+00:00 · checked".into(),
                    "Plan: plan-A".into()
                )
            ]
        );
        assert_eq!(event_rows(false, &records).unwrap()[0].1, "План: plan-A");
        assert!(event_rows(true, &records[..4]).is_none());
        assert_eq!(event_rows(true, &[]), Some(Vec::new()));
    }
    #[test]
    fn preview_shows_current_and_restored_hash_in_that_order() {
        assert_eq!(
            review_summary(true, "time", "new", "old"),
            "time\nCurrent: new\nRestored: old"
        );
        assert_eq!(
            review_summary(false, "time", "new", "old"),
            "time\nСейчас: new\nБудет: old"
        );
    }
}

type Bundle<'a> = (&'a str, Vec<(&'a str, &'a str)>);
fn bundles<'a>(mut cells: &[&'a str]) -> Option<Vec<Bundle<'a>>> {
    let mut bundles = Vec::new();
    while !cells.is_empty() {
        let (header, tail) = cells.split_at_checked(2)?;
        let size = header[1].parse::<usize>().ok()?.checked_mul(2)?;
        let (rows, remaining) = tail.split_at_checked(size)?;
        bundles.push((
            header[0],
            rows.chunks_exact(2).map(|p| (p[0], p[1])).collect(),
        ));
        cells = remaining;
    }
    Some(bundles)
}
fn stages(tx: bool, busy: bool, stage: &str, errors: bool) -> Vec<(&'static str, bool)> {
    if busy {
        vec![("cancel-operation", true)]
    } else if !tx {
        vec![("prepare-snapshot", !errors)]
    } else {
        vec![
            ("evaluate-nix", !matches!(stage, "built" | "checked")),
            ("build-snapshot", stage == "checked"),
            ("release-snapshot", true),
        ]
    }
}
fn controls(en: bool, id: &str) -> &'static str {
    match id {
        "undo-last" => tr(en, "Отменить последнюю правку", "Undo last manifest edit"),
        "discard-all" => tr(en, "Сбросить всё", "Discard all"),
        "save-project" => tr(en, "Сохранить проект", "Save project"),
        "prepare-snapshot" => tr(en, "1. Подготовить снимок", "1. Prepare snapshot"),
        "evaluate-nix" => tr(en, "2. Проверить Nix", "2. Evaluate Nix"),
        "build-snapshot" => tr(
            en,
            "3. Собрать без переключения",
            "3. Build without switching",
        ),
        "release-snapshot" => tr(en, "Освободить снимок", "Release snapshot"),
        "cancel-operation" => tr(en, "Отменить ожидание", "Cancel operation"),
        _ => "",
    }
}
fn flow() -> gtk::FlowBox {
    gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(false)
        .column_spacing(6)
        .row_spacing(4)
        .min_children_per_line(1)
        .max_children_per_line(6)
        .build()
}
fn indexed(page: &Changes, text: &str, signal: &'static str, index: usize) -> gtk::Button {
    let b = gtk::Button::new();
    b.set_child(Some(&label(text, None)));
    accessible(&b, text);
    let owner = page.downgrade();
    b.connect_clicked(move |_| {
        if let Some(page) = owner.upgrade() {
            if let Ok(index) = u32::try_from(index) {
                page.emit_by_name::<()>(signal, &[&index]);
            }
        }
    });
    b
}
mod changes {
    use super::*;
    use std::cell::Cell;
    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type=super::Changes)]
    pub struct Changes {
        #[property(get, construct_only)]
        errors: RefCell<glib::StrV>,
        #[property(get, construct_only)]
        warnings: RefCell<glib::StrV>,
        #[property(get, construct_only)]
        manifest_rows: RefCell<glib::StrV>,
        #[property(get, construct_only)]
        bundle_rows: RefCell<glib::StrV>,
        #[property(get, construct_only, default = "")]
        manifest_diff: RefCell<String>,
        #[property(get, construct_only)]
        save_enabled: Cell<bool>,
        #[property(get, construct_only)]
        tx_present: Cell<bool>,
        #[property(get, construct_only)]
        tx_busy: Cell<bool>,
        #[property(get, construct_only, default = "")]
        tx_stage: RefCell<String>,
        #[property(get, construct_only, default = "")]
        snapshot_id: RefCell<String>,
        #[property(get, construct_only, default = "")]
        project_diff: RefCell<String>,
        #[property(get, construct_only)]
        installed_known: Cell<bool>,
        #[property(get, construct_only, default = "")]
        installed_diff: RefCell<String>,
        #[property(get, construct_only)]
        profile_verified: Cell<bool>,
        #[property(get, construct_only)]
        tx_warnings: RefCell<glib::StrV>,
        #[property(get, construct_only, default = "")]
        stage_result: RefCell<String>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Changes {
        const NAME: &'static str = "MosaicUpdaterNativeChanges";
        type Type = super::Changes;
        type ParentType = gtk::Box;
    }
    #[glib::derived_properties]
    impl ObjectImpl for Changes {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                let mut signals: Vec<_> = [
                    "undo-last",
                    "discard-all",
                    "save-project",
                    "prepare-snapshot",
                    "evaluate-nix",
                    "build-snapshot",
                    "release-snapshot",
                    "cancel-operation",
                ]
                .into_iter()
                .map(|name| glib::subclass::Signal::builder(name).build())
                .collect();
                for name in ["undo-change", "unqueue-update"] {
                    signals.push(
                        glib::subclass::Signal::builder(name)
                            .param_types([u32::static_type()])
                            .build(),
                    );
                }
                signals
            })
        }
        fn constructed(&self) {
            self.parent_constructed();
            let page = self.obj();
            page.set_orientation(gtk::Orientation::Vertical);
            page.set_spacing(12);
            let en = english();
            let changes = self.manifest_rows.borrow();
            let proposal = self.bundle_rows.borrow();
            let bundle_cells: Vec<_> = proposal.iter().map(|s| s.as_str()).collect();
            let Some(extra) = bundles(&bundle_cells) else {
                page.append(&label(
                    tr(
                        en,
                        "Не удалось отобразить очередь.",
                        "Cannot display the queue.",
                    ),
                    None,
                ));
                return;
            };
            let cells: Vec<_> = changes.iter().map(|s| s.as_str()).collect();
            let manifest = cells.chunks_exact(3);
            if !manifest.remainder().is_empty() {
                page.append(&label(
                    tr(
                        en,
                        "Не удалось отобразить очередь.",
                        "Cannot display the queue.",
                    ),
                    None,
                ));
                return;
            }
            for e in self.errors.borrow().iter() {
                page.append(&card(tr(en, "Ошибка проверки", "Validation error"), e));
            }
            for w in self.warnings.borrow().iter() {
                page.append(&card(tr(en, "Предупреждение", "Warning"), w));
            }
            if cells.is_empty() && extra.is_empty() {
                page.append(&label(
                    tr(
                        en,
                        "Очередь пуста. Можно проверить текущий проект.",
                        "No pending edits. You can still check the current project.",
                    ),
                    None,
                ));
            }
            let conflicts = gtk::Box::new(gtk::Orientation::Vertical, 12);
            conflicts.set_widget_name("mosaic-changes-conflicts");
            page.append(&conflicts);
            for (i, c) in manifest.enumerate() {
                let row = card(c[0], c[1]);
                row.append(&disclosure(tr(en, "Было → станет", "Before → after"), c[2]));
                row.append(&indexed(
                    &page,
                    tr(en, "Отменить эту строку", "Undo this change"),
                    "undo-change",
                    i,
                ));
                page.append(&row);
            }
            for (i, (key, parts)) in extra.into_iter().enumerate() {
                let row=card(key,tr(en,"Только во временном плане сборки; запись нескольких файлов в проект недоступна.","Build snapshot only; multi-file project saving is unavailable."));
                for (title, diff) in parts {
                    row.append(&disclosure(title, diff));
                }
                row.append(&indexed(
                    &page,
                    tr(en, "Исключить обновление", "Unqueue update"),
                    "unqueue-update",
                    i,
                ));
                page.append(&row);
            }
            if !cells.is_empty() {
                page.append(&disclosure(
                    tr(
                        en,
                        "Сравнить package-sources.json",
                        "Compare package-sources.json",
                    ),
                    &self.manifest_diff.borrow(),
                ));
            }
            let bar = flow();
            for id in ["undo-last", "discard-all"] {
                bar.insert(&action(&*page, controls(en, id), id), -1);
            }
            page.append(&bar);
            let work = card(
                tr(en, "Рабочая копия", "Working copy"),
                tr(
                    en,
                    "Сохраняет только файл проекта. Без сборки и переключения.",
                    "Save the project file only. Does not build or switch generations.",
                ),
            );
            let save = action(&*page, controls(en, "save-project"), "save-project");
            save.set_sensitive(self.save_enabled.get());
            work.append(&save);
            page.append(&work);
            let tx=card(tr(en,"Проверка и установка","Check and install"),
                tr(en,"Снимок фиксирует текущую очередь. Следующие правки остаются для следующего снимка.","The snapshot freezes this queue. Later edits belong to the next snapshot."));
            if self.tx_present.get() {
                let ident = label(
                    &format!(
                        "{}{}",
                        tr(en, "План: ", "Plan: "),
                        self.snapshot_id.borrow()
                    ),
                    Some("code"),
                );
                ident.set_selectable(true);
                tx.append(&ident);
                let none = tr(en, "Без изменений", "No changes");
                let project = self.project_diff.borrow();
                let installed = self.installed_diff.borrow();
                tx.append(&disclosure(
                    tr(en, "Файлы проекта → снимок", "Project → snapshot"),
                    if project.is_empty() { none } else { &project },
                ));
                tx.append(&disclosure(
                    tr(en, "Система → снимок", "System → snapshot"),
                    if !self.installed_known.get() {
                        tr(
                            en,
                            "Сравнение с установленной системой недоступно.",
                            "Installed system comparison unavailable.",
                        )
                    } else if installed.is_empty() {
                        none
                    } else {
                        &installed
                    },
                ));
                for warn in self.tx_warnings.borrow().iter() {
                    tx.append(&label(warn, Some("caption")));
                }
                tx.append(&label(
                    if self.profile_verified.get() {
                        tr(en, "Профиль машины подтверждён", "Machine profile verified")
                    } else {
                        tr(
                            en,
                            "Профиль машины не подтверждён",
                            "Machine profile not verified",
                        )
                    },
                    None,
                ));
            }
            if !self.stage_result.borrow().is_empty() {
                tx.append(&disclosure(
                    tr(en, "Результат этапа", "Stage result"),
                    &self.stage_result.borrow(),
                ));
            }
            if self.tx_busy.get() {
                tx.append(&label(
                    &format!(
                        "{}{}",
                        tr(en, "Выполняется: ", "Running: "),
                        self.tx_stage.borrow()
                    ),
                    None,
                ));
            }
            let stage_actions = stages(
                self.tx_present.get(),
                self.tx_busy.get(),
                &self.tx_stage.borrow(),
                !self.errors.borrow().is_empty(),
            );
            let stage_bar = flow();
            for (id, enabled) in &stage_actions {
                let b = action(&*page, controls(en, id), id);
                b.set_sensitive(*enabled);
                if stage_actions.len() > 1 {
                    stage_bar.insert(&b, -1);
                } else {
                    tx.append(&b);
                }
            }
            if stage_actions.len() > 1 {
                tx.append(&stage_bar);
            }
            let apply = gtk::Button::new();
            let caption = tr(en, "4. Применить", "4. Apply");
            apply.set_child(Some(&label(caption, None)));
            accessible(&apply, caption);
            apply.set_sensitive(false);
            tx.append(&apply);
            tx.append(&label(tr(en,"Активация отключена: нет проверенной системной службы с Polkit. Активное поколение не изменится.","Activation is disabled: no verified Polkit service is available. The active generation will not change."),Some("caption")));
            page.append(&tx);
        }
    }
    impl WidgetImpl for Changes {}
    impl BoxImpl for Changes {}
}
glib::wrapper! {
    pub struct Changes(ObjectSubclass<changes::Changes>)
        @extends gtk::Box,gtk::Widget,
        @implements gtk::Accessible,gtk::Buildable,gtk::ConstraintTarget,gtk::Orientable;
}
#[cfg(test)]
mod changes_tests {
    use super::*;
    #[test]
    fn changes_text_construct_defaults_and_explicit_values_reach_real_setters() {
        crate::tests::assert_string_defaults::<changes::Changes>(6);
    }
    #[test]
    fn bundle_headers_and_diffs_stay_in_order_without_forging_indices() {
        let data = [
            "a",
            "2",
            "fileA",
            "before/after",
            "fileB",
            "diff",
            "b",
            "1",
            "fileC",
            "delta",
        ];
        assert_eq!(
            bundles(&data).unwrap(),
            vec![
                ("a", vec![("fileA", "before/after"), ("fileB", "diff")]),
                ("b", vec![("fileC", "delta")])
            ]
        );
        assert!(bundles(&data[..8]).is_none());
        assert!(bundles(&["a", "999999999999999999999999999999"]).is_none());
    }
    #[test]
    fn transaction_controls_never_offer_build_until_checked() {
        assert_eq!(
            stages(false, false, "", false),
            vec![("prepare-snapshot", true)]
        );
        assert_eq!(
            stages(false, false, "", true),
            vec![("prepare-snapshot", false)]
        );
        assert_eq!(
            stages(true, true, "check", false),
            vec![("cancel-operation", true)]
        );
        assert_eq!(
            stages(true, false, "prepared", false),
            vec![
                ("evaluate-nix", true),
                ("build-snapshot", false),
                ("release-snapshot", true)
            ]
        );
        assert_eq!(
            stages(true, false, "checked", false),
            vec![
                ("evaluate-nix", false),
                ("build-snapshot", true),
                ("release-snapshot", true)
            ]
        );
        assert_eq!(
            stages(true, false, "built", false),
            vec![
                ("evaluate-nix", false),
                ("build-snapshot", false),
                ("release-snapshot", true)
            ]
        );
    }
}
