//! Draft-only configuration editing. Preview and privileged activation are distinct actions.
#[path = "literal_controls.rs"]
mod literal_controls;
#[path = "literal_demo.rs"]
mod literal_demo;
#[path = "nix_literals.rs"]
mod nix_literals;
#[path = "profile.rs"]
mod profile;

#[path = "editor_locale.rs"]
mod editor_locale;
#[path = "editor_presentation.rs"]
mod editor_presentation;
use super::{editor_client, system, widgets};
use editor_locale::Translator;
use editor_presentation::{Message, ReviewText};
use gtk::{glib, prelude::*};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

fn tr(ru: &'static str, en: &'static str) -> &'static str {
    if system::english() { en } else { ru }
}
fn area(edit: bool, height: i32) -> (gtk::TextView, gtk::ScrolledWindow) {
    let v = gtk::TextView::builder()
        .editable(edit)
        .cursor_visible(edit)
        .monospace(true)
        .wrap_mode(gtk::WrapMode::None)
        .left_margin(8)
        .right_margin(8)
        .top_margin(6)
        .bottom_margin(6)
        .build();
    let sc = gtk::ScrolledWindow::builder()
        .min_content_height(height)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .has_frame(true)
        .build();
    sc.set_child(Some(&v));
    (v, sc)
}
fn content(view: &gtk::TextView) -> String {
    let b = view.buffer();
    b.text(&b.start_iter(), &b.end_iter(), true).into()
}
fn selected(model: &gtk::DropDown) -> Option<String> {
    Some(
        model
            .selected_item()?
            .downcast::<gtk::StringObject>()
            .ok()?
            .string()
            .to_string(),
    )
}
#[derive(Default)]
struct Document {
    root: String,
    path: String,
    revision: String,
    original: String,
    token: Option<String>,
    pending: Option<(String, String)>,
}
struct Editor {
    profile: profile::Profile,
    root: gtk::Entry,
    host: gtk::Entry,
    files: gtk::DropDown,
    open: gtk::Button,
    load: gtk::Button,
    close: gtk::Button,
    recover: gtk::Button,
    undo: gtk::Button,
    preview: gtk::Button,
    apply: gtk::Button,
    source: gtk::TextView,
    diff: gtk::TextView,
    changes: gtk::Stack,
    status: gtk::Label,
    status_message: RefCell<Message>,
    review: RefCell<Option<ReviewText>>,
    translator: Translator,
    doc_name: gtk::Label,
    typed: literal_controls::Controls,
    doc: RefCell<Document>,
    busy: Cell<bool>,
    dirty: Cell<bool>,
    replacing: Cell<bool>,
}
impl Editor {
    fn status(&self, msg: impl Into<Message>) {
        let msg = msg.into();
        editor_client::announce(&self.status, msg.get(system::english()));
        self.status_message.replace(msg);
    }
    fn stage(&self, stage: &str) {
        self.status(Message::pair(
            editor_client::stage(stage, false),
            editor_client::stage(stage, true),
        ));
    }
    fn retranslate(&self) {
        // No unparenting, source buffer writes, validation, token invalidation or focus manipulation.
        self.translator.relabel();
        self.typed.retranslate();
        self.status
            .set_text(self.status_message.borrow().get(system::english()));
        if self.doc.borrow().path.is_empty() {
            self.doc_name
                .set_text(tr("Файл не выбран", "No file selected"));
        }
        if let Some(view) = self.review.borrow().as_ref() {
            let buffer = self.diff.buffer();
            let offset = buffer.iter_at_mark(&buffer.get_insert()).offset();
            buffer.set_text(&view.render(system::english()));
            buffer.place_cursor(&buffer.iter_at_offset(offset.min(buffer.char_count())));
        }
    }
    fn sync(&self) {
        let d = self.doc.borrow();
        let idle = !self.busy.get();
        let ws = !d.root.is_empty();
        let file = !d.path.is_empty();
        self.root
            .set_sensitive(idle && !ws && !self.profile.dirty());
        self.host.set_sensitive(idle && !ws);
        self.profile.sync(idle && !ws);
        self.open
            .set_sensitive(idle && !ws && !self.profile.dirty());
        self.close.set_sensitive(idle && ws);
        // Reserve the recovery action slot so a pending journal never reflows the form.
        self.recover.set_sensitive(idle && d.pending.is_some());
        self.files.set_sensitive(idle && ws);
        self.load.set_sensitive(
            idle && ws
                && d.pending.is_none()
                && !self.dirty.get()
                && selected(&self.files).is_some(),
        );
        self.source.set_editable(idle && file);
        self.typed
            .set_enabled(idle && file && d.path.ends_with(".nix"));
        self.undo.set_sensitive(idle && self.dirty.get());
        self.preview.set_sensitive(idle && self.dirty.get());
        self.apply
            .set_sensitive(idle && self.dirty.get() && d.token.is_some());
    }
    fn invalidate(&self) {
        self.doc.borrow_mut().token.take();
        self.review.borrow_mut().take();
        self.diff.buffer().set_text("");
        self.changes.set_visible_child_name("empty");
    }
    fn changed(&self) {
        if self.replacing.get() {
            return;
        }
        if !self.dirty.replace(true) || self.doc.borrow().token.is_some() {
            self.invalidate();
        }
        self.typed.stale();
        self.sync();
    }
    fn set_buffer(&self, text: &str) {
        self.replacing.set(true);
        self.source.buffer().set_text(text);
        self.replacing.set(false);
        self.dirty.set(false);
        self.invalidate();
        self.typed.reset();
    }
    fn set_files(&self, files: &[&str]) {
        self.files.set_model(Some(&gtk::StringList::new(files)));
        self.files.set_selected(if files.is_empty() {
            gtk::INVALID_LIST_POSITION
        } else {
            files.iter().position(|p| *p == "flake.nix").unwrap_or(0) as u32
        });
    }
    fn list(self: &Rc<Self>) {
        if self.busy.get() || !self.doc.borrow().root.is_empty() {
            return;
        }
        let root = self.root.text().to_string();
        let host = self.host.text().to_string();
        if !std::path::Path::new(&root).is_absolute() || host.trim().is_empty() {
            self.status(Message::pair(
                "Укажите полный путь к рабочей копии Git и имя системы.",
                "Enter the absolute path to the Git checkout and a host name.",
            ));
            return;
        }
        let s = self.clone();
        s.busy.set(true);
        s.sync();
        s.status(Message::pair(
            "Чтение списка файлов…",
            "Reading source files…",
        ));
        glib::spawn_future_local(async move {
            let r = editor_client::request(json!({"op":"list","root":root}), |m| s.stage(m))
                .await
                .and_then(|v| {
                    let items = v["files"].as_array().ok_or("Missing source file list")?;
                    let list = items
                        .iter()
                        .map(|x| x.as_str().ok_or("Invalid source file name"))
                        .collect::<Result<Vec<_>, _>>()?;
                    let pending = match v.get("pending") {
                        None | Some(Value::Null) => None,
                        Some(p) => Some((p["path"].as_str().ok_or("Missing recovery path")?.to_owned(),p["token"].as_str().ok_or("Missing recovery token")?.to_owned())),
                    };
                    { let mut d=s.doc.borrow_mut();d.root=root;d.pending=pending; }
                    s.set_files(&list);
                    s.status(Message::pair(format!("Доступно файлов: {}",list.len()),format!("Source files: {}",list.len())));
                    if s.doc.borrow().pending.is_some(){s.status(Message::pair("Обнаружена незавершённая операция. Перед редактированием проверьте восстановление файла.","An interrupted operation was found. Review file recovery before editing."));}
                    Ok(())
                });
            if let Err(e) = r {
                s.status(&e);
            }
            s.busy.set(false);
            s.sync();
        });
    }
    fn recover(self: &Rc<Self>, expected: String) {
        if self.busy.get() {
            return;
        }
        let (root, path, token) = {
            let d = self.doc.borrow();
            let Some((p, t)) = &d.pending else { return };
            (d.root.clone(), p.clone(), t.clone())
        };
        if expected != token {
            return;
        }
        self.busy.set(true);
        self.sync();
        let s = self.clone();
        glib::spawn_future_local(async move {
            let r = editor_client::request(
                json!({"op":"recover","root":root,"token":token,"confirmed":true}),
                |m| s.stage(m),
            )
            .await
            .and_then(|v| {
                if v["path"].as_str() != Some(path.as_str()) {
                    return Err("Unconfirmed recovery target".to_string());
                }
                let state = match v["state"].as_str() {
                    Some("restored") => Message::pair(
                        "Предыдущее содержимое файла восстановлено.",
                        "Previous file contents restored.",
                    ),
                    Some("kept") => Message::pair(
                        "Подтверждённое новое содержимое файла сохранено.",
                        "Confirmed new file contents retained.",
                    ),
                    Some("unchanged") => {
                        Message::pair("Файл не менялся.", "The file was unchanged.")
                    }
                    _ => return Err("Unrecognized recovery result".into()),
                };
                s.doc.borrow_mut().pending = None;
                s.status(state);
                Ok(())
            });
            if let Err(e) = r {
                s.status(&e);
            }
            s.busy.set(false);
            s.sync();
        });
    }
    fn read(self: &Rc<Self>, path: String) {
        if self.busy.replace(true) {
            return;
        }
        let root = self.doc.borrow().root.clone();
        self.sync();
        self.status(Message::pair("Чтение файла…", "Reading file…"));
        let s = self.clone();
        glib::spawn_future_local(async move {
            let r = editor_client::request(json!({"op":"read","root":root,"path":path}), |m| {
                s.stage(m)
            })
            .await
            .and_then(|v| {
                let raw = v["text"].as_str().ok_or("Missing source text")?;
                let revision = v["revision"].as_str().ok_or("Missing source revision")?;
                {
                    let mut d = s.doc.borrow_mut();
                    d.path = path.clone();
                    d.revision = revision.to_string();
                    d.original = raw.to_string();
                }
                s.set_buffer(raw);
                s.doc_name.set_text(&path);
                s.status(Message::pair(
                    "Черновик открыт. Система не изменена.",
                    "Draft opened. The system has not changed.",
                ));
                Ok(())
            });
            if let Err(e) = r {
                s.status(&e);
            }
            s.busy.set(false);
            s.sync();
        });
    }
    fn discard(&self) {
        let original = self.doc.borrow().original.clone();
        self.set_buffer(&original);
        self.sync();
        self.status(Message::pair("Черновик сброшен.", "Draft discarded."));
    }
    fn close(&self) {
        self.doc.replace(Document::default());
        self.set_buffer("");
        self.set_files(&[]);
        self.doc_name
            .set_text(tr("Файл не выбран", "No file selected"));
        self.status(Message::pair("Рабочая копия закрыта.", "Checkout closed."));
        self.sync();
    }
    fn body(&self, op: &str) -> Value {
        let d = self.doc.borrow();
        json!({"op":op,"root":d.root,"path":d.path,"host":self.host.text().as_str(),"revision":d.revision,"text":content(&self.source)})
    }
    fn preview(self: &Rc<Self>) {
        if self.busy.get() || !self.dirty.get() {
            return;
        }
        let req = self.body("preview");
        if req.get("text").and_then(Value::as_str) == Some(self.doc.borrow().original.as_str()) {
            self.discard();
            return;
        }
        self.busy.set(true);
        self.invalidate();
        self.sync();
        self.status(Message::pair(
            "Подготовка различий…",
            "Preparing source diff…",
        ));
        let s = self.clone();
        glib::spawn_future_local(async move {
            let r = editor_client::request(req, |m| s.stage(m))
                .await
                .and_then(|v| {
                    let diff = v["diff"].as_str().ok_or("Missing preview diff")?;
                    let token = v["token"]
                        .as_str()
                        .filter(|v| !v.is_empty())
                        .ok_or("Missing preview token")?;
                    let paths=v["included_changes"].as_array().ok_or("Missing effective change list")?
                        .iter().map(|p|p.as_str().ok_or("Invalid effective path")).collect::<Result<Vec<_>,_>>()?;
                    if !paths.contains(&s.doc.borrow().path.as_str()) || v["store_warning"].as_str().is_none(){
                        return Err(tr("Снимок не содержит подтверждения состава изменений. Пересборка отключена.","The effective changes were not confirmed. Rebuild is disabled.").into());
                    }
                    let review=ReviewText{raw:diff.into(),paths:paths.into_iter().map(str::to_owned).collect(),
                        running:v["current_generation"].as_str().map(str::to_owned),boot:v["boot_generation"].as_str().map(str::to_owned)};
                    s.diff.buffer().set_text(&review.render(system::english()));
                    s.review.replace(Some(review));
                    s.doc.borrow_mut().token = Some(token.into());
                    let animate =
                        gtk::Settings::default().is_some_and(|g| g.is_gtk_enable_animations());
                    s.changes
                        .set_transition_duration(if animate { 140 } else { 0 });
                    s.changes.set_visible_child_name("diff");
                    s.status(Message::pair(
                        "Различия готовы. Пересборка ещё не запущена.",
                        "Review the diff. No rebuild has started.",
                    ));
                    Ok(())
                });
            if let Err(e) = r {
                s.status(&e);
            }
            s.busy.set(false);
            s.sync();
        });
    }
    fn apply(self: &Rc<Self>) {
        if self.busy.get() || !self.dirty.get() {
            return;
        }
        let Some(token) = self.doc.borrow().token.clone() else {
            return;
        };
        let mut req = self.body("apply");
        req["token"] = json!(token);
        req["confirmed"] = Value::Bool(true);
        self.busy.set(true);
        self.sync();
        self.status(Message::pair(
            "Запущена проверка. Следите за этапами ниже.",
            "Validation started. Progress appears below.",
        ));
        let s = self.clone();
        glib::spawn_future_local(async move {
            let r = editor_client::request(req, |m| s.stage(m)).await.and_then(|v|{
                let d=s.doc.borrow();
                let activated=v["activated"].as_bool()==Some(true);
                let current=v["activated"].as_bool()==Some(false) && v["already_active"].as_bool()==Some(true);
                if (!activated && !current) || v["path"].as_str()!=Some(d.path.as_str()) || v["revision"].as_str().is_none() {
                    return Err(tr("Активное поколение не подтверждено. Проверьте состояние системы и перечитайте рабочую копию.","Activation was not confirmed. Inspect the active generation and reopen the checkout.").into());
                } Ok(activated)
            });
            s.invalidate();
            let activated = match r {
                Ok(activated) => activated,
                Err(e) => {
                    s.busy.set(false);
                    s.sync();
                    s.status(&e);
                    return;
                }
            };
            let (root, path) = {
                let d = s.doc.borrow();
                (d.root.clone(), d.path.clone())
            };
            // Re-read the actual persisted revision; never invent it from local buffer contents.
            let r =
                editor_client::request(json!({"op":"read","root":root,"path":path}), |_| {}).await;
            match r {
                Ok(v) if v["text"].is_string() && v["revision"].is_string() => {
                    let text = v["text"].as_str().unwrap_or_default();
                    {
                        let mut d = s.doc.borrow_mut();
                        d.original = text.to_string();
                        d.revision = v["revision"].as_str().unwrap_or_default().into();
                    }
                    s.set_buffer(text);
                    s.status(if activated {Message::pair("Пересобранное поколение активировано. Файл перечитан.","The rebuilt generation is active. The source file has been reloaded.")}
                        else {Message::pair("Файл сохранён. Нужное поколение уже было активным; переключения не было.","File saved. The requested generation was already active; no switch was performed.")});
                }
                other => {
                    s.doc.borrow_mut().path.clear();
                    s.dirty.set(false);
                    s.typed.reset();
                    let error = other.err().unwrap_or_else(|| "Invalid read reply".into());
                    s.status(Message::pair(format!("Изменения применены, но файл не перечитан. Откройте его снова: {error}"),
                        format!("Changes applied, but the file could not be reloaded. Reopen it: {error}")));
                }
            }
            s.busy.set(false);
            s.sync();
        });
    }
}
pub(super) fn panel(center: &Rc<crate::Center>) -> gtk::Box {
    let mut locale = Translator::default();
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 8);
    box_.append(&locale.text("Выберите /etc/nixos или свою доверенную копию NIXOS-CONFIG. Нажмите «Загрузить настройки», чтобы открыть параметры системы.", "Choose /etc/nixos or a trusted NIXOS-CONFIG checkout. Select Load preferences to open system settings.", "mosaic-muted"));
    let root = gtk::Entry::new();
    root.set_text(&profile::initial());
    let host = gtk::Entry::new();
    host.set_text("nixos");
    locale.accessible(
        &root,
        "Рабочая копия Git (полный путь)",
        "Git checkout (absolute path)",
    );
    locale.append_name(&box_, "Папка конфигурации", "Configuration folder", &root);
    let choose = locale.button("Выбрать папку…", "Choose folder…");
    let entry = root.clone();
    choose.connect_clicked(move |b| {
        let Some(w) = b.root().and_then(|r| r.downcast::<gtk::Window>().ok()) else {
            return;
        };
        let dialog = gtk::FileDialog::builder()
            .title(tr(
                "Выберите доверенную рабочую копию Git",
                "Choose a trusted Git checkout",
            ))
            .build();
        let entry = entry.clone();
        glib::spawn_future_local(async move {
            if let Ok(folder) = dialog.select_folder_future(Some(&w)).await
                && entry.is_sensitive()
                && let Some(path) = folder.path()
                && let Some(path) = path.to_str()
            {
                entry.set_text(path);
            }
        });
    });
    root.bind_property("sensitive", &choose, "sensitive")
        .sync_create()
        .build();
    box_.append(&choose);
    let profile = profile::Profile::new(center, &box_, &mut locale);
    let advanced = gtk::Expander::new(None);
    locale.bind(
        &advanced,
        "Дополнительно · исходники Git",
        "Advanced · Git sources",
        |w, s| w.set_label(Some(s)),
    );
    let page = box_;
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 8);
    advanced.set_child(Some(&box_));
    page.append(&advanced);
    locale.append_name(&box_, "Имя системы во flake", "Flake host name", &host);
    let open = locale.button("Открыть конфигурацию", "Open configuration");
    box_.append(&open);
    let files = gtk::DropDown::from_strings(&[]);
    files.set_enable_search(true);
    locale.accessible(&files, "Поиск по исходным файлам", "Search source files");
    locale.append_name(
        &box_,
        "Поиск по исходным файлам",
        "Search source files",
        &files,
    );
    let load = locale.button("Открыть выбранный файл", "Open selected file");
    box_.append(&load);
    let doc_name = widgets::text(tr("Файл не выбран", "No file selected"), "heading");
    doc_name.set_selectable(true);
    box_.append(&doc_name);
    let (source, source_scroll) = area(true, 188);
    locale.accessible(
        &source,
        "Редактируемый исходный текст",
        "Editable source text",
    );
    let typed = literal_controls::Controls::new(&source, &mut locale);
    box_.append(&typed.widget);
    locale.append_name(&box_, "Исходный текст", "Source text", &source_scroll);
    let undo = locale.button("Сбросить черновик", "Discard draft");
    box_.append(&undo);
    let preview = locale.button("Сравнить с сохранённым файлом", "Preview changes");
    box_.append(&preview);
    let changes = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .transition_duration(0)
        .vhomogeneous(true)
        .hhomogeneous(true)
        .build();
    let empty = locale.text("Здесь появятся добавленные и удалённые строки. Для системных параметров это сравнение исходников, а не имитация работы оборудования.", "Added and removed lines will appear here. For system settings this is a source comparison; hardware behaviour is not simulated.", "mosaic-muted");
    let (diff, diff_scroll) = area(false, 132);
    locale.accessible(
        &diff,
        "Различия: удалённые и добавленные строки",
        "Diff: removed and added lines",
    );
    changes.add_named(&empty, Some("empty"));
    changes.add_named(&diff_scroll, Some("diff"));
    changes.set_visible_child_name("empty");
    box_.append(&changes);
    let apply = locale.button("Пересобрать и применить…", "Rebuild and apply…");
    apply.add_css_class("suggested-action");
    box_.append(&apply);
    let recover = locale.button("Восстановление исходного файла…", "Recover source file…");
    box_.append(&recover);
    let close = locale.button("Закрыть рабочую копию", "Close checkout");
    box_.append(&close);
    let status = widgets::text("", "mosaic-muted");
    status.set_selectable(true);
    let status_scroll = gtk::ScrolledWindow::builder()
        .min_content_height(60)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .build();
    status_scroll.set_child(Some(&status));
    box_.append(&status_scroll);
    let box_ = page;
    let s = Rc::new(Editor {
        profile,
        root,
        host,
        files,
        open,
        load,
        close,
        recover,
        undo,
        preview,
        apply,
        source,
        diff,
        changes,
        status,
        status_message: Default::default(),
        review: Default::default(),
        translator: locale,
        doc_name,
        typed,
        doc: Default::default(),
        busy: Cell::new(false),
        dirty: Cell::new(false),
        replacing: Cell::new(false),
    });
    s.wire_profile();
    let weak = Rc::downgrade(&s);
    s.recover.connect_clicked(move|b|{
        let Some(s)=weak.upgrade() else{return};
        let Some((path,token))=s.doc.borrow().pending.clone() else{return};
        let Some(w)=b.root().and_then(|r|r.downcast::<gtk::Window>().ok()) else{return};
        let info=format!("{}: {path}\n{}",tr("Файл","File"),tr("Помощник сверит файл с активным поколением и при необходимости восстановит его исходный текст. NixOS не переключается. При несовпадении операция остановится.","The helper compares the source with the active generation and restores its previous text if needed. This does not switch NixOS. Ambiguous changes are refused."));
        widgets::confirm(&w,tr("Проверить и восстановить файл?","Check and recover this file?"),&info,tr("Отмена","Cancel"),tr("Проверить и восстановить","Check and recover"),move ||s.recover(token));
    });
    let weak = Rc::downgrade(&s);
    s.source.buffer().connect_changed(move |_| {
        if let Some(s) = weak.upgrade() {
            s.changed();
        }
    });
    let weak = Rc::downgrade(&s);
    s.open.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            s.list();
        }
    });
    let weak = Rc::downgrade(&s);
    s.files.connect_selected_notify(move |_| {
        if let Some(s) = weak.upgrade() {
            s.sync();
        }
    });
    let weak = Rc::downgrade(&s);
    s.load.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade()
            && !s.dirty.get()
            && let Some(path) = selected(&s.files)
        {
            s.read(path);
        }
    });
    let weak = Rc::downgrade(&s);
    s.preview.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            s.preview();
        }
    });
    let weak = Rc::downgrade(&s);
    s.apply.connect_clicked(move |b|{
        let Some(s)=weak.upgrade() else{return};
        let Some(w)=b.root().and_then(|r|r.downcast::<gtk::Window>().ok()) else{return};
        let detail=format!("{}\n{} · {}\n{}",
            tr("Эта операция изменит файл в рабочей копии и запросит обычные системные полномочия для активации. Материалы сборки в Nix store могут читать другие пользователи. Не включайте пароли, токены или закрытые ключи.","This changes the checkout file and requests normal system authorization to activate it. Build inputs in the Nix store may be readable by other users. Never include passwords, tokens or private keys."),
            s.doc.borrow().path,s.host.text(),tr("Все включённые изменения перечислены в сравнении. Не продолжайте при незнакомых изменениях.","Review every included change. Do not continue with unfamiliar changes."));
        // Bind the accepted dialog to this exact preview, not any later edit.
        let token=s.doc.borrow().token.clone(); if token.is_none(){return}
        widgets::confirm(&w,tr("Применить изменения NixOS?","Apply NixOS changes?"),&detail,tr("Отмена","Cancel"),tr("Пересобрать и применить","Rebuild and apply"),move ||{
            if s.doc.borrow().token==token {s.apply();}
        });
    });
    for (b, closing) in [(&s.undo, false), (&s.close, true)] {
        let weak = Rc::downgrade(&s);
        b.connect_clicked(move |b| {
            let Some(s) = weak.upgrade() else { return };
            let pending = s.dirty.get();
            let action = move || if closing { s.close() } else { s.discard() };
            if pending {
                if let Some(w) = b.root().and_then(|r| r.downcast::<gtk::Window>().ok()) {
                    widgets::confirm(
                        &w,
                        tr(
                            "Сбросить несохранённые изменения?",
                            "Discard unsaved changes?",
                        ),
                        tr(
                            "Файл на диске не изменится.",
                            "The file on disk will not change.",
                        ),
                        tr("Отмена", "Cancel"),
                        tr("Сбросить", "Discard"),
                        action,
                    );
                }
            } else {
                action();
            }
        });
    }
    // A cached page may be temporarily unparented; its draft still belongs to this window.
    let wired = Cell::new(false);
    let weak = Rc::downgrade(&s);
    box_.connect_map(move |p| {
        if wired.get() {
            return;
        }
        let Some(w) = p.root().and_then(|r| r.downcast::<gtk::Window>().ok()) else {
            return;
        };
        wired.set(true);
        let weak = weak.clone();
        w.connect_close_request(move |w| {
            let Some(s) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if s.busy.get() {
                let message=Message::pair("Дождитесь завершения операции перед выходом.","Wait for the operation to finish before closing.");
                let message=message.get(system::english());
                s.status(message);
                let dialog=gtk::AlertDialog::builder().message(message)
                    .detail(tr("Откройте страницу конфигурации, чтобы увидеть ход операции. Закрытие окна не должно прерывать пересборку.","Open the configuration page to see progress. Closing the window must not interrupt a rebuild."))
                    .modal(true).buttons([tr("Понятно","OK")]).default_button(0).cancel_button(0).build();
                dialog.show(Some(w));
                return glib::Propagation::Stop;
            }
            if !s.dirty.get() && !s.profile.dirty() {
                return glib::Propagation::Proceed;
            }
            let window = w.downgrade();
            widgets::confirm(
                w,
                tr("Закрыть без сохранения?", "Close without saving?"),
                tr(
                    "Черновик NixOS содержит несохранённые изменения.",
                    "The NixOS draft has unsaved changes.",
                ),
                tr("Отмена", "Cancel"),
                tr("Сбросить и закрыть", "Discard and close"),
                move || {
                    s.profile.clear();
                    s.discard();
                    if let Some(w) = window.upgrade() {
                        w.close();
                    }
                },
            );
            glib::Propagation::Stop
        });
    });
    let weak = Rc::downgrade(&s);
    mosaic_design::on_language_changed(move || {
        if let Some(s) = weak.upgrade() {
            s.retranslate();
        }
    });
    s.sync();
    // Signal owns the controller until the page is destroyed, not per map/unmap.
    box_.connect_destroy(move |_| {
        let _ = &s;
    });
    box_
}
