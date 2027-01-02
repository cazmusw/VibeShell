//! Native GUI approval for a retained, private candidate. No source publication.
use super::*;
use crate::{
    model::Recovery,
    project_preflight::{self, CandidateReceipt, Prepared},
    CheckPrepared,
};
use mosaic_updater_core::project::{digest_bytes, Change, Project};
use std::path::Path;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

fn receipt_matches(
    project: &Project,
    lock: &[u8],
    receipt: &CandidateReceipt,
) -> Result<bool, String> {
    Ok(receipt.manifest_before == digest_bytes(project.baseline())
        && receipt.manifest_after == digest_bytes(&project.content()?)
        && receipt.lock_before == digest_bytes(lock))
}
fn valid_approval(l: &Loaded, root: &Path, receipt: &CandidateReceipt) -> Result<(), String> {
    if l.root != root
        || !matches!(l.recovery, Recovery::None)
        || !receipt_matches(&l.project, &l.lock, receipt)?
    {
        return Err(t(
            "Очередь или источник изменились. Подготовьте новое сравнение.",
            "The queue or source changed. Prepare a new comparison.",
        )
        .into());
    }
    Ok(())
}
fn receipt_text(r: &CandidateReceipt) -> String {
    use std::fmt::Write;
    let mut s=format!("{}: {}\n\nsettings/package-sources.json (SHA-256)\n{}\n→ {}\n\nflake.lock (SHA-256)\n{}\n→ {}\n\n{} (SHA-256)\n{}\n→ {}\n{}: {}",
        t("План","Plan"),r.plan_id,r.manifest_before,r.manifest_after,r.lock_before,r.lock_after,
        t("Входы проекта","Project inputs"),r.source_before,r.source_candidate,t("Ревизия исходной копии","Source revision"),r.source_revision
    );
    if let Some(p) = &r.pin {
        let _ = write!(
            s,
            "\n\n{}: {}\n{}: {} ({})\nrev:\n{}\n→ {}\nnarHash:\n{}\n→ {}",
            t("Предлагаемое закрепление", "Proposed pin"),
            p.input,
            t("Источник", "Source"),
            p.source,
            p.reference
                .as_deref()
                .unwrap_or(t("ветка по умолчанию", "default branch")),
            p.before_rev,
            p.after_rev,
            p.before_nar_hash,
            p.after_nar_hash
        );
    }
    s
}
struct Preview {
    root: PathBuf,
    prepared: Prepared,
    changes: Vec<Change>,
    pin_change: Option<Change>,
}
fn pin_delta(prepared: &Prepared, proposal: Option<&Value>) -> Result<Option<Change>, String> {
    let Some(pin) = &prepared.receipt().pin else {
        return Ok(None);
    };
    let p = proposal.ok_or("Missing reviewed pin proposal")?;
    let old = &p["before"];
    let next = &p["after"];
    let root = old["root"].as_str().ok_or("Missing reviewed root")?;
    let node = old["nodes"][root]["inputs"][&pin.input]
        .as_str()
        .ok_or("Missing reviewed direct node")?;
    let before = old["nodes"][node]["locked"]
        .as_object()
        .ok_or("Missing original lock pin")?;
    let after = next["nodes"][node]["locked"]
        .as_object()
        .ok_or("Missing candidate lock pin")?;
    Ok(Some(Change {
        path: vec![
            "flake.lock".into(),
            "nodes".into(),
            node.into(),
            "locked".into(),
        ],
        before: Some(Value::Object(before.clone())),
        after: Some(Value::Object(after.clone())),
    }))
}
fn comparison_size(c: &Change) -> usize {
    c.path.iter().map(String::len).sum::<usize>()
        + c.before.as_ref().map_or(0, |v| v.to_string().len())
        + c.after.as_ref().map_or(0, |v| v.to_string().len())
}
fn preview(l: &Loaded, proposal: Option<&Value>) -> Result<Preview, String> {
    if !matches!(l.recovery, Recovery::None) {
        return Err(t(
            "Сначала решите, что сделать с предыдущим черновиком.",
            "Resolve the previous draft first.",
        )
        .into());
    }
    let changes = l.project.changes();
    let prepared = project_preflight::prepare(&l.root, &l.project, &l.lock, proposal)?;
    let pin_change = pin_delta(&prepared, proposal)?;
    let size = changes
        .iter()
        .chain(pin_change.iter())
        .map(comparison_size)
        .sum::<usize>();
    if size > 512 * 1024 {
        return Err(t(
            "Сравнение превышает 512 КиБ. Разделите очередь.",
            "Comparison exceeds 512 KiB. Split the queue.",
        )
        .into());
    }
    Ok(Preview {
        root: l.root.clone(),
        prepared,
        changes,
        pin_change,
    })
}
enum Run {
    Check {
        root: PathBuf,
        prepared: Box<Prepared>,
    },
    Build {
        root: PathBuf,
        receipt: Box<CandidateReceipt>,
    },
}
impl Run {
    fn receipt(&self) -> &CandidateReceipt {
        match self {
            Self::Check { prepared, .. } => prepared.receipt(),
            Self::Build { receipt, .. } => receipt,
        }
    }
    fn root(&self) -> &Path {
        match self {
            Self::Check { root, .. } | Self::Build { root, .. } => root,
        }
    }
    fn build(&self) -> bool {
        matches!(self, Self::Build { .. })
    }
}
fn execute(
    l: &mut Loaded,
    runner: CheckPrepared,
    run: Run,
    cancel: &AtomicBool,
) -> Result<String, String> {
    let expected = run.receipt().clone();
    if let Err(e) = valid_approval(l, run.root(), &expected) {
        l.checked = None;
        return Err(e);
    }
    if cancel.load(Ordering::Acquire) {
        return Err("cancelled".into());
    }
    match run {
        Run::Check { prepared, .. } => {
            l.checked = None;
            // Do not recapture a new source after confirmation.
            prepared.verify()?;
            let plan = runner(*prepared, cancel)?;
            if cancel.load(Ordering::Acquire) {
                return Err("cancelled".into());
            }
            if plan.receipt() != Some(&expected) {
                return Err(t(
                    "Проверка вернула другой план.",
                    "Check returned a different plan.",
                )
                .into());
            }
            l.plan_id = expected.plan_id;
            l.checked = Some(plan);
            Ok(t(
                "Проверка завершена. Рабочий проект не изменён; сборка не запускалась.",
                "Check passed. The project is unchanged; no build was started.",
            )
            .into())
        }
        Run::Build { .. } => {
            let mut plan = l
                .checked
                .take()
                .ok_or(t("Сначала проверьте проект.", "Check the project first."))?;
            if plan.receipt() != Some(&expected) || l.plan_id != expected.plan_id {
                return Err(t("Проверенный план устарел.", "The checked plan is stale.").into());
            }
            let out = plan.build(cancel)?;
            if cancel.load(Ordering::Acquire) {
                return Err("cancelled".into());
            }
            if out != plan.result_path() {
                return Err("Built result differs from the checked plan".into());
            }
            // Keep the checked snapshot and its result link alive for this session.
            l.checked = Some(plan);
            Ok(format!(
                "{}: {out}",
                t("Сборка завершена без активации", "Built without activation")
            ))
        }
    }
}
impl Window {
    pub(super) fn preflight_controls(self: &Rc<Self>, l: &Loaded) {
        if !matches!(l.recovery, Recovery::None) {
            return;
        }
        let caption = if l.project.changes().is_empty() {
            t("Проверить сохранённый проект…", "Check saved project…")
        } else {
            t(
                "Проверить очередь без сохранения…",
                "Check the queue without saving…",
            )
        };
        self.button(&self.body, caption, |w| w.review_preflight(None));
        self.body.append(&text(t("Проверка и сборка используют только временную копию. Сохранение файла проекта — отдельное действие.","Check and build use only a private copy. Saving the project file is a separate action.")));
        if let Some(plan) = &l.checked {
            if let Some(r) = plan.receipt() {
                let info = text(&format!(
                    "{} · {}\n{}: {}\n{}: {}\n\n{}",
                    t("Записей в каталоге", "Catalogue records"),
                    plan.catalog_count(),
                    t("Проверенная деривация", "Checked derivation"),
                    plan.derivation(),
                    t("Ожидаемый результат", "Expected result"),
                    plan.result_path(),
                    receipt_text(r)
                ));
                info.set_selectable(true);
                let exp = gtk::Expander::new(Some(t("Проверенный план", "Checked plan")));
                exp.set_child(Some(&info));
                self.body.append(&exp);
                let expected = r.clone();
                let root = l.root.clone();
                self.button(&self.body,t("Собрать проверенную копию…","Build checked copy…"),move|w|{
                    let receipt=expected.clone();let root=root.clone();
                    w.ask(&format!("{}\n\n{}: {}",t("Собрать этот проверенный план без активации? Это может занять время и место на диске.","Build this checked plan without activation? This may take time and disk space."),t("План","Plan"),receipt.plan_id),move|w|w.run_preflight(Run::Build{root,receipt:Box::new(receipt)}));
                });
            }
        }
    }
    pub(super) fn review_preflight(self: &Rc<Self>, proposal: Option<Value>) {
        self.project_job(
            move |l, _| {
                l.checked = None;
                Ok(preview(l, proposal.as_ref()))
            },
            |w, result| match result {
                Ok(p) => w.preview_sheet(p),
                Err(e) => w.say(&e),
            },
        );
    }
    fn preview_sheet(self: &Rc<Self>, preview: Preview) {
        let dlg = gtk::Window::builder()
            .transient_for(&self.window)
            .modal(true)
            .default_height(500)
            .default_width(650)
            .title(t(
                "Сравнение изолированной копии",
                "Review private candidate",
            ))
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let shell = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .child(&body)
            .build();
        shell.append(&scroll);
        body.append(&text(t("Будет проверена только эта временная копия. Сохранение package-sources.json, изменение flake.lock и активация системы не выполняются.","Only this private candidate will be checked. package-sources.json and flake.lock are not written; the system is not activated.")));
        let info = text(&format!(
            "{}: {}\n\n{}",
            t("Проект", "Project"),
            preview.root.display(),
            receipt_text(preview.prepared.receipt())
        ));
        info.set_selectable(true);
        body.append(&info);
        if preview.changes.is_empty() {
            body.append(&text(t("Изменений манифеста нет.", "No manifest changes.")));
        }
        for c in preview.changes.into_iter().chain(preview.pin_change) {
            let path = model::safe(&c.path.join(" / "));
            let fmt = |v: &Option<Value>| {
                v.as_ref()
                    .map(|v| format!("{v:#}"))
                    .unwrap_or_else(|| "∅".into())
            };
            let val = text(&format!("{}\n→\n{}", fmt(&c.before), fmt(&c.after)));
            val.set_selectable(true);
            let exp = gtk::Expander::new(Some(&path));
            exp.set_child(Some(&val));
            body.append(&exp);
        }
        let state = Rc::new(RefCell::new(Some(Run::Check {
            root: preview.root,
            prepared: Box::new(preview.prepared),
        })));
        let closing = state.clone();
        dlg.connect_close_request(move |_| {
            closing.take();
            glib::Propagation::Proceed
        });
        let cancel = gtk::Button::with_label(t("Отмена", "Cancel"));
        cancel.set_widget_name("mosaic-apps-cancel-check");
        let weak = dlg.downgrade();
        let cancel_state = state.clone();
        cancel.connect_clicked(move |_| {
            cancel_state.take();
            if let Some(d) = weak.upgrade() {
                d.close()
            }
        });
        actions.append(&cancel);
        let go = gtk::Button::with_label(t(
            "Подтвердить и проверить эту копию",
            "Confirm and check this candidate",
        ));
        go.set_widget_name("mosaic-apps-confirm-check");
        let weak = dlg.downgrade();
        let live = self.live();
        go.connect_clicked(move |_| {
            let accepted = state.take();
            if let Some(d) = weak.upgrade() {
                d.close()
            }
            if let (Some(w), Some(p)) = (live(), accepted) {
                w.run_preflight(p)
            }
        });
        actions.append(&go);
        shell.append(&actions);
        dlg.set_child(Some(&shell));
        dlg.set_default_widget(Some(&cancel));
        dlg.present();
        cancel.grab_focus();
    }
    fn run_preflight(self: &Rc<Self>, run: Run) {
        if self.project_busy.get() || self.data.borrow().loaded.is_none() {
            return;
        }
        if let Err(e) = model::state_home() {
            self.say(&e);
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let cancel_btn = cancelled.clone();
        let build = run.build();
        let plan_id = run.receipt().plan_id.clone();
        let popup = gtk::Window::builder()
            .transient_for(&self.window)
            .modal(true)
            .title(if build {
                t("Сборка без активации", "Build without activation")
            } else {
                t("Проверка проекта", "Check project")
            })
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        body.append(&text(t(
            "Операция выполняется в изолированной копии. Рабочий проект не изменяется.",
            "Running on a private copy. The working project is unchanged.",
        )));
        body.append(&text(&format!("{}: {plan_id}", t("План", "Plan"))));
        let stop = gtk::Button::with_label(t("Отменить операцию", "Cancel operation"));
        stop.connect_clicked(move |b| {
            cancel_btn.store(true, Ordering::Release);
            b.set_label(t("Отменяю…", "Cancelling…"));
            b.set_sensitive(false)
        });
        let on_close = cancelled.clone();
        popup.connect_close_request(move |_| {
            on_close.store(true, Ordering::Release);
            glib::Propagation::Proceed
        });
        body.append(&stop);
        popup.set_child(Some(&body));
        popup.present();
        stop.grab_focus();
        let runner = self.io.check_prepared;
        self.project_job(
            move |l, state| {
                let r = execute(l, runner, run, &cancelled);
                let stage = if cancelled.load(Ordering::Acquire) && r.is_err() {
                    "cancelled"
                } else {
                    match (build, r.is_ok()) {
                        (true, true) => "built",
                        (true, false) => "build-failed",
                        (false, true) => "checked",
                        (false, false) => "check-failed",
                    }
                };
                let event = crate::events::append(&l.root, state, &plan_id, stage);
                l.history = None;
                Ok(match event {
                    Ok(()) => r,
                    Err(e) => r
                        .map(|s| format!("{s} · {e}"))
                        .map_err(|why: String| format!("{why} · {e}")),
                })
            },
            move |w, r| {
                popup.close();
                if r.is_ok() {
                    w.navigate("changes")
                }
                match r {
                    Ok(s) => w.say(&s),
                    Err(e) => w.say(&e),
                }
            },
        );
    }
}
#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use mosaic_updater_core::project::Edit;
    #[test]
    fn approval_is_bound_to_exact_manifest_queue_and_lock() {
        let raw = br#"{"formatVersion":2,"applications":{}}"#;
        let mut p = Project::parse(raw).unwrap();
        let lock = b"approved lock";
        let receipt = CandidateReceipt {
            plan_id: "a".repeat(64),
            manifest_before: digest_bytes(raw),
            manifest_after: digest_bytes(raw),
            lock_before: digest_bytes(lock),
            lock_after: digest_bytes(lock),
            source_before: "b".repeat(64),
            source_revision: "c".repeat(64),
            source_candidate: "b".repeat(64),
            pin: None,
        };
        assert!(receipt_matches(&p, lock, &receipt).unwrap());
        assert!(!receipt_matches(&p, b"changed lock", &receipt).unwrap());
        p.apply(Edit::AddPackage {
            key: "new".into(),
            source: "stable".into(),
            group: "apps".into(),
        })
        .unwrap();
        assert!(!receipt_matches(&p, lock, &receipt).unwrap());
    }
    use crate::BuildPlan;
    use serde_json::json;
    use std::fs;
    pub(in crate::window) fn fixture_lock() -> (Vec<u8>, Value) {
        let old = json!({"version":7,"root":"root","nodes":{"root":{"inputs":{"nixpkgs":"nixpkgs"}},"nixpkgs":{"locked":{"type":"github","owner":"NixOS","repo":"nixpkgs","rev":"a".repeat(40),"narHash":format!("sha256-{}=","A".repeat(43)),"lastModified":1},"original":{"type":"github","owner":"NixOS","repo":"nixpkgs","ref":"main"}}}});
        let raw = serde_json::to_vec_pretty(&old).unwrap();
        let mut next = old.clone();
        next["nodes"]["nixpkgs"]["locked"]["rev"] = json!("b".repeat(40));
        next["nodes"]["nixpkgs"]["locked"]["narHash"] =
            json!(format!("sha256-{}=", "C".repeat(43)));
        next["nodes"]["nixpkgs"]["locked"]["lastModified"] = 2.into();
        let proposal = json!({"file":"flake.lock","path":[],"before":old,"after":next,"baseline_sha256":digest_bytes(&raw)});
        (raw, proposal)
    }
    struct FakePlan {
        prepared: Prepared,
        receipt: CandidateReceipt,
    }
    impl BuildPlan for FakePlan {
        fn receipt(&self) -> Option<&CandidateReceipt> {
            Some(&self.receipt)
        }
        fn derivation(&self) -> &str {
            "fixture-drv"
        }
        fn result_path(&self) -> &str {
            "fixture-out"
        }
        fn catalog_count(&self) -> usize {
            2
        }
        fn build(&mut self, cancel: &AtomicBool) -> Result<String, String> {
            self.prepared.verify()?;
            if cancel.load(Ordering::Acquire) {
                return Err("cancelled".into());
            }
            Ok(self.result_path().into())
        }
    }
    pub(in crate::window) fn mock_check(
        prepared: Prepared,
        cancel: &AtomicBool,
    ) -> Result<Box<dyn BuildPlan>, String> {
        prepared.verify()?;
        if cancel.load(Ordering::Acquire) {
            return Err("cancelled".into());
        }
        let receipt = prepared.receipt().clone();
        Ok(Box::new(FakePlan { prepared, receipt }))
    }
    fn wrong_receipt(prepared: Prepared, _: &AtomicBool) -> Result<Box<dyn BuildPlan>, String> {
        let mut receipt = prepared.receipt().clone();
        receipt.lock_after = "f".repeat(64);
        Ok(Box::new(FakePlan { prepared, receipt }))
    }
    fn never_check(_: Prepared, _: &AtomicBool) -> Result<Box<dyn BuildPlan>, String> {
        panic!("Stale or cancelled preview entered Nix runner")
    }
    const RAW:&[u8]=br#"{"formatVersion":2,"applications":{"existing":{"type":"package","source":"stable","group":"apps"}}}"#;
    fn fixture() -> (tempfile::TempDir, Loaded, Value) {
        let dir = tempfile::tempdir().unwrap();
        let (lock, pin) = fixture_lock();
        let root = dir.path();
        fs::create_dir(root.join("settings")).unwrap();
        fs::write(root.join("settings/package-sources.json"), RAW).unwrap();
        fs::write(root.join("flake.nix"), "{}").unwrap();
        fs::write(root.join("flake.lock"), &lock).unwrap();
        let project = Project::parse(RAW).unwrap().with_lock(&lock).unwrap();
        let l = Loaded {
            root: root.to_path_buf(),
            saved: project.document().clone(),
            project,
            lock,
            plan_id: String::new(),
            history: None,
            checked: None,
            recovery: Recovery::None,
            pins: vec![],
            channels: vec!["stable".into()],
        };
        (dir, l, pin)
    }
    fn dirty(l: &mut Loaded) {
        l.project
            .apply(Edit::AddPackage {
                key: "new".into(),
                source: "stable".into(),
                group: "apps".into(),
            })
            .unwrap();
    }
    fn check(l: &Loaded, pin: Option<&Value>) -> Run {
        let prepared = preview(l, pin).unwrap().prepared;
        Run::Check {
            prepared: Box::new(prepared),
            root: l.root.clone(),
        }
    }
    #[test]
    fn dirty_pin_check_and_explicit_build_keep_originals_and_queue() {
        let (_dir, mut l, pin) = fixture();
        dirty(&mut l);
        let reviewed = preview(&l, Some(&pin)).unwrap();
        let delta = reviewed.pin_change.as_ref().unwrap();
        assert_eq!(delta.path, ["flake.lock", "nodes", "nixpkgs", "locked"]);
        assert_eq!(delta.before.as_ref().unwrap()["lastModified"], 1);
        assert_eq!(delta.after.as_ref().unwrap()["lastModified"], 2);
        drop(reviewed);
        let run = check(&l, Some(&pin));
        let expected = run.receipt().clone();
        assert_ne!(expected.manifest_before, expected.manifest_after);
        assert_ne!(expected.lock_before, expected.lock_after);
        assert!(expected.pin.is_some());
        let description = receipt_text(&expected);
        assert!(
            description.contains(&expected.plan_id)
                && description.contains("NixOS/nixpkgs")
                && description.contains(&expected.lock_after)
        );
        let cancelled = AtomicBool::new(false);
        execute(&mut l, mock_check, run, &cancelled).unwrap();
        assert_eq!(l.checked.as_ref().unwrap().receipt(), Some(&expected));
        assert_eq!(l.plan_id, expected.plan_id);
        let root = l.root.clone();
        let build = Run::Build {
            root,
            receipt: Box::new(expected.clone()),
        };
        assert!(execute(&mut l, never_check, build, &cancelled)
            .unwrap()
            .contains("fixture-out"));
        assert_eq!(
            fs::read(l.root.join("settings/package-sources.json")).unwrap(),
            RAW
        );
        assert_eq!(fs::read(l.root.join("flake.lock")).unwrap(), l.lock);
        assert_eq!(l.project.changes().len(), 1);
        assert_eq!(l.checked.as_ref().unwrap().receipt(), Some(&expected));
    }
    #[test]
    fn stale_root_source_queue_cancel_and_wrong_receipt_never_authorize_build() {
        let (_dir, mut l, pin) = fixture();
        dirty(&mut l);
        let cancel = AtomicBool::new(true);
        let run = check(&l, None);
        assert!(execute(&mut l, never_check, run, &cancel).is_err());
        assert!(l.checked.is_none());
        cancel.store(false, Ordering::Release);
        let run = check(&l, None);
        l.project.undo();
        assert!(execute(&mut l, never_check, run, &cancel).is_err());
        dirty(&mut l);
        let mut run = check(&l, None);
        if let Run::Check { root, .. } = &mut run {
            *root = PathBuf::from("/other-project")
        };
        assert!(execute(&mut l, never_check, run, &cancel).is_err());
        let run = check(&l, None);
        fs::write(l.root.join("flake.nix"), "{ }").unwrap();
        assert!(execute(&mut l, never_check, run, &cancel).is_err());
        fs::write(l.root.join("flake.nix"), "{}").unwrap();
        let run = check(&l, Some(&pin));
        assert!(execute(&mut l, wrong_receipt, run, &cancel).is_err());
        assert!(l.checked.is_none());
        let run = check(&l, None);
        let expected = run.receipt().clone();
        execute(&mut l, mock_check, run, &cancel).unwrap();
        let mut changed = expected.clone();
        changed.plan_id = "e".repeat(64);
        let root = l.root.clone();
        assert!(execute(
            &mut l,
            never_check,
            Run::Build {
                root,
                receipt: Box::new(changed)
            },
            &cancel
        )
        .is_err());
        assert!(l.checked.is_none());
    }
}
