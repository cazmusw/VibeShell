mod editor_widgets;
mod external;
mod panorama;
mod playback;
mod playlist_editor;
mod preferences;
mod rotation;
mod runtime_stats;
mod schedule;
mod session_events;
mod watches;

pub(in crate::wallpaper) use playback::{Playback, Prepared, prepare};

use super::{
    Fit, Frame, Preference, Settings,
    preview::Preview,
    video::{Clip, Players, Quality, VideoOutput, is_video},
};
use crate::diagnostics;
use gtk::{gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    rc::Rc,
    sync::Mutex,
    time::Duration,
};

pub(super) static DECODER: Mutex<()> = Mutex::new(());

pub(crate) struct Wallpapers {
    app: gtk::Application,
    path: PathBuf,
    settings: RefCell<Settings>,
    monitors: RefCell<Vec<gdk::Monitor>>,
    layers: RefCell<BTreeMap<String, Output>>,
    geometry_watches: RefCell<Vec<(gdk::Monitor, glib::SignalHandlerId)>>,
    videos: Players,
    covered: RefCell<BTreeSet<String>>,
    fullscreen: Cell<bool>,
    reduced: Cell<bool>,
    locked: Cell<bool>,
    sleeping: Cell<bool>,
    session_subs: RefCell<Vec<gio::SignalSubscription>>,
    accent_bus: zbus::Connection,
    published_accent: RefCell<String>,
    battery: Cell<Option<bool>>,
    saver: Cell<bool>,
    power_pending: Cell<bool>,
    power_watch: RefCell<Option<glib::SourceId>>,
    config_watch: RefCell<Option<gio::FileMonitor>>,
    delayed_reload: RefCell<Option<glib::SourceId>>,
}

struct Output {
    monitor: gdk::Monitor,
    region: Option<panorama::Region>,
    rotation: Option<glib::SourceId>,
    preference: Preference,
    window: gtk::ApplicationWindow,
    playback: Rc<Playback>,
}

impl Drop for Output {
    fn drop(&mut self) {
        if let Some(timer) = self.rotation.take() {
            timer.remove();
        }
        self.playback.animate(false);
        self.window.destroy();
    }
}

fn selected_path(value: &Preference) -> Option<&PathBuf> {
    value.video.as_ref().or(value.image.as_ref())
}

fn viewport(monitor: &gdk::Monitor) -> Option<(u32, u32)> {
    let g = monitor.geometry();
    let s = monitor.scale().max(1.);
    Some((
        (f64::from(g.width()) * s).ceil() as u32,
        (f64::from(g.height()) * s).ceil() as u32,
    ))
}

impl Wallpapers {
    pub(crate) fn new(app: &gtk::Application, accent_bus: zbus::Connection) -> Rc<Self> {
        let path = glib::user_config_dir().join("mosaic-shell/wallpapers.toml");
        let settings = Settings::load(&path).unwrap_or_else(|_| {
            diagnostics::event("shell", "wallpaper_settings_load_failed", 1);
            Settings::default()
        });
        let state = Rc::new(Self {
            app: app.clone(),
            accent_bus,
            published_accent: RefCell::new(String::new()),
            path,
            settings: RefCell::new(settings),
            monitors: RefCell::default(),
            layers: RefCell::default(),
            geometry_watches: RefCell::default(),
            videos: Players::default(),
            covered: RefCell::default(),
            fullscreen: Cell::new(false),
            reduced: Cell::new(false),
            locked: Cell::new(false),
            sleeping: Cell::new(false),
            session_subs: RefCell::default(),
            battery: Cell::new(None),
            saver: Cell::new(false),
            power_pending: Cell::new(false),
            power_watch: RefCell::default(),
            config_watch: RefCell::default(),
            delayed_reload: RefCell::default(),
        });
        state.watch_config();
        state.watch_session();
        state.sync_power_watch();
        state
    }

