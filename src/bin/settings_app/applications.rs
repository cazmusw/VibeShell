//! Application management is a page in this Settings window, not a second application.
use gtk::{glib, prelude::*};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

// Home may report a completed explicit check. Opening Home never triggers one.
thread_local! { static LAST_CHECK: Cell<Option<(u64,u64)>> = const { Cell::new(None) }; }
pub(super) fn last_check() -> Option<(u64, u64)> {
    LAST_CHECK.with(Cell::get)
}
type ReviewedRequest = (String, &'static str, &'static str, usize);
type Text = (&'static str, &'static str);
type LocaleBinding = Box<dyn Fn(bool)>;
const PAGE: usize = 24;
const INITIAL: Text = (
    "Проверка и предпросмотр не изменяют конфигурацию.",
    "Checking and previewing do not modify your configuration.",
);
const REVIEW: Text = (
    "Эти локальные изменения будут скопированы в общий Nix store. Просмотрите весь diff. Ничего ещё не экспортировано.",
    "These uncommitted changes would enter the shared Nix store. Review the entire diff. Nothing has been exported yet.",
);
const PREVIEW: Text = (
    "Предпросмотр готов. Файлы и система не изменены.",
    "Preview ready. No files or system state changed.",
);
const WAIT: Text = (
    "Дождитесь завершения подтверждённой пересборки.",
    "Wait for the confirmed rebuild to finish.",
);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Idle,
    Inspect,
    Prepare,
    Apply,
}

impl Phase {
    fn busy(self) -> bool {
        self != Self::Idle
    }
    fn blocks_close(self) -> bool {
        self == Self::Apply
    }
}
fn tr(en: bool, text: Text) -> &'static str {
    if en { text.1 } else { text.0 }
}

fn stage_message(stage: &str) -> Text {
    match stage {
        "prepare" => (
            "Подготавливаю проверенную копию исходников…",
            "Preparing reviewed sources…",
        ),
        "validate" => (
            "Проверяю исходники и вычисляю поколение NixOS…",
            "Validating sources and evaluating the NixOS generation…",
        ),
        "build" => ("Собираю поколение NixOS…", "Building the NixOS generation…"),
        "activate" => (
            "Запрашиваю системную авторизацию и активацию…",
            "Requesting system authorization and activation…",
        ),
        "Checking locked Nix inputs in an isolated copy…" => (
            "Проверяю входы Nix в изолированной копии…",
            "Checking locked Nix inputs in an isolated copy…",
        ),
        _ => ("Проверяю данные помощника…", "Checking helper data…"),
    }
}

struct Apps {
    root: gtk::Entry,
    host: gtk::Entry,
    query: gtk::Entry,
    selected: gtk::Entry,
    rows: gtk::ListBox,
    row_data: RefCell<Vec<Value>>,
    preview: gtk::TextBuffer,
    preview_data: RefCell<Option<Value>>,
    preview_action: Cell<&'static str>,
    status: gtk::Label,
    status_text: RefCell<(String, String)>,
    trust: gtk::Button,
    consent: RefCell<Option<String>>,
    review: RefCell<Option<ReviewedRequest>>,
    confirm: gtk::Button,
    prev: gtk::Button,
    next: gtk::Button,
    actions: Vec<gtk::Button>,
    pending: RefCell<Option<Value>>,
    mode: Cell<&'static str>,
    offset: Cell<usize>,
    total: Cell<usize>,
    checked: RefCell<Vec<Value>>,
    serial: Cell<u64>,
    phase: Cell<Phase>,
    en: Cell<bool>,
    bindings: Vec<LocaleBinding>,
}

