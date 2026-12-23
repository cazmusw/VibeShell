use super::*;

pub(in crate::wallpaper) struct Playback {
    picture: gtk::Picture,
    pub(super) accent: Cell<Option<[u8; 3]>>,
    pub(super) changed: RefCell<Option<Box<dyn Fn()>>>,
    clock: Rc<RefCell<crate::wallpaper::render_policy::FrameClock>>,
    frames: RefCell<Vec<(gdk::Texture, u32)>>,
    live: RefCell<Option<Rc<crate::wallpaper::live::Player>>>,
    fps: u32,
    index: Cell<usize>,
    timer: RefCell<Option<glib::SourceId>>,
    video: RefCell<Option<Rc<VideoOutput>>>,
}

type Delivery = (
    &'static str,
    Option<(u32, u32)>,
    Option<(f64, f64)>,
    Option<u32>,
);
impl Playback {
    pub(in crate::wallpaper) fn new(picture: gtk::Picture, fps: u32) -> Rc<Self> {
        let clock = Rc::new(RefCell::new(
            crate::wallpaper::render_policy::FrameClock::default(),
        ));
        let counter = clock.clone();
        picture.connect_paintable_notify(move |_| {
            counter.borrow_mut().record(std::time::Instant::now())
        });
        Rc::new(Self {
            accent: Cell::new(None),
            changed: RefCell::default(),
            clock,
            picture,
            frames: RefCell::new(Vec::new()),
            live: RefCell::default(),
            fps: fps.clamp(1, 240),
            index: Cell::new(0),
            timer: RefCell::new(None),
            video: RefCell::new(None),
        })
    }

    pub(super) fn metrics(&self) -> Delivery {
        let video = self.video.borrow();
        let frames = self.frames.borrow();
        let live = self.live.borrow();
        let kind = if let Some(live) = live.as_ref() {
            live.kind_str()
        } else if video.is_some() {
            "video"
        } else if frames.len() > 1 {
            "animation"
        } else if frames.len() == 1 {
            "image"
        } else {
            "color"
        };
        let size = self.picture.paintable().and_then(|t| {
            Some((
                u32::try_from(t.intrinsic_width()).ok()?,
                u32::try_from(t.intrinsic_height()).ok()?,
            ))
        });
        (
            kind,
            size,
            self.clock.borrow().measure(std::time::Instant::now()),
            live.as_ref()
                .and_then(|l| l.helper_pid())
                .or_else(|| video.as_ref().and_then(|v| v.pid())),
        )
    }
    fn set_frames(self: &Rc<Self>, frames: Vec<Frame>) {
        let accent = frames
            .first()
            .filter(|f| !f.rec2100_pq)
            .and_then(|f| super::super::accent::representative(&f.rgba));
        if self.accent.replace(accent) != accent
            && let Some(changed) = self.changed.borrow().as_ref()
        {
            changed();
        }
        let frames: Vec<_> = frames
            .into_iter()
            .map(|frame| {
                let milliseconds = frame.milliseconds;
                (super::media_texture(frame), milliseconds)
            })
            .collect();
        if let Some((first, _)) = frames.first() {
            self.picture.set_paintable(Some(first));
        }
        self.frames.replace(frames);
    }

    pub(in crate::wallpaper) fn set_media(
        self: &Rc<Self>,
        media: Prepared,
        videos: &Players,
        independent: bool,
    ) {
        self.animate(false);
        self.video.borrow_mut().take();
        self.live.borrow_mut().take();
        self.index.set(0);
        match media {
            Prepared::Live(spec, worker, first) => {
                self.set_frames(vec![first]);
                self.live.replace(Some(crate::wallpaper::live::Player::new(
                    self.picture.clone(),
                    spec,
                    worker,
                )));
            }
            Prepared::Image(frames) => self.set_frames(frames),
            Prepared::Video(clip, first) => {
                self.set_frames(vec![first]);
                self.video.replace(Some(videos.subscribe(
                    clip,
                    self.picture.clone(),
                    independent,
                )));
            }
        }
    }

    pub(in crate::wallpaper) fn animate(self: &Rc<Self>, enabled: bool) {
        if let Some(live) = self.live.borrow().as_ref() {
            live.animate(enabled);
        } else if let Some(video) = self.video.borrow().as_ref() {
            video.animate(enabled);
        } else if enabled {
            self.schedule();
        } else if let Some(timer) = self.timer.borrow_mut().take() {
            timer.remove();
        }
    }

    pub(in crate::wallpaper) fn preview_pointer(
        &self,
        kind: &str,
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
    ) {
        if let Some(live) = self.live.borrow().as_ref() {
            live.preview_pointer(kind, x, y, dx, dy);
        }
    }
    pub(in crate::wallpaper) fn freeze_first(self: &Rc<Self>) {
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

pub(in crate::wallpaper) enum Prepared {
    Image(Vec<Frame>),
    Video(Clip, Frame),
    Live(
        crate::wallpaper::live::Spec,
        crate::wallpaper::live::Worker,
        Frame,
    ),
}

pub(in crate::wallpaper) async fn prepare(value: Preference) -> std::io::Result<Option<Prepared>> {
    if selected_path(&value).is_none() {
        return Ok(None);
    }
    gio::spawn_blocking(move || {
        let _decoder = DECODER.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(path) = value
            .image
            .as_ref()
            .filter(|p| crate::wallpaper::live::manifest(p))
        {
            let quality = if value.native_quality {
                Quality::Native
            } else if value.high_quality {
                Quality::High
            } else {
                Quality::Standard
            };
            let (w, h) = value.live_viewport.unwrap_or((960, 540));
            let (width, height) = crate::wallpaper::render_policy::frame_dimensions(w, h, quality)
                .filter(|(w, h)| u64::from(*w) * u64::from(*h) <= 8294400)
                .ok_or_else(|| {
                    std::io::Error::other("Live Web/Scene renderer exceeds its 4K pixel budget")
                })?;
            let spec = crate::wallpaper::live::Spec {
                panorama: value.span_displays,
                connector: value.live_connector.clone(),
                path: path.clone(),
                width,
                height,
                fps: value.fps.clamp(1, 120),
                kind: crate::wallpaper::live::classify(path)?,
                desktop_audio: value.spectrum_project.as_ref() == Some(path),
            };
            let (worker, frame) = crate::wallpaper::live::Worker::start(&spec)?;
            return Ok(Some(Prepared::Live(spec, worker, frame)));
        }
        match (value.image, value.video) {
            (Some(path), None) => {
                crate::wallpaper::decode_image(&path, false, value.native_quality)
                    .map(Prepared::Image)
                    .map(Some)
            }
            (None, Some(path)) => Clip::prepare_with(
                path,
                value.fps,
                value.loop_video,
                if value.native_quality {
                    Quality::Native
                } else if value.high_quality {
                    Quality::High
                } else {
                    Quality::Standard
                },
                value.decoder,
            )
            .map(|(clip, frame)| Some(Prepared::Video(clip, frame))),
            _ => Err(std::io::Error::other("Choose one wallpaper source")),
        }
    })
    .await
    .map_err(|_| std::io::Error::other("Wallpaper decoder failed"))?
}

impl Drop for Playback {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.get_mut().take() {
            timer.remove();
        }
    }
}
