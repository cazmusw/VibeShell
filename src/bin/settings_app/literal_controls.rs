//! Typed source-local leaves. Merely choosing a field never rewrites the raw document.
use super::{
    content,
    editor_locale::Translator,
    editor_presentation::Message,
    literal_demo::Demo,
    nix_literals::{self, LiteralField, LiteralValue},
};
use crate::widgets;
use gtk::{glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
pub(super) struct Controls {
    pub(super) widget: gtk::Expander,
    inner: Rc<Inner>,
}
struct Inner {
    source: gtk::TextView,
    choose: gtk::DropDown,
    scan: gtk::Button,
    insert: gtk::Button,
    preview: gtk::Button,
    sample: gtk::Stack,
    summary: gtk::Label,
    before: gtk::Label,
    after: gtk::Label,
    demo: RefCell<Option<Demo>>,
    demo_epoch: Cell<u64>,

    status: gtk::Label,
    status_message: RefCell<Message>,
    edit: gtk::Stack,
    boolean: gtk::CheckButton,
    number: gtk::Entry,
    text: gtk::Entry,
    fields: RefCell<Vec<LiteralField>>,
    valid: Cell<bool>,
    enabled: Cell<bool>,
    epoch: Cell<u64>,
    scanning: Cell<bool>,
}
impl Inner {
    fn status(&self, msg: impl Into<Message>) {
        let msg = msg.into();
        self.status.set_text(msg.get(super::system::english()));
        self.status_message.replace(msg);
    }

    fn sync(&self) {
        let enabled = self.enabled.get();
        self.scan.set_sensitive(enabled && !self.scanning.get());
        let index = self.choose.selected() as usize;
        let fields = self.fields.borrow();
        let available = enabled && self.valid.get() && fields.get(index).is_some();
        self.choose.set_sensitive(available);
        self.insert.set_sensitive(available);
        self.preview.set_sensitive(available);
        self.edit.set_sensitive(available);
    }
    fn choose(&self) {
        self.clear_demo();
        if let Some(f) = self.fields.borrow().get(self.choose.selected() as usize) {
            match &f.value {
                LiteralValue::Bool(b) => {
                    self.boolean.set_active(*b);
                    self.edit.set_visible_child_name("bool");
                }
                LiteralValue::Integer(n) => {
                    self.number.set_text(&n.to_string());
                    self.edit.set_visible_child_name("integer");
                }
                LiteralValue::Text(s) => {
                    self.text.set_text(s);
                    self.edit.set_visible_child_name("text");
                }
            }
        }
        self.sync();
    }
    fn scan(self: &Rc<Self>) {
        if self.scanning.replace(true) {
            return;
        }
        self.sync();
        self.status(Message::pair(
            "Чтение параметров…",
            "Reading literal settings…",
        ));
        let epoch = self.epoch.get();
        let source = content(&self.source);
        let s = self.clone();
        glib::spawn_future_local(async move {
            let parsed = gtk::gio::spawn_blocking(move || nix_literals::fields(&source)).await;
            s.scanning.set(false);
            if epoch != s.epoch.get() {
                s.sync();
                return;
            }
            let Ok(fields) = parsed else {
                s.status(Message::pair(
                    "Не удалось прочитать параметры; используйте исходный текст.",
                    "Could not inspect literals; use the source editor.",
                ));
                s.sync();
                return;
            };
            let names = fields.iter().map(|f| f.path.as_str()).collect::<Vec<_>>();
            let model = gtk::StringList::new(&names);
            let n = fields.len();
            s.fields.replace(fields);
            s.valid.set(true);
            s.choose.set_model(Some(&model));
            s.choose
                .set_selected(if n > 0 { 0 } else { gtk::INVALID_LIST_POSITION });
            s.choose();
            s.status(if n == 0 {
                Message::pair(
                    "Простых однозначных значений не найдено. Редактируйте исходный текст ниже.",
                    "No unambiguous literal values found. Use the source editor below.",
                )
            } else {
                Message::pair(
                    "Изменение поля заменит только его значение в черновике.",
                    "Editing a field replaces only its value in the draft.",
                )
            });
        });
    }
    fn candidate(&self) -> Option<(LiteralField, LiteralValue)> {
        if !self.valid.get() || !self.enabled.get() {
            return None;
        }
        let f = self
            .fields
            .borrow()
            .get(self.choose.selected() as usize)?
            .clone();
        let v = match &f.value {
            LiteralValue::Bool(_) => LiteralValue::Bool(self.boolean.is_active()),
            LiteralValue::Integer(_) => {
                let Ok(n) = self.number.text().parse::<i64>() else {
                    self.status(Message::pair(
                        "Введите целое число в диапазоне i64.",
                        "Enter an integer in the i64 range.",
                    ));
                    return None;
                };
                LiteralValue::Integer(n)
            }
            LiteralValue::Text(_) => LiteralValue::Text(self.text.text().into()),
        };
        Some((f, v))
    }
    fn invalid(&self) {
        self.status(Message::pair("Источник изменился или значение не поддерживается. Обновите список или исправьте исходный текст.","The source changed or the value is unsupported. Refresh the list or edit the source."));
    }
    fn insert(&self) {
        let Some((field, value)) = self.candidate() else {
            return;
        };
        match nix_literals::replace(&content(&self.source), &field, &value) {
            Ok(s) => self.source.buffer().set_text(&s),
            Err(_) => self.invalid(),
        }
    }
    fn repaint_demo(&self) {
        let demo = self.demo.borrow();
        let (summary, before, after) = demo
            .as_ref()
            .map(|d| d.captions(super::system::english()))
            .unwrap_or_default();
        for (label, msg) in [
            (&self.summary, &summary),
            (&self.before, &before),
            (&self.after, &after),
        ] {
            label.set_text(msg);
            label.set_tooltip_text((!msg.is_empty()).then_some(msg));
        }
    }
    fn clear_demo(&self) {
        self.demo_epoch.set(self.demo_epoch.get().wrapping_add(1));
        if self.demo.borrow_mut().take().is_some() {
            self.repaint_demo();
        }
    }
    fn preview(self: &Rc<Self>) {
        let Some((field, value)) = self.candidate() else {
            return;
        };
        if nix_literals::replace(&content(&self.source), &field, &value).is_err() {
            self.invalid();
            return;
        }
        self.clear_demo();
        self.demo.replace(Some(Demo {
            path: field.path,
            before: field.value,
            after: value,
        }));
        self.repaint_demo();
        self.sample.set_transition_duration(0);
        self.sample.set_visible_child_name("before");
        let animate = gtk::Settings::default().is_some_and(|s| s.is_gtk_enable_animations());
        if !animate {
            self.sample.set_visible_child_name("after");
            return;
        }
        let epoch = self.demo_epoch.get();
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(240), move || {
            if let Some(s) = weak.upgrade()
                && s.demo_epoch.get() == epoch
                && s.sample.is_mapped()
            {
                s.sample.set_transition_duration(140);
                s.sample.set_visible_child_name("after");
            }
        });
    }
}
impl Controls {
    pub(super) fn new(source: &gtk::TextView, locale: &mut Translator) -> Self {
        let widget = gtk::Expander::new(None);
        locale.bind(
            &widget,
            "Редактор простых параметров Nix",
            "Nix literal controls",
            |w, s| w.set_label(Some(s)),
        );
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 6);
        widget.set_child(Some(&panel));
        panel.append(&locale.text("Переключатели, целые числа и строки. Вычисляемые выражения и остальные файлы меняются в исходном тексте ниже.", "Switches, integers and strings. Edit expressions and other file types in the source below.", "mosaic-muted"));
        let scan = locale.button("Прочитать параметры черновика", "Read settings from draft");
        panel.append(&scan);
        let choose = gtk::DropDown::from_strings(&[]);
        choose.set_enable_search(true);
        locale.accessible(&choose, "Выбрать параметр Nix", "Select Nix setting");
        panel.append(&choose);
        let edit = gtk::Stack::new();
        let boolean = gtk::CheckButton::new();
        locale.bind(&boolean, "Включено", "Enabled", |w, s| {
            w.set_label(Some(s))
        });
        let number = gtk::Entry::new();
        number.set_input_purpose(gtk::InputPurpose::Number);
        let text = gtk::Entry::new();
        locale.accessible(&number, "Целое значение параметра", "Integer setting value");
        locale.accessible(
            &text,
            "Строковое значение параметра",
            "String setting value",
        );
        edit.add_named(&boolean, Some("bool"));
        edit.add_named(&number, Some("integer"));
        edit.add_named(&text, Some("text"));
        panel.append(&edit);
        let preview = locale.button("Предпросмотр изменения значения", "Preview value change");
        panel.append(&preview);
        panel.append(&locale.text("Сравнение ниже показывает объявленное значение, не настройку работающей системы. Вычисление Nix может изменить итог; просмотр ничего не сохраняет.","This compares source declarations, not the running machine. Nix evaluation may change the effective result; preview saves nothing.","mosaic-muted"));
        let summary = widgets::text("", "");
        summary.set_selectable(true);
        summary.set_wrap(false);
        summary.set_ellipsize(gtk::pango::EllipsizeMode::End);
        summary.set_max_width_chars(55);
        panel.append(&summary);
        let sample = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .hhomogeneous(true)
            .vhomogeneous(true)
            .build();
        let before = widgets::text("", "settings-preview");
        let after = widgets::text("", "settings-preview");
        for (w, name) in [(&before, "before"), (&after, "after")] {
            w.set_wrap(false);
            w.set_ellipsize(gtk::pango::EllipsizeMode::End);
            w.set_max_width_chars(55);
            sample.add_named(w, Some(name));
        }
        panel.append(&sample);
        let insert = locale.button("Внести значение в черновик", "Write value to draft");
        panel.append(&insert);
        let status = widgets::text("", "mosaic-muted");
        panel.append(&status);
        let inner = Rc::new(Inner {
            source: source.clone(),
            choose,
            scan,
            insert,
            preview,
            sample,
            summary,
            before,
            after,
            demo: Default::default(),
            demo_epoch: Cell::new(0),
            status,
            status_message: Default::default(),
            edit,
            boolean,
            number,
            text,
            fields: Default::default(),
            valid: Cell::new(false),
            enabled: Cell::new(false),
            epoch: Cell::new(0),
            scanning: Cell::new(false),
        });
        let weak = Rc::downgrade(&inner);
        inner.choose.connect_selected_notify(move |_| {
            if let Some(s) = weak.upgrade() {
                s.choose();
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.scan.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.scan();
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.insert.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.insert();
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.preview.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.preview();
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.boolean.connect_toggled(move |_| {
            if let Some(s) = weak.upgrade() {
                s.clear_demo();
            }
        });
        for w in [&inner.number, &inner.text] {
            let weak = Rc::downgrade(&inner);
            w.connect_changed(move |_| {
                if let Some(s) = weak.upgrade() {
                    s.clear_demo();
                }
            });
        }
        inner.sync();
        Self { widget, inner }
    }
    pub(super) fn retranslate(&self) {
        self.inner.repaint_demo();
        self.inner.status.set_text(
            self.inner
                .status_message
                .borrow()
                .get(super::system::english()),
        );
    }
    pub(super) fn set_enabled(&self, v: bool) {
        self.inner.enabled.set(v);
        self.widget.set_sensitive(v);
        self.inner.sync();
    }
    pub(super) fn stale(&self) {
        self.inner.clear_demo();
        self.inner.epoch.set(self.inner.epoch.get().wrapping_add(1));
        if self.inner.valid.replace(false) {
            self.inner.status(Message::pair(
                "Черновик изменён. Перечитайте параметры.",
                "The draft changed. Read the fields again.",
            ));
        }
        self.inner.sync();
    }
    pub(super) fn reset(&self) {
        self.stale();
        self.inner.fields.borrow_mut().clear();
        self.inner
            .choose
            .set_model(Some(&gtk::StringList::new(&[])));
        self.inner.status("");
    }
}
