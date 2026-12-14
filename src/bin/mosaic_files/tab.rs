use crate::address::AddressBar;
use crate::filesystem::{self, FileEntry, display_location, resolve_location};
use crate::locale::tr;
use crate::navigation::{History, Navigation};
use crate::transfer::{self, Batch, Kind, TransferError};
use crate::{Browser, admin, archives, folder_sizes, photos, properties, system_search, templates};
use glib::translate::IntoGlib;
use gtk::{gdk, gio, glib, pango, prelude::*};
use mosaic_shell_tools::file_actions::{
    CreateKind, create_entry, open_terminal, rename_selection_end, valid_name,
};
use mosaic_shell_tools::trash::TrashState;
use mosaic_shell_tools::{file_clipboard, file_drag, windows_launch};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
};

type ItemContext = Rc<RefCell<Weak<Tab>>>;
const MODIFIED_WIDTH: i32 = 155;
const TYPE_WIDTH: i32 = 140;
const SIZE_WIDTH: i32 = 96;
const TABLE_RESIZE_MARGIN: i32 = 8;

#[derive(Clone, Copy)]
enum ItemAction {
    Open,
    OpenTab,
    OpenWindow,
    Terminal,
    Pack,
    Unpack,
    OpenAsAdministrator,
    ToggleBookmark,
    CopyPath,
    Properties,
    Create(CreateKind),
    Command(Command),
}

impl ItemAction {
    fn hidden_when_disabled(self) -> bool {
        matches!(
            self,
            Self::OpenTab
                | Self::OpenWindow
                | Self::Terminal
                | Self::OpenAsAdministrator
                | Self::ToggleBookmark
                | Self::Pack
                | Self::Unpack
        )
    }

