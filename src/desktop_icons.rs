mod marquee;
mod menu;
mod placement;

use crate::{
    desktop_layout::{Grid, Layout},
    diagnostics,
    files_locale::tr,
    windows_launch,
};
use gtk::{gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use placement::IconDrag;
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

const INSET: i32 = 12;
const CELL_WIDTH: i32 = 104;
const CELL_HEIGHT: i32 = 92;

pub(crate) struct DesktopIcons {
    window: gtk::ApplicationWindow,
}

impl DesktopIcons {
    pub(crate) fn new(app: &gtk::Application) -> Option<Self> {
        let path = glib::user_special_dir(glib::UserDirectory::Desktop)?;
        let directory = gio::File::for_path(path);
        if directory.equal(&gio::File::for_path(glib::home_dir())) {
            return None;
        }

        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .decorated(false)
            .build();
        window.init_layer_shell();
        window.set_namespace(Some("mosaic-desktop"));
        window.set_layer(Layer::Bottom);
        window.set_exclusive_zone(0);
        if gtk4_layer_shell::protocol_version() >= 4 {
            window.set_keyboard_mode(KeyboardMode::OnDemand);
        }
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
        window.add_css_class("mosaic-desktop");

        let entries = DesktopEntries::new(directory);
        entries.watch();
        let selection = entries.selection.clone();
        let body = gtk::Overlay::new();
        // Keep a transparent buffer mapped even when the directory has no icons.
        let canvas = gtk::DrawingArea::new();
        canvas.set_draw_func(|_, _, _, _| {});
        body.set_child(Some(&canvas));
        let menu = menu::DesktopMenu::new(&window, &body, &entries);
        let marquee = marquee::Marquee::new();
        let grid = gtk::GridView::new(Some(selection.clone()), Some(icon_factory(&menu, &marquee)));
        grid.set_enable_rubberband(false);
        grid.set_min_columns(1);
        grid.set_direction(gtk::TextDirection::Ltr);
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Start)
            .margin_start(INSET)
            .margin_top(INSET)
            .child(&grid)
            .build();
        scroller.set_direction(gtk::TextDirection::Ltr);
        body.add_overlay(&scroller);
        marquee.bind(&body, &scroller, &selection);
        window.set_child(Some(&body));

        let geometry = Rc::new(Cell::new(None));
        window.connect_realize({
            let geometry = geometry.clone();
            let entries = entries.clone();
            let grid = grid.downgrade();
            let scroller = scroller.downgrade();
            move |window| {
                let Some(surface) = window.surface() else {
                    return;
                };
                geometry.set(None);
                if let (Some(grid), Some(scroller)) = (grid.upgrade(), scroller.upgrade()) {
                    resize_grid(&surface, &grid, &scroller, &entries, &geometry);
                }
                let geometry = geometry.clone();
                let entries = Rc::downgrade(&entries);
                let grid = grid.clone();
                let scroller = scroller.clone();
                surface.connect_layout(move |surface, _, _| {
                    if let (Some(grid), Some(scroller), Some(entries)) =
                        (grid.upgrade(), scroller.upgrade(), entries.upgrade())
                    {
                        resize_grid(surface, &grid, &scroller, &entries, &geometry);
                    }
                });
            }
        });
        scroller.set_visible(selection.n_items() > 0);
        selection.connect_items_changed({
            let scroller = scroller.downgrade();
            move |model, _, _, _| {
                if let Some(scroller) = scroller.upgrade() {
                    scroller.set_visible(model.n_items() > 0);
                }
            }
        });
        grid.connect_activate({
            let window = window.downgrade();
            let selection = selection.clone();
            move |_, position| {
                let Some(info) = selection.item(position).and_downcast::<gio::FileInfo>() else {
                    return;
                };
                if let (Some(window), Some(file)) = (window.upgrade(), file_for_info(&info)) {
                    open(&window, file, info.file_type() == gio::FileType::Directory);
                }
            }
        });
        menu.bind_background(&body);
        menu.bind_drop(&body);
        entries.bind_rearrange(&body, &scroller);
        bind_keys(&window, &menu);
        Some(Self { window })
    }

    pub(crate) fn set_monitor(&self, monitor: Option<&gdk::Monitor>) {
        let visible = monitor.is_some();
        if !visible {
            self.window.set_visible(false);
        }
        if self.window.monitor().as_ref() != monitor {
            self.window.set_monitor(monitor);
        }
        if visible {
            self.window.set_visible(true);
        }
    }
}

