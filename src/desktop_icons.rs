mod entries;
mod grid;
mod input;

use grid::{icon_factory, resize_grid};
use input::bind_keys;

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
}

fn selected_positions(selection: &gtk::Bitset) -> impl Iterator<Item = u32> {
    gtk::BitsetIter::init_first(selection)
        .into_iter()
        .flat_map(|(rest, first)| std::iter::once(first).chain(rest))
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
        let context = crate::ui::gpu::context(&gtk::prelude::WidgetExt::display(&window));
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

fn show_error(window: &gtk::ApplicationWindow, message: &str, error: &glib::Error) {
    gtk::AlertDialog::builder()
        .message(tr(message))
        .detail(error.message())
        .modal(true)
        .build()
        .show(Some(window));
}
