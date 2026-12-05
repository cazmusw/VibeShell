use super::{DesktopEntries, file_for_info, open, selected_positions, show_error};
use crate::{
    diagnostics,
    file_actions::{CreateKind, create_entry, open_terminal, rename_selection_end, valid_name},
    file_clipboard, file_drag, file_properties, file_templates,
    file_transfer::{Batch, Kind, transfer},
    files_locale::tr,
    trash,
};
use gtk::{gdk, gio, glib, graphene, prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::PathBuf,
    rc::Rc,
};

pub(super) struct DesktopMenu {
    window: glib::WeakRef<gtk::ApplicationWindow>,
    body: glib::WeakRef<gtk::Overlay>,
    entries: Rc<DesktopEntries>,
    popup: RefCell<Option<gtk::Popover>>,
    busy: Cell<bool>,
}

#[derive(Clone)]
struct Target {
    file: gio::File,
    name: glib::GString,
    directory: bool,
}

impl Target {
    fn from_info(info: gio::FileInfo) -> Option<Self> {
        Some(Self {
            file: file_for_info(&info)?,
            name: info.display_name(),
            directory: info.file_type() == gio::FileType::Directory,
        })
    }
}

enum Action {
    Create(CreateKind),
    Open(Target),
    Rename(Target),
    Properties(Target),
    Trash,
    Paste,
    Refresh,
    Terminal,
}

impl DesktopMenu {
    pub(super) fn new(
        window: &gtk::ApplicationWindow,
        body: &gtk::Overlay,
        entries: &Rc<DesktopEntries>,
    ) -> Rc<Self> {
        Rc::new(Self {
            window: window.downgrade(),
            body: body.downgrade(),
            entries: entries.clone(),
            popup: RefCell::new(None),
            busy: Cell::new(false),
        })
    }