    pub(crate) fn sync(self: &Rc<Self>, monitors: &[gdk::Monitor]) {
        if *self.monitors.borrow() != monitors {
            for (m, id) in self.geometry_watches.borrow_mut().drain(..) {
                m.disconnect(id);
            }
            self.monitors.replace(monitors.to_vec());
            for m in monitors {
                let weak = Rc::downgrade(self);
                let notify = move |_: &gdk::Monitor| {
                    let weak = weak.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(s) = weak.upgrade() {
                            let list = s.monitors.borrow().clone();
                            s.sync(&list);
                        }
                    });
                };
                self.geometry_watches.borrow_mut().extend([
                    (m.clone(), m.connect_geometry_notify(notify.clone())),
                    (m.clone(), m.connect_scale_notify(notify)),
                ]);
            }
        }
        self.layers.borrow_mut().retain(|connector, output| {
            (!output.preference.span_displays
                || output.region == panorama::region(monitors, &output.monitor))
                && monitors.contains(&output.monitor)
                && self.settings.borrow().outputs.get(connector) == Some(&output.preference)
        });
        for monitor in monitors {
            let Some(name) = monitor.connector() else {
                continue;
            };
            if self.layers.borrow().contains_key(name.as_str()) {
                continue;
            }
            let preference = self.settings.borrow().outputs.get(name.as_str()).cloned();
            if let Some(preference) = preference {
                self.mount(name.to_string(), monitor, preference, None);
            }
        }
        self.publish_accent();
    }

    pub(crate) fn current_accent(&self) -> String {
        let layers = self.layers.borrow();
        self.monitors
            .borrow()
            .iter()
            .filter_map(|m| m.connector())
            .find_map(|name| layers.get(name.as_str()))
            .map(|o| {
                let [r, g, b] = o.playback.accent.get().unwrap_or(o.preference.color);
                format!("#{r:02X}{g:02X}{b:02X}")
            })
            .unwrap_or_default()
    }
    fn publish_accent(&self) {
        let color = self.current_accent();
        if *self.published_accent.borrow() == color {
            return;
        }
        self.published_accent.replace(color.clone());
        let bus = self.accent_bus.clone();
        glib::spawn_future_local(async move {
            let _ = bus
                .emit_signal(
                    None::<&str>,
                    mosaic_ipc::SHELL_PATH,
                    mosaic_ipc::SHELL_BUS,
                    "WallpaperAccentChanged",
                    &(color,),
                )
                .await;
        });
    }
    pub(crate) fn set_visibility(
        &self,
        reduced: bool,
        fullscreen: bool,
        is_covered: impl Fn(&str) -> bool,
    ) {
        let reset = self.reduced.replace(reduced) != reduced && reduced;
        self.fullscreen.set(fullscreen);
        self.covered.replace(
            self.monitors
                .borrow()
                .iter()
                .filter_map(gdk::Monitor::connector)
                .filter(|monitor| is_covered(monitor))
                .map(|monitor| monitor.to_string())
                .collect(),
        );
        for (connector, output) in self.layers.borrow().iter() {
            output
                .playback
                .animate(self.can_animate(connector, &output.preference));
            if reset {
                output.playback.freeze_first();
            }
        }
    }

    fn can_animate(&self, name: &str, preference: &Preference) -> bool {
        self.pause_reason(name, preference).is_empty()
    }
    fn pause_reason(&self, name: &str, p: &Preference) -> &'static str {
        if self.sleeping.get() {
            "sleeping"
        } else if self.locked.get() {
            "session_locked"
        } else if self.reduced.get() {
            "reduced_motion"
        } else if self.covered.borrow().contains(name) {
            "covered"
        } else if p.pause_for_fullscreen_elsewhere && self.fullscreen.get() {
            "fullscreen"
        } else if super::render_policy::power_pause(
            p.pause_on_battery,
            false,
            self.battery.get(),
            false,
        ) {
            "battery"
        } else if super::render_policy::power_pause(
            false,
            p.pause_on_power_saver,
            None,
            self.saver.get(),
        ) {
            "power_saver"
        } else {
            ""
        }
    }

    fn mount(
        self: &Rc<Self>,
        name: String,
        monitor: &gdk::Monitor,
        preference: Preference,
        media: Option<(Prepared, Option<usize>)>,
    ) {
        let picture = gtk::Picture::builder()
            .can_shrink(true)
            .content_fit(content_fit(preference.fit))
            .build();
        let background = gtk::DrawingArea::new();
        let [red, green, blue] = preference.color.map(|value| f64::from(value) / 255.);
        background.set_draw_func(move |_, context, _, _| {
            context.set_source_rgb(red, green, blue);
            let _ = context.paint();
        });
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&background));
        let region = preference
            .span_displays
            .then(|| panorama::region(&self.monitors.borrow(), monitor))
            .flatten();
        if let Some(r) = region {
            overlay.add_overlay(&panorama::Canvas::new(&picture, r));
        } else {
            overlay.add_overlay(&picture);
        }
        overlay.add_overlay(&dimmer(preference.dim));
        if preference.show_metrics {
            overlay.add_overlay(&super::metrics::label(&picture));
        }

        let window = gtk::ApplicationWindow::builder()
            .application(&self.app)
            .decorated(false)
            .child(&overlay)
            .css_classes(["mosaic-wallpaper"])
            .build();
        window.init_layer_shell();
        window.set_layer(Layer::Background);
        window.set_namespace(Some("mosaic-wallpaper"));
        window.set_monitor(Some(monitor));
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::None);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            window.set_anchor(edge, true);
        }
        window.connect_realize(|window| {
            if let Some(surface) = window.surface() {
                surface.set_input_region(Some(&gtk::cairo::Region::create()));
            }
        });
        let mut pending = preference.clone();
        pending.live_viewport = viewport(monitor);
        pending.live_connector = Some(name.clone());
        if let Some(r) = region {
            pending.live_viewport = Some((r.pixel_w, r.pixel_h));
            pending.live_connector = None;
            pending.independent_video = false;
        }
        pending.fps = super::render_policy::Rate::display_cap(
            pending.fps,
            pending.match_monitor_rate,
            monitor.refresh_rate(),
        );
        let playback = Playback::new(picture, pending.fps);
        let owner = Rc::downgrade(self);
        *playback.changed.borrow_mut() = Some(Box::new(move || {
            if let Some(w) = owner.upgrade() {
                w.publish_accent();
            }
        }));
        let output = Output {
            region,
            monitor: monitor.clone(),
            rotation: None,
            preference,
            window,
            playback: playback.clone(),
        };
        output.window.present();
        self.layers.borrow_mut().insert(name.clone(), output);
        self.publish_accent();
        let scheduled = matches!(
            pending.playlist.timing,
            super::playlist::Timing::Daily { .. }
        );
        let present = media.filter(|(_, slot)| {
            !scheduled
                || *slot
                    == super::playlist::local_minute()
                        .and_then(|m| pending.playlist.timing.daily_slot(m))
        });
        self.start_rotation(
            &name,
            &pending,
            &playback,
            present.as_ref().and_then(|(_, slot)| *slot),
        );
        if let Some((media, _)) = present {
            playback.set_media(media, &self.videos, pending.independent_video);
            playback.animate(self.can_animate(&name, &pending));
        } else if !scheduled && selected_path(&pending).is_some() {
            let weak = Rc::downgrade(self);
            let playback = Rc::downgrade(&playback);
            glib::spawn_future_local(async move {
                match prepare(pending.clone()).await {
                    Ok(Some(media)) => {
                        if let (Some(wallpapers), Some(playback)) =
                            (weak.upgrade(), playback.upgrade())
                        {
                            playback.set_media(
                                media,
                                &wallpapers.videos,
                                pending.independent_video,
                            );
                            playback.animate(wallpapers.can_animate(&name, &pending));
                        }
                    }
                    Ok(None) => {}
                    Err(_) => diagnostics::event("shell", "wallpaper_media_load_failed", 1),
                }
            });
        }
    }

    async fn save(self: &Rc<Self>, name: String, value: Option<Preference>) -> std::io::Result<()> {
        self.save_targets(vec![name], value).await
    }

    async fn save_targets(
        self: &Rc<Self>,
        names: Vec<String>,
        value: Option<Preference>,
    ) -> std::io::Result<()> {
        if names.is_empty() {
            return Err(std::io::Error::other(super::tr(
                "Нет подключённых дисплеев",
                "No connected displays",
            )));
        }
        // Decode before committing; a bad file must never replace a working background.
        let mut media = match value.clone() {
            Some(mut preference) => {
                preference.live_connector = Some(names[0].clone());
                preference.live_viewport = self
                    .monitors
                    .borrow()
                    .iter()
                    .find(|m| m.connector().as_deref() == Some(&names[0]))
                    .and_then(viewport);
                if preference.span_displays {
                    let list = self.monitors.borrow();
                    if let Some(r) = list
                        .iter()
                        .find(|m| m.connector().as_deref() == Some(&names[0]))
                        .and_then(|m| panorama::region(&list, m))
                    {
                        preference.live_viewport = Some((r.pixel_w, r.pixel_h));
                        preference.live_connector = None;
                    }
                }
                let refresh = self
                    .monitors
                    .borrow()
                    .iter()
                    .find(|m| m.connector().as_deref() == Some(&names[0]))
                    .map_or(0, |m| m.refresh_rate());
                preference.fps = super::render_policy::Rate::display_cap(
                    preference.fps,
                    preference.match_monitor_rate,
                    refresh,
                );
                preference.playlist.validate()?;
                let slot = if matches!(
                    preference.playlist.timing,
                    super::playlist::Timing::Daily { .. }
                ) {
                    let now = super::playlist::local_minute()
                        .ok_or_else(|| std::io::Error::other("Local time unavailable"))?;
                    let slot = preference
                        .playlist
                        .timing
                        .daily_slot(now)
                        .ok_or_else(|| std::io::Error::other("Invalid local schedule"))?;
                    rotation::use_entry(&mut preference, slot);
                    Some(slot)
                } else {
                    None
                };
                prepare(preference).await?.map(|media| (media, slot))
            }
            None => None,
        };
        let attached = self.monitors.borrow().clone();
        if names.iter().any(|name| {
            !attached
                .iter()
                .any(|m| m.connector().as_deref() == Some(name))
        }) {
            return Err(std::io::Error::other(super::tr(
                "Набор мониторов изменился; повторите применение.",
                "Connected displays changed; apply again.",
            )));
        }
        let mut next = Settings::load(&self.path)?;
        for name in &names {
            if let Some(p) = &value {
                next.outputs.insert(name.clone(), p.clone());
            } else {
                next.outputs.remove(name);
            }
        }
        next.save(&self.path)?;
        self.settings.replace(next);
        self.sync_power_watch();
        for name in names {
            self.layers.borrow_mut().remove(&name);
            if let Some(m) = attached
                .iter()
                .find(|m| m.connector().as_deref() == Some(&name))
                && let Some(p) = value.clone()
            {
                self.mount(name, m, p, media.take());
            }
        }
        // An external writer may also have changed an output not in this transaction.
        self.sync(&attached);
        Ok(())
    }
}