    fn menu_icon(self) -> &'static str {
        match self {
            Self::Open => "document-open-symbolic",
            Self::OpenTab => "tab-new-symbolic",
            Self::OpenWindow => "window-new-symbolic",
            Self::Terminal => "utilities-terminal-symbolic",
            Self::Pack => "package-x-generic-symbolic",
            Self::Unpack => "folder-download-symbolic",
            Self::OpenAsAdministrator => "changes-prevent-symbolic",
            Self::ToggleBookmark => "bookmark-new-symbolic",
            Self::CopyPath | Self::Command(Command::Clip(Kind::Copy)) => "edit-copy-symbolic",
            Self::Command(Command::Clip(Kind::Move)) => "edit-cut-symbolic",
            Self::Properties => "document-properties-symbolic",
            Self::Create(CreateKind::File) => "document-new-symbolic",
            Self::Create(CreateKind::Folder) => "folder-new-symbolic",
            Self::Command(Command::Rename) => "document-edit-symbolic",
            Self::Command(Command::Trash) => "user-trash-symbolic",
            Self::Command(_) => "view-refresh-symbolic",
        }
    }

    fn shortcut(self) -> Option<&'static str> {
        match self {
            Self::Command(Command::Clip(Kind::Copy)) => Some("Ctrl+C"),
            Self::Command(Command::Clip(Kind::Move)) => Some("Ctrl+X"),
            Self::Command(Command::Rename) => Some("F2"),
            Self::Command(Command::Refresh) => Some("F5"),
            Self::Open => Some("Enter"),
            Self::CopyPath => Some("Ctrl+Shift+C"),
            Self::Properties => Some("Alt+Enter"),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct Clipboard {
    watch: RefCell<Option<(gdk::Clipboard, glib::SignalHandlerId)>>,
    busy: Cell<bool>,
    tabs: RefCell<Vec<Weak<Tab>>>,
}

impl Clipboard {
    pub fn watch(self: &Rc<Self>, clipboard: gdk::Clipboard) {
        let weak = Rc::downgrade(self);
        let handler = clipboard.connect_changed(move |_| {
            if let Some(clipboard) = weak.upgrade() {
                clipboard.sync();
            }
        });
        self.watch.replace(Some((clipboard, handler)));
    }

    fn tabs(&self) -> Vec<Rc<Tab>> {
        let mut tabs = self.tabs.borrow_mut();
        tabs.retain(|tab| tab.strong_count() > 0);
        tabs.iter().filter_map(Weak::upgrade).collect()
    }

    fn sync(&self) {
        for tab in self.tabs() {
            tab.update_controls();
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        if let Some((clipboard, handler)) = self.watch.get_mut().take() {
            clipboard.disconnect(handler);
        }
    }
}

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
    table_mode: gtk::ToggleButton,
    icon_mode: gtk::ToggleButton,
    rows: gio::ListStore,
    filtered: gtk::FilterListModel,
    filter: gtk::CustomFilter,
    selection: gtk::MultiSelection,
    size_sorter: gtk::CustomSorter,
    resort_pending: Cell<bool>,
}

impl Tab {
    pub fn new(
        directory: &gio::File,
        clipboard: Rc<Clipboard>,
        browser: Weak<Browser>,
    ) -> Rc<Self> {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let title = gtk::Label::new(Some(&display_location(directory)));
        title.set_width_chars((title.text().chars().count() as i32).clamp(8, 28));
        title.connect_label_notify(|title| {
            title.set_width_chars((title.text().chars().count() as i32).clamp(8, 28));
        });
        title.set_max_width_chars(29);
        title.set_ellipsize(pango::EllipsizeMode::Middle);

        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        toolbar.add_css_class("files-toolbar");
        let back = icon_button("go-previous-symbolic", tr("Назад (Alt+←)"));
        let forward = icon_button("go-next-symbolic", tr("Вперёд (Alt+→)"));
        let up = icon_button("go-up-symbolic", tr("На уровень выше (Alt+↑)"));
        let refresh = icon_button("view-refresh-symbolic", tr("Обновить (F5)"));
        let empty_trash = gtk::Button::with_label(tr("Очистить корзину"));
        empty_trash.set_visible(false);
        let address = AddressBar::new();
        toolbar.append(&back);
        toolbar.append(&forward);
        toolbar.append(&up);
        toolbar.append(&refresh);
        toolbar.append(&address.widget);
        let toolbar_viewport = compact_toolbar(&toolbar, &[&forward, &refresh], 340);
        page.append(&toolbar_viewport);

        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        actions.add_css_class("files-actions");
        let (create, create_title) = crate::commands::create_menu();
        let rename = icon_button("document-edit-symbolic", tr("Переименовать (F2)"));
        let trash = icon_button("user-trash-symbolic", tr("Переместить в корзину"));
        let search = gtk::SearchEntry::builder()
            .placeholder_text(tr("Поиск по системе"))
            .tooltip_text(tr("Введите имя файла или папки и нажмите Enter."))
            .build();
        actions.append(&create);
        actions.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        let cut = icon_button("edit-cut-symbolic", tr("Вырезать (Ctrl+X)"));
        let copy = icon_button("edit-copy-symbolic", tr("Копировать (Ctrl+C)"));
        let paste = icon_button("edit-paste-symbolic", tr("Вставить (Ctrl+V)"));
        actions.append(&cut);
        actions.append(&copy);
        actions.append(&paste);
        actions.append(&rename);
        actions.append(&trash);
        actions.append(&gtk::Separator::new(gtk::Orientation::Vertical));

        search.set_width_chars(21);
        toolbar.append(&search);
        toolbar.append(&empty_trash);
        let narrow_search = search.downgrade();
        toolbar_viewport
            .hadjustment()
            .connect_page_size_notify(move |width| {
                if let Some(search) = narrow_search.upgrade() {
                    search.set_width_chars(if width.page_size() >= 900.0 { 26 } else { 6 });
                }
            });
        let (sort, sort_title) =
            crate::commands::menu("view-sort-ascending-symbolic", tr("Сортировать"));
        let (view, view_title) = crate::commands::menu("view-list-symbolic", tr("Просмотреть"));
        let table_mode = crate::commands::view_button("view-list-symbolic", tr("Таблица"));
        let icon_mode = crate::commands::view_button("view-grid-symbolic", tr("Значки"));
        icon_mode.set_group(Some(&table_mode));
        table_mode.set_active(true);
        actions.append(&sort);
        actions.append(&view);
        actions.append(&crate::settings_button());
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        actions.append(&spacer);
        let info = gtk::ToggleButton::new();
        let caption = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        caption.append(&gtk::Image::from_icon_name("sidebar-show-right-symbolic"));
        let info_title = gtk::Label::new(Some(tr("Сведения")));
        caption.append(&info_title);
        info.set_child(Some(&caption));
        info.set_tooltip_text(Some(tr("Сведения")));
        actions.append(&info);
        let actions_viewport =
            compact_toolbar(&actions, &[&rename, &trash, &cut, &copy, &paste], 860);
        page.append(&actions_viewport);

        let notice = gtk::Label::new(None);
        notice.add_css_class("files-notice");
        notice.set_wrap(true);
        notice.set_wrap_mode(pango::WrapMode::WordChar);
        notice.set_xalign(0.0);
        notice.set_selectable(true);
        notice.set_max_width_chars(60);
        notice.set_visible(false);
        page.append(&notice);

        let rows = gio::ListStore::new::<glib::BoxedAnyObject>();
        let filter = gtk::CustomFilter::new(|_| true);
        let filtered = gtk::FilterListModel::new(Some(rows.clone()), Some(filter.clone()));
        let item_context: ItemContext = Rc::default();
        let window_width = browser
            .upgrade()
            .and_then(|browser| browser.window.upgrade())
            .map_or(1000, |window| {
                if window.width() > 0 {
                    window.width()
                } else {
                    window.default_width()
                }
            });
        let name_width = (window_width
            - crate::PLACES_WIDTH
            - 3
            - MODIFIED_WIDTH
            - TYPE_WIDTH
            - SIZE_WIDTH
            - TABLE_RESIZE_MARGIN)
            .max(150);
        let (list, selection, size_sorter) = file_list(&filtered, &item_context, name_width);
        crate::commands::install_sort(&sort, &list);
        let grid = gtk::GridView::new(
            Some(selection.clone()),
            Some(file_factory(true, &item_context)),
        );
        grid.add_css_class("files-grid");
        grid.set_min_columns(1);
        grid.set_max_columns(14);
        grid.set_enable_rubberband(true);
        let empty = gtk::Label::new(None);
        empty.add_css_class("files-empty");
        empty.set_wrap(true);
        empty.set_justify(gtk::Justification::Center);
        let content = gtk::Stack::builder().vexpand(true).focusable(true).build();
        let details = file_scroller(&list, gtk::PolicyType::External);
        fit_table_columns(&list, &details.hadjustment());
        content.add_named(&details, Some("details"));
        content.add_named(&file_scroller(&grid, gtk::PolicyType::Never), Some("icons"));
        content.add_named(&empty, Some("empty"));
        let pinned = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let places = browser
            .upgrade()
            .expect("browser owns the new tab")
            .places(&pinned);
        let inspector = crate::inspector::Inspector::new();
        info.set_active(window_width >= 1100);
        let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        content.set_hexpand(true);
        body.append(&content);
        body.append(&inspector.panel);
        let split = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&places)
            .end_child(&body)
            .wide_handle(true)
            .position(crate::PLACES_WIDTH)
            .resize_start_child(false)
            .shrink_start_child(false)
            .shrink_end_child(true)
            .build();
        page.append(&split);
        // Preserve the menu buttons when a narrow window cannot fit their captions.
        let captions =
            [create_title, sort_title, view_title, info_title].map(|label| label.downgrade());
        let panel = inspector.panel.downgrade();
        let toggle = info.downgrade();
        let layout = move |width: i32| {
            if let (Some(panel), Some(toggle)) = (panel.upgrade(), toggle.upgrade()) {
                for label in captions.iter().filter_map(glib::WeakRef::upgrade) {
                    label.set_visible(width >= 615);
                }
                toggle.set_sensitive(width >= 760);
                panel.set_visible(width >= 760 && toggle.is_active());
                panel.set_width_request((width / 4).clamp(236, 340));
            }
        };
        layout(window_width);
        let resize = layout.clone();
        actions_viewport
            .hadjustment()
            .connect_page_size_notify(move |a| resize(a.page_size() as i32));
        let viewport = actions_viewport.downgrade();
        info.connect_toggled(move |_| {
            if let Some(viewport) = viewport.upgrade() {
                layout(viewport.hadjustment().page_size() as i32);
            }
        });

        let status = gtk::Label::new(None);
        status.set_xalign(0.0);
        status.set_hexpand(true);
        status.set_ellipsize(pango::EllipsizeMode::End);
        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        footer.add_css_class("files-status");
        footer.append(&status);
        footer.append(&table_mode);
        footer.append(&icon_mode);
        page.append(&footer);
        let tab = Rc::new(Self {
            page,
            title,
            history: RefCell::new(History::new(directory.uri().into())),
            request: RefCell::new(None),
            loaded: Cell::new(false),
            mutating: Cell::new(false),
            address,
            context_menu: RefCell::default(),
            search,
            hidden: Cell::new(false),
            back,
            forward,
            up,
            refresh,
            empty_trash,
            create,
            rename,
            trash,
            cut,
            copy,
            paste,
            clipboard,
            browser,
            pinned,
            inspector,
            status,
            notice,
            empty,
            content,
            list: list.clone(),
            grid: grid.clone(),
            table_mode,
            icon_mode,
            rows,
            filtered,
            filter,
            selection,
            size_sorter,
            resort_pending: Cell::new(false),
        });
        *item_context.borrow_mut() = Rc::downgrade(&tab);
        let weak = Rc::downgrade(&tab);
        crate::commands::install_view(&view, move || {
            weak.upgrade()
                .map(|tab| (tab.icon_mode.is_active(), tab.hidden.get()))
        });
        tab.connect(&list, &grid);
        tab.sync_address();
        tab.clipboard.tabs.borrow_mut().push(Rc::downgrade(&tab));
        tab.update_filter();
        tab.update_controls();
        tab
    }

    fn connect(self: &Rc<Self>, list: &gtk::ColumnView, grid: &gtk::GridView) {
        // A click in the file area also transfers focus when the folder is empty.
        let focus_files = gtk::GestureClick::new();
        focus_files.set_button(gdk::BUTTON_PRIMARY);
        focus_files.set_propagation_phase(gtk::PropagationPhase::Capture);
        focus_files.connect_pressed(|gesture, _, _, _| {
            if let Some(view) = gesture.widget()
                && let Some(window) = view.root().and_downcast::<gtk::Window>()
                && GtkWindowExt::focus(&window)
                    .is_none_or(|focus| focus != view && !focus.is_ancestor(&view))
            {
                view.grab_focus();
            }
        });
        self.content.add_controller(focus_files);

        let tab = Rc::downgrade(self);
        file_drag::target(
            &self.content,
            true,
            move || {
                let tab = tab.upgrade()?;
                let directory = tab.directory().path()?;
                (tab.create.is_sensitive() && !tab.clipboard.busy.get()).then_some((tab, directory))
            },
            |(tab, directory), sources| {
                if tab.directory().path().as_ref() != Some(&directory)
                    || tab.clipboard.busy.get()
                    || !tab.create.is_sensitive()
                {
                    return false;
                }
                tab.transfer_batch(Some(Batch {
                    sources,
                    kind: Kind::Copy,
                }));
                true
            },
        );
        for (button, command) in [
            (&self.back, Command::Back),
            (&self.forward, Command::Forward),
            (&self.up, Command::Up),
            (&self.refresh, Command::Refresh),
            (&self.rename, Command::Rename),
            (&self.trash, Command::Trash),
            (&self.empty_trash, Command::EmptyTrash),
            (&self.cut, Command::Clip(Kind::Move)),
            (&self.copy, Command::Clip(Kind::Copy)),
            (&self.paste, Command::Paste),
            (&self.address.edit, Command::Location),
        ] {
            let tab = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(tab) = tab.upgrade() {
                    tab.command(command);
                }
            });
        }
        let tab = Rc::downgrade(self);
        self.address.entry.connect_activate(move |entry| {
            if let Some(tab) = tab.upgrade() {
                let text = entry.text();
                tab.address.finish();
                if !text.is_empty() {
                    tab.open_request(resolve_location(&text, &tab.directory()));
                }
            }
        });
        let tab = Rc::downgrade(self);
        self.address.connect_edit_blank(move || {
            if let Some(tab) = tab.upgrade() {
                tab.command(Command::Location);
            }
        });
        let tab = Rc::downgrade(self);
        self.search.connect_activate(move |search| {
            let query = search.text();
            let query = query.trim();
            if !query.is_empty()
                && let Some(tab) = tab.upgrade()
                && !tab.mutating.get()
                && let Some(parent) = tab.parent_window()
            {
                let reveal = Rc::downgrade(&tab);
                system_search::show(&parent, query, tab.hidden.get(), move |path| {
                    if let Some(tab) = reveal.upgrade()
                        && let Some(directory) = path.parent()
                    {
                        tab.reveal(
                            gio::File::for_path(directory),
                            vec![gio::File::for_path(path)],
                        );
                    }
                });
            }
        });
        self.search
            .connect_stop_search(|search| search.set_text(""));
        let tab = Rc::downgrade(self);
        self.filtered.connect_items_changed(move |_, _, _, _| {
            if let Some(tab) = tab.upgrade() {
                tab.update_status();
            }
        });
        let tab = Rc::downgrade(self);
        self.selection.connect_selection_changed(move |_, _, _| {
            if let Some(tab) = tab.upgrade() {
                tab.close_context_menu();
                tab.update_controls();
                tab.update_status();
            }
        });
        let tab = Rc::downgrade(self);
        list.connect_activate(move |_, position| {
            if let Some(tab) = tab.upgrade() {
                tab.open_at(position);
            }
        });
        let tab = Rc::downgrade(self);
        grid.connect_activate(move |_, position| {
            if let Some(tab) = tab.upgrade() {
                tab.open_at(position);
            }
        });
        let tab = Rc::downgrade(self);
        self.icon_mode.connect_toggled(move |_| {
            if let Some(tab) = tab.upgrade() {
                tab.close_context_menu();
                tab.update_status();
            }
        });
        let tab = Rc::downgrade(self);
        self.page.connect_unmap(move |_| {
            if let Some(tab) = tab.upgrade() {
                tab.close_context_menu();
            }
        });
        let tab = Rc::downgrade(self);
        let clear = gtk::GestureClick::new();
        clear.set_button(gdk::BUTTON_PRIMARY);
        clear.set_propagation_phase(gtk::PropagationPhase::Capture);
        clear.connect_pressed(move |gesture, _, x, y| {
            let Some(tab) = tab.upgrade() else { return };
            if gesture
                .current_event_state()
                .intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK)
            {
                return;
            }
            let mut pick = tab.content.pick(x, y, gtk::PickFlags::DEFAULT);
            while let Some(widget) = pick {
                if widget == tab.content {
                    break;
                }
                match widget.css_name().as_str() {
                    "header" | "scrollbar" | "button" | "popover" => return,
                    "row" | "child" => {
                        // Include padding around the cell. Keep the sequence available
                        // for GTK's range selection, double-click and drag handlers.
                        let mut cell = widget.first_child();
                        while let Some(child) = cell {
                            if child.activate_action("files-row.select", None).is_ok() {
                                break;
                            }
                            cell = child.first_child();
                        }
                        return;
                    }
                    _ => {}
                }
                pick = widget.parent();
            }
            tab.selection.unselect_all();
        });
        self.content.add_controller(clear);

        // Only file views own Delete. Editors, search and rename dialogs keep theirs.
        let delete = gtk::EventControllerKey::new();
        delete.set_propagation_phase(gtk::PropagationPhase::Capture);
        let tab = Rc::downgrade(self);
        delete.connect_key_pressed(move |_, key, _, modifiers| {
            if matches!(key, gdk::Key::Delete | gdk::Key::KP_Delete)
                && !modifiers.intersects(
                    gdk::ModifierType::CONTROL_MASK
                        | gdk::ModifierType::SHIFT_MASK
                        | gdk::ModifierType::ALT_MASK
                        | gdk::ModifierType::SUPER_MASK,
                )
                && let Some(tab) = tab.upgrade()
                && tab.trash.is_sensitive()
            {
                tab.command(Command::Trash);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.content.add_controller(delete);
        let tab = Rc::downgrade(self);
        let context_click = gtk::GestureClick::new();
        context_click.set_button(gdk::BUTTON_SECONDARY);
        context_click.set_propagation_phase(gtk::PropagationPhase::Capture);
        context_click.connect_released(move |gesture, _, x, y| {
            let (Some(tab), Some(anchor)) = (tab.upgrade(), gesture.widget()) else {
                return;
            };
            let mut target = anchor.pick(x, y, gtk::PickFlags::DEFAULT);
            while let Some(widget) = target {
                if widget == anchor {
                    break;
                }
                if ["files-name", "files-detail", "files-tile"]
                    .iter()
                    .any(|class| widget.has_css_class(class))
                {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    let _ = widget.activate_action("files-row.menu", Some(&(x, y).to_variant()));
                    return;
                }
                target = widget.parent();
            }
            if let Some((_, first)) = gtk::BitsetIter::init_first(&tab.selection.selection())
                && tab.selection.selection().size() > 1
            {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                tab.show_context_menu(Some(first), &anchor, x, y);
            } else if tab.create.is_sensitive() {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                tab.show_context_menu(None, &anchor, x, y);
            }
        });
        self.content.add_controller(context_click);
    }

    pub fn finish_address(&self) {
        self.address.finish();
    }

    fn sync_address(self: &Rc<Self>) {
        let tab = Rc::downgrade(self);
        self.address.update(&self.directory(), move |target| {
            if let Some(tab) = tab.upgrade()
                && !target.equal(&tab.directory())
            {
                tab.open_directory(target.clone());
            }
        });
    }

    fn open_at(self: &Rc<Self>, position: u32) {
        if !self.loading()
            && let Some(entry) = self
                .selection
                .item(position)
                .and_downcast::<glib::BoxedAnyObject>()
        {
            let entry = entry.borrow::<FileEntry>();
            if entry.is_directory {
                self.open_directory(entry.file.clone());
            } else {
                self.open_file(entry.file.clone());
            }
        }
    }

    fn run_windows_file(self: &Rc<Self>, path: PathBuf) {
        let tab = Rc::downgrade(self);
        let parent = self
            .parent_window()
            .map(|window| window.downgrade())
            .unwrap_or_default();
        glib::spawn_future_local(async move {
            if let Err(error) = windows_launch::launch(&path, parent).await
                && let Some(tab) = tab.upgrade()
            {
                tab.file_error(
                    "windows_launch_failed",
                    tr("Не удалось запустить Windows-приложение"),
                    &error,
                );
            }
        });
    }

    fn show_context_menu(
        self: &Rc<Self>,
        position: Option<u32>,
        anchor: &gtk::Widget,
        x: f64,
        y: f64,
    ) {
        if self.loading()
            || self.mutating.get()
            || position.is_some_and(|position| position >= self.selection.n_items())
        {
            return;
        }
        let point = gtk::graphene::Point::new(x as f32, y as f32);
        let Some(point) = anchor.compute_point(&self.page, &point) else {
            return;
        };
        self.close_context_menu();
        if let Some(position) = position
            && !self.selection.is_selected(position)
            && self.selection.selection().size() <= 1
        {
            self.selection.select_item(position, true);
        }
        let menu = gtk::Box::new(gtk::Orientation::Vertical, 1);
        menu.add_css_class("files-context-actions");
        let directory = self.directory();
        let item = position.and_then(|position| self.entry_target(position));
        let local_folder = item
            .as_ref()
            .filter(|(_, directory)| *directory)
            .and_then(|(file, _)| file.path());
        let local_directory = directory.path();
        let archive = item
            .as_ref()
            .filter(|(_, folder)| !folder)
            .and_then(|(file, _)| file.path())
            .is_some_and(|path| archives::is_zip(&path));
        let single_archive = archive && self.selection.selection().size() == 1;
        let pinned = local_folder
            .as_deref()
            .or(local_directory.as_deref())
            .is_some_and(|path| {
                self.browser
                    .upgrade()
                    .is_some_and(|browser| browser.is_bookmarked(path))
            });
        let bookmark = if pinned {
            "Открепить папку"
        } else {
            "Закрепить папку слева"
        };
        let create = [
            (
                "Новый файл…",
                ItemAction::Create(CreateKind::File),
                self.create.is_sensitive(),
            ),
            (
                "Новая папка…",
                ItemAction::Create(CreateKind::Folder),
                self.create.is_sensitive(),
            ),
        ];
        let refresh = (
            "Обновить",
            ItemAction::Command(Command::Refresh),
            self.refresh.is_sensitive(),
        );
        let terminal = (
            "Открыть терминал в папке",
            ItemAction::Terminal,
            if position.is_some() {
                local_folder.is_some()
            } else {
                self.loaded.get() && local_directory.is_some()
            },
        );
        let single = self.selection.selection().size() == 1;
        let folder = single && item.as_ref().is_some_and(|(_, directory)| *directory);
        let item_sections: &[&[(&str, ItemAction, bool)]] = &[
            &[
                (
                    "Вырезать",
                    ItemAction::Command(Command::Clip(Kind::Move)),
                    self.cut.is_sensitive(),
                ),
                (
                    "Копировать",
                    ItemAction::Command(Command::Clip(Kind::Copy)),
                    self.copy.is_sensitive(),
                ),
                (
                    "Переименовать",
                    ItemAction::Command(Command::Rename),
                    self.rename.is_sensitive(),
                ),
                (
                    "В корзину",
                    ItemAction::Command(Command::Trash),
                    self.trash.is_sensitive(),
                ),
            ],
            &[
                (
                    if archive {
                        "Открыть архив"
                    } else {
                        "Открыть"
                    },
                    ItemAction::Open,
                    single,
                ),
                ("Открыть в новой вкладке", ItemAction::OpenTab, folder),
                ("Открыть в новом окне", ItemAction::OpenWindow, folder),
            ],
            &[("Копировать путь", ItemAction::CopyPath, true)],
            &[("Свойства", ItemAction::Properties, single)],
            &[
                (
                    bookmark,
                    ItemAction::ToggleBookmark,
                    local_folder.is_some() && self.selection.selection().size() == 1,
                ),
                ("Запаковать…", ItemAction::Pack, local_directory.is_some()),
                ("Распаковать…", ItemAction::Unpack, single_archive),
                (
                    "Открыть с правами администратора…",
                    ItemAction::OpenAsAdministrator,
                    single && item.as_ref().is_some_and(|(file, _)| file.path().is_some()),
                ),
                refresh,
            ],
            &[(terminal.0, terminal.1, terminal.2 && single)],
        ];
        let background_sections: &[&[(&str, ItemAction, bool)]] = &[
            &create,
            &[
                (
                    bookmark,
                    ItemAction::ToggleBookmark,
                    local_directory.is_some() && self.loaded.get(),
                ),
                refresh,
                terminal,
                (
                    "Открыть эту папку с правами администратора…",
                    ItemAction::OpenAsAdministrator,
                    local_directory.is_some(),
                ),
            ],
        ];
        let sections = if position.is_some() {
            item_sections
        } else {
            background_sections
        };
        for (index, entries) in sections.iter().enumerate() {
            if !entries
                .iter()
                .any(|(_, item, enabled)| *enabled || !item.hidden_when_disabled())
            {
                continue;
            }
            if index != 0 {
                menu.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            }
            let quick = position.is_some() && index == 0;
            let strip = quick.then(|| {
                let strip = gtk::Box::new(gtk::Orientation::Horizontal, 2);
                strip.add_css_class("files-quick");
                strip.set_homogeneous(true);
                menu.append(&strip);
                strip
            });
            for &(label, item, enabled) in *entries {
                if !enabled && item.hidden_when_disabled() {
                    continue;
                }
                let label = tr(label);
                let action = gtk::Button::new();
                action.update_property(&[gtk::accessible::Property::Label(label)]);
                let row = if quick {
                    gtk::Box::new(gtk::Orientation::Vertical, 5)
                } else {
                    gtk::Box::new(gtk::Orientation::Horizontal, 9)
                };
                let icon = gtk::Image::from_icon_name(item.menu_icon());
                icon.set_pixel_size(16);
                row.append(&icon);
                let caption = gtk::Label::new(Some(label));
                caption.set_xalign(if quick { 0.5 } else { 0.0 });
                if quick {
                    caption.set_ellipsize(pango::EllipsizeMode::End);
                    caption.set_max_width_chars(14);
                    if let Some(keys) = item.shortcut() {
                        action.set_tooltip_text(Some(&format!("{label} ({keys})")));
                    } else {
                        action.set_tooltip_text(Some(label));
                    }
                }
                caption.set_hexpand(true);
                row.append(&caption);
                if !quick && let Some(keys) = item.shortcut() {
                    let hint = gtk::Label::new(Some(keys));
                    hint.add_css_class("files-context-shortcut");
                    row.append(&hint);
                }
                action.set_child(Some(&row));
                action.add_css_class("flat");
                action.set_sensitive(enabled);
                let tab = Rc::downgrade(self);
                action.connect_clicked(move |_| {
                    if let Some(tab) = tab.upgrade() {
                        tab.close_context_menu();
                        tab.run_item_action(position, item);
                    }
                });
                strip.as_ref().unwrap_or(&menu).append(&action);
            }
        }
        let popup = gtk::Popover::new();
        popup.add_css_class("files-context-menu");
        popup.set_has_arrow(false);
        popup.set_autohide(true);
        popup.set_position(gtk::PositionType::Bottom);
        let mut y = point.y() as i32;
        if position.is_some() {
            let window_height = self
                .parent_window()
                .map_or(self.page.height(), |window| window.height());
            let usable_height = (window_height - 24).max(96);
            let scroll = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .vscrollbar_policy(gtk::PolicyType::Automatic)
                .max_content_height(usable_height)
                .propagate_natural_height(true)
                .propagate_natural_width(true)
                .child(&menu)
                .build();
            popup.set_child(Some(&scroll));
            popup.set_parent(&self.page);
            // Shift tall menus up before mapping so the bottom actions fit the window.
            let natural = menu
                .measure(gtk::Orientation::Vertical, -1)
                .1
                .min(usable_height);
            y = y.min(self.page.height() - natural - 16);
        } else {
            popup.set_child(Some(&menu));
            popup.set_parent(&self.page);
        }
        popup.set_pointing_to(Some(&gdk::Rectangle::new(point.x() as i32, y, 1, 1)));
        let tab = Rc::downgrade(self);
        popup.connect_closed(move |popup| {
            if let Some(tab) = tab.upgrade() {
                let mut current = tab.context_menu.borrow_mut();
                if current.as_ref() == Some(popup) {
                    current.take();
                }
            }
            unparent_popup(popup);
        });
        *self.context_menu.borrow_mut() = Some(popup.clone());
        popup.popup();
    }

    fn close_context_menu(&self) {
        let popup = self.context_menu.borrow_mut().take();
        if let Some(popup) = popup {
            popup.popdown();
            unparent_popup(&popup);
        }
    }

    fn run_item_action(self: &Rc<Self>, position: Option<u32>, item: ItemAction) {
        match item {
            ItemAction::Command(command) => self.command(command),
            ItemAction::Create(kind) => {
                self.prompt_name(NamePrompt::Create(kind), self.directory());
            }
            ItemAction::Open => {
                if let Some(position) = position {
                    self.open_at(position);
                }
            }
            ItemAction::OpenWindow => {
                if let Some((file, true)) =
                    position.and_then(|position| self.entry_target(position))
                    && let Some(app) = self.parent_window().and_then(|window| window.application())
                {
                    let (browser, window) = Browser::new(&app);
                    browser.add_tab(file).command(Command::Refresh);
                    window.present();
                }
            }
            ItemAction::OpenTab => {
                if let Some((file, true)) =
                    position.and_then(|position| self.entry_target(position))
                    && let Some(browser) = self.browser.upgrade()
                {
                    browser.add_tab(self.directory()).open_directory(file);
                }
            }
            ItemAction::Terminal => {
                let directory = match position {
                    Some(position) => self
                        .entry_target(position)
                        .filter(|(_, folder)| *folder)
                        .and_then(|(file, _)| file.path()),
                    None => self.directory().path(),
                };
                if let Some(directory) = directory
                    && let Err(error) = open_terminal(&directory)
                {
                    self.file_error(
                        "terminal_launch_failed",
                        tr("Не удалось открыть терминал"),
                        &error,
                    );
                }
            }
            ItemAction::Pack => {
                if let Some(parent) = self.parent_window()
                    && let Some(directory) = self.directory().path()
                    && let Some(sources) = self
                        .selected_files()
                        .iter()
                        .map(gio::File::path)
                        .collect::<Option<Vec<_>>>()
                    && !sources.is_empty()
                {
                    archives::create(&parent, &directory, sources, self.archive_refresh());
                }
            }
            ItemAction::Unpack => {
                if let Some((file, false)) =
                    position.and_then(|position| self.entry_target(position))
                {
                    self.open_file_with_unpack(file, true);
                }
            }
            ItemAction::OpenAsAdministrator => {
                let file = match position {
                    Some(position) => self.entry_target(position).map(|(file, _)| file),
                    None => Some(self.directory()),
                };
                if let Some(file) = file {
                    self.open_as_administrator(file);
                }
            }
            ItemAction::ToggleBookmark => {
                let file = match position {
                    Some(position) => self
                        .entry_target(position)
                        .filter(|(_, folder)| *folder)
                        .map(|(file, _)| file),
                    None => Some(self.directory()),
                };
                if let Some(file) = file {
                    self.toggle_bookmark(file);
                }
            }
            ItemAction::CopyPath | ItemAction::Properties => {
                let Some(position) = position else {
                    return;
                };
                let Some(row) = self
                    .selection
                    .item(position)
                    .and_downcast::<glib::BoxedAnyObject>()
                else {
                    return;
                };
                let entry = row.borrow::<FileEntry>();
                let path = entry.file.parse_name();
                if matches!(item, ItemAction::CopyPath) {
                    let paths = self
                        .selected_files()
                        .iter()
                        .map(|file| file.parse_name().to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    self.page.clipboard().set_text(&paths);
                } else if let Some(parent) = self.parent_window() {
                    let mut details = format!(
                        "{}: {path}\n{}: {}",
                        tr("Путь"),
                        tr("Тип"),
                        entry.type_label
                    );
                    if let Some(size) = entry.size {
                        details.push_str(&format!(
                            "\n{}: {}",
                            tr("Размер"),
                            glib::format_size(size)
                        ));
                    }
                    if let Some(date) = entry
                        .modified
                        .as_ref()
                        .and_then(|date| date.format("%d.%m.%Y %H:%M").ok())
                    {
                        details.push_str(&format!("\n{}: {date}", tr("Изменён")));
                    }
                    properties::show(&parent, &entry.file, &entry.name, &details);
                }
            }
        }
    }

    fn entry_target(&self, position: u32) -> Option<(gio::File, bool)> {
        let item = self
            .selection
            .item(position)?
            .downcast::<glib::BoxedAnyObject>()
            .ok()?;
        let entry = item.borrow::<FileEntry>();
        Some((entry.file.clone(), entry.is_directory))
    }

    pub fn toggle_bookmark(&self, file: gio::File) {
        if let (Some(path), Some(browser)) = (file.path(), self.browser.upgrade())
            && let Err(error) = browser.change_bookmark(&path, false)
        {
            self.bookmark_error(&error);
        }
    }

    pub fn bookmark_error(&self, error: &str) {
        mosaic_shell_tools::diagnostics::event("files", "bookmark_save_failed", -1);
        self.show_error(tr("Не удалось изменить закрепления"), &error);
    }

    fn open_as_administrator(self: &Rc<Self>, file: gio::File) {
        let Some(parent) = self.parent_window() else {
            return;
        };
        let Some(file) = (if file.has_uri_scheme("admin") {
            Some(file)
        } else {
            admin::target(&file)
        }) else {
            self.show_error(
                tr("Административный доступ недоступен"),
                &tr("Выберите локальный файл или папку."),
            );
            return;
        };
        let tab = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = admin::open(file.clone(), &parent).await;
            let Some(tab) = tab.upgrade() else { return };
            match result {
                Ok(true) => tab.open_directory(file),
                Ok(false) => {}
                Err(error) if error.matches(gio::IOErrorEnum::Cancelled) => {}
                Err(error) => tab.file_error(
                    "admin_open_failed",
                    tr("Не удалось открыть с правами администратора"),
                    &error,
                ),
            }
        });
    }

    fn offer_admin(self: &Rc<Self>, file: gio::File) {
        let Some(parent) = self.parent_window() else {
            return;
        };
        let dialog = gtk::AlertDialog::builder()
            .message(tr("Нет доступа"))
            .detail(file.parse_name())
            .buttons([tr("Отмена"), tr("Открыть с правами администратора")])
            .cancel_button(0)
            .default_button(0)
            .modal(true)
            .build();
        let tab = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if dialog.choose_future(Some(&parent)).await == Ok(1)
                && let Some(tab) = tab.upgrade()
            {
                tab.open_as_administrator(file);
            }
        });
    }

    pub fn directory(&self) -> gio::File {
        gio::File::for_uri(self.history.borrow().current())
    }

    pub fn open_directory(self: &Rc<Self>, directory: gio::File) {
        self.navigate(Navigation::Open(directory.uri().into()));
    }

    pub fn open_request(self: &Rc<Self>, file: gio::File) {
        self.navigate_to(Navigation::Open(file.uri().into()), true, Vec::new());
    }

    pub fn reveal(self: &Rc<Self>, directory: gio::File, files: Vec<gio::File>) {
        self.navigate_to(Navigation::Open(directory.uri().into()), false, files);
    }

    fn open_file(self: &Rc<Self>, file: gio::File) {
        if let Some(path) = windows_launch::executable(&file) {
            self.run_windows_file(path);
        } else {
            self.open_file_with_unpack(file, false);
        }
    }

    fn archive_refresh(self: &Rc<Self>) -> impl Fn(&Path) + Clone + 'static {
        let browser = self.browser.clone();
        move |written| {
            if let Some(browser) = browser.upgrade() {
                browser.folder_sizes.invalidate([written.to_path_buf()]);
                if let Some(directory) = written.parent() {
                    for tab in browser.clipboard.tabs() {
                        if !tab.loading() && tab.directory().path().as_deref() == Some(directory) {
                            tab.command(Command::Refresh);
                        }
                    }
                }
                browser.refresh_folder_sizes();
            }
        }
    }

    fn open_file_with_unpack(self: &Rc<Self>, file: gio::File, unpack: bool) {
        if file.has_uri_scheme("admin") {
            self.open_as_administrator(file);
            return;
        }
        let tab = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if file.path().is_some() {
                let info = file
                    .query_info_future(
                        "access::can-read",
                        gio::FileQueryInfoFlags::NONE,
                        glib::Priority::DEFAULT,
                    )
                    .await;
                let denied = match info {
                    Ok(info) => {
                        info.has_attribute("access::can-read") && !info.boolean("access::can-read")
                    }
                    Err(error) => error.matches(gio::IOErrorEnum::PermissionDenied),
                };
                if denied {
                    if let Some(tab) = tab.upgrade() {
                        tab.offer_admin(file);
                    }
                    return;
                }
            }
            if let Some(path) = file.path().filter(|path| archives::is_zip(path))
                && let Some(tab) = tab.upgrade()
                && let Some(parent) = tab.parent_window()
            {
                let refresh = tab.archive_refresh();
                if unpack {
                    archives::unpack_to_folder(&parent, path, refresh);
                } else if let Some(browser) = tab.browser.upgrade() {
                    archives::show(&parent, path, browser.archive_copies.clone(), refresh);
                }
                return;
            }
            if let Some(photo) = photos::Photo::from_file(&file)
                && let Some(tab) = tab.upgrade()
                && let Some(parent) = tab.parent_window()
            {
                let gallery = (0..tab.selection.n_items())
                    .filter_map(|position| tab.entry_target(position))
                    .filter(|(_, directory)| !directory)
                    .filter_map(|(file, _)| photos::Photo::from_file(&file))
                    .collect();
                photos::show(&parent, gallery, photo);
                return;
            }
            let context = gdk::Display::default().map(|display| display.app_launch_context());
            let result =
                gio::AppInfo::launch_default_for_uri_future(&file.uri(), context.as_ref()).await;
            if let Err(error) = result
                && let Some(tab) = tab.upgrade()
            {
                if file.path().is_some() && error.matches(gio::IOErrorEnum::PermissionDenied) {
                    tab.offer_admin(file);
                } else if error.matches(gio::IOErrorEnum::NotSupported) {
                    tab.choose_file_application(file, &error);
                } else {
                    tab.file_error("open_file_failed", tr("Не удалось открыть файл"), &error);
                }
            }
        });
    }

    fn choose_file_application(self: &Rc<Self>, file: gio::File, no_handler: &glib::Error) {
        let Some(parent) = self.parent_window() else {
            return;
        };
        let local = file.is_native();
        let mut apps: Vec<_> = gio::AppInfo::all()
            .into_iter()
            .filter(|app| {
                app.should_show()
                    && app.id().as_deref() != Some("org.mosaic.Files.desktop")
                    && (local || app.supports_uris())
            })
            .collect();
        apps.sort_by_cached_key(|app| app.display_name().to_lowercase());
        if apps.is_empty() {
            self.file_error(
                "open_file_failed",
                tr("Не удалось открыть файл"),
                no_handler,
            );
            return;
        }

        let dialog = gtk::Window::builder()
            .title(tr("Выбрать приложение"))
            .default_width(420)
            .transient_for(&parent)
            .modal(true)
            .destroy_with_parent(true)
            .build();
        dialog.set_application(parent.application().as_ref());
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.set_margin_top(16);
        body.set_margin_bottom(16);
        body.set_margin_start(16);
        body.set_margin_end(16);
        let name = gtk::Label::new(Some(&file.parse_name()));
        name.set_xalign(0.0);
        name.set_ellipsize(pango::EllipsizeMode::Middle);
        body.append(&name);
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some(tr("Найти приложение")));
        body.append(&search);
        let list = gtk::ListBox::builder()
            .activate_on_single_click(false)
            .build();
        let mut rows = Vec::new();
        for app in &apps {
            let name = app.display_name();
            let label = gtk::Label::builder()
                .label(name.as_str())
                .xalign(0.0)
                .margin_top(6)
                .margin_bottom(6)
                .margin_start(8)
                .margin_end(8)
                .build();
            let row = gtk::ListBoxRow::builder().child(&label).build();
            list.append(&row);
            rows.push((name.to_lowercase(), row));
        }
        let scroll = gtk::ScrolledWindow::builder()
            .min_content_height(220)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();
        body.append(&scroll);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        buttons.set_halign(gtk::Align::End);
        let cancel = gtk::Button::with_label(tr("Отмена"));
        let open = gtk::Button::with_label(tr("Открыть"));
        open.add_css_class("suggested-action");
        open.set_sensitive(false);
        let weak_open = open.downgrade();
        list.connect_row_selected(move |_, row| {
            if let Some(open) = weak_open.upgrade() {
                open.set_sensitive(row.is_some());
            }
        });
        buttons.append(&cancel);
        buttons.append(&open);
        body.append(&buttons);
        dialog.set_child(Some(&body));
        dialog.set_default_widget(Some(&open));
        let weak_dialog = dialog.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(dialog) = weak_dialog.upgrade() {
                dialog.close();
            }
        });
        let keys = gtk::EventControllerKey::new();
        let weak_dialog = dialog.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape
                && let Some(dialog) = weak_dialog.upgrade()
            {
                dialog.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        dialog.add_controller(keys);
        let weak_dialog = dialog.downgrade();
        let tab = Rc::downgrade(self);
        let weak_list = list.downgrade();
        open.connect_clicked(move |_| {
            let (Some(dialog), Some(list)) = (weak_dialog.upgrade(), weak_list.upgrade()) else {
                return;
            };
            if let Some(row) = list.selected_row()
                && let Some(app) = apps.get(row.index() as usize)
            {
                let context = gtk::prelude::WidgetExt::display(&dialog).app_launch_context();
                let result = app.launch(std::slice::from_ref(&file), Some(&context));
                dialog.close();
                if let Err(error) = result
                    && let Some(tab) = tab.upgrade()
                {
                    tab.file_error("open_file_failed", tr("Не удалось открыть файл"), &error);
                }
            }
        });
        let weak_open = open.downgrade();
        list.connect_row_activated(move |list, row| {
            list.select_row(Some(row));
            if let Some(open) = weak_open.upgrade() {
                open.emit_clicked();
            }
        });
        let weak_list = list.downgrade();
        search.connect_changed(move |entry| {
            if let Some(list) = weak_list.upgrade() {
                let query = entry.text();
                let query = query.trim().to_lowercase();
                let mut visible = 0;
                let mut last_match = None;
                for (name, row) in &rows {
                    let matches = name.contains(&query);
                    row.set_visible(matches);
                    if matches {
                        visible += 1;
                        last_match = Some(row);
                    }
                }
                list.select_row(last_match.filter(|_| visible == 1));
            }
        });
        let weak_open = open.downgrade();
        search.connect_activate(move |_| {
            if let Some(open) = weak_open.upgrade().filter(WidgetExt::is_sensitive) {
                open.emit_clicked();
            }
        });
        dialog.present();
        search.grab_focus();
    }

    fn loading(&self) -> bool {
        self.request.borrow().is_some()
    }

    fn navigate(self: &Rc<Self>, navigation: Navigation) {
        self.navigate_to(navigation, false, Vec::new());
    }

    fn navigate_to(
        self: &Rc<Self>,
        navigation: Navigation,
        allow_file: bool,
        focus: Vec<gio::File>,
    ) {
        if self.mutating.get() {
            return;
        }
        let Some(uri) = self
            .history
            .borrow()
            .destination(&navigation)
            .map(str::to_owned)
        else {
            return;
        };
        self.close_context_menu();
        self.address.finish();
        if let Some(previous) = self.request.borrow_mut().take() {
            previous.abort();
        }
        if let Some(browser) = self.active_browser() {
            browser.folder_sizes.cancel();
        }
        let file = gio::File::for_uri(&uri);
        if file.has_uri_scheme("trash")
            && let Some(browser) = self.browser.upgrade()
        {
            browser.trash.start();
        }
        self.notice.set_visible(false);
        let tab = Rc::downgrade(self);
        let task = glib::spawn_future_local(async move {
            let result = filesystem::read_directory(&file).await;
            let Some(tab) = tab.upgrade() else { return };
            tab.request.borrow_mut().take();
            let force = tab.loaded.get() && matches!(navigation, Navigation::Reload);
            match result {
                Ok(entries) => {
                    let changed = tab.history.borrow().current() != uri;
                    tab.history.borrow_mut().commit(navigation);
                    tab.loaded.set(true);
                    tab.title.set_text(&display_location(&file));
                    tab.title.set_tooltip_text(Some(&file.parse_name()));
                    if changed {
                        tab.sync_address();
                    }
                    if changed || !focus.is_empty() {
                        tab.search.set_text("");
                    }
                    let rows: Vec<_> = entries.into_iter().map(glib::BoxedAnyObject::new).collect();
                    tab.rows.splice(0, tab.rows.n_items(), &rows);
                    tab.select_and_reveal(&focus);
                }
                Err(error) if allow_file && error.matches(gio::IOErrorEnum::NotDirectory) => {
                    if let Some(parent) = file.parent() {
                        tab.reveal(parent, vec![file.clone()]);
                    }
                    tab.open_file(file);
                }
                Err(error)
                    if file.path().is_some()
                        && error.matches(gio::IOErrorEnum::PermissionDenied) =>
                {
                    tab.offer_admin(file);
                }
                Err(error) => tab.file_error(
                    "open_directory_failed",
                    tr("Не удалось открыть папку"),
                    &error,
                ),
            }
            tab.update_controls();
            tab.update_status();
            tab.request_folder_sizes(force);
        });
        *self.request.borrow_mut() = Some(task);
        self.update_controls();
        self.update_status();
    }

    fn active_browser(self: &Rc<Self>) -> Option<Rc<Browser>> {
        self.browser.upgrade().filter(|browser| {
            browser
                .current_tab()
                .is_some_and(|current| Rc::ptr_eq(&current, self))
        })
    }

    pub fn schedule_folder_sizes(self: &Rc<Self>) {
        self.request_folder_sizes(false);
    }

    fn request_folder_sizes(self: &Rc<Self>, force: bool) {
        let Some(browser) = self.active_browser() else {
            return;
        };
        if !self.loaded.get() || self.loading() || self.mutating.get() {
            browser.folder_sizes.cancel();
            return;
        }
        let mut folders = Vec::new();
        let mut sizes = HashMap::new();
        for index in 0..self.filtered.n_items() {
            if let Some(row) = self
                .filtered
                .item(index)
                .and_downcast::<glib::BoxedAnyObject>()
            {
                let entry = row.borrow::<FileEntry>();
                if let (Some(size), Some(path)) = (&entry.folder_size, entry.file.path()) {
                    folders.push(path.clone());
                    sizes.insert(path, size.clone());
                }
            }
        }
        let tab = Rc::downgrade(self);
        browser
            .folder_sizes
            .submit(folders, force, move |path, value| {
                let Some(tab) = tab.upgrade() else { return };
                let Some(size) = sizes.get(path) else { return };
                use folder_sizes::Value;
                let (bytes, text) = match value {
                    Value::Cached(bytes) => {
                        (Some(bytes), format!("≈ {}", glib::format_size(bytes)))
                    }
                    Value::Measured(bytes) => (Some(bytes), glib::format_size(bytes).into()),
                    Value::Unavailable => (None, tr("Недоступно").into()),
                    Value::Partial(bytes) => (None, format!("≥ {}", glib::format_size(bytes))),
                };
                let changed = size.update(bytes, &text);
                if tab
                    .selected_row()
                    .is_some_and(|row| row.borrow::<FileEntry>().folder_size.as_ref() == Some(size))
                {
                    tab.update_status();
                }
                if changed && !tab.resort_pending.replace(true) {
                    let tab = Rc::downgrade(&tab);
                    glib::timeout_add_local_once(
                        std::time::Duration::from_millis(200),
                        move || {
                            if let Some(tab) = tab.upgrade() {
                                tab.resort_pending.set(false);
                                tab.size_sorter.changed(gtk::SorterChange::Different);
                            }
                        },
                    );
                }
            });
    }

    pub fn handle_file_key(self: &Rc<Self>, key: gdk::Key) -> glib::Propagation {
        let command = match key.to_lower() {
            gdk::Key::a => {
                self.selection.select_all();
                return glib::Propagation::Stop;
            }
            gdk::Key::x => Command::Clip(Kind::Move),
            gdk::Key::c => Command::Clip(Kind::Copy),
            gdk::Key::v => Command::Paste,
            _ => return glib::Propagation::Proceed,
        };
        self.command(command);
        glib::Propagation::Stop
    }

    pub fn command(self: &Rc<Self>, command: Command) {
        match command {
            Command::Back => self.navigate(Navigation::Back),
            Command::Forward => self.navigate(Navigation::Forward),
            Command::Refresh => self.navigate(Navigation::Reload),
            Command::Up => {
                if let Some(parent) = self.directory().parent() {
                    self.open_directory(parent);
                }
            }
            Command::Location => self.address.begin(&self.directory()),
            Command::Search => {
                self.search.grab_focus();
            }
            Command::Hidden => {
                self.hidden.set(!self.hidden.get());
                self.update_filter();
                self.schedule_folder_sizes();
            }
            Command::Properties | Command::CopyPath => {
                let selection = self.selection.selection();
                if selection.size() == 1
                    || (matches!(command, Command::CopyPath) && selection.size() > 0)
                {
                    let action = if matches!(command, Command::CopyPath) {
                        ItemAction::CopyPath
                    } else {
                        ItemAction::Properties
                    };
                    self.run_item_action(Some(selection.nth(0)), action);
                }
            }
            Command::NewFile if self.create.is_sensitive() => {
                self.prompt_name(NamePrompt::Create(CreateKind::File), self.directory())
            }
            Command::NewFolder if self.create.is_sensitive() => {
                self.prompt_name(NamePrompt::Create(CreateKind::Folder), self.directory())
            }
            Command::Rename if self.rename.is_sensitive() => {
                self.prompt_name(NamePrompt::Rename, self.directory())
            }
            Command::Trash if self.trash.is_sensitive() => self.confirm_trash(),
            Command::EmptyTrash if self.empty_trash.is_sensitive() => {
                if let Some(browser) = self.browser.upgrade() {
                    browser.confirm_empty_trash();
                }
            }
            Command::Clip(kind) if self.can_transfer(&self.directory()) => {
                let files = self.selected_files();
                if let Some(sources) = files
                    .iter()
                    .map(gio::File::path)
                    .collect::<Option<Vec<_>>>()
                    && !sources.is_empty()
                    && let Err(error) = file_clipboard::write(
                        &self.page.clipboard(),
                        Some(&Batch { sources, kind }),
                    )
                {
                    self.show_error(tr("Не удалось скопировать файлы в системный буфер"), &error);
                }
            }
            Command::Paste
                if self.can_transfer(&self.directory())
                    && file_clipboard::has_files(&self.page.clipboard()) =>
            {
                self.transfer_batch(None);
            }
            Command::Details => self.table_mode.set_active(true),
            Command::Icons => self.icon_mode.set_active(true),
            _ => {}
        }
    }

    fn can_transfer(&self, directory: &gio::File) -> bool {
        self.loaded.get()
            && !self.loading()
            && !self.mutating.get()
            && !self.clipboard.busy.get()
            && directory.path().is_some()
    }

    pub(super) fn update_controls(&self) {
        let history = self.history.borrow();
        let can_navigate = !self.mutating.get();
        self.search.set_sensitive(can_navigate);
        self.back
            .set_sensitive(can_navigate && history.destination(&Navigation::Back).is_some());
        self.forward
            .set_sensitive(can_navigate && history.destination(&Navigation::Forward).is_some());
        let directory = gio::File::for_uri(history.current());
        self.up
            .set_sensitive(can_navigate && directory.parent().is_some());
        self.refresh.set_sensitive(can_navigate);
        self.address.widget.set_sensitive(can_navigate);
        let trash_root = directory.has_uri_scheme("trash") && directory.parent().is_none();
        self.empty_trash.set_visible(trash_root);
        self.empty_trash.set_sensitive(
            trash_root
                && self.loaded.get()
                && !self.loading()
                && can_navigate
                && self.browser.upgrade().is_some_and(|browser| {
                    !browser.confirming_trash.get() && browser.trash.state() == TrashState::Full
                }),
        );
        let editable = self.loaded.get()
            && !self.loading()
            && can_navigate
            && !directory.has_uri_scheme("trash");
        let selected = self.selection.selection().size();
        self.create.set_sensitive(editable);
        self.rename.set_sensitive(editable && selected == 1);
        self.trash
            .set_sensitive(editable && selected != 0 && !directory.has_uri_scheme("admin"));
        let clipboard_ready = self.can_transfer(&directory);
        let local_selection = clipboard_ready && selected != 0;
        self.copy.set_sensitive(local_selection);
        self.cut.set_sensitive(local_selection);
        self.paste
            .set_sensitive(clipboard_ready && file_clipboard::has_files(&self.page.clipboard()));
    }

    fn update_filter(&self) {
        let show_hidden = self.hidden.get();
        self.filter.set_filter_func(move |row| {
            let item = row
                .downcast_ref::<glib::BoxedAnyObject>()
                .expect("file list rows use BoxedAnyObject")
                .borrow::<FileEntry>();
            show_hidden || !item.is_hidden
        });
        self.update_status();
    }

    fn update_status(&self) {
        let loading = self.loading();
        let count = self.filtered.n_items();
        if count > 0 {
            self.content
                .set_visible_child_name(if self.icon_mode.is_active() {
                    "icons"
                } else {
                    "details"
                });
        } else {
            let text = if loading {
                tr("Чтение папки…")
            } else if !self.loaded.get() {
                tr("Выберите место или укажите путь")
            } else if self.rows.n_items() > 0 {
                tr("В папке только скрытые файлы")
            } else {
                tr("Папка пуста")
            };
            self.empty.set_text(text);
            self.content.set_visible_child_name("empty");
        }
        let selected = self.selection.selection().size();
        let row = self.selected_row();
        let entry = row.as_ref().map(|row| row.borrow::<FileEntry>());
        self.inspector
            .update(&self.directory(), count, selected, entry.as_deref());
        let status = if loading {
            tr("Чтение папки…").to_owned()
        } else if self.mutating.get() {
            tr("Выполняется операция…").to_owned()
        } else {
            let mut summary = format!("{}: {count}", tr("Объектов"));
            if let Some(entry) = entry.as_deref() {
                summary.push_str(&format!("    │    {}: {}", tr("Выбрано"), entry.name));
                if let Some(size) = entry.size {
                    summary.push_str(&format!("    │    {}", glib::format_size(size)));
                } else if let Some(size) = &entry.folder_size {
                    summary.push_str(&format!("    │    {}: {}", tr("На диске"), size.text()));
                }
            } else if selected > 0 {
                summary.push_str(&format!("    │    {}: {selected}", tr("Выбрано объектов")));
            }
            summary
        };
        let admin = self.directory().has_uri_scheme("admin");
        let status = if admin {
            self.status.add_css_class("files-admin-status");
            format!("{} · {status}", tr("Административный режим"))
        } else {
            self.status.remove_css_class("files-admin-status");
            status
        };
        self.status.set_text(&status);
        self.status.set_tooltip_text(Some(&status));
    }

    fn show_error(&self, message: &str, error: &impl std::fmt::Display) {
        self.notice.set_text(&format!("{message}\n{error}"));
        self.notice.set_visible(true);
    }

    fn file_error(&self, event: &str, message: &str, error: &glib::Error) {
        let code = error
            .kind::<gio::IOErrorEnum>()
            .map_or(-1, IntoGlib::into_glib);
        mosaic_shell_tools::diagnostics::event("files", event, code);
        self.show_error(message, error);
    }

    fn transfer_batch(self: &Rc<Self>, dropped: Option<Batch>) {
        let Some(directory) = self.directory().path() else {
            return;
        };
        let system_clipboard = self.page.clipboard();
        let parent = self.parent_window();
        if self.clipboard.busy.replace(true) {
            return;
        }
        self.mutating.set(true);
        self.notice.set_visible(false);
        self.clipboard.sync();
        self.update_status();
        let tab = Rc::downgrade(self);
        let clipboard = self.clipboard.clone();
        let browser = self.browser.clone();
        let hold = self
            .parent_window()
            .and_then(|window| window.application())
            .map(|app| app.hold());
        glib::spawn_future_local(async move {
            let _hold = hold;
            let offer = dropped
                .is_none()
                .then(|| file_clipboard::Offer::watch(&system_clipboard, parent.as_ref()));
            let incoming = match dropped {
                Some(batch) => Ok(batch),
                None => file_clipboard::read(&system_clipboard).await,
            };
            let batch = match incoming {
                Ok(batch) => batch,
                Err(error) => {
                    finish_paste(&clipboard, &tab);
                    if let Some(tab) = tab.upgrade() {
                        tab.file_error("paste_failed", tr("Не удалось вставить объекты"), &error);
                    }
                    return;
                }
            };
            let total = batch.sources.len();
            let kind = batch.kind;
            let mut completed = HashSet::new();
            let mut errors = 0;
            let mut first_error = None;
            for source in &batch.sources {
                let mut result = transfer_job(source.clone(), directory.clone(), kind, false).await;
                if matches!(result, Err(TransferError::Conflict)) {
                    match conflict_choice(&tab, source, total > 1).await {
                        Some(1) => {
                            result =
                                transfer_job(source.clone(), directory.clone(), kind, true).await;
                        }
                        Some(2) => continue,
                        _ => break,
                    }
                }
                match result {
                    Ok(_) => {
                        completed.insert(source.clone());
                    }
                    Err(error) => {
                        errors += 1;
                        first_error.get_or_insert(error);
                    }
                }
            }
            let affected: HashSet<_> = completed.iter().filter_map(|path| path.parent()).collect();
            let inserted = completed.len();
            if let Some(offer) = offer
                && let Err(error) = offer.finish(batch, &completed)
                && let Some(tab) = tab.upgrade()
            {
                tab.file_error(
                    "clipboard_update_failed",
                    tr("Не удалось обновить буфер обмена"),
                    &error,
                );
            }
            finish_paste(&clipboard, &tab);
            if inserted > 0 {
                let browser = browser.upgrade();
                if let Some(browser) = &browser {
                    browser.folder_sizes.invalidate(
                        std::iter::once(directory.clone()).chain(
                            affected
                                .iter()
                                .filter(|_| kind == Kind::Move)
                                .map(|path| path.to_path_buf()),
                        ),
                    );
                }
                for open in clipboard.tabs() {
                    let current = open.directory().path();
                    if !open.loading()
                        && current.as_deref().is_some_and(|current| {
                            current == directory
                                || (kind == Kind::Move && affected.contains(current))
                        })
                    {
                        open.navigate(Navigation::Reload);
                    }
                }
                if let Some(browser) = browser {
                    browser.refresh_folder_sizes();
                }
            }
            if let Some(error) = first_error {
                let code = match &error {
                    TransferError::Conflict => -(gio::IOErrorEnum::Exists.into_glib()),
                    TransferError::Io(error) => -error.raw_os_error().unwrap_or(1),
                    TransferError::Gio(error) => error
                        .kind::<gio::IOErrorEnum>()
                        .map_or(-1, IntoGlib::into_glib),
                };
                mosaic_shell_tools::diagnostics::event("files", "paste_failed", code);
                if let Some(tab) = tab.upgrade() {
                    tab.show_error(
                        &format!(
                            "{}: {inserted}. {}: {errors}.",
                            tr("Вставлено"),
                            tr("Ошибок")
                        ),
                        &error,
                    );
                }
            } else if total > 1
                && inserted < total
                && let Some(tab) = tab.upgrade()
            {
                tab.notice.set_text(&format!(
                    "{}: {inserted} {} {total}.",
                    tr("Вставлено"),
                    tr("из")
                ));
                tab.notice.set_visible(true);
            }
        });
    }

    fn selected_row(&self) -> Option<glib::BoxedAnyObject> {
        let positions = self.selection.selection();
        if positions.size() != 1 {
            return None;
        }
        self.selection.item(positions.nth(0)).and_downcast()
    }

    fn selected(&self) -> Option<(gio::File, glib::GString)> {
        let selected = self.selected_row()?;
        let entry = selected.borrow::<FileEntry>();
        Some((entry.file.clone(), entry.name.clone()))
    }

    fn selected_files(&self) -> Vec<gio::File> {
        let positions = self.selection.selection();
        let Some((rest, first)) = gtk::BitsetIter::init_first(&positions) else {
            return Vec::new();
        };
        std::iter::once(first)
            .chain(rest)
            .filter_map(|position| {
                self.selection
                    .item(position)
                    .and_downcast::<glib::BoxedAnyObject>()
            })
            .map(|entry| entry.borrow::<FileEntry>().file.clone())
            .collect()
    }

    fn parent_window(&self) -> Option<gtk::Window> {
        self.page.root().and_downcast()
    }

    fn select_and_reveal(self: &Rc<Self>, files: &[gio::File]) {
        if files.is_empty() {
            return;
        }
        let targets: HashSet<_> = files.iter().map(gio::File::uri).collect();
        if !self.hidden.get()
            && (0..self.rows.n_items()).any(|position| {
                self.rows
                    .item(position)
                    .and_downcast::<glib::BoxedAnyObject>()
                    .is_some_and(|row| {
                        let entry = row.borrow::<FileEntry>();
                        entry.is_hidden && targets.contains(&entry.file.uri())
                    })
            })
        {
            self.command(Command::Hidden);
        }
        let mut positions = (0..self.selection.n_items()).filter(|&position| {
            self.entry_target(position)
                .is_some_and(|(file, _)| targets.contains(&file.uri()))
        });
        if let Some(first) = positions.next() {
            self.selection.select_item(first, true);
            for position in positions {
                self.selection.select_item(position, false);
            }
            self.update_status();
            if let Some((file, _)) = self.entry_target(first) {
                let tab = Rc::downgrade(self);
                // Let the view lay out its new model before moving its scroll anchor.
                self.page.add_tick_callback(move |_, _| {
                    let tab = tab.clone();
                    let file = file.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(tab) = tab.upgrade()
                            && !tab.loading()
                            && tab.selection.is_selected(first)
                            && tab
                                .entry_target(first)
                                .is_some_and(|(entry, _)| entry.equal(&file))
                        {
                            if tab.icon_mode.is_active() {
                                tab.grid.grab_focus();
                                tab.grid.scroll_to(first, gtk::ListScrollFlags::FOCUS, None);
                            } else {
                                tab.list.grab_focus();
                                tab.list
                                    .scroll_to(first, None, gtk::ListScrollFlags::FOCUS, None);
                            }
                        }
                    });
                    glib::ControlFlow::Break
                });
            }
        }
    }

    fn prompt_name(self: &Rc<Self>, action: NamePrompt, directory: gio::File) {
        let Some(parent) = self.parent_window() else {
            return;
        };
        let target = if matches!(action, NamePrompt::Rename) {
            let Some(selected) = self.selected_row() else {
                return;
            };
            let entry = selected.borrow::<FileEntry>();
            Some((entry.file.clone(), entry.name.clone(), entry.is_directory))
        } else {
            None
        };
        let label = match action {
            NamePrompt::Rename => tr("Переименовать"),
            NamePrompt::Create(CreateKind::File) => tr("Новый файл"),
            NamePrompt::Create(CreateKind::Folder) => tr("Новая папка"),
        };
        let dialog = gtk::Window::builder()
            .title(label)
            .transient_for(&parent)
            .destroy_with_parent(true)
            .modal(true)
            .default_width(360)
            .resizable(false)
            .build();
        dialog.set_application(parent.application().as_ref());
        let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
        content.set_margin_top(16);
        content.set_margin_bottom(16);
        content.set_margin_start(16);
        content.set_margin_end(16);
        let caption = gtk::Label::new(Some(tr("Имя")));
        caption.set_xalign(0.0);
        let entry = gtk::Entry::builder().activates_default(true).build();
        if let Some((_, original, _)) = &target {
            entry.set_text(original);
        }
        let picker = if matches!(action, NamePrompt::Create(CreateKind::File))
            && directory.path().is_some()
        {
            Some(templates::Picker::add(&content, &entry))
        } else {
            None
        };
        caption.set_mnemonic_widget(Some(&entry));
        content.append(&caption);
        content.append(&entry);
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        buttons.set_halign(gtk::Align::End);
        let cancel = gtk::Button::with_label(tr("Отмена"));
        let save = gtk::Button::with_label(if matches!(action, NamePrompt::Rename) {
            tr("Сохранить")
        } else {
            tr("Создать")
        });
        save.add_css_class("suggested-action");
        save.set_sensitive(valid_name(&entry.text()));
        buttons.append(&cancel);
        buttons.append(&save);
        content.append(&buttons);
        let keyboard = gtk::EventControllerKey::new();
        let weak_dialog = dialog.downgrade();
        keyboard.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape
                && let Some(dialog) = weak_dialog.upgrade()
            {
                dialog.close();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        dialog.add_controller(keyboard);
        dialog.set_child(Some(&content));
        dialog.set_default_widget(Some(&save));
        GtkWindowExt::set_focus(&dialog, Some(&entry));
        let selection_end = target.as_ref().map_or(-1, |(_, name, is_directory)| {
            rename_selection_end(name, *is_directory)
        });
        entry.select_region(0, selection_end);

        let weak_save = save.downgrade();
        entry.connect_changed(move |entry| {
            if let Some(save) = weak_save.upgrade() {
                save.set_sensitive(valid_name(&entry.text()));
            }
        });
        let weak_dialog = dialog.downgrade();
        cancel.connect_clicked(move |_| {
            if let Some(dialog) = weak_dialog.upgrade() {
                dialog.close();
            }
        });
        let weak_dialog = dialog.downgrade();
        let weak_entry = entry.downgrade();
        let tab = Rc::downgrade(self);
        save.connect_clicked(move |_| {
            let (Some(tab), Some(entry), Some(dialog)) =
                (tab.upgrade(), weak_entry.upgrade(), weak_dialog.upgrade())
            else {
                return;
            };
            let name = entry.text();
            if !valid_name(&name) {
                return;
            }
            dialog.close();
            let action = match (action, &target) {
                (NamePrompt::Create(kind), _) => Operation::Create(
                    name,
                    kind,
                    picker.as_ref().and_then(templates::Picker::selected),
                ),
                (NamePrompt::Rename, Some((file, original, _))) if *original != name => {
                    Operation::Rename(file.clone(), name)
                }
                _ => return,
            };
            tab.perform(directory.clone(), action);
        });
        dialog.present();
    }

    fn confirm_trash(self: &Rc<Self>) {
        let files = self.selected_files();
        let Some(parent) = self.parent_window().filter(|_| !files.is_empty()) else {
            return;
        };
        let directory = self.directory();
        let name = self.selected().map(|(_, name)| name);
        let tab = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if mosaic_shell_tools::trash::confirm_move(&parent, name.as_deref(), files.len()).await
                && let Some(tab) = tab.upgrade()
            {
                tab.perform(directory, Operation::Trash(files));
            }
        });
    }

    fn perform(self: &Rc<Self>, directory: gio::File, operation: Operation) {
        if self.mutating.replace(true) {
            return;
        }
        self.notice.set_visible(false);
        self.update_controls();
        self.update_status();
        let tab = Rc::downgrade(self);
        let browser = self.browser.clone();
        let hold = self
            .parent_window()
            .and_then(|window| window.application())
            .map(|app| app.hold());
        glib::spawn_future_local(async move {
            let _hold = hold;
            let mut trashed = None;
            let mut created = None;
            let (result, event, message) = match operation {
                Operation::Create(name, kind, template) => {
                    let from_template = template.is_some();
                    let result = match template {
                        Some(path) => templates::create(&directory, &name, path).await,
                        None => create_entry(&directory, &name, kind).await,
                    }
                    .map(|file| created = Some(file));
                    match kind {
                        CreateKind::File if from_template => (
                            result,
                            "create_from_template_failed",
                            tr("Не удалось создать файл из шаблона"),
                        ),
                        CreateKind::File => {
                            (result, "create_file_failed", tr("Не удалось создать файл"))
                        }
                        CreateKind::Folder => (
                            result,
                            "create_folder_failed",
                            tr("Не удалось создать папку"),
                        ),
                    }
                }
                Operation::Rename(file, name) => (
                    file.set_display_name_future(&name, glib::Priority::DEFAULT)
                        .await
                        .map(|_| ()),
                    "rename_failed",
                    tr("Не удалось переименовать объект"),
                ),
                Operation::Trash(files) => {
                    let total = files.len();
                    let (succeeded, result) = mosaic_shell_tools::trash::move_files(files).await;
                    trashed = Some((succeeded, total));
                    (
                        result,
                        "trash_failed",
                        tr("Не удалось переместить в корзину"),
                    )
                }
            };
            let changed = result.is_ok() || trashed.is_some_and(|(done, _)| done > 0);
            let browser = browser.upgrade().filter(|_| changed);
            if let Some(browser) = &browser {
                browser.folder_sizes.invalidate(directory.path());
            }
            let Some(tab) = tab.upgrade() else {
                if let Some(browser) = browser {
                    browser.refresh_folder_sizes();
                }
                return;
            };
            tab.mutating.set(false);
            if changed && tab.directory().equal(&directory) && !tab.loading() {
                tab.navigate_to(Navigation::Reload, false, created.into_iter().collect());
            }
            if let Some(browser) = browser {
                browser.refresh_folder_sizes();
            }
            if let Err(error) = result {
                if let Some((done, total)) = trashed
                    && total > 1
                {
                    tab.file_error(
                        event,
                        &format!("{} {done} {} {total}. {message}", tr("В корзине"), tr("из")),
                        &error,
                    );
                } else {
                    tab.file_error(event, message, &error);
                }
            }
            tab.update_controls();
            tab.update_status();
        });
    }
}

