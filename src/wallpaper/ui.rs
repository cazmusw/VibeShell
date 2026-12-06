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

struct Playback {
    picture: gtk::Picture,
    frames: RefCell<Vec<(gdk::Texture, u32)>>,
    fps: u32,
    index: Cell<usize>,
    timer: RefCell<Option<glib::SourceId>>,
    video: RefCell<Option<Rc<VideoOutput>>>,
}

impl Playback {
    fn new(picture: gtk::Picture, fps: u32) -> Rc<Self> {
        Rc::new(Self {
            picture,
            frames: RefCell::new(Vec::new()),
            fps: fps.clamp(1, 24),
            index: Cell::new(0),
            timer: RefCell::new(None),
            video: RefCell::new(None),
        })
    }

    fn set_frames(self: &Rc<Self>, frames: Vec<Frame>) {
        let frames: Vec<_> = frames
            .into_iter()
            .map(|frame| {
                let milliseconds = frame.milliseconds;
                (texture(frame).upcast(), milliseconds)
            })
            .collect();
        if let Some((first, _)) = frames.first() {
            self.picture.set_paintable(Some(first));
        }
        self.frames.replace(frames);
    }

    fn set_media(self: &Rc<Self>, media: Prepared, videos: &Players) {
        match media {
            Prepared::Image(frames) => self.set_frames(frames),
            Prepared::Video(clip, first) => {
                self.set_frames(vec![first]);
                self.video
                    .replace(Some(videos.subscribe(clip, self.picture.clone())));
            }
        }
    }

    fn animate(self: &Rc<Self>, enabled: bool) {
        if let Some(video) = self.video.borrow().as_ref() {
            video.animate(enabled);
        } else if enabled {
            self.schedule();
        } else if let Some(timer) = self.timer.borrow_mut().take() {
            timer.remove();
        }
    }

    fn freeze_first(self: &Rc<Self>) {
        self.index.set(0);
        if let Some(video) = self.video.borrow().as_ref() {
            video.rewind();
        }
        if let Some((first, _)) = self.frames.borrow().first() {
            self.picture.set_paintable(Some(first));
        }
    }

    fn schedule(self: &Rc<Self>) {
        let frames = self.frames.borrow();
        if frames.len() < 2 || self.timer.borrow().is_some() {
            return;
        }
        let delay = frames[self.index.get()].1.max(1000u32.div_ceil(self.fps));
        let weak = Rc::downgrade(self);
        *self.timer.borrow_mut() = Some(glib::timeout_add_local_once(
            Duration::from_millis(delay.into()),
            move || {
                let Some(playback) = weak.upgrade() else {
                    return;
                };
                playback.timer.borrow_mut().take();
                {
                    let frames = playback.frames.borrow();
                    let index = (playback.index.get() + 1) % frames.len();
                    playback.index.set(index);
                    playback.picture.set_paintable(Some(&frames[index].0));
                }
                playback.schedule();
            },
        ));
    }
}

enum Prepared {
    Image(Vec<Frame>),
    Video(Clip, Frame),
}

fn selected_path(value: &Preference) -> Option<&PathBuf> {
    value.video.as_ref().or(value.image.as_ref())
}