pub(super) fn content_fit(fit: Fit) -> gtk::ContentFit {
    match fit {
        Fit::Cover => gtk::ContentFit::Cover,
        Fit::Contain => gtk::ContentFit::Contain,
        Fit::Fill => gtk::ContentFit::Fill,
    }
}

pub(super) fn dimmer(percent: u8) -> gtk::DrawingArea {
    let shade = gtk::DrawingArea::new();
    shade.set_can_target(false);
    shade.set_opacity(f64::from(percent.min(100)) / 100.);
    shade.set_draw_func(|_, context, _, _| {
        context.set_source_rgb(0., 0., 0.);
        let _ = context.paint();
    });
    shade
}

pub(super) fn media_texture(frame: Frame) -> gdk::Texture {
    if !frame.rec2100_pq {
        return texture(frame).upcast();
    }
    gdk::MemoryTextureBuilder::new()
        .set_width(frame.width as i32)
        .set_height(frame.height as i32)
        .set_stride(frame.width as usize * 8)
        .set_format(gdk::MemoryFormat::R16g16b16a16)
        .set_color_state(&gdk::ColorState::rec2100_pq())
        .set_bytes(Some(&glib::Bytes::from_owned(frame.rgba)))
        .build()
}

pub(super) fn texture(frame: Frame) -> gdk::MemoryTexture {
    gdk::MemoryTexture::new(
        frame.width as i32,
        frame.height as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from_owned(frame.rgba),
        frame.width as usize * 4,
    )
}