async fn conflict_choice(tab: &Weak<Tab>, source: &Path, group: bool) -> Option<i32> {
    let window = tab.upgrade()?.parent_window()?;
    let name = source.file_name().map(glib::filename_display_name);
    let detail = name.map_or_else(
        || tr("Можно вставить объект под новым именем.").to_owned(),
        |name| format!("«{name}» {}", tr("можно вставить под новым именем.")),
    );
    let buttons: &[&str] = if group {
        &[tr("Отмена"), tr("Сохранить оба"), tr("Пропустить")]
    } else {
        &[tr("Отмена"), tr("Сохранить оба")]
    };
    gtk::AlertDialog::builder()
        .message(tr("Объект с таким именем уже существует"))
        .detail(detail)
        .buttons(buttons)
        .cancel_button(0)
        .default_button(0)
        .modal(true)
        .build()
        .choose_future(Some(&window))
        .await
        .ok()
}

fn finish_paste(clipboard: &Clipboard, tab: &Weak<Tab>) {
    clipboard.busy.set(false);
    if let Some(tab) = tab.upgrade() {
        tab.mutating.set(false);
        tab.update_status();
    }
    clipboard.sync();
}

async fn transfer_job(
    source: PathBuf,
    directory: PathBuf,
    kind: Kind,
    keep_both: bool,
) -> Result<PathBuf, TransferError> {
    gio::spawn_blocking(move || transfer::transfer(&source, &directory, kind, keep_both))
        .await
        .unwrap_or_else(|_| {
            Err(std::io::Error::other(tr("Фоновая операция завершилась ошибкой")).into())
        })
}

