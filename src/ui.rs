use crate::{
    desktop::{self, Application as Desktop, Window},
    ipc::{ApiError, Command, DialogInfo, Shared},
    panel::{LayoutEdit, LayoutEditor},
    settings::{self, DockEdge, IconFilter, PanelItem, Settings, SymbolicIconWeight, ThemeMode},
    shell_style,
    temperatures::{self, Kind as SensorKind, Reading, Snapshot as Temperatures},
    toplevel::Tracker,
};
use crate::{
    dock::{self, Action, Dock},
    dock_model::Launches,
};
use gtk::{gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    future::{Future, poll_fn},
    path::PathBuf,
    rc::Rc,
    task::Poll,
    time::{Duration, Instant},
};

mod appearance;
mod catalog;
mod commands;
mod configuration;
mod controls;
mod dialogs;
mod dock_interaction;
mod launcher;
mod outputs;
mod preferences;
mod quick_settings;
mod state;
mod status_popup;

struct AppEntry {
    info: gio::AppInfo,
    model: Desktop,
    name: String,
    desktop_file: Option<PathBuf>,
}
struct AppCatalog {
    entries: Vec<Rc<AppEntry>>,
    models: Vec<Desktop>,
}
impl AppCatalog {
    fn load() -> Self {
        let mut entries: Vec<_> = gio::AppInfo::all()
            .into_iter()
            .filter(|a| a.should_show())
            .filter_map(|info| {
                let id = info.id()?.to_string();
                let desktop = gio_unix::DesktopAppInfo::new(&id);
                let wm_class = desktop
                    .as_ref()
                    .and_then(|d| d.startup_wm_class())
                    .map(|s| s.to_string());
                let desktop_file = desktop.and_then(|d| d.filename());
                let name = info.display_name().to_string();
                Some(Rc::new(AppEntry {
                    info,
                    model: Desktop { id, wm_class },
                    name,
                    desktop_file,
                }))
            })
            .collect();
        entries.sort_by_cached_key(|a| a.name.to_lowercase());
        let models = entries.iter().map(|a| a.model.clone()).collect();
        Self { entries, models }
    }
}
struct View {
    outputs: state::OutputViews,
    panes: state::DevicePanes,
    thermal: state::ThermalView,
    app: gtk::Application,
    session_socket: Option<PathBuf>,
    appearance_css: gtk::CssProvider,
    appearance_style: Cell<(u32, u32, SymbolicIconWeight, String)>,
    trash: Rc<crate::trash::Trash>,
    tray: Rc<crate::tray_ui::Tray>,
    notifications: Rc<crate::notifications::Notifications>,
    desktop_icons: Option<crate::desktop_icons::DesktopIcons>,
    wallpapers: Rc<crate::wallpaper::ui::Wallpapers>,
    status_text: RefCell<String>,

    apps: RefCell<AppCatalog>,
    windows: RefCell<Vec<Window>>,
    settings: RefCell<Settings>,
    path: PathBuf,
    tracker: Rc<RefCell<Tracker>>,
    preview_busy: Cell<bool>,
    preview_cache: RefCell<std::collections::VecDeque<CachedFrame>>,
    shared: Shared,
    pending: RefCell<Launches>,
    preferences: RefCell<Option<Preferences>>,
    quick_appearance: RefCell<Option<QuickAppearance>>,
    status_popup: RefCell<Option<status_popup::StatusPopup>>,
    notification_preferences: RefCell<Option<NotificationPreferences>>,
    dialog: RefCell<Option<ShellDialog>>,
    syncing: Cell<bool>,
    dropping_file: Cell<bool>,
}
struct DockView {
    dock: Dock,
    monitor: RefCell<Option<gdk::Monitor>>,
    geometry: Cell<Option<gdk::Rectangle>>,
    popup: RefCell<Option<DockMenu>>,
    cards: RefCell<Option<WindowCards>>,
    cards_timer: RefCell<Option<glib::SourceId>>,
}
impl DockView {
    fn new(app: &gtk::Application) -> Rc<Self> {
        Rc::new(Self {
            dock: Dock::new(app, None),
            monitor: RefCell::new(None),
            geometry: Cell::new(None),
            popup: RefCell::new(None),
            cards: RefCell::new(None),
            cards_timer: RefCell::new(None),
        })
    }
    fn place(&self, monitor: Option<&gdk::Monitor>) {
        let geometry = monitor.map(|m| m.geometry());
        let changed = self.monitor.borrow().as_ref() != monitor;
        if changed || self.geometry.get() != geometry {
            self.close_cards();
            self.close_popup();
            *self.monitor.borrow_mut() = monitor.cloned();
            self.geometry.set(geometry);
            self.dock.set_monitor(monitor);
        }
    }
    fn close_cards(&self) {
        if let Some(timer) = self.cards_timer.borrow_mut().take() {
            timer.remove();
        }
        let open = self.cards.borrow_mut().take();
        if let Some(open) = open {
            open.popup.popdown();
            if open.popup.parent().is_some() {
                open.popup.unparent();
            }
            self.dock.menu(false);
        }
    }

