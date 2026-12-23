use super::{
    Preference, decode_preview, tr,
    ui::{DECODER, Playback, content_fit, dimmer, prepare, texture},
    video::{Clip, Players, Quality, is_video},
};
use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

pub(super) struct Preview {
    pub widget: gtk::AspectFrame,
    pub picture: gtk::Picture,
    pub shade: gtk::DrawingArea,
    pub play: gtk::ToggleButton,
    path: RefCell<Option<PathBuf>>,
    options: RefCell<Preference>,
    playback: RefCell<Option<Rc<Playback>>>,
    videos: Players,
    delayed: RefCell<Option<glib::SourceId>>,
    background: gtk::DrawingArea,
    color: Rc<Cell<[u8; 3]>>,
    message: gtk::Label,
    generation: Arc<AtomicU64>,
}

impl Preview {
    pub fn new() -> Rc<Self> {
        let picture = gtk::Picture::builder()
            .can_shrink(true)
            .content_fit(content_fit(super::Fit::Cover))
            .build();
        let background = gtk::DrawingArea::new();
        let color = Rc::new(Cell::new(super::Preference::default().color));
        background.set_draw_func({
            let color = color.clone();
            move |_, context, _, _| {
                let [r, g, b] = color.get().map(|value| f64::from(value) / 255.);
                context.set_source_rgb(r, g, b);
                let _ = context.paint();
            }
        });
        let shade = dimmer(0);
        let message = gtk::Label::new(None);
        message.set_can_target(false);
        message.add_css_class("mosaic-card");
        message.set_wrap(true);
        message.set_halign(gtk::Align::Center);
        message.set_valign(gtk::Align::Center);
        message.set_visible(false);
        let overlay = gtk::Overlay::new();
        overlay.add_css_class("wallpaper-preview");
        overlay.set_overflow(gtk::Overflow::Hidden);
        overlay.set_child(Some(&background));
        overlay.add_overlay(&picture);
        overlay.add_overlay(&shade);
        overlay.add_overlay(&message);
        let widget = gtk::AspectFrame::builder()
            .ratio(16. / 9.)
            .obey_child(false)
            .height_request(114)
            .child(&overlay)
            .build();
        let play = gtk::ToggleButton::with_label(tr("Воспроизвести предпросмотр", "Play preview"));
        play.set_sensitive(false);
        let state = Rc::new(Self {
            widget,
            picture,
            shade,
            background,
            color,
            message,
            generation: Arc::default(),
            play: play.clone(),
            path: RefCell::default(),
            options: RefCell::new(Preference::default()),
            playback: RefCell::default(),
            videos: Players::default(),
            delayed: RefCell::default(),
        });
        state.install_pointer();
        let weak = Rc::downgrade(&state);
        play.connect_toggled(move |_| {
            if let Some(p) = weak.upgrade() {
                p.reload();
            }
        });
        let weak = Rc::downgrade(&state);
        state.widget.connect_unmap(move |_| {
            if let Some(p) = weak.upgrade() {
                p.generation.fetch_add(1, Ordering::Relaxed);
                p.stop();
            }
        });
        let weak = Rc::downgrade(&state);
        state.widget.connect_map(move |_| {
            if let Some(p) = weak.upgrade() {
                p.reload();
            }
        });
        state
    }

    fn install_pointer(self: &Rc<Self>) {
        let send = Rc::new({
            let weak = Rc::downgrade(self);
            move |kind: &str, x: f64, y: f64, dx: f64, dy: f64| {
                if let Some(s) = weak.upgrade()
                    && let Some(p) = s.playback.borrow().as_ref()
                {
                    let w = f64::from(s.picture.width()).max(1.);
                    let h = f64::from(s.picture.height()).max(1.);
                    let (x, y) = (x / w, y / h);
                    if (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) {
                        p.preview_pointer(kind, x, y, dx, dy);
                    }
                }
            }
        });
        let target = self.picture.clone();
        let last = Rc::new(Cell::new((0., 0.)));
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion({
            let send = send.clone();
            let last = last.clone();
            move |_, x, y| {
                last.set((x, y));
                send("mouseMove", x, y, 0., 0.);
            }
        });
        target.add_controller(motion);
        let click = gtk::GestureClick::new();
        click.set_button(1);
        click.connect_pressed({
            let send = send.clone();
            move |_, _, x, y| send("mouseDown", x, y, 0., 0.)
        });
        click.connect_released({
            let send = send.clone();
            move |_, _, x, y| send("mouseUp", x, y, 0., 0.)
        });
        target.add_controller(click);
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        wheel.connect_scroll(move |_, dx, dy| {
            let (x, y) = last.get();
            send("mouseWheel", x, y, -dx * 40., -dy * 40.);
            glib::Propagation::Proceed
        });
        target.add_controller(wheel);
    }
    pub fn set_connector(self: &Rc<Self>, connector: Option<String>) {
        let mut options = self.options.borrow_mut();
        if options.live_connector != connector {
            options.live_connector = connector;
            drop(options);
            if self.play.is_active() {
                self.reload();
            }
        }
    }

