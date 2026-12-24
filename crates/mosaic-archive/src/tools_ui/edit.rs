use super::*;
pub(super) fn open(parent: &gtk::Window, session: w::EditSession) {
    let s = Arc::new(session);
    let win = gtk::Window::builder()
        .transient_for(parent)
        .title(t("Редактирование файла", "Edit archive member"))
        .default_width(670)
        .default_height(530)
        .build();
    win.add_css_class("archive-dialog");
    crate::dialogs::escape_closes(&win);
    if let Some(app) = parent.application() {
        win.set_application(Some(&app))
    }
    let body = gtk::Box::new(gtk::Orientation::Vertical, 7);
    body.set_margin_top(12);
    body.set_margin_bottom(12);
    body.set_margin_start(12);
    body.set_margin_end(12);
    body.append(&note(&format!(
        "{} · {}",
        s.member,
        t(
            "Изменения попадут в ZIP только после подтверждения.",
            "Changes are not written to the ZIP until confirmed."
        )
    )));
    let text = gtk::TextView::builder()
        .monospace(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .vexpand(true)
        .build();
    let buf = text.buffer();
    buf.set_text(&s.original_text);
    text.update_property(&[gtk::accessible::Property::Label(t(
        "Редактируемый текст",
        "Editable text",
    ))]);
    body.append(
        &gtk::ScrolledWindow::builder()
            .vexpand(true)
            .child(&text)
            .build(),
    );
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let ext = button(
        &controls,
        t("В текстовом редакторе", "External text editor"),
    );
    let save = button(&controls, t("Обновить ZIP…", "Update ZIP…"));
    body.append(&controls);
    let status = note(&format!(
        "{}: {}",
        t("Рабочая копия", "Working copy"),
        s.file.display()
    ));
    body.append(&status);
    let monitor = gio::File::for_path(s.file.parent().unwrap_or(Path::new("/")))
        .monitor_directory(gio::FileMonitorFlags::NONE, None::<&gio::Cancellable>)
        .ok();
    if let Some(mon) = &monitor {
        let status = status.clone();
        let file = s.file.clone();
        mon.connect_changed(move |_, f, _, _| {
            if f.path().as_deref() == Some(&file) {
                status.set_label(&format!(
                    "{}: {}",
                    t("Рабочий файл изменён", "Working file changed"),
                    file.display()
                ))
            }
        });
    }
    let se = s.clone();
    let st = status.clone();
    let view = text.clone();
    let bf = buf.clone();
    ext.connect_clicked(move|b|{
 let value=bf.text(&bf.start_iter(),&bf.end_iter(),false);let result=se.write_text(&value).and_then(|_|{
 let app=gio::AppInfo::default_for_type("text/plain",false).ok_or_else(||io::Error::other(t("Текстовый редактор не назначен","No plain-text editor is configured")))?;
 app.launch(&[gio::File::for_path(&se.file)],None::<&gio::AppLaunchContext>).map_err(io::Error::other)
 });match result{Ok(())=>{se.external.store(true,Ordering::Relaxed);view.set_editable(false);b.set_sensitive(false);st.set_label(&format!("{}: {}",t("Сохраните изменения в редакторе и нажмите «Обновить ZIP». Копия сохранится","Save in the editor then select Update ZIP. Working copy will be retained"),se.file.display()));},Err(e)=>st.set_label(&e.to_string())}
 });
    let se = s.clone();
    let st = status.clone();
    let par = win.clone();
    let tx = text.clone();
    let bf = buf.clone();
    save.connect_clicked(move|b|{
 let dlg=gtk::AlertDialog::builder().message(t("Заменить файл в архиве?","Replace the member in this archive?"))
 .detail(t("ZIP будет пересобран во временный файл. Конфликт или ошибка сохранят рабочую копию.","The ZIP will be rebuilt in a temporary file. Conflicts or errors preserve the working copy."))
 .buttons([t("Отмена","Cancel"),t("Обновить","Update")]).cancel_button(0).default_button(0).build();
 let s=se.clone();let st=st.clone();let win=par.clone();let b=b.clone();let external=s.external.load(Ordering::Relaxed);
 let value=if external{None}else{Some(bf.text(&bf.start_iter(),&bf.end_iter(),false).to_string())};let tx=tx.clone();
 glib::spawn_future_local(async move{if dlg.choose_future(Some(&win)).await!=Ok(1){return}
 b.set_sensitive(false);tx.set_editable(false);let (send,recv)=async_channel::bounded(1);
 std::thread::spawn(move||{let res=(||{if let Some(v)=value{s.write_text(&v)?}s.save(&AtomicBool::new(false))})();let _=send.send_blocking(res);});
 match recv.recv().await{Ok(Ok(()))=>{st.set_label(t("Файл в архиве обновлён.","Archive member updated."));win.close()},Ok(Err(e))=>{st.set_label(&e.to_string());b.set_sensitive(true);tx.set_editable(!external)},Err(_)=>st.set_label(t("Операция прервана","Operation interrupted"))}
 });
 });
    let ss = s.clone();
    let closing_status = status.clone();
    win.connect_close_request(move |_| {
        let _ = &monitor;
        if !ss.external.load(Ordering::Relaxed) {
            let value = buf.text(&buf.start_iter(), &buf.end_iter(), false);
            if value.as_str() != ss.original_text
                && let Err(e) = ss.write_text(&value)
            {
                closing_status.set_label(&format!(
                    "{}: {e}",
                    t(
                        "Сохраните текст перед закрытием",
                        "Save your text before closing"
                    )
                ));
                return glib::Propagation::Stop;
            }
        }
        glib::Propagation::Proceed
    });
    win.set_child(Some(&body));
    win.present();
}