    fn defer_cards_close(self: &Rc<Self>, delay_ms: u64) {
        if let Some(timer) = self.cards_timer.borrow_mut().take() {
            timer.remove();
        }
        if self.cards.borrow().is_none() {
            return;
        }
        let weak = Rc::downgrade(self);
        let timer =
            glib::timeout_add_local_once(std::time::Duration::from_millis(delay_ms), move || {
                if let Some(v) = weak.upgrade() {
                    v.cards_timer.borrow_mut().take();
                    v.close_cards();
                }
            });
        *self.cards_timer.borrow_mut() = Some(timer);
    }

    fn close_popup(&self) {
        let open = self.popup.borrow_mut().take();
        if let Some(DockMenu { popup: p, .. }) = open {
            p.popdown();
            if p.parent().is_some() {
                p.unparent();
            }
            self.dock.menu(false);
        }
    }
}
struct WindowCards {
    app: String,
    rows: Vec<WindowCard>,
    popup: gtk::Popover,
}
struct DockMenu {
    app: String,
    windows: Vec<(u64, u32)>,
    popup: gtk::Popover,
}
struct WindowCard {
    key: (u64, u32),
    button: gtk::Button,
    title: gtk::Label,
    status: Cell<&'static str>,
    preview: CardPreview,
}
struct CachedFrame {
    key: (u64, u32),
    identifier: String,
    texture: gdk::Texture,
    captured: Instant,
}
struct CardPreview {
    stack: gtk::Stack,
    picture: gtk::Picture,
    identifier: RefCell<Option<String>>,
    last_attempt: Cell<Option<Instant>>,
}
impl CardPreview {
    fn new(fallback: &gtk::Box, capture_available: bool, height: i32) -> Self {
        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Contain)
            .can_shrink(true)
            .build();
        let stack = gtk::Stack::new();
        stack.add_named(fallback, Some("fallback"));
        if capture_available {
            let canvas = gtk::Overlay::new();
            canvas.set_size_request(248, height);
            canvas.add_css_class("dock-window-preview");
            canvas.add_overlay(&picture);
            stack.add_named(&canvas, Some("frame"));
        }
        Self {
            stack,
            picture,
            identifier: RefCell::new(None),
            last_attempt: Cell::new(None),
        }
    }
    fn invalidate(&self, identifier: Option<&str>) -> bool {
        let invalid = self
            .identifier
            .borrow()
            .as_deref()
            .is_some_and(|current| Some(current) != identifier);
        if invalid {
            self.identifier.borrow_mut().take();
            self.picture.set_paintable(gdk::Paintable::NONE);
            self.stack.set_visible_child_name("fallback");
            self.last_attempt.set(None);
        }
        invalid
    }
    fn display(&self, identifier: String, image: &gdk::Texture) {
        self.picture.set_paintable(Some(image));
        *self.identifier.borrow_mut() = Some(identifier);
        self.stack.set_visible_child_name("frame");
    }
}
impl WindowCard {
    fn visible_in(&self, scroll: &gtk::ScrolledWindow) -> bool {
        self.button.compute_bounds(scroll).is_some_and(|bounds| {
            bounds.y() + bounds.height() > 0. && bounds.y() < scroll.height() as f32
        })
    }