struct DesktopEntries {
    directory: gio::File,
    files: gio::ListStore,
    listed: RefCell<Vec<gio::FileInfo>>,
    layout: RefCell<Layout>,
    grid: Cell<Grid>,
    layout_path: PathBuf,
    saving: Cell<bool>,
    save_pending: Cell<bool>,
    drag: RefCell<Option<IconDrag>>,
    selection: gtk::MultiSelection,
    scheduled: Cell<bool>,
    loading: Cell<bool>,
    changed_while_loading: Cell<bool>,
    monitor: RefCell<Option<gio::FileMonitor>>,
    refresh_generation: Cell<u64>,
}

impl DesktopEntries {
    fn new(directory: gio::File) -> Rc<Self> {
        let files = gio::ListStore::new::<gio::FileInfo>();
        let layout_path = diagnostics::Journal::local()
            .map(|state| state.directory().join("desktop-layout.toml"))
            .unwrap_or_else(|| glib::home_dir().join(".local/state/mosaic/desktop-layout.toml"));
        let layout = Layout::load(&layout_path).unwrap_or_else(|_| {
            diagnostics::event("shell", "desktop_layout_load_failed", 1);
            Layout::default()
        });
        Rc::new(Self {
            directory,
            selection: gtk::MultiSelection::new(Some(files.clone())),
            files,
            listed: RefCell::new(Vec::new()),
            layout: RefCell::new(layout),
            grid: Cell::new(Grid::new(1, 1)),
            layout_path,
            saving: Cell::new(false),
            save_pending: Cell::new(false),
            drag: RefCell::new(None),
            scheduled: Cell::new(false),
            loading: Cell::new(false),
            changed_while_loading: Cell::new(false),
            monitor: RefCell::new(None),
            refresh_generation: Cell::new(0),
        })
    }

    fn watch(self: &Rc<Self>) {
        let monitor = self
            .directory
            .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE);
        match monitor {
            Ok(monitor) => {
                let entries = Rc::downgrade(self);
                monitor.connect_changed(move |_, file, other, event| {
                    if let Some(entries) = entries.upgrade() {
                        if event == gio::FileMonitorEvent::Renamed
                            && let Some(other) = other
                            && entries
                                .layout
                                .borrow_mut()
                                .rename(&file.uri(), &other.uri())
                        {
                            entries.save_layout();
                        }
                        entries.schedule();
                    }
                });
                self.monitor.replace(Some(monitor));
            }
            Err(_) => diagnostics::event("shell", "desktop_monitor_failed", 1),
        }
        self.schedule();
    }

    fn schedule(self: &Rc<Self>) {
        if self.loading.get() {
            self.changed_while_loading.set(true);
        } else if !self.scheduled.replace(true) {
            let entries = self.clone();
            glib::timeout_add_local_once(Duration::from_millis(100), move || {
                entries.scheduled.set(false);
                entries.loading.set(true);
                glib::spawn_future_local(async move {
                    entries.reload().await;
                    entries.loading.set(false);
                    if entries.changed_while_loading.replace(false) {
                        entries.schedule();
                    }
                });
            });
        }
    }

    async fn reload(&self) {
        let generation = self.refresh_generation.get().wrapping_add(1);
        self.refresh_generation.set(generation);
        let result = self.read().await;
        if self.refresh_generation.get() != generation {
            return;
        }
        match result {
            Ok(files) => self.replace(files),
            Err(error) => {
                if !error.matches(gio::IOErrorEnum::NotFound) {
                    diagnostics::event("shell", "desktop_list_failed", 1);
                }
                self.replace(Vec::new());
            }
        }
    }

    async fn read(&self) -> Result<Vec<gio::FileInfo>, glib::Error> {
        let priority = glib::Priority::DEFAULT_IDLE;
        let listing = self.directory.enumerate_children_future(
            "standard::name,standard::display-name,standard::type,standard::icon,standard::is-hidden,standard::is-backup",
            gio::FileQueryInfoFlags::NONE,
            priority,
        ).await?;
        let mut files = Vec::new();
        loop {
            let batch = listing.next_files_future(128, priority).await?;
            if batch.is_empty() {
                break;
            }
            for info in batch {
                if !info.is_hidden() && !info.is_backup() {
                    info.set_attribute_object("standard::file", &listing.child(&info));
                    files.push(info);
                }
            }
        }
        files.sort_by_cached_key(|info| {
            (
                glib::FilenameCollationKey::from(info.display_name()),
                info.name(),
            )
        });
        Ok(files)
    }

    fn replace(&self, files: Vec<gio::FileInfo>) {
        let old_files = self.listed.borrow();
        let same = old_files.len() == files.len()
            && old_files.iter().zip(&files).all(|(old, new)| {
                old.name() == new.name()
                    && old.display_name() == new.display_name()
                    && old.file_type() == new.file_type()
                    && match (old.icon(), new.icon()) {
                        (None, None) => true,
                        (Some(a), Some(b)) => a.equal(Some(&b)),
                        _ => false,
                    }
            });
        drop(old_files);
        if !same {
            self.listed.replace(files);
            self.arrange();
        }
    }

    fn arrange(&self) {
        let listed = self.listed.borrow();
        let files: Vec<_> = listed
            .iter()
            .filter_map(|info| Some((file_for_info(info)?.uri(), info)))
            .collect();
        let keys: Vec<_> = files.iter().map(|(key, _)| key.as_str()).collect();
        let grid = self.grid.get();
        let projected = self.layout.borrow().project(&keys, grid);
        let length = projected
            .values()
            .map(|cell| cell.index(grid.columns) + 1)
            .max()
            .unwrap_or(0);
        let mut slots = vec![None; length as usize];
        for (key, info) in &files {
            slots[projected[key.as_str()].index(grid.columns) as usize] = Some((*info).clone());
        }

        let count = self.files.n_items();
        if count as usize == slots.len()
            && self
                .files
                .iter::<gio::FileInfo>()
                .zip(&slots)
                .all(|(old, new)| {
                    old.is_ok_and(|old| match new {
                        Some(info) => old == *info,
                        None => file_for_info(&old).is_none(),
                    })
                })
        {
            return;
        }
        let selection = self.selection.selection();
        let selected: HashSet<_> = selected_positions(&selection)
            .filter_map(|position| self.files.item(position).and_downcast::<gio::FileInfo>())
            .filter_map(|info| Some(file_for_info(&info)?.uri()))
            .collect();
        // GTK identifies list items by object identity, including empty cells.
        let slots: Vec<_> = slots
            .into_iter()
            .map(|slot| slot.unwrap_or_else(gio::FileInfo::new))
            .collect();
        self.files.splice(0, count, &slots);
        let selected_slots = gtk::Bitset::new_empty();
        for key in selected {
            if let Some(cell) = projected.get(key.as_str()) {
                selected_slots.add(cell.index(grid.columns));
            }
        }
        self.selection
            .set_selection(&selected_slots, &gtk::Bitset::new_range(0, length));
    }
}