    pub fn set_color(&self, color: [u8; 3]) {
        self.color.set(color);
        self.background.queue_draw();
    }

    pub fn set_source(self: &Rc<Self>, path: Option<&Path>) {
        let next = path.map(Path::to_path_buf);
        if *self.path.borrow() == next {
            return;
        }
        self.path.replace(next);
        self.play.set_sensitive(path.is_some());
        self.reload();
    }

    pub fn set_options(
        self: &Rc<Self>,
        fps: u32,
        looped: bool,
        high: bool,
        native: bool,
        decoder: super::DecoderOptions,
    ) {
        let mut options = self.options.borrow_mut();
        if (
            options.fps,
            options.loop_video,
            options.high_quality,
            options.native_quality,
            options.decoder,
        ) == (fps, looped, high, native, decoder)
        {
            return;
        }
        options.fps = fps;
        options.loop_video = looped;
        options.high_quality = high;
        options.native_quality = native;
        options.decoder = decoder;
        drop(options);
        if self.play.is_active() {
            if let Some(t) = self.delayed.borrow_mut().take() {
                t.remove();
            }
            let weak = Rc::downgrade(self);
            *self.delayed.borrow_mut() = Some(glib::timeout_add_local_once(
                std::time::Duration::from_millis(180),
                move || {
                    if let Some(p) = weak.upgrade() {
                        p.delayed.borrow_mut().take();
                        p.reload();
                    }
                },
            ));
        }
    }

    fn stop(&self) {
        if let Some(current) = self.playback.borrow_mut().take() {
            current.animate(false);
        }
    }

    fn reload(self: &Rc<Self>) {
        let current = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        self.stop();
        self.picture.set_paintable(gdk::Paintable::NONE);
        let path = self.path.borrow().clone();
        self.message.set_visible(path.is_some());
        let Some(path) = path else {
            return;
        };
        if !self.widget.is_mapped() {
            return;
        }
        self.message
            .set_text(tr("Подготовка предпросмотра…", "Preparing preview…"));
        if self.play.is_active() {
            let mut opts = self.options.borrow().clone();
            let fps = opts.fps;
            opts.live_viewport = Some((
                self.picture.width().max(320) as u32,
                self.picture.height().max(180) as u32,
            ));
            if is_video(&path) {
                opts.video = Some(path);
            } else {
                opts.image = Some(path);
            }
            let weak = Rc::downgrade(self);
            glib::spawn_future_local(async move {
                let result = prepare(opts).await;
                let Some(preview) = weak.upgrade() else {
                    return;
                };
                if preview.generation.load(Ordering::Relaxed) != current
                    || !preview.widget.is_mapped()
                {
                    return;
                }
                match result {
                    Ok(Some(media)) => {
                        let player = Playback::new(preview.picture.clone(), fps);
                        player.set_media(media, &preview.videos, true);
                        preview.message.set_visible(false);
                        player.animate(true);
                        preview.playback.replace(Some(player));
                    }
                    Ok(None) => preview
                        .message
                        .set_text(tr("Не выбран файл", "No file selected")),
                    Err(err) => preview.message.set_text(&format!(
                        "{}: {err}",
                        tr("Ошибка воспроизведения", "Playback failed")
                    )),
                }
            });
            return;
        }
        self.message
            .set_text(tr("Загрузка эскиза…", "Loading poster…"));
        let weak = Rc::downgrade(self);
        let generation = self.generation.clone();
        glib::spawn_future_local(async move {
            let frame = gio::spawn_blocking(move || {
                let _decoder = DECODER.lock().unwrap_or_else(|error| error.into_inner());
                if generation.load(Ordering::Relaxed) != current {
                    return None;
                }
                Some(if is_video(&path) {
                    Clip::prepare(path, 1, false, Quality::Preview).map(|(_, frame)| frame)
                } else if crate::wallpaper::live::manifest(&path) {
                    // Merely opening the editor never executes a project.
                    return None;
                } else {
                    decode_preview(&path)
                })
            })
            .await;
            let Some(preview) = weak.upgrade() else {
                return;
            };
            if preview.generation.load(Ordering::Relaxed) != current {
                return;
            }
            if let Ok(Some(Ok(frame))) = frame {
                preview.picture.set_paintable(Some(&texture(frame)));
                preview.message.set_visible(false);
            } else {
                preview.message.set_text(tr(
                    "Для живого проекта нажмите «Воспроизвести». Для файла эскиз недоступен.",
                    "For a live project choose Play. No file poster available.",
                ));
            }
        });
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        if let Some(t) = self.delayed.get_mut().take() {
            t.remove();
        }
    }
}