    fn update(&self, window: &Window) {
        self.title.set_text(if window.title.is_empty() {
            "Окно"
        } else {
            &window.title
        });
        self.status.set(if window.minimized {
            "Свёрнуто"
        } else if window.active {
            "Активно"
        } else {
            "Открыто"
        });
        self.describe();
    }
    fn describe(&self) {
        let mut description = format!("{}. {}.", self.title.text(), self.status.get());
        if self.preview.identifier.borrow().is_some() {
            description.push_str(" Миниатюра окна.");
        }
        self.button
            .update_property(&[gtk::accessible::Property::Label(&description)]);
    }
}
struct Preferences {
    window: gtk::ApplicationWindow,
    pages: gtk::Stack,
    appearance: Appearance,
    dock_edge: gtk::DropDown,
    preferred: gtk::Entry,
    current_output_only: gtk::Switch,
    all_outputs: gtk::Switch,
    show_utilities: gtk::Switch,
    auto_hide: gtk::Switch,
    magnification: gtk::Switch,
    hover_values: [gtk::SpinButton; HOVER_VALUES.len()],
    hover_easing: gtk::DropDown,
    hover_cards: gtk::Switch,
    minimize: gtk::Switch,
    size: gtk::SpinButton,
    visual_size: gtk::SpinButton,
    icon_filter: gtk::DropDown,
    show_delay: gtk::SpinButton,
    hide_delay: gtk::SpinButton,
    panel_transparency: gtk::SpinButton,
    dock_transparency: gtk::SpinButton,
    dock_color: gtk::ColorDialogButton,
    reset_dock_color: gtk::Button,
    panel: LayoutEditor,
    error: gtk::Label,
}

const HOVER_VALUES: [(&str, &str, f64, f64, f64); 7] = [
    (
        "Увеличение значков, %",
        "dock.hover.zoom_percent",
        0.,
        100.,
        5.,
    ),
    (
        "Радиус влияния, % размера значка",
        "dock.hover.radius_percent",
        25.,
        200.,
        5.,
    ),
    (
        "Расширение фона, %",
        "dock.hover.background_percent",
        0.,
        25.,
        1.,
    ),
    (
        "Длительность увеличения, мс",
        "dock.hover.grow_ms",
        0.,
        1_000.,
        25.,
    ),
    (
        "Длительность возврата, мс",
        "dock.hover.shrink_ms",
        0.,
        1_000.,
        25.,
    ),
    (
        "Задержка открытия карточек, мс",
        "dock.hover.cards_show_delay_ms",
        0.,
        2_000.,
        50.,
    ),
    (
        "Задержка закрытия карточек, мс",
        "dock.hover.cards_hide_delay_ms",
        0.,
        2_000.,
        50.,
    ),
];

const SYMBOLIC_WEIGHTS: [(SymbolicIconWeight, &str, &str); 3] = [
    (SymbolicIconWeight::Default, "default", "Из темы"),
    (SymbolicIconWeight::Medium, "medium", "Толще"),
    (SymbolicIconWeight::Bold, "bold", "Максимальная"),
];

const ICON_FILTERS: [(IconFilter, &str, &str); 3] = [
    (IconFilter::Linear, "linear", "Обычная"),
    (IconFilter::Smooth, "smooth", "Сглаженная"),
    (IconFilter::Nearest, "nearest", "Пиксельная"),
];