fn selected_positions(selection: &gtk::Bitset) -> impl Iterator<Item = u32> {
    gtk::BitsetIter::init_first(selection)
        .into_iter()
        .flat_map(|(rest, first)| std::iter::once(first).chain(rest))
}

fn resize_grid(
    surface: &gdk::Surface,
    view: &gtk::GridView,
    scroller: &gtk::ScrolledWindow,
    entries: &DesktopEntries,
    geometry: &Cell<Option<(i32, i32)>>,
) {
    let size = (surface.width(), surface.height());
    if geometry.replace(Some(size)) == Some(size) {
        return;
    }
    let width = (surface.width() - 2 * INSET).max(0);
    let height = (surface.height() - 2 * INSET).max(0);
    let grid = Grid::new((width / CELL_WIDTH) as u32, (height / CELL_HEIGHT) as u32);
    scroller.set_size_request(CELL_WIDTH * grid.columns as i32, height);
    if entries.grid.replace(grid) != grid {
        view.set_min_columns(1);
        view.set_max_columns(grid.columns);
        view.set_min_columns(grid.columns);
        entries.arrange();
    }
}

fn icon_factory(
    menu: &Rc<menu::DesktopMenu>,
    marquee: &Rc<marquee::Marquee>,
) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    let menu = menu.clone();
    let marquee = marquee.clone();
    factory.connect_setup(move |_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().expect("list item");
        let tile = gtk::Box::new(gtk::Orientation::Vertical, 4);
        tile.add_css_class("desktop-tile");
        tile.set_valign(gtk::Align::Center);
        let image = gtk::Image::builder().pixel_size(40).build();
        let label = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(20)
            .single_line_mode(true)
            .build();
        tile.append(&image);
        tile.append(&label);
        // Overlay children do not participate in measurement. Icon and label
        // sizes can change without altering the grid's cell geometry.
        let row = gtk::Overlay::new();
        row.set_size_request(CELL_WIDTH, CELL_HEIGHT);
        row.set_overflow(gtk::Overflow::Hidden);
        row.add_overlay(&tile);
        menu.bind_item(&row, item);
        item.set_child(Some(&row));
        marquee.track(item);
    });
    factory.connect_bind(|_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().expect("list item");
        let Some(info) = item.item().and_downcast::<gio::FileInfo>() else {
            return;
        };
        let tile = item
            .child()
            .and_then(|row| row.first_child())
            .expect("tile");
        let filled = file_for_info(&info).is_some();
        item.set_selectable(filled);
        item.set_activatable(filled);
        item.set_focusable(filled);
        tile.set_visible(filled);
        if !filled {
            return;
        }
        let image = tile
            .first_child()
            .and_downcast::<gtk::Image>()
            .expect("icon");
        let label = tile
            .last_child()
            .and_downcast::<gtk::Label>()
            .expect("name");
        if let Some(icon) = info.icon() {
            image.set_from_gicon(&icon);
        } else {
            image.set_icon_name(Some("text-x-generic"));
        }
        let name = info.display_name();
        label.set_label(&name);
        tile.set_tooltip_text(Some(&name));
    });
    factory
}