impl Drop for Tab {
    fn drop(&mut self) {
        self.close_context_menu();
        if let Some(task) = self.request.get_mut().take() {
            task.abort();
        }
    }
}

#[derive(Clone, Copy)]
enum NamePrompt {
    Create(CreateKind),
    Rename,
}

enum Operation {
    Create(glib::GString, CreateKind, Option<templates::Source>),
    Rename(gio::File, glib::GString),
    Trash(Vec<gio::File>),
}

pub fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    let button = gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tooltip)
        .build();
    button.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    button
}

fn file_scroller(
    child: &impl IsA<gtk::Widget>,
    horizontal: gtk::PolicyType,
) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(horizontal)
        .vexpand(true)
        .child(child)
        .build()
}

fn compact_toolbar(
    toolbar: &gtk::Box,
    secondary: &[&gtk::Button],
    breakpoint: i32,
) -> gtk::ScrolledWindow {
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::External)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(toolbar)
        .build();
    let secondary: Vec<_> = secondary.iter().map(|button| button.downgrade()).collect();
    scroll.hadjustment().connect_page_size_notify(move |width| {
        let expanded = width.page_size() >= f64::from(breakpoint);
        for button in secondary.iter().filter_map(glib::WeakRef::upgrade) {
            button.set_visible(expanded);
        }
    });
    scroll
}

