use super::*;

pub fn run(
    app: &gtk::Application,
    commands: async_channel::Receiver<Command>,
    shared: Shared,
    bus: zbus::Connection,
    edge_allow_direct: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if !gtk4_layer_shell::is_supported() {
        return Err("wlr-layer-shell unavailable".into());
    }
    let (tracker, events) = Tracker::new(edge_allow_direct)?;
    let provider = gtk::CssProvider::new();
    let appearance_css = gtk::CssProvider::new();
    provider.load_from_string(include_str!("../../assets/style.css"));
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
    let (preview_wakeup, preview_events) = async_channel::bounded(1);
    let view = Rc::new_cyclic(|owner: &std::rc::Weak<View>| View {
        outputs: state::OutputViews {
            panels: RefCell::default(),
            primary: RefCell::new(DockView::new(app)),
            additional: RefCell::default(),
        },
        thermal: Default::default(),
        app: app.clone(),
        publisher: config_bus::Publisher::new(bus.clone()),
        appearance_css,
        appearance_style: RefCell::default(),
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
        notifications: crate::notifications::Notifications::start(app, {
            let owner = owner.clone();
            move |hint, name| {
                if let Some(view) = owner.upgrade() {
                    view.notification_delivered(hint, name);
                }
            }
        }),
        desktop_icons: crate::desktop_icons::DesktopIcons::new(app),
        wallpapers: crate::wallpaper::ui::Wallpapers::new(app, bus),
        status_text: RefCell::new(error.unwrap_or("").into()),
        apps: RefCell::new(AppCatalog::load()),
        windows: RefCell::new(Vec::new()),
        settings: RefCell::new(settings),
        path,
        tracker,
        preview_wakeup,
        preview_busy: Cell::new(false),
        preview_cache: RefCell::default(),
        shared,
        pending: RefCell::new(Launches::default()),
        attention: RefCell::default(),
        dialog: RefCell::new(None),
        dropping_file: Cell::new(false),
    });
    let weak = Rc::downgrade(&view);
    view.tracker.borrow_mut().on_confirmed_entry(move |app_id| {
        if let Some(view) = weak.upgrade() {
            view.confirmed_entry(app_id);
        }
    });
    view.wire_dock(&view.primary_dock());
    view.warm_previews(preview_events);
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
            v.observe_attention(&windows);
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