fn field(
    parent: &gtk::Box,
    bindings: &mut Vec<LocaleBinding>,
    en: bool,
    text: Text,
    placeholder: &str,
) -> gtk::Entry {
    let title = gtk::Label::new(None);
    title.set_xalign(0.);
    let entry = gtk::Entry::new();
    entry.set_hexpand(true);
    entry.set_placeholder_text(Some(placeholder));
    parent.append(&title);
    parent.append(&entry);
    let (label, widget) = (title, entry.clone());
    let binding = move |en| {
        let name = tr(en, text);
        label.set_text(name);
        widget.update_property(&[gtk::accessible::Property::Label(name)]);
    };
    binding(en);
    bindings.push(Box::new(binding));
    entry
}

fn buttons(parent: &gtk::Box) -> gtk::FlowBox {
    let row = gtk::FlowBox::new();
    row.set_selection_mode(gtk::SelectionMode::None);
    row.set_min_children_per_line(1);
    row.set_max_children_per_line(4);
    row.set_column_spacing(6);
    row.set_row_spacing(4);
    parent.append(&row);
    row
}

fn button(bindings: &mut Vec<LocaleBinding>, en: bool, text: Text) -> gtk::Button {
    let b = gtk::Button::new();
    let label = gtk::Label::new(None);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_justify(gtk::Justification::Center);
    b.set_child(Some(&label));
    let widget = b.clone();
    let binding = move |en| {
        let name = tr(en, text);
        label.set_text(name);
        widget.update_property(&[gtk::accessible::Property::Label(name)]);
    };
    binding(en);
    bindings.push(Box::new(binding));
    b
}
fn add_button(
    row: &gtk::FlowBox,
    bindings: &mut Vec<LocaleBinding>,
    en: bool,
    text: Text,
) -> gtk::Button {
    let b = button(bindings, en, text);
    row.insert(&b, -1);
    b
}

fn description(item: &Value, en: bool) -> String {
    let mut parts = vec![item["name"].as_str().unwrap_or_default().to_string()];
    for (key, text) in [
        ("installed", ("Активно", "Active")),
        ("configured", ("В конфигурации", "Configured")),
        ("stable", ("Stable", "Stable")),
        ("unstable", ("Unstable", "Unstable")),
        ("latest", ("Доступно", "Available")),
        ("source", ("Источник", "Source")),
        ("choice", ("Выбор", "Selection")),
        ("error", ("Не проверено", "Check failed")),
    ] {
        if let Some(value) = item[key].as_str().filter(|s| !s.is_empty()) {
            let value = if key == "choice" && value == "excluded" {
                tr(en, ("Исключён", "Excluded"))
            } else {
                value
            };
            parts.push(format!("{}: {value}", tr(en, text)));
        }
    }
    parts.join(" · ")
}