pub(crate) fn unparent_popup(popup: &gtk::Popover) {
    let popup = popup.clone();
    glib::idle_add_local_once(move || {
        if popup.parent().is_some() {
            popup.unparent();
        }
    });
}

fn connect_item_actions(
    item: &gtk::ListItem,
    widget: &impl IsA<gtk::Widget>,
    context: &ItemContext,
) {
    let drag_item = item.downgrade();
    let drag_context = context.clone();
    file_drag::source(widget, move || {
        let (Some(tab), Some(item)) = (drag_context.borrow().upgrade(), drag_item.upgrade()) else {
            return Vec::new();
        };
        if tab.loading() || tab.mutating.get() {
            return Vec::new();
        }
        let position = item.position();
        if tab.selection.is_selected(position) {
            tab.selected_files()
        } else {
            tab.entry_target(position)
                .map(|(file, _)| vec![file])
                .unwrap_or_default()
        }
    });

    let actions = gio::SimpleActionGroup::new();
    let select = gio::SimpleAction::new("select", None);
    let select_item = item.downgrade();
    let select_context = context.clone();
    select.connect_activate(move |_, _| {
        if let (Some(tab), Some(item)) = (select_context.borrow().upgrade(), select_item.upgrade())
        {
            let position = item.position();
            if position < tab.selection.n_items() && !tab.selection.is_selected(position) {
                tab.selection.select_item(position, true);
            }
        }
    });
    actions.add_action(&select);
    let activate =
        gio::SimpleAction::new("menu", Some(<(f64, f64)>::static_variant_type().as_ref()));
    let item = item.downgrade();
    let context = context.clone();
    activate.connect_activate(move |_, value| {
        if let (Some(tab), Some(item), Some((x, y))) = (
            context.borrow().upgrade(),
            item.upgrade(),
            value.and_then(glib::Variant::get::<(f64, f64)>),
        ) {
            tab.show_context_menu(Some(item.position()), tab.content.upcast_ref(), x, y);
        }
    });
    actions.add_action(&activate);
    widget.insert_action_group("files-row", Some(&actions));
}

