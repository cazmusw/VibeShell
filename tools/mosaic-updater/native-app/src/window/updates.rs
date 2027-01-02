use super::*;
use mosaic_updater_shell::NativeUpdates;
use serde_json::json;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
fn manifest_proposal(result: &Value) -> bool {
    result["changes"]
        .as_array()
        .is_some_and(|c| c.len() == 1 && c[0]["file"] == "settings/package-sources.json")
}
fn lock_proposal(result: &Value) -> Option<&Value> {
    if result["status"] != "changed"
        || !matches!(result["kind"].as_str(), Some("channel" | "shell"))
    {
        return None;
    }
    let changes = result["changes"].as_array()?;
    let proposal = changes.first()?;
    (changes.len() == 1
        && proposal["file"] == "flake.lock"
        && proposal["path"].as_array().is_some_and(Vec::is_empty))
    .then_some(proposal)
}
impl Window {
    pub(super) fn updates_page(self: &Rc<Self>, d: &Data) {
        let Some(l) = &d.loaded else { return };
        let channels: glib::StrV = l.channels.clone().into();
        let results = d
            .updates
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect::<Vec<_>>();
        let mut rows = vec![];
        let mut review_only = vec![];
        let mut check_only = vec![];
        for (k, v) in &results {
            if lock_proposal(v).is_some() {
                check_only.push(k.clone());
            } else if !manifest_proposal(v) {
                review_only.push(k.clone());
            }
            let display = |field: &str| v[field].as_str().map(model::safe).unwrap_or_default();
            let formatted = |field: &str| {
                v[field]
                    .as_array()
                    .filter(|a| !a.is_empty())
                    .map(|a| model::safe(&format!("{:#}", json!(a))))
                    .unwrap_or_default()
            };
            rows.extend([
                model::safe(k),
                display("current"),
                display("latest"),
                display("status"),
                display("error"),
                display("last_success"),
                formatted("affected"),
                formatted("changes"),
            ]);
        }
        let p: NativeUpdates = glib::Object::builder()
            .property("source-options", channels)
            .property("default-source", d.source.as_deref().unwrap_or("stable"))
            .property("result-rows", glib::StrV::from(rows))
            .property("review-only-keys", glib::StrV::from(review_only))
            .property("private-check-keys", glib::StrV::from(check_only))
            .build();
        for (signal, kind) in [("check-channel", "channel"), ("check-release", "release")] {
            let live = self.live();
            p.connect_local(signal, false, move |a| {
                if let (Some(w), Ok(key)) = (live(), a[1].get::<String>()) {
                    w.remote_check(kind, key.trim().to_owned())
                }
                None
            });
        }
        let live = self.live();
        p.connect_local("check-shell", false, move |_| {
            if let Some(w) = live() {
                w.remote_check("shell", "vibeshell".into())
            }
            None
        });
        let live = self.live();
        p.connect_local("stage-result",false,move|args|{
            if let(Some(w),Ok(i))=(live(),args[1].get::<u32>()){
                if let Some((id,old))=results.get(i as usize){
                    if w.data.borrow().updates.get(id)!=Some(old){w.say(t("Сравнение устарело; проверьте снова.","This comparison is stale; check again."));return None}
                    if let Some(proposal)=lock_proposal(old){
                        if w.remote_cancel.borrow().is_some(){w.say(t("Дождитесь окончания проверки источника.","Wait for the current source check."));return None}
                        w.review_preflight(Some(proposal.clone()));return None
                    }
                    let changes=old["changes"].as_array();
                    let Some(change)=changes.filter(|v|v.len()==1).and_then(|v|v.first()).filter(|v|v["file"]=="settings/package-sources.json")else{
                        w.say(t("Изменения flake.lock показаны для сравнения. Эта сборка не применяет их к проекту.","The flake.lock changes are available for comparison. This build cannot apply them to the project."));return None
                    };
                    let proposal=change.clone();let io=w.io;let root=w.data.borrow().root.clone();
                    w.edit(move|model|{
                        let on_disk=mosaic_updater_storage::project_files::read_manifest(&root).map_err(|e|e.to_string())?;
                        if on_disk!=model.baseline(){return Err(t("Проект изменился. Обновите сравнение.","Project changed. Repeat the comparison.").into())}
                        (io.stage_release)(model,&proposal).map(|_|())
                    });
                }
            }None
        });
        self.body.append(&p);
        if self.remote_cancel.borrow().is_some() {
            self.button(
                &self.body,
                t("Отменить проверку источника", "Cancel source check"),
                |w| {
                    if let Some(stop) = w.remote_cancel.borrow().as_ref() {
                        stop.store(true, Ordering::Release);
                    }
                    w.say(t("Отменяю проверку…", "Cancelling source check…"));
                },
            );
        }
    }
    fn remote_check(self: &Rc<Self>, kind: &'static str, target: String) {
        if self.project_busy.get() || self.closing.get() || target.is_empty() || target.len() > 128
        {
            return;
        }
        if kind == "channel"
            && !self
                .data
                .borrow()
                .loaded
                .as_ref()
                .is_some_and(|l| l.channels.contains(&target))
        {
            self.say(t(
                "Неизвестный закреплённый канал.",
                "Unknown pinned channel.",
            ));
            return;
        }
        if self.remote_cancel.borrow().is_some() {
            self.say(t(
                "Дождитесь окончания предыдущей проверки или отмените её.",
                "Wait for the current check or cancel it first.",
            ));
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.remote_cancel.replace(Some(stop.clone()));
        let root = self.data.borrow().root.clone();
        let epoch = self.generation.get();
        let owner = Rc::downgrade(self);
        let io = self.io;
        self.render();
        self.say(t(
            "Сравниваю закреплённый источник…",
            "Comparing the pinned source…",
        ));
        glib::spawn_future_local(async move {
            let key = format!("{kind} / {target}");
            let token = stop.clone();
            let r = gio::spawn_blocking(move || (io.update)(&root, kind, &target, &token))
                .await
                .unwrap_or_else(|_| Err(t("Проверка прервана", "Check interrupted").into()));
            if let Some(w) = owner
                .upgrade()
                .filter(|w| !w.closing.get() && w.generation.get() == epoch)
            {
                if !w
                    .remote_cancel
                    .borrow()
                    .as_ref()
                    .is_some_and(|t| Arc::ptr_eq(t, &stop))
                {
                    return;
                }
                w.remote_cancel.take();
                let now = glib::DateTime::now_utc()
                    .ok()
                    .and_then(|time| time.format("%Y-%m-%dT%H:%M:%S+00:00").ok())
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let mut d = w.data.borrow_mut();
                let prev = d.updates.get(&key);
                let result = match r {
                    Ok(mut result) if !stop.load(Ordering::Acquire) => {
                        result["last_success"] = now.into();
                        result
                    }
                    other => {
                        json!({"status":if stop.load(Ordering::Acquire){"cancelled"}else if other.as_ref().is_err_and(|e|e.starts_with("unavailable:")){"unavailable"}else{"error"},"error":other.err().unwrap_or_else(||t("Отменено","Cancelled").into()),"current":prev.map(|r|&r["current"]),"latest":prev.map(|r|&r["latest"]),"last_success":prev.map(|r|&r["last_success"]),"affected":[],"changes":[]})
                    }
                };
                if d.updates.len() >= 128 && !d.updates.contains_key(&key) {
                    d.updates.pop_first();
                }
                d.updates.insert(key, result);
                let shown = d.route == "updates";
                drop(d);
                if shown {
                    w.render();
                    w.say(t(
                        "Проверка завершена. См. статус источника.",
                        "Check finished. See the source status.",
                    ));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lock_and_mixed_proposals_are_review_only() {
        let m = json!({"file":"settings/package-sources.json"});
        let l = json!({"file":"flake.lock"});
        assert!(manifest_proposal(&json!({"changes":[m]})));
        assert!(!manifest_proposal(&json!({"changes":[l]})));
        assert!(!manifest_proposal(&json!({"changes":[m,l]})));
        assert!(!manifest_proposal(&json!({"changes":[]})));
    }
    #[test]
    fn private_check_accepts_only_one_current_direct_lock_proposal() {
        let lock = json!({"file":"flake.lock","path":[]});
        let manifest = json!({"file":"settings/package-sources.json"});
        assert_eq!(
            lock_proposal(&json!({"status":"changed","kind":"channel","changes":[lock.clone()]})),
            Some(&lock)
        );
        assert!(lock_proposal(
            &json!({"status":"changed","kind":"shell","changes":[lock.clone()]})
        )
        .is_some());
        for v in [
            json!({"status":"error","kind":"channel","changes":[lock.clone()]}),
            json!({"status":"changed","kind":"release","changes":[lock.clone()]}),
            json!({"status":"changed","kind":"channel","changes":[lock,manifest]}),
        ] {
            assert!(lock_proposal(&v).is_none());
        }
    }
}