    pub(super) fn bind_background(self: &Rc<Self>, body: &gtk::Overlay) {
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_SECONDARY);
        let menu = self.clone();
        click.connect_pressed(move |click, _, x, y| {
            click.set_state(gtk::EventSequenceState::Claimed);
            menu.show(graphene::Point::new(x as f32, y as f32), None);
        });
        body.add_controller(click);
        let menu = Rc::downgrade(self);
        body.connect_unmap(move |_| {
            if let Some(menu) = menu.upgrade() {
                menu.close_popup();
            }
        });
    }

    pub(super) fn bind_drop(self: &Rc<Self>, body: &gtk::Overlay) {
        let menu = Rc::downgrade(self);
        file_drag::target(
            body,
            true,
            move || {
                let menu = menu.upgrade()?;
                (!menu.busy.get()).then(|| (menu.clone(), menu.entries.directory.clone()))
            },
            |(menu, directory), sources| menu.receive_drop(directory, sources),
        );
    }

    pub(super) fn bind_item(self: &Rc<Self>, row: &gtk::Overlay, item: &gtk::ListItem) {
        let item_for_drag = item.downgrade();
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_SECONDARY);
        let menu = Rc::downgrade(self);
        let item = item.downgrade();
        click.connect_pressed(move |click, _, x, y| {
            let (Some(menu), Some(item), Some(row)) =
                (menu.upgrade(), item.upgrade(), click.widget())
            else {
                return;
            };
            let target = item
                .item()
                .and_downcast::<gio::FileInfo>()
                .and_then(Target::from_info);
            if let (Some(body), Some(target)) = (menu.body.upgrade(), target)
                && let Some(point) =
                    row.compute_point(&body, &graphene::Point::new(x as f32, y as f32))
            {
                click.set_state(gtk::EventSequenceState::Claimed);
                let position = item.position();
                if !menu.entries.selection.is_selected(position) {
                    menu.entries.selection.select_item(position, true);
                }
                menu.show(point, Some(target));
            }
        });
        row.add_controller(click);
        file_drag::source_with_start(
            row,
            {
                let menu = Rc::downgrade(self);
                let source = item_for_drag.clone();
                move || {
                    let (Some(menu), Some(item)) = (menu.upgrade(), source.upgrade()) else {
                        return Vec::new();
                    };
                    if menu.busy.get() {
                        return Vec::new();
                    }
                    if menu.entries.selection.is_selected(item.position()) {
                        menu.selected().map(|target| target.file).collect()
                    } else {
                        item.item()
                            .and_downcast::<gio::FileInfo>()
                            .and_then(|info| file_for_info(&info))
                            .into_iter()
                            .collect()
                    }
                }
            },
            {
                let menu = Rc::downgrade(self);
                let source = item_for_drag.clone();
                move |drag, files| {
                    if let (Some(menu), Some(info)) = (
                        menu.upgrade(),
                        source
                            .upgrade()
                            .and_then(|item| item.item())
                            .and_downcast::<gio::FileInfo>(),
                    ) && let Some(anchor) = file_for_info(&info)
                    {
                        menu.entries.begin_rearrange(drag, &anchor, files);
                    }
                }
            },
        );
        let menu = Rc::downgrade(self);
        file_drag::target(
            row,
            false,
            move || {
                let menu = menu.upgrade()?;
                let item = item_for_drag.upgrade()?;
                let target = item
                    .item()
                    .and_downcast::<gio::FileInfo>()
                    .and_then(Target::from_info)?;
                (target.directory && !menu.busy.get()).then_some((menu, target.file))
            },
            |(menu, directory), sources| menu.receive_drop(directory, sources),
        );
    }

    fn show(self: &Rc<Self>, point: graphene::Point, target: Option<Target>) {
        let Some(body) = self.body.upgrade() else {
            return;
        };
        self.close_popup();
        let popup = gtk::Popover::builder()
            .has_arrow(false)
            .position(gtk::PositionType::Bottom)
            .build();
        popup.add_css_class("desktop-context");
        let actions = if let Some(target) = target {
            let single = self.entries.selection.selection().size() == 1;
            vec![
                (
                    "Открыть",
                    "document-open-symbolic",
                    Action::Open(target.clone()),
                    true,
                ),
                (
                    "Переименовать",
                    "document-edit-symbolic",
                    Action::Rename(target.clone()),
                    single,
                ),
                (
                    "Свойства",
                    "document-properties-symbolic",
                    Action::Properties(target),
                    single,
                ),
                (
                    "В корзину",
                    "user-trash-symbolic",
                    Action::Trash,
                    !self.busy.get(),
                ),
            ]
        } else {
            vec![
                (
                    "Новая папка…",
                    "folder-new-symbolic",
                    Action::Create(CreateKind::Folder),
                    true,
                ),
                (
                    "Новый файл…",
                    "document-new-symbolic",
                    Action::Create(CreateKind::File),
                    true,
                ),
                ("Вставить", "edit-paste-symbolic", Action::Paste, false),
                ("Обновить", "view-refresh-symbolic", Action::Refresh, true),
                (
                    "Открыть терминал в папке",
                    "utilities-terminal-symbolic",
                    Action::Terminal,
                    true,
                ),
            ]
        };
        let buttons = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let mut first = None;
        for (label, icon, action, enabled) in actions {
            let button = gtk::Button::builder()
                .has_frame(false)
                .sensitive(enabled)
                .build();
            let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            content.append(&gtk::Image::from_icon_name(icon));
            let label = gtk::Label::new(Some(tr(label)));
            label.set_xalign(0.0);
            content.append(&label);
            button.set_child(Some(&content));
            if matches!(action, Action::Paste) && !self.busy.get() {
                body.clipboard()
                    .bind_property("formats", &button, "sensitive")
                    .transform_to(|_, formats: gdk::ContentFormats| {
                        Some(file_clipboard::available(&formats))
                    })
                    .sync_create()
                    .build();
                button.set_sensitive(file_clipboard::has_files(&body.clipboard()));
            }
            let menu = Rc::downgrade(self);
            let action = Rc::new(action);
            button.connect_clicked(move |_| {
                if let Some(menu) = menu.upgrade() {
                    if !matches!(action.as_ref(), Action::Paste) {
                        menu.close_popup();
                    }
                    menu.run(&action);
                }
            });
            if first.is_none() {
                first = Some(button.clone());
            }
            buttons.append(&button);
        }
        popup.set_child(Some(&buttons));
        popup.set_parent(&body);
        popup.set_pointing_to(Some(&gdk::Rectangle::new(
            point.x() as i32,
            point.y() as i32,
            1,
            1,
        )));
        let menu = Rc::downgrade(self);
        popup.connect_closed(move |popup| {
            if let Some(menu) = menu.upgrade() {
                let mut current = menu.popup.borrow_mut();
                if current.as_ref() == Some(popup) {
                    current.take();
                }
            }
            let popup = popup.clone();
            glib::idle_add_local_once(move || {
                if popup.parent().is_some() {
                    popup.unparent();
                }
            });
        });
        self.popup.replace(Some(popup.clone()));
        popup.popup();
        if let Some(first) = first {
            first.grab_focus();
        }
    }

    fn close_popup(&self) {
        let popup = self.popup.take();
        if let Some(popup) = popup {
            popup.popdown();
        }
    }

    fn run(self: &Rc<Self>, action: &Action) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        match action {
            Action::Create(kind) => self.prompt(NameAction::Create(*kind)),
            Action::Open(target) => open(&window, target.file.clone(), target.directory),
            Action::Rename(target) => self.prompt(NameAction::Rename(target.clone())),
            Action::Properties(target) => file_properties::show(
                window.upcast_ref(),
                &target.file,
                &target.name,
                &target.file.parse_name(),
            ),
            Action::Trash => self.trash_selection(),
            Action::Paste => self.paste(&window),
            Action::Refresh => self.entries.watch(),
            Action::Terminal => {
                let menu = self.clone();
                glib::spawn_future_local(async move {
                    let result = ensure_directory(&menu.entries.directory)
                        .await
                        .and_then(|path| open_terminal(&path));
                    menu.entries.watch();
                    if let Err(error) = result {
                        diagnostics::event("shell", "desktop_terminal_failed", 1);
                        show_error(&window, "Не удалось открыть терминал", &error);
                    }
                });
            }
        }
    }

    pub(super) fn popup_open(&self) -> bool {
        self.popup.borrow().is_some()
    }

    pub(super) fn select_all(&self) {
        let selection = &self.entries.selection;
        let populated = gtk::Bitset::new_empty();
        for (index, item) in self.entries.files.iter::<gio::FileInfo>().enumerate() {
            if item.is_ok_and(|info| file_for_info(&info).is_some()) {
                populated.add(index as u32);
            }
        }
        selection.set_selection(&populated, &gtk::Bitset::new_range(0, selection.n_items()));
    }

    pub(super) fn clear_selection(&self) {
        self.entries.selection.unselect_all();
    }

    fn selected(&self) -> impl Iterator<Item = Target> {
        let selection = self.entries.selection.selection();
        selected_positions(&selection)
            .filter_map(|index| {
                self.entries
                    .selection
                    .item(index)
                    .and_downcast::<gio::FileInfo>()
            })
            .filter_map(Target::from_info)
            .collect::<Vec<_>>()
            .into_iter()
    }

    pub(super) fn rename_selection(self: &Rc<Self>) {
        let mut selected = self.selected();
        if let Some(target) = selected.next()
            && selected.next().is_none()
        {
            self.prompt(NameAction::Rename(target));
        }
    }

    pub(super) fn trash_selection(self: &Rc<Self>) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let selected: Vec<_> = self.selected().collect();
        if selected.is_empty() || self.busy.replace(true) {
            return;
        }
        let menu = self.clone();
        glib::spawn_future_local(async move {
            let name = (selected.len() == 1).then(|| selected[0].name.as_str());
            if trash::confirm_move(&window, name, selected.len()).await {
                let (_, result) =
                    trash::move_files(selected.into_iter().map(|target| target.file).collect())
                        .await;
                menu.entries.schedule();
                if let Err(error) = result {
                    diagnostics::event("shell", "desktop_trash_failed", 1);
                    show_error(&window, "Не удалось переместить в корзину", &error);
                }
            }
            menu.busy.set(false);
        });
    }

    fn prompt(self: &Rc<Self>, action: NameAction) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        if self.busy.replace(true) {
            return;
        }
        let dialog = gtk::Window::builder()
            .title(tr(action.title()))
            .application(window.application().as_ref().expect("shell application"))
            .transient_for(&window)
            .destroy_with_parent(true)
            .default_width(420)
            .resizable(false)
            .modal(true)
            .build();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 10);
        content.set_margin_top(16);
        content.set_margin_bottom(16);
        content.set_margin_start(16);
        content.set_margin_end(16);
        let label = gtk::Label::new(Some(tr("Имя")));
        label.set_xalign(0.0);
        let name = gtk::Entry::builder().activates_default(true).build();
        label.set_mnemonic_widget(Some(&name));
        content.append(&label);
        content.append(&name);
        let picker = matches!(action, NameAction::Create(CreateKind::File))
            .then(|| file_templates::Picker::add(&content, &name));
        let error = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .visible(false)
            .build();
        error.add_css_class("error");
        content.append(&error);

        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        buttons.set_halign(gtk::Align::End);
        let cancel = gtk::Button::with_label(tr("Отмена"));
        let save = gtk::Button::with_label(tr(if matches!(action, NameAction::Rename(_)) {
            "Сохранить"
        } else {
            "Создать"
        }));
        save.add_css_class("suggested-action");
        buttons.append(&cancel);
        buttons.append(&save);
        content.append(&buttons);
        dialog.set_child(Some(&content));
        dialog.set_default_widget(Some(&save));
        gtk::prelude::GtkWindowExt::set_focus(&dialog, Some(&name));
        if let NameAction::Rename(target) = &action {
            name.set_text(&target.name);
            name.select_region(0, rename_selection_end(&target.name, target.directory));
        }
        save.set_sensitive(valid_name(&name.text()));
        let weak_save = save.downgrade();
        name.connect_changed(move |name| {
            if let Some(save) = weak_save.upgrade() {
                save.set_sensitive(valid_name(&name.text()));
            }
        });
        let keys = gtk::EventControllerKey::new();
        let weak = dialog.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape
                && let Some(dialog) = weak.upgrade()
            {
                dialog.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        dialog.add_controller(keys);
        let weak = dialog.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(dialog) = weak.upgrade() {
                dialog.close();
            }
        });

        let menu = self.clone();
        let pending = Rc::new(Cell::new(false));
        let closing = pending.clone();
        dialog.connect_close_request(move |_| {
            if closing.get() {
                glib::Propagation::Stop
            } else {
                menu.busy.set(false);
                glib::Propagation::Proceed
            }
        });
        let menu = self.clone();
        let weak = dialog.downgrade();
        let name = name.downgrade();
        let content = content.downgrade();
        let action = Rc::new(action);
        save.connect_clicked(move |_| {
            let (Some(dialog), Some(name), Some(content)) =
                (weak.upgrade(), name.upgrade(), content.upgrade())
            else {
                return;
            };
            let text = name.text();
            if !valid_name(&text) || pending.replace(true) {
                return;
            }
            let template = picker.as_ref().and_then(file_templates::Picker::selected);
            let action = action.clone();
            let pending = pending.clone();
            let error = error.clone();
            let menu = menu.clone();
            content.set_sensitive(false);
            glib::spawn_future_local(async move {
                let result = action.apply(&menu.entries.directory, &text, template).await;
                pending.set(false);
                match result {
                    Ok(()) => {
                        menu.entries.watch();
                        menu.entries.reload().await;
                        dialog.close();
                    }
                    Err(failure) => {
                        diagnostics::event("shell", "desktop_name_failed", 1);
                        error.set_label(failure.message());
                        error.set_visible(true);
                        content.set_sensitive(true);
                        name.grab_focus();
                    }
                }
            });
        });
        dialog.present();
    }

    fn receive_drop(self: &Rc<Self>, directory: gio::File, sources: Vec<PathBuf>) -> bool {
        let Some(window) = self.window.upgrade() else {
            return false;
        };
        if self.busy.replace(true) {
            return false;
        }
        let desktop = directory.equal(&self.entries.directory);
        let move_into_folder = !desktop
            && self.entries.directory.path().is_some_and(|path| {
                sources
                    .iter()
                    .all(|source| source.parent() == Some(path.as_path()))
            });
        let kind = if move_into_folder {
            self.entries.remember_positions();
            Kind::Move
        } else {
            Kind::Copy
        };
        let menu = self.clone();
        glib::spawn_future_local(async move {
            let batch = Batch { sources, kind };
            let result = apply_batch(batch, &directory, desktop, None).await;
            menu.entries.schedule();
            menu.busy.set(false);
            if let Err(error) = result {
                diagnostics::event("shell", "desktop_drop_failed", 1);
                let message = if kind == Kind::Move {
                    "Не удалось переместить объекты"
                } else {
                    "Не удалось скопировать объекты"
                };
                show_error(&window, message, &error);
            }
        });
        true
    }

    pub(super) fn clip(&self, kind: Kind) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let sources = self
            .selected()
            .map(|target| target.file.path())
            .collect::<Option<Vec<_>>>();
        if let Some(sources) = sources.filter(|sources| !sources.is_empty())
            && let Err(error) =
                file_clipboard::write(&window.clipboard(), Some(&Batch { sources, kind }))
        {
            show_error(
                &window,
                "Не удалось скопировать файлы в системный буфер",
                &error,
            );
        }
    }

    pub(super) fn paste_selection(self: &Rc<Self>) {
        if let Some(window) = self.window.upgrade()
            && file_clipboard::has_files(&window.clipboard())
        {
            self.paste(&window);
        }
    }

    fn paste(self: &Rc<Self>, window: &gtk::ApplicationWindow) {
        if self.busy.replace(true) {
            return;
        }
        let menu = self.clone();
        let window = window.clone();
        let clipboard = window.clipboard();
        let popup = self.popup.borrow().clone();
        glib::spawn_future_local(async move {
            let offer = file_clipboard::Offer::watch(&clipboard, Some(window.upcast_ref()));
            let batch = file_clipboard::read(&clipboard).await;
            if let Some(popup) = popup {
                popup.popdown();
            }
            let result = match batch {
                Ok(batch) => apply_batch(batch, &menu.entries.directory, true, Some(&offer)).await,
                Err(error) => Err(error),
            };
            menu.entries.watch();
            menu.busy.set(false);
            if let Err(error) = result {
                diagnostics::event("shell", "desktop_paste_failed", 1);
                show_error(&window, "Не удалось вставить объекты", &error);
            }
        });
    }
}