fn file_factory(tile: bool, context: &ItemContext) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let context = context.clone();
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let icon = gtk::Image::new();
        let name = gtk::Label::new(None);
        let row = if tile {
            icon.set_pixel_size(38);
            name.set_width_chars(8);
            name.set_max_width_chars(11);
            name.set_wrap(true);
            name.set_wrap_mode(pango::WrapMode::WordChar);
            name.set_lines(2);
            name.set_justify(gtk::Justification::Center);
            let row = gtk::Box::new(gtk::Orientation::Vertical, 7);
            row.add_css_class("files-tile");
            row
        } else {
            name.set_xalign(0.0);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 9);
            row.add_css_class("files-name");
            row
        };
        name.set_hexpand(true);
        name.set_ellipsize(pango::EllipsizeMode::End);
        row.append(&icon);
        row.append(&name);
        connect_item_actions(item, &row, &context);
        item.set_child(Some(&row));
        if tile {
            let weak_item = item.downgrade();
            icon.connect_map(move |icon| {
                if let Some(item) = weak_item.upgrade() {
                    photos::thumbnail(&item, icon);
                }
            });
        }
    });
    factory.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(data) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
            return;
        };
        let Some(row) = item.child().and_downcast::<gtk::Box>() else {
            return;
        };
        let entry = data.borrow::<FileEntry>();
        if let Some(icon) = row.first_child().and_downcast::<gtk::Image>() {
            if entry.is_directory {
                crate::inspector::set_folder(&icon);
            } else if let Some(source) = &entry.icon {
                icon.set_from_gicon(source);
            } else {
                icon.set_icon_name(Some("text-x-generic-symbolic"));
            }
            if tile && icon.is_mapped() {
                photos::thumbnail(item, &icon);
            }
        }
        if let Some(label) = row.last_child().and_downcast::<gtk::Label>() {
            label.set_text(&entry.name);
            label.set_tooltip_text(Some(&entry.name));
        }
    });
    factory
}