fn file_for_info(info: &gio::FileInfo) -> Option<gio::File> {
    info.attribute_object("standard::file").and_downcast()
}

fn open(window: &gtk::ApplicationWindow, file: gio::File, directory: bool) {
    let window = window.downgrade();
    glib::spawn_future_local(async move {
        let Some(window) = window.upgrade() else {
            return;
        };
        if !directory && let Some(path) = windows_launch::executable(&file) {
            if let Err(error) =
                windows_launch::launch(&path, window.upcast_ref::<gtk::Window>().downgrade()).await
            {
                diagnostics::event("shell", "windows_launch_failed", error.code());
                show_error(&window, "Не удалось запустить Windows-приложение", &error);
            }
            return;
        }
        let context = gtk::prelude::WidgetExt::display(&window).app_launch_context();
        let result = if directory {
            let program = std::env::current_exe()
                .ok()
                .map(|path| path.with_file_name("mosaic-files"))
                .filter(|path| path.is_file())
                .unwrap_or_else(|| "mosaic-files".into());
            let command = glib::shell_quote(program)
                .to_string_lossy()
                .replace('%', "%%");
            gio::AppInfo::create_from_commandline(
                command,
                Some("Mosaic Files"),
                gio::AppInfoCreateFlags::SUPPORTS_URIS
                    | gio::AppInfoCreateFlags::SUPPORTS_STARTUP_NOTIFICATION,
            )
            .and_then(|app| app.launch(&[file], Some(&context)))
        } else {
            gio::AppInfo::launch_default_for_uri_future(&file.uri(), Some(&context)).await
        };
        if let Err(error) = result {
            diagnostics::event("shell", "desktop_open_failed", 1);
            show_error(&window, "Не удалось открыть объект", &error);
        }
    });
}

fn bind_keys(window: &gtk::ApplicationWindow, menu: &Rc<menu::DesktopMenu>) {
    use crate::file_transfer::Kind;
    let keyboard = gtk::EventControllerKey::new();
    keyboard.set_propagation_phase(gtk::PropagationPhase::Capture);
    let menu = menu.clone();
    keyboard.connect_key_pressed(move |_, key, _, modifiers| {
        if menu.popup_open()
            || modifiers.intersects(
                gdk::ModifierType::SHIFT_MASK
                    | gdk::ModifierType::ALT_MASK
                    | gdk::ModifierType::SUPER_MASK,
            )
        {
            return glib::Propagation::Proceed;
        }
        if modifiers.contains(gdk::ModifierType::CONTROL_MASK) {
            match key.to_lower() {
                gdk::Key::a => menu.select_all(),
                gdk::Key::c => menu.clip(Kind::Copy),
                gdk::Key::x => menu.clip(Kind::Move),
                gdk::Key::v => menu.paste_selection(),
                _ => return glib::Propagation::Proceed,
            }
        } else {
            match key {
                gdk::Key::Escape => menu.clear_selection(),
                gdk::Key::Delete => menu.trash_selection(),
                gdk::Key::F2 => menu.rename_selection(),
                _ => return glib::Propagation::Proceed,
            }
        }
        glib::Propagation::Stop
    });
    window.add_controller(keyboard);
}

fn show_error(window: &gtk::ApplicationWindow, message: &str, error: &glib::Error) {
    gtk::AlertDialog::builder()
        .message(tr(message))
        .detail(error.message())
        .modal(true)
        .build()
        .show(Some(window));
}
