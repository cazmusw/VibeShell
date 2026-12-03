use crate::{diagnostics, trash};
use gtk::{cairo, gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{cell::Cell, collections::HashSet, rc::Rc, time::Duration};

const INSET: i32 = 12;
const CELL_WIDTH: i32 = 104;
const CELL_HEIGHT: i32 = 82;
const COLUMNS: u32 = 3;

pub(crate) struct DesktopIcons {
    window: gtk::ApplicationWindow,
    selection: gtk::MultiSelection,
    _monitor: Option<gio::FileMonitor>,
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
        let monitor = entries.watch();
        let selection = entries.selection.clone();
        let grid = gtk::GridView::new(Some(selection.clone()), Some(icon_factory()));
        grid.set_max_columns(COLUMNS);
        grid.set_min_columns(COLUMNS);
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
        // The input region uses physical coordinates measured from the left.
        scroller.set_direction(gtk::TextDirection::Ltr);
        let body = gtk::Overlay::new();
        body.set_child(Some(&gtk::Box::new(gtk::Orientation::Vertical, 0)));
        body.add_overlay(&scroller);
        window.set_child(Some(&body));

        // Leave the wallpaper and the compositor's root menu reachable outside the grid.
        let geometry = Rc::new(Cell::new(None));
        window.connect_realize({
            let geometry = geometry.clone();
            let selection = selection.clone();
            let scroller = scroller.downgrade();
            move |window| {
                let Some(surface) = window.surface() else {
                    return;
                };
                geometry.set(None);
                if let Some(scroller) = scroller.upgrade() {
                    resize_grid(&surface, &scroller, selection.n_items(), &geometry);
                }
                let geometry = geometry.clone();
                let selection = selection.downgrade();
                let scroller = scroller.clone();
                surface.connect_layout(move |surface, _, _| {
                    if let (Some(selection), Some(scroller)) =
                        (selection.upgrade(), scroller.upgrade())
                    {
                        resize_grid(surface, &scroller, selection.n_items(), &geometry);
                    }
                });
            }
        });
        selection.connect_items_changed({
            let window = window.downgrade();
            let scroller = scroller.downgrade();
            move |model, _, _, _| {
                let Some(window) = window.upgrade() else {
                    return;
                };
                let visible = model.n_items() > 0
                    && window.monitor().is_some_and(|monitor| monitor.is_valid());
                window.set_visible(visible);
                if let (Some(surface), Some(scroller)) = (window.surface(), scroller.upgrade()) {
                    resize_grid(&surface, &scroller, model.n_items(), &geometry);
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
        bind_delete(&grid, &window, &selection);
        Some(Self {
            window,
            selection,
            _monitor: monitor,
        })
    }

    pub(crate) fn set_monitor(&self, monitor: Option<&gdk::Monitor>) {
        let visible = monitor.is_some() && self.selection.n_items() > 0;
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
    selection: gtk::MultiSelection,
    scheduled: Cell<bool>,
    loading: Cell<bool>,
    changed_while_loading: Cell<bool>,
}

impl DesktopEntries {
    fn new(directory: gio::File) -> Rc<Self> {
        let files = gio::ListStore::new::<gio::FileInfo>();
        Rc::new(Self {
            directory,
            selection: gtk::MultiSelection::new(Some(files.clone())),
            files,
            scheduled: Cell::new(false),
            loading: Cell::new(false),
            changed_while_loading: Cell::new(false),
        })
    }

    fn watch(self: &Rc<Self>) -> Option<gio::FileMonitor> {
        let monitor = self
            .directory
            .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE);
        self.schedule();
        match monitor {
            Ok(monitor) => {
                let entries = self.clone();
                monitor.connect_changed(move |_, _, _, _| entries.schedule());
                Some(monitor)
            }
            Err(_) => {
                diagnostics::event("shell", "desktop_monitor_failed", 1);
                None
            }
        }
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
                    match entries.read().await {
                        Ok(files) => entries.replace(&files),
                        Err(error) => {
                            if !error.matches(gio::IOErrorEnum::NotFound) {
                                diagnostics::event("shell", "desktop_list_failed", 1);
                            }
                            entries.replace(&[]);
                        }
                    }
                    entries.loading.set(false);
                    if entries.changed_while_loading.replace(false) {
                        entries.schedule();
                    }
                });
            });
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

    fn replace(&self, files: &[gio::FileInfo]) {
        let count = self.files.n_items();
        if count as usize == files.len()
            && self
                .files
                .iter::<gio::FileInfo>()
                .zip(files)
                .all(|(old, new)| {
                    old.is_ok_and(|old| {
                        old.name() == new.name()
                            && old.display_name() == new.display_name()
                            && old.file_type() == new.file_type()
                            && match (old.icon(), new.icon()) {
                                (None, None) => true,
                                (Some(a), Some(b)) => a.equal(Some(&b)),
                                _ => false,
                            }
                    })
                })
        {
            return;
        }

        let selection = self.selection.selection();
        let selected: HashSet<_> = selected_positions(&selection)
            .filter_map(|position| self.files.item(position).and_downcast::<gio::FileInfo>())
            .map(|info| info.name())
            .collect();
        self.files.splice(0, count, files);
        for (index, info) in files.iter().enumerate() {
            if selected.contains(&info.name()) {
                self.selection.select_item(index as u32, false);
            }
        }
    }
}

fn selected_positions(selection: &gtk::Bitset) -> impl Iterator<Item = u32> {
    gtk::BitsetIter::init_first(selection)
        .into_iter()
        .flat_map(|(rest, first)| std::iter::once(first).chain(rest))
}

fn resize_grid(
    surface: &gdk::Surface,
    scroller: &gtk::ScrolledWindow,
    entries: u32,
    geometry: &Cell<Option<(i32, i32, u32)>>,
) {
    let next = Some((surface.width(), surface.height(), entries));
    if geometry.replace(next) == next {
        return;
    }
    let rows = entries.div_ceil(COLUMNS);
    let preferred_height = i64::from(rows) * i64::from(CELL_HEIGHT);
    let height = preferred_height.min(i64::from((surface.height() - 2 * INSET).max(0))) as i32;
    let width = CELL_WIDTH * COLUMNS as i32;
    let region = cairo::Region::create();
    if height > 0 {
        let full_rows = (rows - 1).min((height / CELL_HEIGHT) as u32);
        if full_rows > 0 {
            let rect =
                cairo::RectangleInt::new(INSET, INSET, width, full_rows as i32 * CELL_HEIGHT);
            let _ = region.union_rectangle(&rect);
        }
        let visible_height = height - full_rows as i32 * CELL_HEIGHT;
        if visible_height > 0 {
            let columns = if preferred_height > i64::from(height) {
                COLUMNS
            } else {
                (entries - full_rows * COLUMNS).min(COLUMNS)
            };
            let last_row = cairo::RectangleInt::new(
                INSET,
                INSET + full_rows as i32 * CELL_HEIGHT,
                (columns as i32 * CELL_WIDTH).min((surface.width() - INSET).max(0)),
                visible_height,
            );
            let _ = region.union_rectangle(&last_row);
        }
    }
    scroller.set_size_request(width, height);
    surface.set_input_region(Some(&region));
    scroller.queue_draw();
}

fn icon_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().expect("list item");
        let tile = gtk::Box::new(gtk::Orientation::Vertical, 4);
        tile.add_css_class("desktop-tile");
        tile.set_valign(gtk::Align::Center);
        let image = gtk::Image::builder().pixel_size(40).build();
        let label = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(12)
            .single_line_mode(true)
            .build();
        tile.append(&image);
        tile.append(&label);
        item.set_child(Some(&tile));
    });
    factory.connect_bind(|_, object| {
        let item = object.downcast_ref::<gtk::ListItem>().expect("list item");
        let Some(info) = item.item().and_downcast::<gio::FileInfo>() else {
            return;
        };
        let tile = item.child().expect("tile");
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

fn bind_delete(
    grid: &gtk::GridView,
    window: &gtk::ApplicationWindow,
    selection: &gtk::MultiSelection,
) {
    let keyboard = gtk::EventControllerKey::new();
    keyboard.set_propagation_phase(gtk::PropagationPhase::Capture);
    let window = window.downgrade();
    let selection = selection.clone();
    let busy = Rc::new(Cell::new(false));
    keyboard.connect_key_pressed(move |_, key, _, modifiers| {
        if modifiers.intersects(
            gdk::ModifierType::SHIFT_MASK
                | gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SUPER_MASK,
        ) {
            return glib::Propagation::Proceed;
        }
        if key == gdk::Key::Escape {
            selection.unselect_all();
            return glib::Propagation::Stop;
        }
        if key != gdk::Key::Delete {
            return glib::Propagation::Proceed;
        }
        let Some(window) = window.upgrade() else {
            return glib::Propagation::Stop;
        };
        let selected = selection.selection();
        let mut files = Vec::new();
        let mut name = None;
        for position in selected_positions(&selected) {
            if let Some(info) = selection.item(position).and_downcast::<gio::FileInfo>()
                && let Some(file) = file_for_info(&info)
            {
                name = Some(info.display_name());
                files.push(file);
            }
        }
        if files.is_empty() || busy.replace(true) {
            return glib::Propagation::Stop;
        }
        let busy = busy.clone();
        let name = name.filter(|_| files.len() == 1);
        glib::spawn_future_local(async move {
            if trash::confirm_move(&window, name.as_deref(), files.len()).await {
                let (_, result) = trash::move_files(files).await;
                if let Err(error) = result {
                    diagnostics::event("shell", "desktop_trash_failed", 1);
                    show_error(&window, "Не удалось переместить в корзину", &error);
                }
            }
            busy.set(false);
        });
        glib::Propagation::Stop
    });
    grid.add_controller(keyboard);
}

fn show_error(window: &gtk::ApplicationWindow, message: &str, error: &glib::Error) {
    gtk::AlertDialog::builder()
        .message(message)
        .detail(error.message())
        .modal(true)
        .build()
        .show(Some(window));
}
