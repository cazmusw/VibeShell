mod playback;
mod preferences;

use playback::{Playback, Prepared, prepare};

use super::{
    Fit, Frame, Preference, Settings, decode,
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
    videos: Players,
    covered: RefCell<BTreeSet<String>>,
    fullscreen: Cell<bool>,
    reduced: Cell<bool>,
}

struct Output {
    monitor: gdk::Monitor,
    preference: Preference,
    window: gtk::ApplicationWindow,
    playback: Rc<Playback>,
}

impl Drop for Output {
    fn drop(&mut self) {
        self.playback.animate(false);
        self.window.destroy();
    }
}

fn selected_path(value: &Preference) -> Option<&PathBuf> {
    value.video.as_ref().or(value.image.as_ref())
}

impl Wallpapers {
    pub(crate) fn new(app: &gtk::Application) -> Rc<Self> {
        let path = glib::user_config_dir().join("mosaic-shell/wallpapers.toml");
        let settings = Settings::load(&path).unwrap_or_else(|_| {
            diagnostics::event("shell", "wallpaper_settings_load_failed", 1);
            Settings::default()
        });
        Rc::new(Self {
            app: app.clone(),
            path,
            settings: RefCell::new(settings),
            monitors: RefCell::default(),
            layers: RefCell::default(),
            videos: Players::default(),
            covered: RefCell::default(),
            fullscreen: Cell::new(false),
            reduced: Cell::new(false),
        })
    }

    pub(crate) fn sync(self: &Rc<Self>, monitors: &[gdk::Monitor]) {
        self.monitors.replace(monitors.to_vec());
        self.layers.borrow_mut().retain(|connector, output| {
            monitors.contains(&output.monitor)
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
        let pause_all = preference.pause_for_fullscreen_elsewhere && self.fullscreen.get();
        !(self.reduced.get() || self.covered.borrow().contains(name) || pause_all)
    }

    fn mount(
        self: &Rc<Self>,
        name: String,
        monitor: &gdk::Monitor,
        preference: Preference,
        media: Option<Prepared>,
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
        overlay.add_overlay(&picture);
        overlay.add_overlay(&dimmer(preference.dim));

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
        let playback = Playback::new(picture, preference.fps);
        let pending = preference.clone();
        let output = Output {
            monitor: monitor.clone(),
            preference,
            window,
            playback: playback.clone(),
        };
        output.window.present();
        self.layers.borrow_mut().insert(name.clone(), output);
        if let Some(media) = media {
            playback.set_media(media, &self.videos);
            playback.animate(self.can_animate(&name, &pending));
        } else if selected_path(&pending).is_some() {
            let weak = Rc::downgrade(self);
            let playback = Rc::downgrade(&playback);
            glib::spawn_future_local(async move {
                match prepare(pending.clone()).await {
                    Ok(Some(media)) => {
                        if let (Some(wallpapers), Some(playback)) =
                            (weak.upgrade(), playback.upgrade())
                        {
                            playback.set_media(media, &wallpapers.videos);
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
        let media = match value.clone() {
            Some(preference) => prepare(preference).await?,
            None => None,
        };
        let mut next = self.settings.borrow().clone();
        if let Some(value) = &value {
            next.outputs.insert(name.clone(), value.clone());
        } else {
            next.outputs.remove(&name);
        }
        next.save(&self.path)?;
        self.settings.replace(next);
        self.layers.borrow_mut().remove(&name);
        let monitor = self
            .monitors
            .borrow()
            .iter()
            .find(|monitor| monitor.connector().as_deref() == Some(&name))
            .cloned();
        if let (Some(monitor), Some(value)) = (monitor, value) {
            self.mount(name, &monitor, value, media);
        }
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