fn file_list(
    filtered: &gtk::FilterListModel,
    context: &ItemContext,
    name_width: i32,
) -> (gtk::ColumnView, gtk::MultiSelection, gtk::CustomSorter) {
    let view = gtk::ColumnView::new(None::<gtk::SelectionModel>);
    view.add_css_class("files-list");
    view.set_show_column_separators(false);
    view.set_enable_rubberband(true);
    let name = gtk::ColumnViewColumn::new(Some(tr("Имя")), Some(file_factory(false, context)));
    name.set_fixed_width(name_width);
    name.set_sorter(Some(&file_sorter(|a, b| a.name_key.cmp(&b.name_key))));
    name.set_resizable(true);
    view.append_column(&name);

    let modified = details_column(
        tr("Дата изменения"),
        MODIFIED_WIDTH,
        context,
        |entry| {
            entry
                .modified
                .as_ref()
                .and_then(|date| date.format("%d.%m.%Y %H:%M").ok())
                .unwrap_or_default()
        },
    );
    modified.set_sorter(Some(&file_sorter(|a, b| a.modified.cmp(&b.modified))));
    view.append_column(&modified);
    let kind = details_column(tr("Тип"), TYPE_WIDTH, context, |entry| {
        entry.type_label.clone()
    });
    kind.set_sorter(Some(&file_sorter(|a, b| a.type_label.cmp(&b.type_label))));
    view.append_column(&kind);
    let size = size_column(context);
    let size_sorter = file_sorter(|a, b| {
        let bytes = |entry: &FileEntry| entry.size.or_else(|| entry.folder_size.as_ref()?.bytes());
        bytes(a).cmp(&bytes(b))
    });
    size.set_sorter(Some(&size_sorter));
    view.append_column(&size);
    // GTK allocates spare width only to expanding columns and reserves the
    // final column's outer edge, so keep a flexible column after the data.
    let spare_factory = gtk::SignalListItemFactory::new();
    let spare_context = context.clone();
    spare_factory.connect_setup(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            let empty = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            connect_item_actions(item, &empty, &spare_context);
            item.set_child(Some(&empty));
        }
    });
    let spare = gtk::ColumnViewColumn::new(None, Some(spare_factory));
    spare.set_fixed_width(TABLE_RESIZE_MARGIN);
    spare.set_expand(true);
    view.append_column(&spare);
    let column_count = view.columns().n_items();
    let column_view = view.downgrade();
    let spare_column = spare.downgrade();
    view.columns()
        .connect_items_changed(move |columns, _, _, _| {
            let last = column_count - 1;
            if columns.n_items() != column_count {
                return;
            }
            let (Some(view), Some(spare)) = (column_view.upgrade(), spare_column.upgrade()) else {
                return;
            };
            if columns
                .item(last)
                .and_downcast::<gtk::ColumnViewColumn>()
                .as_ref()
                != Some(&spare)
            {
                glib::idle_add_local_once(move || view.insert_column(last, &spare));
            }
        });
    view.sort_by_column(Some(&name), gtk::SortType::Ascending);
    let sorters = gtk::MultiSorter::new();
    sorters.append(file_sorter(|a, b| b.is_directory.cmp(&a.is_directory)));
    if let Some(active) = view.sorter() {
        sorters.append(active);
    }
    let model = gtk::SortListModel::new(Some(filtered.clone()), Some(sorters));
    let selection = gtk::MultiSelection::new(Some(model));
    view.set_model(Some(&selection));
    (view, selection, size_sorter)
}

