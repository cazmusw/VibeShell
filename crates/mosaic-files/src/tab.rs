use crate::address::AddressBar;
use crate::filesystem::{self, FileEntry, display_location, resolve_location};
use crate::locale::tr;
use crate::transfer::{self, Batch, Kind, TransferError};
use crate::{Browser, admin, archives, photos, properties, system_search, templates};
use glib::translate::IntoGlib;
use gtk::{gdk, gio, glib, pango, prelude::*};
use mosaic_core::files::navigation::{History, Navigation};
use mosaic_files::file_actions::{
    CreateKind, create_entry, open_terminal, rename_selection_end, valid_name,
};
use mosaic_files::trash::TrashState;
use mosaic_files::{file_clipboard, file_drag, windows_launch};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
};

#[path = "tab/clipboard.rs"]
mod clipboard;
#[path = "tab/compose.rs"]
mod compose;
#[path = "tab/controls.rs"]
mod controls;
#[path = "tab/list_view.rs"]
mod list_view;
#[path = "tab/menu.rs"]
mod menu;
#[path = "tab/mutations.rs"]
mod mutations;
#[path = "tab/navigation.rs"]
mod navigation;
#[path = "tab/opening.rs"]
mod opening;
#[path = "tab/widgets.rs"]
mod widgets;

pub use clipboard::Clipboard;
pub(crate) use list_view::ViewMode;
pub use widgets::icon_button;
pub(crate) use widgets::unparent_popup;

type ItemContext = Rc<RefCell<Weak<Tab>>>;

#[derive(Clone, Copy)]
pub enum Command {
    Back,
    Forward,
    Up,
    Refresh,
    Location,
    Search,
    Hidden,
    NewFolder,
    NewFile,
    Properties,
    CopyPath,
    Rename,
    Trash,
    EmptyTrash,
    Clip(Kind),
    Paste,
    Details,
    Icons,
}

pub struct Tab {
    pub page: gtk::Box,
    pub title: gtk::Label,
    history: RefCell<History>,
    request: RefCell<Option<glib::JoinHandle<()>>>,
    loaded: Cell<bool>,
    mutating: Cell<bool>,
    address: AddressBar,
    context_menu: RefCell<Option<gtk::Popover>>,
    search: gtk::SearchEntry,
    hidden: Cell<bool>,
    back: gtk::Button,
    forward: gtk::Button,
    up: gtk::Button,
    refresh: gtk::Button,
    empty_trash: gtk::Button,
    create: gtk::MenuButton,
    rename: gtk::Button,
    trash: gtk::Button,
    copy: gtk::Button,
    cut: gtk::Button,
    paste: gtk::Button,
    clipboard: Rc<Clipboard>,
    browser: Weak<Browser>,
    pub pinned: gtk::Box,
    inspector: crate::inspector::Inspector,
    status: gtk::Label,
    notice: gtk::Label,
    empty: gtk::Label,
    content: gtk::Stack,
    list: gtk::ColumnView,
    grid: gtk::GridView,
    view_mode: Cell<ViewMode>,
    item_context: ItemContext,
    view_switches: gtk::Box,
    row_mode: gtk::ToggleButton,
    table_mode: gtk::ToggleButton,
    icon_mode: gtk::ToggleButton,
    rows: gio::ListStore,
    filtered: gtk::FilterListModel,
    filter: gtk::CustomFilter,
    selection: gtk::MultiSelection,
    size_sorter: gtk::CustomSorter,
    resort_pending: Cell<bool>,
    folder_roster: RefCell<Rc<HashMap<PathBuf, filesystem::FolderSize>>>,
    open_size_paths: RefCell<Vec<PathBuf>>,
    pending_size_keys: RefCell<HashMap<PathBuf, filesystem::FolderSize>>,
    size_epoch: Cell<u64>,
    size_status_dirty: Cell<bool>,
    visible_folders: RefCell<HashMap<usize, PathBuf>>,
    priority_pending: Cell<bool>,
}

impl Drop for Tab {
    fn drop(&mut self) {
        self.close_context_menu();
        if let Some(task) = self.request.get_mut().take() {
            task.abort();
        }
    }
}
