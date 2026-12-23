use super::*;

pub(in crate::wallpaper) struct Playback {
    picture: gtk::Picture,
    frames: RefCell<Vec<(gdk::Texture, u32)>>,
    fps: u32,
    index: Cell<usize>,
    timer: RefCell<Option<glib::SourceId>>,
    video: RefCell<Option<Rc<VideoOutput>>>,
}

impl Playback {
    pub(in crate::wallpaper) fn new(picture: gtk::Picture, fps: u32) -> Rc<Self> {
        Rc::new(Self {
            picture,
            frames: RefCell::new(Vec::new()),
            fps: fps.clamp(1, 240),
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

    pub(in crate::wallpaper) fn set_media(
        self: &Rc<Self>,
        media: Prepared,
        videos: &Players,
        independent: bool,
    ) {
        self.animate(false);
        self.video.borrow_mut().take();
        self.index.set(0);
        match media {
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
        if let Some(video) = self.video.borrow().as_ref() {
            video.animate(enabled);
        } else if enabled {
            self.schedule();
        } else if let Some(timer) = self.timer.borrow_mut().take() {
            timer.remove();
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
}

pub(in crate::wallpaper) async fn prepare(value: Preference) -> std::io::Result<Option<Prepared>> {
    if selected_path(&value).is_none() {
        return Ok(None);
    }
    gio::spawn_blocking(move || {
        let _decoder = DECODER.lock().unwrap_or_else(|error| error.into_inner());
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