fn file_sorter(compare: fn(&FileEntry, &FileEntry) -> std::cmp::Ordering) -> gtk::CustomSorter {
    gtk::CustomSorter::new(move |a, b| {
        let a = a.downcast_ref::<glib::BoxedAnyObject>().expect("file row");
        let b = b.downcast_ref::<glib::BoxedAnyObject>().expect("file row");
        compare(&a.borrow(), &b.borrow()).into()
    })
}

fn fit_table_columns(view: &gtk::ColumnView, viewport: &gtk::Adjustment) {
    let mut child = view.first_child();
    while let Some(widget) = child {
        if widget.css_name() == "header" {
            ellipsize_table_headers(&widget);
            break;
        }
        child = widget.next_sibling();
    }

    let columns: Vec<_> = (0..view.columns().n_items() - 1)
        .filter_map(|index| {
            view.columns()
                .item(index)
                .and_downcast::<gtk::ColumnViewColumn>()
        })
        .collect();
    let requested = Rc::new(RefCell::new(
        columns
            .iter()
            .map(gtk::ColumnViewColumn::fixed_width)
            .collect::<Vec<_>>(),
    ));
    let minimum: Vec<_> = columns
        .iter()
        .map(|column| {
            let layout = view.create_pango_layout(column.title().as_deref());
            // Header padding and the sort indicator need room in addition to the label.
            // Leave room for actual values, especially when the inspector opens.
            (layout.pixel_size().0 + 34).max(column.fixed_width().min(132))
        })
        .collect();
    let weak_columns: Vec<_> = columns
        .iter()
        .map(gtk::ColumnViewColumn::downgrade)
        .collect();
    let applying = Rc::new(Cell::new(false));
    let weak_viewport = viewport.downgrade();
    let layout = {
        let requested = requested.clone();
        let applying = applying.clone();
        Rc::new(move |preferred: Option<usize>| {
            let Some(viewport) = weak_viewport.upgrade() else {
                return;
            };
            let width = viewport.page_size() as i32;
            if width <= TABLE_RESIZE_MARGIN {
                return;
            }
            let widths = bounded_table_widths(
                &requested.borrow(),
                &minimum,
                width - TABLE_RESIZE_MARGIN,
                preferred,
            );
            applying.set(true);
            for (column, width) in weak_columns.iter().zip(widths) {
                if let Some(column) = column.upgrade()
                    && column.fixed_width() != width
                {
                    column.set_fixed_width(width);
                }
            }
            applying.set(false);
        })
    };
    for (index, column) in columns.iter().enumerate() {
        let requested = requested.clone();
        let applying = applying.clone();
        let layout = layout.clone();
        column.connect_fixed_width_notify(move |column| {
            if !applying.get() {
                requested.borrow_mut()[index] = column.fixed_width();
                layout(Some(index));
            }
        });
    }
    let resize = layout.clone();
    viewport.connect_page_size_notify(move |_| {
        // The adjustment is updated during GTK allocation. Change widths
        // afterwards so GTK schedules another layout with the new sizes.
        let resize = resize.clone();
        glib::idle_add_local_once(move || resize(None));
    });
    viewport.connect_value_changed(|viewport| {
        if viewport.value() != 0. {
            viewport.set_value(0.);
        }
    });
    layout(None);
}

fn ellipsize_table_headers(widget: &gtk::Widget) {
    if let Some(label) = widget.downcast_ref::<gtk::Label>() {
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_tooltip_text(Some(&label.label()));
    }
    let mut child = widget.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        ellipsize_table_headers(&widget);
    }
}

fn bounded_table_widths(
    requested: &[i32],
    minimum: &[i32],
    available: i32,
    preferred: Option<usize>,
) -> Vec<i32> {
    let minimum_total: i32 = minimum.iter().sum();
    if available < minimum_total {
        // On very narrow windows GTK ellipsizes the headers to fit these widths.
        let mut used = 0;
        let mut weight = 0;
        return minimum
            .iter()
            .map(|width| {
                weight += width;
                let next = weight * available / minimum_total;
                let column = next - used;
                used = next;
                column
            })
            .collect();
    }

    let mut budget = available - minimum_total;
    let mut widths = minimum.to_vec();
    for index in preferred
        .into_iter()
        .chain((0..minimum.len()).filter(|index| Some(*index) != preferred))
    {
        let extra = (requested[index].max(minimum[index]) - minimum[index]).min(budget);
        widths[index] += extra;
        budget -= extra;
    }
    widths
}

fn details_column(
    title: &str,
    width: i32,
    context: &ItemContext,
    text: impl Fn(&FileEntry) -> glib::GString + 'static,
) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    let context = context.clone();
    factory.connect_setup(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            let label = detail_label();
            connect_item_actions(item, &label, &context);
            item.set_child(Some(&label));
        }
    });
    factory.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(data) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
            return;
        };
        if let Some(label) = item.child().and_downcast::<gtk::Label>() {
            let value = text(&data.borrow::<FileEntry>());
            label.set_text(&value);
            label.set_tooltip_text(Some(&value));
        }
    });
    let column = gtk::ColumnViewColumn::new(Some(title), Some(factory));
    column.set_fixed_width(width);
    column.set_resizable(true);
    column
}

fn detail_label() -> gtk::Label {
    let label = gtk::Label::new(None);
    label.add_css_class("files-detail");
    label.set_xalign(0.0);
    label.set_ellipsize(pango::EllipsizeMode::End);
    label
}

fn size_column(context: &ItemContext) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    let context = context.clone();
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let label = detail_label();
        connect_item_actions(item, &label, &context);
        item.set_child(Some(&label));
        let label = label.downgrade();
        let bindings: RefCell<Vec<glib::Binding>> = RefCell::default();
        item.connect_item_notify(move |item| {
            for binding in bindings.take() {
                if binding.source().is_some() && binding.target().is_some() {
                    binding.unbind();
                }
            }
            let Some(label) = label.upgrade() else { return };
            let row = item.item().and_downcast::<glib::BoxedAnyObject>();
            let entry = row.as_ref().map(|row| row.borrow::<FileEntry>());
            if let Some(size) = entry.as_ref().and_then(|entry| entry.folder_size.as_ref()) {
                for property in ["label", "tooltip-text"] {
                    bindings.borrow_mut().push(
                        size.bind_property("text", &label, property)
                            .sync_create()
                            .build(),
                    );
                }
            } else {
                let text = entry.and_then(|entry| entry.size).map(glib::format_size);
                label.set_text(text.as_deref().unwrap_or_default());
                label.set_tooltip_text(text.as_deref());
            }
        });
    });
    let column = gtk::ColumnViewColumn::new(Some(tr("Размер")), Some(factory));
    column.set_fixed_width(SIZE_WIDTH);
    column.set_resizable(true);
    column
}

#[cfg(test)]
mod table_width_tests {
    use super::bounded_table_widths;

    #[test]
    fn resizing_reserves_space_for_other_headers() {
        let requested = [400, 180, 90, 1000];
        let minimum = [70, 100, 90, 70];
        assert_eq!(
            bounded_table_widths(&requested, &minimum, 500, Some(3)),
            [70, 100, 90, 240]
        );
    }

    #[test]
    fn narrow_viewport_shrinks_headers_without_overflow() {
        let requested = [400, 180, 90, 95];
        let minimum = [70, 100, 90, 70];
        let widths = bounded_table_widths(&requested, &minimum, 160, None);
        assert_eq!(widths.iter().sum::<i32>(), 160);
        assert!(widths.iter().zip(minimum).all(|(&width, min)| width < min));
    }
}
