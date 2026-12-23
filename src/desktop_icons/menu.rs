mod files;
mod input;

use files::{NameAction, ensure_directory};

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
    Personalize,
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
                    "Персонализация",
                    "preferences-desktop-theme-symbolic",
                    Action::Personalize,
                    true,
                ),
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
            Action::Personalize => {
                glib::spawn_future_local(async move {
                    let result = async {
                        let bus = gio::bus_get_future(gio::BusType::Session).await?;
                        bus.call_future(
                            Some("org.mosaic.Shell1"),
                            "/org/mosaic/Shell1",
                            "org.mosaic.Shell1",
                            "OpenSettings",
                            Some(&("personalization",).to_variant()),
                            None,
                            gio::DBusCallFlags::NO_AUTO_START,
                            3000,
                        )
                        .await
                    }
                    .await;
                    if let Err(error) = result {
                        show_error(&window, tr("Не удалось открыть настройки"), &error);
                    }
                });
            }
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
}