const HOVER_EASINGS: [(settings::HoverEasing, &str, &str); 3] = [
    (settings::HoverEasing::Linear, "linear", "Линейная"),
    (
        settings::HoverEasing::EaseOut,
        "ease_out",
        "Замедление к концу",
    ),
    (
        settings::HoverEasing::EaseInOut,
        "ease_in_out",
        "Плавное начало и конец",
    ),
];
#[derive(Clone, Copy)]
enum PreferencesSection {
    General,
    Appearance,
    Dock,
}
impl PreferencesSection {
    fn name(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Dock => "dock",
        }
    }
}
struct Appearance {
    theme: gtk::DropDown,
    symbolic_weight: gtk::DropDown,
    reduced: gtk::Switch,
}
impl Appearance {
    fn sync(&self, settings: &Settings) {
        self.theme.set_selected(match settings.theme.mode {
            ThemeMode::Dark => 0,
            ThemeMode::Light => 1,
            ThemeMode::System => 2,
        });
        self.symbolic_weight.set_selected(
            SYMBOLIC_WEIGHTS
                .iter()
                .position(|(weight, _, _)| *weight == settings.theme.symbolic_icon_weight)
                .unwrap_or(0) as u32,
        );
        self.reduced.set_active(settings.general.reduced_motion);
    }
}
struct QuickAppearance {
    popup: gtk::Popover,
    monitor: gdk::Monitor,
    appearance: Appearance,
    controls: gtk::Box,
    quiet: gtk::ToggleButton,
    managed_note: gtk::Label,
    error: gtk::Label,
    _audio: Rc<crate::audio_ui::AudioPane>,
    _brightness: Rc<crate::brightness_ui::BrightnessPane>,
    _media: Rc<crate::media_ui::MediaPane>,
}
struct NotificationPreferences {
    quiet: gtk::CheckButton,
    managed_note: gtk::Label,
    error: gtk::Label,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum DialogKind {
    Launcher,
    Settings,
    ControlCenter,
    Wifi,
    Bluetooth,
    Brightness,
    Temperatures,
    Power,
    Audio,
    Media,
    Notifications,
    EmptyTrash,
}
impl DialogKind {
    fn name(self) -> &'static str {
        match self {
            Self::Launcher => "launcher",
            Self::Settings => "settings",
            Self::ControlCenter => "control-center",
            Self::Wifi => "wifi",
            Self::Bluetooth => "bluetooth",
            Self::Brightness => "brightness",
            Self::Temperatures => "temperatures",
            Self::Power => "power",
            Self::Audio => "audio",
            Self::Media => "media",
            Self::Notifications => "notifications",
            Self::EmptyTrash => "empty-trash",
        }
    }
}
struct ShellDialog {
    kind: DialogKind,
    monitor: gdk::Monitor,
    window: gtk::ApplicationWindow,
}
fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    base.join("mosaic-shell/config.toml")
}
async fn read_desktop_drop(drop: &gdk::Drop) -> Option<PathBuf> {
    let (stream, _) = drop
        .read_future(&[dock::FILE_DROP_MIME], glib::Priority::DEFAULT)
        .await
        .ok()?;
    let (bytes, size, error) = stream
        .read_all_future(
            vec![0; desktop::DESKTOP_DROP_LIMIT + 1],
            glib::Priority::DEFAULT,
        )
        .await
        .ok()?;
    if error.is_some() {
        return None;
    }
    let uri = desktop::dropped_desktop_uri(&bytes[..size])?;
    gio::File::for_uri(uri).path()
}
fn label(text: &str) -> gtk::Label {
    gtk::Label::new(Some(text))
}
fn file_image(path: &std::path::Path, size: i32, native_raster: bool) -> Option<gtk::Widget> {
    let size = if native_raster {
        let (format, width, height) = gtk::gdk_pixbuf::Pixbuf::file_info(path)?;
        if format.name().as_deref() == Some("svg") {
            size
        } else {
            size.min(width.max(height))
        }
    } else {
        size
    };
    gtk::gdk_pixbuf::Pixbuf::from_file_at_scale(path, size, size, true)
        .ok()
        .map(pixbuf_image)
}

fn pixbuf_image(pixels: gtk::gdk_pixbuf::Pixbuf) -> gtk::Widget {
    let format = if pixels.has_alpha() {
        gdk::MemoryFormat::R8g8b8a8
    } else {
        gdk::MemoryFormat::R8g8b8
    };
    let texture = gdk::MemoryTexture::new(
        pixels.width(),
        pixels.height(),
        format,
        &pixels.read_pixel_bytes(),
        pixels.rowstride() as usize,
    );
    gtk::Picture::for_paintable(&texture).upcast()
}

