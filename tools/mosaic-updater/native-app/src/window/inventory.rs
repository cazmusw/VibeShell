use super::*;
use std::collections::{BTreeMap, BTreeSet};
type Id = (String, String);
fn declarations(v: &Value) -> BTreeMap<Id, &Value> {
    let mut m = BTreeMap::new();
    for (key, r) in v["applications"].as_object().into_iter().flatten() {
        let section = match r["type"].as_str() {
            Some("selection") => "choices",
            Some("appimage") => "appImages",
            Some(s @ ("editor" | "runtime" | "updater" | "shell" | "local")) => s,
            _ => "packages",
        };
        m.insert((section.to_string(), key.clone()), r);
        if r.get("channelOverride").is_some() {
            m.insert(("choices".into(), key.clone()), r);
        }
    }
    for k in ["libraries", "modules", "desktopModules"] {
        if let Some(r) = v.get(k) {
            m.insert((k.into(), k.into()), r);
        }
    }
    m
}
fn status(base: Option<&Value>, new: Option<&Value>, row: &Value, sec: &str) -> &'static str {
    if base.is_none() && new.is_some() {
        return t("В очереди: добавление", "Queued: add");
    }
    if base.is_some() && new.is_none() {
        return t("В очереди: удаление", "Queued: remove");
    }
    if base != new {
        return t("В очереди: правка", "Queued: edit");
    }
    if matches!(sec, "external" | "user-profile") {
        return t("Внешнее", "External");
    }
    if row["provenance"] == "module" {
        return t("Через модуль", "Provided by a module");
    }
    if row["active"] == true {
        if sec == "system" {
            return t(
                "В активном системном профиле",
                "In the active system profile",
            );
        }
        if let (Some(a), Some(b)) = (row["version"].as_str(), row["configured_version"].as_str()) {
            if a != b || row["source_changed"] == true {
                return t(
                    "Версии или источники отличаются",
                    "Versions or sources differ",
                );
            }
            return t("Установлено", "Installed");
        }
    }
    if row["active"] == false && base.is_some() {
        return t("Сохранено в проекте", "Saved to project");
    }
    t("Требует проверки", "Needs verification")
}
impl Window {
    pub(super) fn sources(self: &Rc<Self>, l: &Loaded) {
        use mosaic_updater_shell::NativeSources;
        let pins = l
            .pins
            .iter()
            .flat_map(|(id, detail)| {
                let value: Value = serde_json::from_str(detail).unwrap_or_default();
                [
                    id.clone(),
                    model::safe(value["rev"].as_str().unwrap_or("")),
                    model::safe(detail),
                ]
            })
            .collect::<Vec<_>>();
        let records = declarations(l.project.document())
            .into_iter()
            .filter(|((sec, _), r)| {
                matches!(sec.as_str(), "local" | "appImages" | "editor" | "shell")
                    || sec == "packages" && r["type"] != "package"
            })
            .map(|((sec, id), v)| (sec, id, v.clone()))
            .collect::<Vec<_>>();
        let rows = records
            .iter()
            .flat_map(|(sec, id, _)| [sec.clone(), model::safe(id)])
            .collect::<Vec<_>>();
        let p: NativeSources = glib::Object::builder()
            .property("pinned-rows", glib::StrV::from(pins))
            .property("record-rows", glib::StrV::from(rows))
            .build();
        let live = self.live();
        p.connect_local("open-source", false, move |args| {
            if let (Some(w), Ok(index)) = (live(), args[1].get::<u32>()) {
                if let Some((_, key, v)) = records.get(index as usize) {
                    w.record(key.clone(), v.clone());
                }
            }
            None
        });
        self.body.append(&p);
    }
    pub(super) fn mine_page(self: &Rc<Self>, d: &Data) {
        let Some(l) = &d.loaded else { return };
        self.body.append(&text(t("Наличие записи не подтверждает установку. Для проверки активной версии нужны данные системного поколения.","A project declaration is not proof of installation. An active version needs generation evidence.")));
        self.button(
            &self.body,
            t(
                "Проверить активное поколение и профиль",
                "Check active generation and profile",
            ),
            |w| w.start_inventory(),
        );
        if d.advanced {
            self.recipe_control(&self.body, None, serde_json::json!({}));
        }
        let mut inventory = BTreeMap::new();
        if let Some(result) = &d.inventory {
            match result {
                Err(e) => self.body.append(&text(e)),
                Ok(rows) => {
                    for r in rows.as_array().into_iter().flatten() {
                        if let (Some(s), Some(k)) = (r["section"].as_str(), r["key"].as_str()) {
                            inventory.insert((s.to_owned(), k.to_owned()), r);
                        }
                    }
                }
            }
        }
        let new = declarations(l.project.document());
        let saved = declarations(&l.saved);
        let all = saved
            .keys()
            .chain(new.keys())
            .chain(inventory.keys())
            .collect::<BTreeSet<_>>();
        let total = all.len();
        let page = if total == 0 {
            0
        } else {
            d.inventory_page.min(((total - 1) / 24) * 24)
        };
        if total == 0 {
            self.body.append(&text(t(
                "В проекте нет записей.",
                "The project has no entries.",
            )));
        }
        for id in all.into_iter().skip(page).take(24) {
            let (sec, k) = id;
            let row = inventory.get(id).copied().unwrap_or(&Value::Null);
            let before = saved.get(id).copied();
            let after = new.get(id).copied();
            let label = status(before, after, row, sec);
            let title = format!("{} · {} · {}", model::safe(k), model::safe(sec), label);
            let v = after.cloned();
            let r = row.clone();
            let orig = before.cloned();
            let k = k.clone();
            let sec = sec.clone();
            self.button(&self.body, &title, move |w| {
                if let Some(v) = &v {
                    if !matches!(sec.as_str(), "libraries" | "modules" | "desktopModules") {
                        w.record_evidence(k.clone(), v.clone(), Some((sec.clone(), r.clone())));
                        return;
                    }
                }
                w.evidence_sheet(&k, &sec, v.as_ref(), orig.as_ref(), &r);
            });
        }
        if page > 0 {
            self.button(&self.body, t("Назад", "Previous"), move |w| {
                w.data.borrow_mut().inventory_page = page - 24;
                w.render()
            });
        }
        if page + 24 < total {
            self.button(&self.body, t("Далее", "Next"), move |w| {
                w.data.borrow_mut().inventory_page = page + 24;
                w.render()
            });
        }
    }
    pub(super) fn launch_controls(
        self: &Rc<Self>,
        b: &gtk::Box,
        section: &str,
        key: &str,
        row: &Value,
    ) {
        if row["active"] != true {
            return;
        }
        for id in row["desktop_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let surface = b.downgrade();
            let pending = Rc::new(Cell::new(false));
            let ident = id.to_owned();
            let section = section.to_owned();
            let k = key.to_owned();
            self.button(
                b,
                &format!("{}: {}", t("Запустить", "Launch"), model::safe(id)),
                move |w| {
                    if pending.get() {
                        return;
                    }
                    let (root, saved, draft) = {
                        let d = w.data.borrow();
                        let Some(l) = &d.loaded else { return };
                        (
                            l.root.clone(),
                            l.saved.clone(),
                            l.project.document().clone(),
                        )
                    };
                    pending.set(true);
                    let finished = pending.clone();
                    let mapped = surface.clone();
                    let id = ident.clone();
                    let sec = section.clone();
                    let key = k.clone();
                    let io = w.io;
                    let live = w.live();
                    w.say(t(
                        "Проверяю запись запуска активного поколения…",
                        "Checking the launcher against the active generation…",
                    ));
                    glib::spawn_future_local(async move {
                        let p = gio::spawn_blocking(move || {
                            (io.verify_desktop)(&root, &saved, &draft, &sec, &key, &id)
                        })
                        .await
                        .unwrap_or_else(|_| {
                            Err(t("Проверка прервана", "Check interrupted").into())
                        });
                        finished.set(false);
                        if !mapped.upgrade().is_some_and(|b| b.is_mapped()) {
                            return;
                        }
                        let Some(w) = live() else { return };
                        let result = p.and_then(|path| {
                            if !(io.recheck_desktop)(&path) {
                                return Err("Immutable desktop entry unavailable".into());
                            }
                            let a = gio_unix::DesktopAppInfo::from_filename(path)
                                .filter(|a| a.should_show())
                                .ok_or("Verified application is not available")?;
                            a.launch(&[], gio::AppLaunchContext::NONE)
                                .map_err(|e| e.to_string())
                        });
                        match result {
                            Ok(()) => w.say(t("Запрос запуска отправлен.", "Launch request sent.")),
                            Err(e) => w.say(&e),
                        }
                    });
                },
            );
        }
    }
    fn evidence_sheet(
        self: &Rc<Self>,
        k: &str,
        section: &str,
        after: Option<&Value>,
        before: Option<&Value>,
        r: &Value,
    ) {
        let dlg = gtk::Window::builder()
            .transient_for(&self.window)
            .modal(true)
            .default_height(440)
            .default_width(520)
            .title(k)
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        body.append(&text(&format!("{section} / {}", model::safe(k))));
        for (caption, value) in [
            (t("Исходная запись", "Saved record"), before),
            (t("В очереди", "Queued record"), after),
            (
                t("Сведения об установке", "Installation evidence"),
                (!r.is_null()).then_some(r),
            ),
        ] {
            if let Some(v) = value {
                let exp = gtk::Expander::new(Some(caption));
                let val = text(&format!("{v:#}"));
                val.set_selectable(true);
                exp.set_child(Some(&val));
                body.append(&exp);
            }
        }
        self.launch_controls(&body, section, k, r);
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .child(&body)
            .build();
        dlg.set_child(Some(&scroll));
        dlg.present();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn declaration_and_incomplete_evidence_never_imply_installation() {
        let d = json!({"applications":{"a":{"type":"package","channelOverride":"stable"},"b":{"type":"appimage"},"c":{"type":"local"}},"modules":{"tool":"value"}});
        assert_eq!(declarations(&d).len(), 5);
        let v = json!({"type":"package"});
        assert_eq!(
            status(Some(&v), Some(&v), &json!({"active":true}), "packages"),
            t("Требует проверки", "Needs verification")
        );
        assert_eq!(
            status(
                Some(&v),
                Some(&v),
                &json!({"active":true,"version":"1","configured_version":"1"}),
                "packages"
            ),
            t("Установлено", "Installed")
        );
        assert_eq!(
            status(Some(&v), None, &Value::Null, "packages"),
            t("В очереди: удаление", "Queued: remove")
        );
    }
}
