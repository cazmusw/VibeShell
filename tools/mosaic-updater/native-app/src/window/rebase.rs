use super::*;
use mosaic_updater_core::project::{Choice, Project};
use mosaic_updater_storage::project_files::{read_lock, read_manifest};
use std::collections::BTreeMap;
type Answers = BTreeMap<Vec<String>, Choice>;
struct ConflictField {
    path: Vec<String>,
    mine: Option<Value>,
    disk: Option<Value>,
}
struct Recheck {
    raw: Vec<u8>,
    fields: Vec<ConflictField>,
}
fn at<'a>(v: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(v, |o, k| o.get(k))
}
impl Window {
    pub(super) fn reload_queue(self: &Rc<Self>) {
        self.rebase(None, Answers::new());
    }
    fn rebase(self: &Rc<Self>, expected: Option<Vec<u8>>, answers: Answers) {
        self.project_job(move|l,state|{
            if !matches!(l.recovery,model::Recovery::None){return Err(t("Сначала проверьте предыдущий черновик.","Review the previous draft first.").into())}
            let raw=read_manifest(&l.root).map_err(|e|e.to_string())?;
            if read_lock(&l.root).map_err(|e|e.to_string())?!=l.lock{return Err(t("Закреплённые источники изменились. Откройте проект заново.","Pinned sources changed. Reopen the project.").into())}
            if expected.as_ref().is_some_and(|v|v!=&raw){return Err(t("Файл снова изменился; обновите сравнение.","The file changed again; repeat the comparison.").into())}
            let from=Project::parse(&raw)?;
            match l.project.rebase(&raw,&answers){
                Ok(())=>{
                    l.checked=None;l.saved=from.document().clone();
                    let draft=if l.project.changes().is_empty(){ // Preserve unrelated recovery records; no automatic deletion.
                        Ok(())
                    }else{crate::project_workflow::persist_draft(&l.root,state,&l.project)};
                    Ok((None,draft))
                }
                Err(conflicts) if !conflicts.paths.is_empty()=>{
                    let fields=conflicts.paths.into_iter().map(|path|ConflictField{mine:at(l.project.document(),&path).cloned(),disk:at(from.document(),&path).cloned(),path}).collect();
                    Ok((Some(Recheck{raw,fields}),Ok(())))
                }
                Err(e)=>Err(e.message),
            }
        },|w,(report,draft)|match (report,draft){
            (Some(report),_)=>w.conflict_sheet(report),
            (None,Ok(()))=>{w.data.borrow_mut().inventory=None;w.say(t("Очередь согласована с текущим файлом. На диск ничего не записано.","Queue reconciled with the current project file. No project file was written."));},
            (None,Err(e))=>w.say(&format!("{}: {e}",t("Очередь согласована, но не удалось обновить черновик","Queue reconciled, but the private draft could not be updated"))),
        });
    }
    fn conflict_sheet(self: &Rc<Self>, report: Recheck) {
        let dlg = gtk::Window::builder()
            .transient_for(&self.window)
            .modal(true)
            .default_height(440)
            .default_width(620)
            .title(t("Конфликт изменений", "Conflicting changes"))
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let shell = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .child(&body)
            .build();
        shell.append(&scroll);
        body.append(&text(t("Выберите значение для каждого конфликта. Файл останется неизменным, пока вы отдельно не подтвердите сохранение.","Choose a value for every conflict. The file remains unchanged until a separate save confirmation.")));
        let mut edits = vec![];
        for c in report.fields {
            let path = model::safe(&c.path.join(" / "));
            let exp = gtk::Expander::new(Some(&path));
            let fmt = |v: &Option<Value>| {
                v.as_ref()
                    .map(|v| format!("{v:#}"))
                    .unwrap_or_else(|| "∅".into())
            };
            let val = text(&format!(
                "{}: {}\n{}: {}",
                t("В очереди", "Queue"),
                fmt(&c.mine),
                t("На диске", "Disk"),
                fmt(&c.disk)
            ));
            val.set_selectable(true);
            exp.set_child(Some(&val));
            body.append(&exp);
            let d = gtk::DropDown::from_strings(&[
                t("Выберите значение", "Choose a value"),
                t("Оставить из очереди", "Keep queued value"),
                t("Взять с диска", "Use disk value"),
            ]);
            d.update_property(&[gtk::accessible::Property::Label(&path)]);
            body.append(&d);
            edits.push((c.path, d));
        }
        let cancel = gtk::Button::with_label(t("Отмена", "Cancel"));
        let cb = dlg.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(d) = cb.upgrade() {
                d.close()
            }
        });
        shell.append(&cancel);
        let cb = dlg.downgrade();
        let raw = report.raw;
        self.button(
            &shell,
            t("Согласовать очередь", "Reconcile queue"),
            move |w| {
                let mut answers = Answers::new();
                for (p, d) in &edits {
                    let c = match d.selected() {
                        1 => Choice::Mine,
                        2 => Choice::Disk,
                        _ => {
                            w.say(t(
                                "Требуется выбор по каждому полю.",
                                "Choose a value for every field.",
                            ));
                            d.grab_focus();
                            return;
                        }
                    };
                    answers.insert(p.clone(), c);
                }
                if let Some(d) = cb.upgrade() {
                    d.close()
                }
                w.rebase(Some(raw.clone()), answers);
            },
        );
        dlg.set_child(Some(&shell));
        dlg.set_default_widget(Some(&cancel));
        dlg.present();
        cancel.grab_focus();
    }
}