fn preview_text(data: &Value, action: &str, en: bool) -> String {
    let diff = data["diff"].as_str().unwrap_or_default();
    if data["sourceReview"].is_string() {
        return diff.to_string();
    }
    let effect = tr(
        en,
        match action {
            "install" => (
                "Правка выбора приложения",
                "Change direct application selection",
            ),
            "remove" => (
                "Удаление прямого выбора; приложение может оставаться в зависимостях или других профилях.",
                "Remove direct selection; dependencies or other profiles may retain the app.",
            ),
            "update" => (
                "Обновление закреплённого источника; обновление канала затрагивает все его пакеты.",
                "Update the pinned source; updating a channel affects all its packages.",
            ),
            _ => ("Проверяемая правка источника", "Reviewed source change"),
        },
    );
    let paths = data["included_changes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    let running = data["current_generation"].as_str().unwrap_or_default();
    let boot = data["boot_generation"].as_str().unwrap_or_default();
    // The effect details returned by the helper may contain exact versions; retain them.
    let detail = data["effect"].as_str().unwrap_or_default();
    const STORE_WARNING: Text = (
        "Исходники будут доступны другим пользователям в общем локальном Nix store. Не продолжайте при незнакомых изменениях или секретах.",
        "The supported trusted sources become publicly readable in the local Nix store. Do not continue with secrets or unfamiliar changes.",
    );
    let supplied = data["store_warning"].as_str().filter(|v| !v.is_empty());
    let warning = match supplied {
        Some(v) if en => v.to_string(),
        Some(v) if v != STORE_WARNING.1 => format!("{}\n{v}", STORE_WARNING.0),
        _ => tr(en, STORE_WARNING).to_string(),
    };
    format!(
        "{effect}\n{detail}\n{}: {paths}\n{}: {running}\n{}: {boot}\n{warning}\n\n{diff}",
        tr(en, ("Включённые файлы", "Included files")),
        tr(en, ("Активное поколение", "Running generation")),
        tr(en, ("Загрузочный профиль", "Boot profile"))
    )
}

impl Apps {
    fn t(&self, ru: &'static str, en: &'static str) -> &'static str {
        tr(self.en.get(), (ru, en))
    }
    fn say(&self, text: Text) {
        self.say_pair(text.0.into(), text.1.into());
    }
    fn say_pair(&self, ru: String, en: String) {
        self.status_text.replace((ru, en));
        let texts = self.status_text.borrow();
        let msg = if self.en.get() { &texts.1 } else { &texts.0 };
        if self.status.text() != msg.as_str() {
            self.status.set_text(msg);
            // Do not steal focus or announce repeated frames from a worker.
            if self.status.is_mapped() {
                self.status
                    .announce(msg, gtk::AccessibleAnnouncementPriority::Medium);
            }
        }
    }
    fn error(&self, error: &str) {
        self.say_pair(
            format!("Операция не выполнена: {error}"),
            format!("Operation failed: {error}"),
        );
    }
    fn retranslate(&self) {
        let en = super::system::english();
        if self.en.replace(en) == en {
            return;
        }
        for f in &self.bindings {
            f(en);
        }
        let texts = self.status_text.borrow();
        self.status.set_text(if en { &texts.1 } else { &texts.0 });
        if let Some(data) = self.preview_data.borrow().as_ref() {
            self.preview
                .set_text(&preview_text(data, self.preview_action.get(), en));
        }
        let data = self.row_data.borrow();
        for (i, item) in data.iter().enumerate() {
            if let Some(row) = self.rows.row_at_index(i as i32)
                && let Some(label) = row.child().and_downcast::<gtk::Label>()
            {
                label.set_text(&description(item, en));
            }
        }
    }

    fn sync_controls(&self) {
        let idle = !self.phase.get().busy();
        for b in &self.actions {
            b.set_sensitive(idle);
        }
        for e in [&self.root, &self.host, &self.query, &self.selected] {
            e.set_sensitive(!self.phase.get().blocks_close());
        }
        self.rows.set_sensitive(!self.phase.get().blocks_close());
        self.trust
            .set_sensitive(idle && self.review.borrow().is_some());
        self.confirm
            .set_sensitive(idle && self.pending.borrow().is_some());
        self.prev.set_sensitive(idle && self.offset.get() > 0);
        self.next
            .set_sensitive(idle && self.offset.get() + PAGE < self.total.get());
    }

    fn invalidate(&self) {
        self.serial.set(self.serial.get().wrapping_add(1));
        self.pending.take();
        self.review.take();
        self.preview_data.take();
        self.preview.set_text("");
        self.sync_controls();
    }

    fn changed(&self) {
        let had_preview = self.pending.borrow().is_some() || self.review.borrow().is_some();
        self.invalidate();
        if had_preview {
            self.say((
                "Параметры изменились. Подготовьте новый предпросмотр.",
                "Inputs changed. Prepare a new preview.",
            ));
        }
    }

    fn show(&self, vals: &[Value]) {
        while let Some(w) = self.rows.first_child() {
            self.rows.remove(&w);
        }
        let mut data = self.row_data.borrow_mut();
        data.clear();
        for item in vals {
            let k = item["name"].as_str().unwrap_or_default();
            if k.is_empty() {
                continue;
            }
            let label = gtk::Label::new(Some(&description(item, self.en.get())));
            label.set_xalign(0.);
            label.set_wrap(true);
            label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            let row = gtk::ListBoxRow::new();
            row.set_widget_name(k);
            row.set_child(Some(&label));
            self.rows.append(&row);
            data.push(item.clone());
        }
    }

    fn run(self: &Rc<Self>, op: &'static str, action: &'static str, offset: usize) {
        if self.phase.get().busy() {
            return;
        }
        let request = if op == "apply" {
            let Some(plan) = self.pending.take() else {
                return;
            };
            json!({"op":"apply","confirmed":true,"plan":plan})
        } else {
            json!({"op":op,"action":action,"offset":offset,"root":self.root.text().trim(),"host":self.host.text().trim(),
                "sourceConsent":self.consent.borrow().as_ref(),"query":self.query.text().trim(),"name":self.selected.text().trim()})
        };
        // Keep the reviewed diff visible during confirmed work; the draft is
        // disabled and the token consumed, so it cannot be submitted twice.
        if op != "apply" {
            self.invalidate();
        } else {
            self.review.take();
        }
        if self.root.text().trim().is_empty() {
            self.say((
                "Укажите путь к доверенной копии NIXOS-CONFIG.",
                "Enter a trusted NIXOS-CONFIG checkout path.",
            ));
            return;
        }
        let Some(program) = option_env!("MOSAIC_SETTINGS_APPS") else {
            self.say((
                "В этой сборке нет помощника управления приложениями.",
                "Application management is unavailable in this build.",
            ));
            return;
        };
        let (phase, msg) = match op {
            "apply" => (
                Phase::Apply,
                (
                    "Начинаю подтверждённую пересборку…",
                    "Starting confirmed rebuild…",
                ),
            ),
            "prepare" => (
                Phase::Prepare,
                ("Готовлю проверяемый план…", "Preparing a reviewable plan…"),
            ),
            "search" => (
                Phase::Inspect,
                (
                    "Ищу пакеты в закреплённых источниках…",
                    "Searching packages in locked inputs…",
                ),
            ),
            "check" => (
                Phase::Inspect,
                (
                    "Проверяю доступные обновления…",
                    "Checking available updates…",
                ),
            ),
            _ => (
                Phase::Inspect,
                (
                    "Читаю каталог приложений…",
                    "Reading the application catalog…",
                ),
            ),
        };
        self.phase.set(phase);
        self.sync_controls();
        self.say(msg);
        let serial = self.serial.get();
        let state = self.clone();
        glib::spawn_future_local(async move {
            let result = super::editor_client::request_with(Path::new(program), request, |stage| {
                if state.serial.get() == serial {
                    state.say(stage_message(stage));
                }
            })
            .await;
            state.phase.set(Phase::Idle);
            if state.serial.get() != serial && op != "apply" {
                state.say((
                    "Запрос изменился. Повторите проверку.",
                    "Inputs changed. Run the check again.",
                ));
            } else {
                match result {
                    Err(e) => state.error(&e),
                    Ok(data) => state.finish(op, action, offset, data),
                }
            }
            state.sync_controls();
        });
    }

    fn finish(&self, op: &'static str, action: &'static str, offset: usize, data: Value) {
        if let Some(token) = data["sourceReview"].as_str() {
            self.review
                .replace(Some((token.to_string(), op, action, offset)));
            self.preview
                .set_text(&preview_text(&data, action, self.en.get()));
            self.preview_data.replace(Some(data));
            self.preview_action.set(action);
            self.say(REVIEW);
        } else if op == "prepare" {
            let (Some(plan), Some(_)) = (data.get("plan"), data["diff"].as_str()) else {
                self.say((
                    "Не получен проверяемый план.",
                    "No verifiable preview was returned.",
                ));
                return;
            };
            self.pending.replace(Some(plan.clone()));
            self.preview
                .set_text(&preview_text(&data, action, self.en.get()));
            self.preview_data.replace(Some(data));
            self.preview_action.set(action);
            self.say(PREVIEW);
        } else if op == "apply" {
            if data["already_active"].as_bool() == Some(true) {
                self.say(("Исходный файл сохранён. Это поколение уже активно; повторного переключения не было.","Source saved. This generation was already active; no switch was performed."));
            } else if data["activated"].as_bool() == Some(true) {
                self.say((
                    "Подтверждённое поколение активировано. Обновите список.",
                    "Confirmed generation activated. Refresh the list.",
                ));
            } else {
                self.say(("Помощник не подтвердил активацию. Проверьте конфигурацию перед повтором.","The helper did not confirm activation. Review the configuration before retrying."));
            }
        } else {
            self.mode.set(op);
            self.offset.set(offset);
            self.total
                .set(data["total"].as_u64().unwrap_or_default() as usize);
            let rows = data["rows"].as_array().cloned().unwrap_or_default();
            if op == "check" {
                LAST_CHECK.set(data["updates"].as_u64().zip(data["failed"].as_u64()));
                self.checked.replace(rows);
                self.show(
                    &self.checked.borrow()
                        [..self.total.get().min(PAGE).min(self.checked.borrow().len())],
                );
                self.say_pair(
                    format!(
                        "Обновлений: {} · Не проверено: {}",
                        data["updates"], data["failed"]
                    ),
                    format!(
                        "Updates: {} · Failed checks: {}",
                        data["updates"], data["failed"]
                    ),
                );
            } else {
                self.checked.borrow_mut().clear();
                self.show(&rows);
                let mut ru = format!("Показано: {} · Всего: {}", rows.len(), self.total.get());
                let mut en = format!("Shown: {} · Total: {}", rows.len(), self.total.get());
                if let Some(w) = data["warning"].as_str().filter(|w| !w.is_empty()) {
                    ru.push_str(&format!(" · Активное поколение недоступно: {w}"));
                    en.push_str(&format!(" · Active generation unavailable: {w}"));
                }
                self.say_pair(ru, en);
            }
        }
    }

    fn page(self: &Rc<Self>, offset: usize) {
        if self.phase.get().busy() {
            return;
        }
        if self.mode.get() == "check" {
            self.invalidate();
            let rows = self.checked.borrow();
            self.show(&rows[offset.min(rows.len())..(offset + PAGE).min(rows.len())]);
            self.offset.set(offset);
            self.sync_controls();
        } else {
            self.run(self.mode.get(), "", offset);
        }
    }
}

