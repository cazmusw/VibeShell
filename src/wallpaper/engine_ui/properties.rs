use super::super::engine::properties::{self as prop, Kind, Schema, Values};
use super::*;
use serde_json::Value;
type Changed = Rc<dyn Fn(String, Value)>;

struct Form {
    window: glib::WeakRef<gtk::Window>,
    list: gtk::Box,
    status: gtk::Label,
    draft: RefCell<Values>,
    history: RefCell<Vec<Values>>,
    defs: Schema,
    manifest: PathBuf,
    output: Option<String>,
    conditions: RefCell<Vec<(gtk::Widget, String)>>,
    applying: Cell<bool>,
}
impl Form {
    fn push(&self, previous: Values) {
        let mut h = self.history.borrow_mut();
        if h.len() >= 24 {
            h.remove(0);
        }
        h.push(previous);
    }
    fn change(&self, key: String, value: Value) {
        if self.applying.get() || self.draft.borrow().get(&key) == Some(&value) {
            return;
        }
        self.push(self.draft.borrow().clone());
        self.draft.borrow_mut().insert(key, value);
        self.visibility();
    }
    fn visibility(&self) {
        let map = self.draft.borrow();
        for (w, condition) in self.conditions.borrow().iter() {
            let show = prop::visible(condition, &map);
            w.set_visible(show.unwrap_or(true));
            if show.is_none() {
                w.set_tooltip_text(Some(t(
                    "Условие проекта не поддерживается; поле показано.",
                    "Project condition unsupported; field shown.",
                )));
            }
        }
    }
    fn replace(self: &Rc<Self>, new: Values) {
        self.push(self.draft.replace(new));
        self.draw();
    }
    fn draw(self: &Rc<Self>) {
        while let Some(w) = self.list.first_child() {
            self.list.remove(&w)
        }
        self.conditions.borrow_mut().clear();
        let mut group: Option<gtk::Box> = None;
        let draft = self.draft.borrow();
        for f in &self.defs.fields {
            if let Kind::End = f.kind {
                group = None;
                continue;
            }
            if let Kind::Group = f.kind {
                let exp = gtk::Expander::new(Some(&f.label));
                let box_ = gtk::Box::new(gtk::Orientation::Vertical, 5);
                exp.set_child(Some(&box_));
                self.list.append(&exp);
                self.conditions
                    .borrow_mut()
                    .push((exp.upcast(), f.condition.clone()));
                group = Some(box_);
                continue;
            }
            let line = gtk::Box::new(gtk::Orientation::Vertical, 3);
            let name = note(&f.label);
            name.add_css_class("mosaic-section-title");
            line.append(&name);
            let weak = Rc::downgrade(self);
            let change: Changed = Rc::new(move |k, v| {
                if let Some(form) = weak.upgrade() {
                    form.change(k, v)
                }
            });
            let k = f.key.clone();
            let val = draft.get(&k).unwrap_or(&Value::Null);
            match &f.kind {
                Kind::Bool => {
                    let checker = gtk::CheckButton::with_label(&f.label);
                    name.set_visible(false);
                    checker.set_active(val.as_bool().unwrap_or_default());
                    checker.connect_toggled(move |b| change(k.clone(), Value::Bool(b.is_active())));
                    line.append(&checker);
                }
                Kind::Range {
                    min,
                    max,
                    step,
                    digits,
                } => {
                    let spin = gtk::SpinButton::with_range(*min, *max, *step);
                    spin.set_digits(*digits);
                    spin.set_value(val.as_f64().unwrap_or(*min));
                    spin.set_tooltip_text(Some(&f.label));
                    name.set_mnemonic_widget(Some(&spin));
                    spin.set_snap_to_ticks(true);
                    spin.connect_value_changed(move |b| change(k.clone(), Value::from(b.value())));
                    line.append(&spin);
                }
                Kind::Color => {
                    let color = gtk::ColorDialog::builder().with_alpha(false).build();
                    let b = gtk::ColorDialogButton::new(Some(color));
                    let c = val.as_str().and_then(prop::color).unwrap_or([0.; 3]);
                    b.set_rgba(&gtk::gdk::RGBA::new(
                        c[0] as f32,
                        c[1] as f32,
                        c[2] as f32,
                        1.,
                    ));
                    b.set_tooltip_text(Some(&f.label));
                    name.set_mnemonic_widget(Some(&b));
                    b.connect_rgba_notify(move |b| {
                        let c = b.rgba();
                        change(
                            k.clone(),
                            Value::from(format!("{:.6} {:.6} {:.6}", c.red(), c.green(), c.blue())),
                        )
                    });
                    line.append(&b);
                }
                Kind::Choices(options) => {
                    let labels: Vec<_> = options.iter().map(|(s, _)| s.as_str()).collect();
                    let picker = gtk::DropDown::from_strings(&labels);
                    name.set_mnemonic_widget(Some(&picker));
                    if let Some(i) = options.iter().position(|(_, v)| v == val) {
                        picker.set_selected(i as u32)
                    }
                    let opts = options.clone();
                    picker.connect_selected_notify(move |b| {
                        if let Some((_, v)) = opts.get(b.selected() as usize) {
                            change(k.clone(), v.clone())
                        }
                    });
                    line.append(&picker);
                }
                Kind::Text => {
                    let entry = gtk::Entry::new();
                    entry.set_max_length(2048);
                    entry.set_text(val.as_str().unwrap_or(""));
                    name.set_mnemonic_widget(Some(&entry));
                    entry.connect_changed(move |b| {
                        change(k.clone(), Value::String(b.text().to_string()))
                    });
                    line.append(&entry);
                }
                Kind::File => {
                    let path = val.as_str().unwrap_or("");
                    let label = note(path);
                    line.append(&label);
                    let b = action(t(
                        "Выбрать медиафайл проекта…",
                        "Choose media from project…",
                    ));
                    name.set_mnemonic_widget(Some(&b));
                    let parent = self.manifest.parent().unwrap().to_path_buf();
                    b.connect_clicked(move |anchor| {
                        let (parent, change, k, label) =
                            (parent.clone(), change.clone(), k.clone(), label.clone());
                        let anchor = anchor.clone().upcast();
                        glib::spawn_future_local(async move {
                            match super::super::ui::pick_file(
                                anchor,
                                t("Медиафайл проекта", "Project media"),
                                t("Медиа", "Media"),
                                &[
                                    "png", "jpg", "jpeg", "webp", "gif", "mp4", "webm", "mkv",
                                    "avif",
                                ],
                            )
                            .await
                            {
                                Ok(Some(path)) => match path.canonicalize().ok().and_then(|p| {
                                    p.strip_prefix(&parent)
                                        .ok()
                                        .and_then(|p| p.to_str().map(String::from))
                                }) {
                                    Some(rel) => {
                                        label.set_text(&rel);
                                        change(k, Value::String(rel));
                                    }
                                    None => label.set_text(t(
                                        "Выберите файл внутри каталога проекта.",
                                        "Choose a file inside the project directory.",
                                    )),
                                },
                                Err(e) => label.set_text(&e),
                                Ok(None) => (),
                            }
                        });
                    });
                    line.append(&b);
                }
                Kind::Unsupported(reason) => line.append(&note(&format!(
                    "{}: {reason}",
                    t("Тип не поддерживается", "Unsupported property type")
                ))),
                Kind::Group | Kind::End => (),
            }
            self.conditions
                .borrow_mut()
                .push((line.clone().upcast(), f.condition.clone()));
            group.as_ref().unwrap_or(&self.list).append(&line);
        }
        drop(draft);
        self.visibility();
    }
}
pub(super) fn open(
    parent: &gtk::Window,
    manifest: PathBuf,
    output: Option<String>,
    outputs: &[String],
) {
    let locale = t("ru-ru", "en-us");
    let (defs, values) = match prop::schema(&manifest, locale)
        .and_then(|s| Ok((s, prop::effective_for(&manifest, output.as_deref())?)))
    {
        Ok(pair) => pair,
        Err(e) => {
            gtk::AlertDialog::builder()
                .message(t(
                    "Не удалось открыть свойства",
                    "Could not open properties",
                ))
                .detail(e.to_string())
                .build()
                .show(Some(parent));
            return;
        }
    };
    let w = gtk::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .default_width(510)
        .default_height(530)
        .title(t("Свойства проекта", "Project properties"))
        .build();
    w.add_css_class("mosaic-surface");
    w.add_css_class("mosaic-settings");
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    pad(&body, 12);
    w.set_child(Some(&body));
    body.append(&note(&format!(
        "{}: {}",
        t("Редактируется монитор", "Editing display"),
        output
            .as_deref()
            .unwrap_or(t("Общие свойства", "Shared properties"))
    )));
    let list = gtk::Box::new(gtk::Orientation::Vertical, 9);
    body.append(&scroller(&list));
    let bar = actions();
    body.append(&bar);
    let status = note(t(
        "Изменения вступят в силу после применения.",
        "Changes take effect when applied.",
    ));
    body.append(&status);
    let form = Rc::new(Form {
        window: w.downgrade(),
        list,
        status,
        draft: RefCell::new(values),
        history: Default::default(),
        defs,
        manifest,
        output: output.clone(),
        conditions: Default::default(),
        applying: Cell::new(false),
    });
    let reset = action(t("По умолчанию", "Defaults"));
    let undo = action(t("Отменить правку", "Undo edit"));
    let save = action(t("Применить свойства", "Apply properties"));
    let export = action(t("Экспорт пресета…", "Export preset…"));
    let import = action(t("Импорт пресета…", "Import preset…"));
    for b in [&save, &undo, &reset, &export, &import] {
        add(&bar, b)
    }
    if !outputs.is_empty() {
        let mut choices = vec![t("Общие свойства проекта", "Shared project values").to_string()];
        choices.extend(
            outputs
                .iter()
                .filter(|n| Some(*n) != output.as_ref())
                .cloned(),
        );
        let scope =
            gtk::DropDown::from_strings(&choices.iter().map(String::as_str).collect::<Vec<_>>());
        let target = action(t("Скопировать значения в", "Copy values to"));
        let row = actions();
        add(&row, &target);
        add(&row, &scope);
        body.append(&row);
        let f = form.clone();
        target.connect_clicked(move |_| {
            let dest = (scope.selected() != 0)
                .then(|| choices.get(scope.selected() as usize).map(|s| s.as_str()))
                .flatten();
            match prop::save_for(&prop::settings_path(), &f.manifest, dest, &f.draft.borrow()) {
                Ok(()) => f
                    .status
                    .set_text(t("Значения скопированы.", "Values copied.")),
                Err(e) => f.status.set_text(&e.to_string()),
            }
        });
    }
    let f = form.clone();
    reset.connect_clicked(move |_| f.replace(f.defs.defaults()));
    let f = form.clone();
    undo.connect_clicked(move |_| {
        let old = f.history.borrow_mut().pop();
        if let Some(old) = old {
            f.draft.replace(old);
            f.draw();
        }
    });
    let f = form.clone();
    save.connect_clicked(move |_| {
        match prop::save_for(
            &prop::settings_path(),
            &f.manifest,
            f.output.as_deref(),
            &f.draft.borrow(),
        ) {
            Ok(()) => f
                .status
                .set_text(t("Свойства применены.", "Properties applied.")),
            Err(e) => f.status.set_text(&e.to_string()),
        }
    });
    let f = form.clone();
    export.connect_clicked(move |_| {
        let f = f.clone();
        glib::spawn_future_local(async move {
            let dialog = gtk::FileDialog::builder()
                .title(t("Экспорт пресета", "Export preset"))
                .initial_name("wallpaper-preset.json")
                .build();
            if let Ok(file) = dialog.save_future(f.window.upgrade().as_ref()).await
                && let Some(path) = file.path()
            {
                let res = (|| -> io::Result<()> {
                    let values = f.defs.checked(&f.manifest, &f.draft.borrow())?;
                    let bytes = prop::preset_text(&values)?;
                    use std::io::Write;
                    let mut temp = tempfile::NamedTempFile::new_in(
                        path.parent()
                            .ok_or_else(|| io::Error::other("Missing directory"))?,
                    )?;
                    temp.write_all(bytes.as_bytes())?;
                    temp.persist(path).map_err(|e| e.error)?;
                    Ok(())
                })();
                f.status.set_text(
                    &res.err()
                        .map(|e| e.to_string())
                        .unwrap_or_else(|| t("Пресет сохранён.", "Preset exported.").into()),
                )
            }
        });
    });
    let f = form.clone();
    import.connect_clicked(move |_| {
        let f = f.clone();
        glib::spawn_future_local(async move {
            let dialog = gtk::FileDialog::builder()
                .title(t("Импорт пресета", "Import preset"))
                .build();
            if let Ok(file) = dialog.open_future(f.window.upgrade().as_ref()).await
                && let Some(path) = file.path()
            {
                match super::super::engine::read_preset_text(&path)
                    .and_then(|s| prop::preset_values(&s, &f.defs, &f.manifest))
                {
                    Ok(values) => {
                        f.replace(values);
                        f.status.set_text(t(
                            "Пресет загружен. Проверьте и примените.",
                            "Preset loaded. Review it and apply.",
                        ))
                    }
                    Err(e) => f.status.set_text(&e.to_string()),
                }
            }
        });
    });
    form.draw();
    w.present()
}