pub(super) async fn pick_file(
    anchor: gtk::Widget,
    title: &str,
    filter_name: &str,
    extensions: &[&str],
) -> Result<Option<PathBuf>, String> {
    if gio::SettingsSchemaSource::default()
        .and_then(|source| source.lookup("org.gtk.gtk4.Settings.FileChooser", true))
        .is_none()
    {
        return Err("Для выбора файла нужны схемы настроек GTK 4.".into());
    }
    let filter = gtk::FileFilter::new();
    filter.set_name(Some(filter_name));
    for extension in extensions {
        filter.add_suffix(extension);
    }
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let dialog = gtk::FileDialog::builder()
        .title(title)
        .filters(&filters)
        .default_filter(&filter)
        .modal(true)
        .build();
    let parent = anchor
        .root()
        .and_downcast::<gtk::Window>()
        .filter(|window| window.is_visible());
    if let Some(parent) = &parent {
        parent.set_visible(false);
    }
    let result = dialog.open_future(None::<&gtk::Window>).await;
    if let Some(parent) = parent
        && anchor.root().is_some()
    {
        parent.set_visible(true);
    }
    match result {
        Ok(file) => file
            .path()
            .map(Some)
            .ok_or_else(|| "Выберите локальный файл.".into()),
        Err(error)
            if error.matches(gtk::DialogError::Dismissed)
                || error.matches(gtk::DialogError::Cancelled) =>
        {
            Ok(None)
        }
        Err(error) => Err(error.to_string()),
    }
}