enum NameAction {
    Create(CreateKind),
    Rename(Target),
}

impl NameAction {
    fn title(&self) -> &'static str {
        match self {
            Self::Create(CreateKind::File) => "Новый файл…",
            Self::Create(CreateKind::Folder) => "Новая папка…",
            Self::Rename(_) => "Переименовать",
        }
    }

    async fn apply(
        &self,
        directory: &gio::File,
        name: &str,
        template: Option<file_templates::Source>,
    ) -> Result<(), glib::Error> {
        match self {
            Self::Create(kind) => {
                ensure_directory(directory).await?;
                match template {
                    Some(template) => file_templates::create(directory, name, template).await?,
                    None => create_entry(directory, name, *kind).await?,
                };
            }
            Self::Rename(target) if target.name != name => {
                target
                    .file
                    .set_display_name_future(name, glib::Priority::DEFAULT)
                    .await?;
            }
            Self::Rename(_) => {}
        }
        Ok(())
    }
}

async fn ensure_directory(directory: &gio::File) -> Result<std::path::PathBuf, glib::Error> {
    let path = directory.path().expect("desktop directory is local");
    let path_for_worker = path.clone();
    gio::spawn_blocking(move || std::fs::create_dir_all(path_for_worker))
        .await
        .map_err(|_| error(tr("Не удалось создать папку")))?
        .map_err(|failure| error(&failure.to_string()))?;
    Ok(path)
}

async fn apply_batch(
    batch: Batch,
    directory: &gio::File,
    create_root: bool,
    offer: Option<&file_clipboard::Offer>,
) -> Result<(), glib::Error> {
    let destination = if create_root {
        ensure_directory(directory).await?
    } else {
        directory
            .path()
            .ok_or_else(|| error(tr("Нужен файл или папка")))?
    };
    let sources = batch.sources.clone();
    let kind = batch.kind;
    let (completed, result) = gio::spawn_blocking(move || {
        let mut completed = HashSet::new();
        let mut first_error = None;
        for source in sources {
            match transfer(&source, &destination, kind, false) {
                Ok(_) => {
                    completed.insert(source);
                }
                Err(failure) => {
                    first_error.get_or_insert(failure);
                }
            }
        }
        (completed, first_error)
    })
    .await
    .map_err(|_| error(tr("Не удалось вставить объекты")))?;
    if let Some(offer) = offer
        && offer.finish(batch, &completed).is_err()
    {
        diagnostics::event("shell", "desktop_clipboard_update_failed", 1);
    }
    result.map_or(Ok(()), |failure| Err(error(&failure.to_string())))
}

fn error(message: &str) -> glib::Error {
    glib::Error::new(gio::IOErrorEnum::Failed, message)
}