fn caption(parent: &gtk::Box, bindings: &mut Vec<LocaleBinding>, en: bool, text: Text) {
    let label = gtk::Label::new(None);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_xalign(0.);
    parent.append(&label);
    let f = move |en| label.set_text(tr(en, text));
    f(en);
    bindings.push(Box::new(f));
}

pub(super) fn panel() -> gtk::Box {
    let en = super::system::english();
    let mut labels: Vec<LocaleBinding> = Vec::new();
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let root = field(
        &b,
        &mut labels,
        en,
        (
            "Доверенная копия NIXOS-CONFIG",
            "Trusted NIXOS-CONFIG checkout",
        ),
        "/path/to/NIXOS-CONFIG",
    );
    let saved = super::nixos_editor::initial();
    root.set_text(&saved);
    let entry = root.clone();
    let previous = RefCell::new(saved);
    b.connect_map(move |_| {
        let path = super::nixos_editor::initial();
        if path != *previous.borrow() {
            entry.set_text(&path);
            previous.replace(path);
        }
    });
    let host = field(
        &b,
        &mut labels,
        en,
        ("Хост из flake", "Flake host"),
        "nixos",
    );
    host.set_text("nixos");
    let query = field(
        &b,
        &mut labels,
        en,
        ("Поиск по каталогу", "Catalog filter"),
        "firefox",
    );
    caption(
        &b,
        &mut labels,
        en,
        (
            "Поиск, каталог и предпросмотр передают поддерживаемые исходники в общий локальный Nix store. Открывайте только доверенную копию без секретов, даже если всё уже закоммичено.",
            "Inventory, search and previews copy supported sources into the shared local Nix store. Choose only a trusted checkout without secrets, even if everything is committed.",
        ),
    );
    let tools = buttons(&b);
    let windows = add_button(
        &tools,
        &mut labels,
        en,
        ("Windows-приложения…", "Windows applications…"),
    );
    let list = add_button(&tools, &mut labels, en, ("В конфигурации", "Inventory"));
    let search = add_button(
        &tools,
        &mut labels,
        en,
        ("Найти в Stable/Unstable", "Search Stable/Unstable"),
    );
    let check = add_button(
        &tools,
        &mut labels,
        en,
        ("Проверить обновления", "Check updates"),
    );
    let rows = gtk::ListBox::new();
    rows.set_selection_mode(gtk::SelectionMode::Single);
    let scroll = gtk::ScrolledWindow::builder()
        .min_content_height(180)
        .max_content_height(180)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    scroll.set_child(Some(&rows));
    b.append(&scroll);
    let pages = buttons(&b);
    let prev = add_button(
        &pages,
        &mut labels,
        en,
        ("Предыдущая страница", "Previous page"),
    );
    let next = add_button(&pages, &mut labels, en, ("Следующая страница", "Next page"));
    let selected = field(
        &b,
        &mut labels,
        en,
        ("Пакет для изменения", "Package to change"),
        "ripgrep",
    );
    caption(
        &b,
        &mut labels,
        en,
        (
            "Предпросмотр обновления может скачать архив для проверки. Обновление канала затрагивает все пакеты этого канала.",
            "Previewing an update may download an archive for verification. Updating a channel affects all packages using it.",
        ),
    );
    let plan = buttons(&b);
    let install = add_button(
        &plan,
        &mut labels,
        en,
        ("Предпросмотр установки", "Preview install"),
    );
    let remove = add_button(
        &plan,
        &mut labels,
        en,
        ("Предпросмотр удаления", "Preview removal"),
    );
    let update = add_button(
        &plan,
        &mut labels,
        en,
        ("Предпросмотр обновления", "Preview update"),
    );
    let preview_view = gtk::TextView::new();
    preview_view.set_editable(false);
    preview_view.set_monospace(true);
    preview_view.set_wrap_mode(gtk::WrapMode::WordChar);
    let preview = preview_view.buffer();
    let label_preview = preview_view.clone();
    let f = move |en| {
        label_preview.update_property(&[gtk::accessible::Property::Label(tr(
            en,
            ("Проверяемые изменения", "Changes for review"),
        ))])
    };
    f(en);
    labels.push(Box::new(f));
    let diff_scroll = gtk::ScrolledWindow::builder()
        .min_content_height(145)
        .max_content_height(145)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    diff_scroll.set_child(Some(&preview_view));
    b.append(&diff_scroll);
    // Keep consent and confirmation in the same position, disabled until their
    // specific reviewed artefact exists. No layout shift when the result arrives.
    let trust = button(
        &mut labels,
        en,
        (
            "Разрешить экспорт проверенной копии в Nix store",
            "Use the reviewed source in the shared Nix store",
        ),
    );
    b.append(&trust);
    let confirm = button(
        &mut labels,
        en,
        (
            "Подтвердить изменение и пересборку",
            "Confirm change and rebuild",
        ),
    );
    b.append(&confirm);
    let status = gtk::Label::new(Some(tr(en, INITIAL)));
    status.set_wrap(true);
    status.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    status.set_selectable(true);
    status.set_xalign(0.);
    status.set_yalign(0.);
    let status_scroll = gtk::ScrolledWindow::builder()
        .min_content_height(84)
        .max_content_height(84)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .build();
    status_scroll.set_child(Some(&status));
    b.append(&status_scroll);
    let app = Rc::new(Apps {
        root,
        host,
        query,
        selected,
        rows,
        row_data: RefCell::default(),
        preview,
        preview_data: RefCell::default(),
        preview_action: Cell::new(""),
        status,
        status_text: RefCell::new((INITIAL.0.into(), INITIAL.1.into())),
        trust,
        consent: RefCell::default(),
        review: RefCell::default(),
        confirm,
        prev,
        next,
        actions: vec![
            list.clone(),
            search.clone(),
            check.clone(),
            install.clone(),
            remove.clone(),
            update.clone(),
        ],
        pending: RefCell::default(),
        mode: Cell::new("inventory"),
        offset: Cell::new(0),
        total: Cell::new(0),
        checked: RefCell::default(),
        serial: Cell::new(0),
        phase: Cell::new(Phase::Idle),
        en: Cell::new(en),
        bindings: labels,
    });
    let weak_windows = Rc::downgrade(&app);
    windows.connect_clicked(move |_| {
        if let Some(app) = weak_windows.upgrade() {
            let language = if app.en.get() { "--en" } else { "--ru" };
            if let Err(error) = super::system::launch("mosaic-windows", &[language, "--manage"]) {
                app.error(&error);
            }
        }
    });
    for (btn, op, action) in [
        (list, "inventory", ""),
        (search, "search", ""),
        (check, "check", ""),
        (install, "prepare", "install"),
        (remove, "prepare", "remove"),
        (update, "prepare", "update"),
    ] {
        let weak = Rc::downgrade(&app);
        btn.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.run(op, action, 0);
            }
        });
    }
    for entry in [&app.root, &app.host, &app.query] {
        let weak = Rc::downgrade(&app);
        entry.connect_changed(move |_| {
            if let Some(s) = weak.upgrade() {
                s.changed();
                s.checked.borrow_mut().clear();
                s.selected.set_text("");
                s.offset.set(0);
                s.total.set(0);
                s.show(&[]);
                s.sync_controls();
            }
        });
    }
    let weak = Rc::downgrade(&app);
    app.selected.connect_changed(move |_| {
        if let Some(s) = weak.upgrade() {
            s.changed();
        }
    });
    let weak = Rc::downgrade(&app);
    app.rows.connect_row_selected(move |_, row| {
        if let (Some(s), Some(row)) = (weak.upgrade(), row) {
            s.selected.set_text(row.widget_name().as_str());
        }
    });
    let weak = Rc::downgrade(&app);
    app.trust.connect_clicked(move |b|{
        let Some(s)=weak.upgrade() else{return};
        if s.phase.get().busy(){return}
        let Some(w)=b.root().and_then(|r|r.downcast::<gtk::Window>().ok()) else{return};
        let Some(item)=s.review.borrow().clone() else{return};
        let serial=s.serial.get();
        super::widgets::confirm(&w,s.t("Экспортировать проверенные исходники?","Use reviewed sources?"),s.t(
            "Локальные изменения попадут в общий Nix store. Не продолжайте, если diff содержит секреты или незнакомые изменения.",
            "Local changes will enter the shared Nix store. Stop if the diff contains secrets or unfamiliar changes."),
            s.t("Отмена","Cancel"),s.t("Экспортировать и продолжить","Use reviewed sources and continue"),
            move ||{
                if s.serial.get()!=serial || s.review.borrow().as_ref()!=Some(&item) || s.phase.get().busy(){return}
                let (token,op,action,offset)=item;s.consent.replace(Some(token));s.run(op,action,offset);
            });
    });
    let weak = Rc::downgrade(&app);
    app.confirm.connect_clicked(move |b|{
        let Some(s)=weak.upgrade() else{return};
        if s.phase.get().busy(){return}
        let Some(w)=b.root().and_then(|r|r.downcast::<gtk::Window>().ok()) else{return};
        let Some(plan)=s.pending.borrow().clone() else{return};
        let serial=s.serial.get();
        let detail=format!("{}\n{}: {}\n{}: {}",s.t(
            "Правка сохранится после проверок и сборки. Активация требует штатной авторизации. Проверьте весь diff, включая рабочие изменения и возможные последствия для других пакетов.",
            "The reviewed source is saved after validation and build. Activation requires normal authorization. Review the entire diff and effects on other packages."),
            s.t("Хост","Host"),s.host.text(),s.t("Файл","File"),plan["path"].as_str().unwrap_or_default());
        super::widgets::confirm(&w,s.t("Пересобрать и применить?","Rebuild and apply?"),&detail,s.t("Отмена","Cancel"),s.t("Пересобрать и применить","Rebuild and apply"),
            move || if s.serial.get()==serial && s.pending.borrow().as_ref()==Some(&plan) && !s.phase.get().busy(){s.run("apply","",0)});
    });
    let weak = Rc::downgrade(&app);
    app.prev.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            s.page(s.offset.get().saturating_sub(PAGE));
        }
    });
    let weak = Rc::downgrade(&app);
    app.next.connect_clicked(move |_| {
        if let Some(s) = weak.upgrade() {
            s.page(s.offset.get() + PAGE);
        }
    });
    let weak = Rc::downgrade(&app);
    app.query.connect_activate(move |_| {
        if let Some(s) = weak.upgrade() {
            s.run("search", "", 0);
        }
    });
    let weak = Rc::downgrade(&app);
    mosaic_design::on_language_changed(move || {
        if let Some(s) = weak.upgrade() {
            s.retranslate();
        }
    });
    let wired = Cell::new(false);
    let weak = Rc::downgrade(&app);
    b.connect_map(move |p| {
        if wired.get() {
            return;
        }
        let Some(w) = p.root().and_then(|r| r.downcast::<gtk::Window>().ok()) else {
            return;
        };
        wired.set(true);
        let weak = weak.clone();
        let alert_open = Rc::new(Cell::new(false));
        w.connect_close_request(move |w| {
            let Some(s) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if !s.phase.get().blocks_close() {
                return glib::Propagation::Proceed;
            }
            // A cached page may be temporarily unparented. Explain at the
            // window as well as on the application page.
            if !alert_open.replace(true) {
                let alert = gtk::AlertDialog::builder()
                    .message(tr(s.en.get(), WAIT))
                    .buttons([s.t("Закрыть сообщение", "Dismiss")])
                    .default_button(0)
                    .cancel_button(0)
                    .modal(true)
                    .build();
                let w = w.clone();
                let open = alert_open.clone();
                glib::spawn_future_local(async move {
                    let _ = alert.choose_future(Some(&w)).await;
                    open.set(false);
                });
            }
            glib::Propagation::Stop
        });
    });
    app.sync_controls();
    b.connect_destroy(move |_| {
        let _ = &app;
    });
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_confirmed_application_blocks_closing() {
        for phase in [Phase::Idle, Phase::Inspect, Phase::Prepare] {
            assert!(!phase.blocks_close());
        }
        assert!(Phase::Apply.blocks_close());
        assert!(!Phase::Idle.busy());
    }
    #[test]
    fn localized_semantic_stages_and_full_diff() {
        for stage in [
            "prepare",
            "validate",
            "build",
            "activate",
            "Checking locked Nix inputs in an isolated copy…",
            "unexpected",
        ] {
            let text = stage_message(stage);
            assert_ne!(text.0, text.1);
            assert!(!text.0.contains('%') && !text.1.contains('%'));
        }
        let data = json!({"diff":"+ package;\n","effect":"demo 2","included_changes":["settings/package-sources.json"],"current_generation":"previous","boot_generation":"boot"});
        for en in [false, true] {
            let review = preview_text(&data, "update", en);
            for important in [
                "+ package;",
                "demo 2",
                "settings/package-sources.json",
                "previous",
                "boot",
                "Nix store",
            ] {
                assert!(review.contains(important));
            }
        }
        let data = json!({"sourceReview":"token","diff":"- old\n+ new\n"});
        assert_eq!(
            preview_text(&data, "", true),
            preview_text(&data, "", false)
        );
    }
}
