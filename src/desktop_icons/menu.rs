use super::{DesktopEntries, file_for_info, open, selected_positions, show_error};
use crate::{
    diagnostics,
    file_actions::{CreateKind, create_entry, open_terminal, rename_selection_end, valid_name},
    file_properties, file_templates,
    file_transfer::{Kind, transfer},
    files_locale::tr,
    trash,
};
use gtk::{gdk, gio, glib, graphene, prelude::*};
use std::{
    cell::{Cell, RefCell},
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

    pub(super) fn bind_item(self: &Rc<Self>, row: &gtk::Box, item: &gtk::ListItem) {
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
                        Some(
                            formats.contains_type(gdk::FileList::static_type())
                                || formats.contain_mime_type("text/uri-list"),
                        )
                    })
                    .sync_create()
                    .build();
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

    fn paste(self: &Rc<Self>, window: &gtk::ApplicationWindow) {
        if self.busy.replace(true) {
            return;
        }
        let menu = self.clone();
        let window = window.clone();
        let clipboard = window.clipboard();
        let popup = self.popup.borrow().clone();
        glib::spawn_future_local(async move {
            let sources = futures_lite::future::or(read_clipboard(&clipboard), async {
                glib::timeout_future(std::time::Duration::from_secs(5)).await;
                Err(error(tr("Буфер обмена не ответил")))
            })
            .await;
            if let Some(popup) = popup {
                popup.popdown();
            }
            let result = match sources {
                Ok(sources) => copy_to_desktop(sources, &menu.entries.directory).await,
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

async fn read_clipboard(
    clipboard: &gdk::Clipboard,
) -> Result<Vec<std::path::PathBuf>, glib::Error> {
    const LIMIT: usize = 1024 * 1024;
    let (stream, _) = clipboard
        .read_future(&["text/uri-list"], glib::Priority::DEFAULT)
        .await?;
    let mut buffer = Vec::new();
    loop {
        let bytes = stream
            .read_bytes_future(16384, glib::Priority::DEFAULT)
            .await?;
        if bytes.is_empty() {
            break;
        }
        if buffer.len() + bytes.len() > LIMIT || bytes.contains(&0) {
            return Err(error(tr("Некорректный список файлов в буфере обмена")));
        }
        buffer.extend_from_slice(&bytes);
    }
    let text = std::str::from_utf8(&buffer)
        .map_err(|_| error(tr("Некорректный список файлов в буфере обмена")))?;
    let sources = local_clipboard_paths(text)?;
    if sources.is_empty() {
        return Err(error(tr("В буфере обмена нет файлов")));
    }
    Ok(sources)
}

fn local_clipboard_paths(text: &str) -> Result<Vec<std::path::PathBuf>, glib::Error> {
    glib::Uri::list_extract_uris(text)
        .iter()
        .map(|uri| {
            let (path, host) = glib::filename_from_uri(uri)?;
            if host.is_some_and(|host| !host.is_empty() && !host.eq_ignore_ascii_case("localhost"))
            {
                return Err(error(tr("Для вставки нужны локальные файлы")));
            }
            Ok(path)
        })
        .collect()
}

#[cfg(test)]
#[test]
fn clipboard_file_uris_keep_local_paths_and_reject_remote_hosts() {
    use std::path::PathBuf;
    assert_eq!(
        local_clipboard_paths(
            "# copied files\r\nfile:///tmp/one%20file\r\nfile://localhost/tmp/two\r\n"
        )
        .unwrap(),
        [PathBuf::from("/tmp/one file"), PathBuf::from("/tmp/two")]
    );
    assert!(local_clipboard_paths("file://remote.invalid/tmp/one\r\n").is_err());
    assert!(local_clipboard_paths("https://example.invalid/one\r\n").is_err());
}

async fn copy_to_desktop(
    sources: Vec<std::path::PathBuf>,
    directory: &gio::File,
) -> Result<(), glib::Error> {
    let destination = ensure_directory(directory).await?;
    gio::spawn_blocking(move || {
        let mut first_error = None;
        for source in sources {
            if let Err(failure) = transfer(&source, &destination, Kind::Copy, false) {
                first_error.get_or_insert(failure);
            }
        }
        first_error.map_or(Ok(()), |failure| Err(error(&failure.to_string())))
    })
    .await
    .map_err(|_| error(tr("Не удалось вставить объекты")))?
}

fn error(message: &str) -> glib::Error {
    glib::Error::new(gio::IOErrorEnum::Failed, message)
}