fn image(info: Option<&gio::AppInfo>, id: &str, name: &str, size: i32, dock: bool) -> gtk::Widget {
    let icon = info.and_then(|a| a.icon());
    if let Some(file) = icon.and_downcast_ref::<gio::FileIcon>()
        && let Some(path) = file.file().path()
        && let Some(image) = file_image(&path, if dock { 160 } else { size }, dock)
    {
        return image;
    }
    let display_theme =
        gdk::Display::default().map(|display| gtk::IconTheme::for_display(&display));
    let app_id = id.strip_prefix("window:").unwrap_or(id);
    let app_id = app_id.strip_suffix(".desktop").unwrap_or(app_id);
    let base_name = app_id.rsplit('.').next().unwrap_or(app_id);
    let lower_name = base_name.to_lowercase();
    let mut names = icon
        .and_downcast_ref::<gio::ThemedIcon>()
        .map(gio::ThemedIcon::names)
        .unwrap_or_default();
    names.extend([app_id.into(), base_name.into(), lower_name.into()]);
    for name in names
        .iter()
        .filter(|name| !name.is_empty() && !name.contains(['/', '\\', ':']))
    {
        if let Some(theme) = display_theme.as_ref().filter(|theme| theme.has_icon(name)) {
            if dock && !name.ends_with("-symbolic") {
                let icon = theme.lookup_icon(
                    name,
                    &[],
                    size,
                    1,
                    gtk::TextDirection::None,
                    gtk::IconLookupFlags::empty(),
                );
                if let Some(path) = icon.file().and_then(|file| file.path())
                    && !path.to_string_lossy().ends_with(".symbolic.png")
                    && path
                        .extension()
                        .and_then(std::ffi::OsStr::to_str)
                        .is_some_and(|extension| {
                            matches!(extension, "png" | "xpm" | "jpg" | "jpeg" | "webp")
                        })
                    && let Some(image) = file_image(&path, 160, true)
                {
                    return image;
                }
            }
            let image = gtk::Image::from_icon_name(name);
            image.set_pixel_size(size);
            return image.upcast();
        }
        // Some launchers install freestanding icons under XDG pixmaps.
        for dir in std::iter::once(glib::user_data_dir()).chain(glib::system_data_dirs()) {
            for extension in ["png", "svg", "xpm"] {
                let path = dir.join("pixmaps").join(format!("{name}.{extension}"));
                if path.is_file()
                    && let Some(image) = file_image(&path, if dock { 160 } else { size }, dock)
                {
                    return image;
                }
            }
        }
    }
    let text: String = name
        .rsplit('.')
        .next()
        .filter(|name| *name != "desktop")
        .unwrap_or(base_name)
        .chars()
        .find(|character| character.is_alphanumeric())
        .unwrap_or('?')
        .to_uppercase()
        .collect();
    let tile = label(&text);
    tile.add_css_class("fallback-icon");
    tile.set_size_request(size, size);
    tile.upcast()
}
pub fn run(
    app: &gtk::Application,
    commands: async_channel::Receiver<Command>,
    shared: Shared,
    session_socket: Option<PathBuf>,
) -> Result<(), Box<dyn std::error::Error>> {
    if !gtk4_layer_shell::is_supported() {
        return Err("wlr-layer-shell unavailable".into());
    }
    let (tracker, events) = Tracker::new()?;
    let provider = gtk::CssProvider::new();
    let appearance_css = gtk::CssProvider::new();
    provider.load_from_string(include_str!("../assets/style.css"));
    if let Some(display) = gdk::Display::default() {
        if let Some(icons) = option_env!("MOSAIC_GTK_ICON_DIR") {
            gtk::IconTheme::for_display(&display).add_search_path(icons);
        }
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        gtk::style_context_add_provider_for_display(
            &display,
            &appearance_css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
    let path = config_path();
    let (settings, error) = match settings::load(&path) {
        Ok(s) => (s, None),
        Err(_) => (
            Settings::default(),
            Some("Неверная конфигурация; используются встроенные значения"),
        ),
    };
    let view = Rc::new_cyclic(|owner: &std::rc::Weak<View>| View {
        outputs: state::OutputViews {
            panels: RefCell::default(),
            primary: RefCell::new(DockView::new(app)),
            additional: RefCell::default(),
        },
        panes: Default::default(),
        thermal: Default::default(),
        app: app.clone(),
        session_socket,
        appearance_css,
        appearance_style: Cell::default(),
        trash: crate::trash::Trash::new({
            let owner = owner.clone();
            move |state| {
                if let Some(view) = owner.upgrade() {
                    for dock in view.docks() {
                        dock.dock.set_trash_state(state);
                    }
                }
            }
        }),
        tray: crate::tray_ui::Tray::new(),
        notifications: crate::notifications::Notifications::start(app),
        desktop_icons: crate::desktop_icons::DesktopIcons::new(app),
        wallpapers: crate::wallpaper::ui::Wallpapers::new(app),
        status_text: RefCell::new(error.unwrap_or("").into()),
        apps: RefCell::new(AppCatalog::load()),
        windows: RefCell::new(Vec::new()),
        settings: RefCell::new(settings),
        path,
        tracker,
        preview_busy: Cell::new(false),
        preview_cache: RefCell::default(),
        shared,
        pending: RefCell::new(Launches::default()),
        preferences: RefCell::new(None),
        quick_appearance: RefCell::new(None),
        status_popup: RefCell::new(None),
        notification_preferences: RefCell::new(None),
        dialog: RefCell::new(None),
        syncing: Cell::new(false),
        dropping_file: Cell::new(false),
    });
    view.wire_dock(&view.primary_dock());
    if let Some(settings) = gtk::Settings::default() {
        let weak = Rc::downgrade(&view);
        settings.connect_gtk_interface_color_scheme_notify(move |_| {
            if let Some(v) = weak.upgrade() {
                v.reconfigure();
            }
        });
        let weak = Rc::downgrade(&view);
        settings.connect_gtk_enable_animations_notify(move |_| {
            if let Some(v) = weak.upgrade() {
                v.reconfigure();
            }
        });
    }
    if let Some(display) = gdk::Display::default() {
        let weak = Rc::downgrade(&view);
        display.monitors().connect_items_changed(move |_, _, _, _| {
            if let Some(v) = weak.upgrade() {
                v.sync_outputs();
            }
        });
        let weak = Rc::downgrade(&view);
        gtk::IconTheme::for_display(&display).connect_changed(move |_| {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(view) = weak.upgrade() {
                    for dock in view.docks() {
                        dock.dock.invalidate_icons();
                    }
                    view.redraw();
                }
            });
        });
    }
    view.reconfigure();
    view.trash.start();
    let v = view.clone();
    glib::MainContext::default().spawn_local(async move {
        while let Ok((windows, healthy)) = events.recv().await {
            if !healthy {
                v.fail("Wayland отключён; управление окнами недоступно");
            }
            let opened: HashSet<_> = desktop::newly_observed_windows(&v.windows.borrow(), &windows)
                .into_iter()
                .filter_map(|w| desktop::match_app(&w.app_id, &v.apps.borrow().models))
                .collect();
            v.pending.borrow_mut().acknowledge(&opened);
            if let Ok(mut shared) = v.shared.lock() {
                *shared = windows.clone();
            }
            *v.windows.borrow_mut() = windows;
            v.redraw();
            if v.tracker.borrow_mut().take_force_denied() {
                crate::diagnostics::event("shell", "force_close_denied", 1);
                v.fail("Labwc не смог подтвердить безопасное завершение процесса окна");
            }
        }
    });
    glib::MainContext::default().spawn_local(async move {
        while let Ok(command) = commands.recv().await {
            if view.dispatch(command).is_break() {
                break;
            }
        }
    });
    Ok(())
}