async fn prepare(value: Preference) -> std::io::Result<Option<Prepared>> {
    if selected_path(&value).is_none() {
        return Ok(None);
    }
    gio::spawn_blocking(move || {
        let _decoder = DECODER.lock().unwrap_or_else(|error| error.into_inner());
        match (value.image, value.video) {
            (Some(path), None) => decode(&path).map(Prepared::Image).map(Some),
            (None, Some(path)) => Clip::prepare(
                path,
                value.fps,
                value.loop_video,
                if value.high_quality {
                    Quality::High
                } else {
                    Quality::Standard
                },
            )
            .map(|(clip, frame)| Some(Prepared::Video(clip, frame))),
            _ => Err(std::io::Error::other("Choose one wallpaper source")),
        }
    })
    .await
    .map_err(|_| std::io::Error::other("Wallpaper decoder failed"))?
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

    pub(crate) fn page(self: &Rc<Self>, initial: &gdk::Monitor) -> gtk::Box {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let columns = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        columns.set_vexpand(true);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.set_margin_end(6);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .overlay_scrolling(false)
            .hexpand(true)
            .child(&body)
            .build();
        let names = gtk::StringList::new(&[]);
        for name in self
            .monitors
            .borrow()
            .iter()
            .filter_map(gdk::Monitor::connector)
        {
            names.append(&name);
        }
        let monitor = gtk::DropDown::new(Some(names.clone()), gtk::Expression::NONE);
        if let Some(name) = initial.connector()
            && let Some(index) =
                (0..names.n_items()).find(|&index| names.string(index).as_ref() == Some(&name))
        {
            monitor.set_selected(index);
        }
        let fit = gtk::DropDown::from_strings(&["Заполнить", "Вписать", "Растянуть"]);
        let fps = slider(1., 24., "кадр/с");
        let dim = slider(0., 100., "%");
        let quality = gtk::Switch::new();
        let pause = gtk::Switch::new();
        let preview = Preview::new();
        let color = gtk::Entry::builder().width_chars(8).max_length(7).build();
        color.set_placeholder_text(Some("#1e1e2e"));
        let choose = gtk::Button::with_label("Выбрать файл…");
        let loop_video = gtk::Switch::new();
        let clear = gtk::Button::with_label("Только цвет");
        let selected = gtk::Label::new(None);
        selected.add_css_class("wallpaper-source");
        selected.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        selected.set_xalign(0.);
        let apply = gtk::Button::with_label("Применить");
        apply.add_css_class("wallpaper-apply");
        let reset = gtk::Button::with_label("Вернуть системный фон");
        let status = gtk::Label::new(None);
        status.set_xalign(0.);
        status.set_wrap(true);
        let source_file = Rc::new(RefCell::new(None::<PathBuf>));
        let dirty = Rc::new(Cell::new(false));

        root.append(&row("Монитор", None, &monitor));
        let card = gtk::Box::new(gtk::Orientation::Vertical, 9);
        card.add_css_class("wallpaper-settings-card");
        card.set_valign(gtk::Align::Start);
        card.set_width_request(225);
        card.append(&preview.widget);
        card.append(&selected);
        let source = gtk::Box::new(gtk::Orientation::Vertical, 6);
        source.append(&choose);
        let engine = super::engine_ui::button(&monitor, &status, {
            let source_file = source_file.clone();
            let selected = selected.clone();
            let status = status.clone();
            let preview = preview.clone();
            move |project| {
                selected.set_text(&format!("{} · {}", project.title, project.kind.label()));
                preview.set_source(Some(&project.source));
                source_file.replace(Some(project.source));
                status.set_text("");
            }
        });
        source.append(&engine);
        source.append(&clear);
        card.append(&source);
        columns.append(&card);
        columns.append(&scroll);
        root.append(&columns);

        let appearance = section("Оформление");
        appearance.append(&slider_row("Затемнение", &dim));
        appearance.append(&row("Подгонка", None, &fit));
        appearance.append(&row("Цвет фона", None, &color));
        body.append(&appearance);

        let playback = section("Анимация");
        playback.append(&slider_row("Частота кадров", &fps));
        playback.append(&row(
            "Высокое качество видео",
            Some("До 1920 × 1080 с учётом пропорций исходника"),
            &quality,
        ));
        playback.append(&row("Зацикливать видео", None, &loop_video));
        playback.append(&row(
            "Пауза на всех мониторах",
            Some("При полноэкранном окне или игре"),
            &pause,
        ));
        body.append(&playback);

        color.connect_changed({
            let preview = preview.clone();
            move |entry| {
                if let Some(rgb) = parse_color(&entry.text()) {
                    preview.set_color(rgb);
                }
            }
        });
        fit.connect_selected_notify({
            let picture = preview.picture.clone();
            move |selection| picture.set_content_fit(content_fit(selected_fit(selection)))
        });
        dim.connect_value_changed({
            let shade = preview.shade.clone();
            move |scale| shade.set_opacity(scale.value() / 100.)
        });

        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        actions.append(&apply);
        actions.append(&reset);
        root.append(&actions);
        root.append(&status);

        let refresh = {
            let wallpapers = Rc::downgrade(self);
            let names = names.clone();
            let fit = fit.clone();
            let fps = fps.clone();
            let dim = dim.clone();
            let quality = quality.clone();
            let pause = pause.clone();
            let loop_video = loop_video.clone();
            let color = color.clone();
            let source_file = source_file.clone();
            let selected = selected.clone();
            let reset = reset.downgrade();
            let status = status.clone();
            let preview = preview.clone();
            move |index| {
                let Some(wallpapers) = wallpapers.upgrade() else {
                    return;
                };
                let settings = wallpapers.settings.borrow();
                let preference = names
                    .string(index)
                    .and_then(|name| settings.outputs.get(name.as_str()));
                if let Some(reset) = reset.upgrade() {
                    reset.set_sensitive(preference.is_some() && !wallpapers.path.is_symlink());
                }
                let value = preference.cloned().unwrap_or_default();
                let [r, g, b] = value.color;
                color.set_text(&format!("#{r:02x}{g:02x}{b:02x}"));
                fit.set_selected(match value.fit {
                    Fit::Cover => 0,
                    Fit::Contain => 1,
                    Fit::Fill => 2,
                });
                fps.set_value(f64::from(value.fps));
                dim.set_value(f64::from(value.dim.min(100)));
                quality.set_active(value.high_quality);
                pause.set_active(value.pause_for_fullscreen_elsewhere);
                loop_video.set_active(value.loop_video);
                show_source(&selected, selected_path(&value));
                preview.set_source(selected_path(&value).map(PathBuf::as_path));
                source_file.replace(value.video.or(value.image));
                status.set_text("");
            }
        };
        refresh(monitor.selected());
        monitor.connect_selected_notify({
            let refresh = refresh.clone();
            move |monitor| refresh(monitor.selected())
        });
        choose.connect_clicked({
            let source_file = source_file.clone();
            let selected = selected.clone();
            let monitor = monitor.clone();
            let status = status.clone();
            let preview = preview.clone();
            move |button| {
                let source_file = source_file.clone();
                let selected = selected.clone();
                let monitor = monitor.clone();
                let status = status.clone();
                let preview = preview.clone();
                let index = monitor.selected();
                let anchor = button.clone().upcast();
                glib::spawn_future_local(async move {
                    match pick_file(
                        anchor,
                        "Выберите обои",
                        "Изображения и видео",
                        &[
                            "gif", "jpg", "jpeg", "png", "apng", "webp", "mp4", "m4v", "mov",
                            "mkv", "webm",
                        ],
                    )
                    .await
                    {
                        Ok(Some(path)) if monitor.selected() == index => {
                            show_source(&selected, Some(&path));
                            preview.set_source(Some(&path));
                            source_file.replace(Some(path));
                            status.set_text("");
                        }
                        Err(error) => status.set_text(&error),
                        _ => {}
                    }
                });
            }
        });
        clear.connect_clicked({
            let source_file = source_file.clone();
            let selected = selected.clone();
            let preview = preview.clone();
            move |_| {
                source_file.replace(None);
                show_source(&selected, None);
                preview.set_source(None);
            }
        });
        for (button, remove) in [(apply, false), (reset, true)] {
            if self.path.is_symlink() || names.n_items() == 0 {
                button.set_sensitive(false);
            }
            let context = Rc::downgrade(self);
            let names = names.clone();
            let monitor = monitor.clone();
            let dirty = dirty.clone();
            let color = color.clone();
            let fit = fit.clone();
            let fps = fps.clone();
            let dim = dim.clone();
            let quality = quality.clone();
            let pause = pause.clone();
            let columns = columns.downgrade();
            let loop_video = loop_video.clone();
            let source_file = source_file.clone();
            let status = status.clone();
            let refresh = refresh.clone();
            button.connect_clicked(move |_| {
                let (Some(context), Some(name)) =
                    (context.upgrade(), names.string(monitor.selected()))
                else {
                    return;
                };
                if dirty.replace(true) {
                    return;
                }
                let value = if remove {
                    None
                } else {
                    let Some(rgb) = parse_color(&color.text()) else {
                        dirty.set(false);
                        status.set_text("Введите цвет в формате #RRGGBB.");
                        return;
                    };
                    let file = source_file.borrow().clone();
                    let video = file.as_deref().is_some_and(is_video);
                    let (image, video) = if video { (None, file) } else { (file, None) };
                    Some(Preference {
                        color: rgb,
                        image,
                        video,
                        loop_video: loop_video.is_active(),
                        fit: selected_fit(&fit),
                        fps: fps.value().round() as u32,
                        dim: dim.value().round() as u8,
                        high_quality: quality.is_active(),
                        pause_for_fullscreen_elsewhere: pause.is_active(),
                    })
                };
                status.set_text("Применение обоев…");
                let (monitor, status, dirty, refresh) = (
                    monitor.clone(),
                    status.clone(),
                    dirty.clone(),
                    refresh.clone(),
                );
                let index = monitor.selected();
                monitor.set_sensitive(false);
                let columns = columns.clone();
                if let Some(columns) = columns.upgrade() {
                    columns.set_sensitive(false);
                }
                glib::spawn_future_local(async move {
                    let result = context.save(name.to_string(), value).await;
                    dirty.set(false);
                    monitor.set_sensitive(true);
                    if let Some(columns) = columns.upgrade() {
                        columns.set_sensitive(true);
                    }
                    match result {
                        Ok(()) => {
                            refresh(index);
                            status.set_text("Обои сохранены");
                        }
                        Err(error) => {
                            diagnostics::event("shell", "wallpaper_apply_failed", 1);
                            status.set_text(&format!("Не удалось применить обои. {error}"));
                        }
                    }
                });
            });
        }
        root
    }
}

