mod marquee;
mod menu;

use crate::{diagnostics, files_locale::tr};
use gtk::{gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
    time::Duration,
};

const INSET: i32 = 12;
const CELL_WIDTH: i32 = 104;
const COLUMNS: u32 = 3;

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
        grid.set_enable_rubberband(true);
        grid.set_max_columns(COLUMNS);
        grid.set_min_columns(COLUMNS);
        grid.set_direction(gtk::TextDirection::Ltr);
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic)
            .propagate_natural_height(true)
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Start)
            .margin_start(INSET)
            .margin_top(INSET)
            .child(&grid)
            .build();
        scroller.set_direction(gtk::TextDirection::Ltr);
        body.add_overlay(&scroller);
        marquee.bind(&body, &canvas, &scroller, &selection);
        window.set_child(Some(&body));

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
        menu.bind_background(&body);
        menu.bind_drop(&body);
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
        Rc::new(Self {
            directory,
            selection: gtk::MultiSelection::new(Some(files.clone())),
            files,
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
                monitor.connect_changed(move |_, _, _, _| {
                    if let Some(entries) = entries.upgrade() {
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
            Ok(files) => self.replace(&files),
            Err(error) => {
                if !error.matches(gio::IOErrorEnum::NotFound) {
                    diagnostics::event("shell", "desktop_list_failed", 1);
                }
                self.replace(&[]);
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
    let available_height = (surface.height() - 2 * INSET).max(0);
    // Let GTK account for the complete row, including theme padding and text.
    scroller.set_max_content_height(available_height);
    scroller.set_size_request(CELL_WIDTH * COLUMNS as i32, -1);
    scroller.set_visible(entries > 0 && available_height > 0);
    scroller.queue_draw();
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
        tile.set_vexpand(true);
        let image = gtk::Image::builder().pixel_size(40).build();
        let label = gtk::Label::builder()
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .max_width_chars(20)
            .single_line_mode(true)
            .build();
        tile.append(&image);
        tile.append(&label);
        let row = gtk::Box::new(gtk::Orientation::Vertical, 0);
        row.set_valign(gtk::Align::Fill);
        row.append(&tile);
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