fn section(title: &str) -> gtk::Box {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.add_css_class("wallpaper-settings-card");
    let heading = gtk::Label::builder().label(title).xalign(0.).build();
    heading.add_css_class("wallpaper-source");
    content.append(&heading);
    content
}

fn row(title: &str, description: Option<&str>, widget: &impl IsA<gtk::Widget>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let labels = gtk::Box::new(gtk::Orientation::Vertical, 3);
    labels.set_hexpand(true);
    labels.append(
        &gtk::Label::builder()
            .label(title)
            .xalign(0.)
            .wrap(true)
            .build(),
    );
    if let Some(description) = description {
        let note = gtk::Label::builder()
            .label(description)
            .xalign(0.)
            .wrap(true)
            .build();
        note.add_css_class("dim-label");
        labels.append(&note);
    }
    widget.set_valign(gtk::Align::Center);
    widget
        .upcast_ref::<gtk::Widget>()
        .update_property(&[gtk::accessible::Property::Label(title)]);
    row.append(&labels);
    row.append(widget);
    row
}

fn slider(min: f64, max: f64, unit: &'static str) -> gtk::Scale {
    let scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, min, max, 1.);
    scale.set_digits(0);
    scale.set_draw_value(true);
    scale.set_value_pos(gtk::PositionType::Right);
    scale.set_format_value_func(move |_, value| format!("{value:.0} {unit}"));
    scale
}

fn slider_row(title: &str, scale: &gtk::Scale) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
    row.append(&gtk::Label::builder().label(title).xalign(0.).build());
    scale.update_property(&[gtk::accessible::Property::Label(title)]);
    row.append(scale);
    row
}

fn selected_fit(selection: &gtk::DropDown) -> Fit {
    match selection.selected() {
        1 => Fit::Contain,
        2 => Fit::Fill,
        _ => Fit::Cover,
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

fn show_source(label: &gtk::Label, path: Option<&PathBuf>) {
    if let Some(path) = path {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        label.set_text(&name);
    } else {
        label.set_text("Однотонный фон");
    }
}

fn parse_color(text: &str) -> Option<[u8; 3]> {
    let code = text.strip_prefix('#')?;
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(code, 16).ok()?;
    Some([(value >> 16) as u8, (value >> 8) as u8, value as u8])
}
