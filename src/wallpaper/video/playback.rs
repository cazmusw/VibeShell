use super::*;

#[derive(Default)]
pub(in crate::wallpaper) struct Players(RefCell<Vec<Weak<Player>>>);

impl Players {
    pub(in crate::wallpaper) fn subscribe(
        &self,
        clip: Clip,
        picture: gtk::Picture,
        independent: bool,
    ) -> Rc<VideoOutput> {
        let player = if clip.looped && !independent {
            let mut players = self.0.borrow_mut();
            players.retain(|player| player.strong_count() != 0);
            if let Some(player) = players
                .iter()
                .filter_map(Weak::upgrade)
                .find(|player| player.clip == clip && !player.ended.get())
            {
                player
            } else {
                let player = Player::new(clip);
                players.push(Rc::downgrade(&player));
                player
            }
        } else {
            Player::new(clip)
        };
        let output = Rc::new(VideoOutput {
            player: player.clone(),
            picture,
            active: Cell::new(false),
        });
        player.outputs.borrow_mut().push(Rc::downgrade(&output));
        output
    }
}

pub(in crate::wallpaper) struct VideoOutput {
    player: Rc<Player>,
    picture: gtk::Picture,
    active: Cell<bool>,
}

impl VideoOutput {
    pub(in crate::wallpaper) fn pid(&self) -> Option<u32> {
        self.player
            .process
            .borrow()
            .as_ref()?
            .identifier()?
            .parse()
            .ok()
    }
    pub(in crate::wallpaper) fn animate(&self, enabled: bool) {
        if self.active.replace(enabled) != enabled {
            self.player.sync();
        }
    }

    pub(in crate::wallpaper) fn rewind(&self) {
        self.player.position.set(0);
    }
}

impl Drop for VideoOutput {
    fn drop(&mut self) {
        self.animate(false);
    }
}

struct Player {
    clip: Clip,
    outputs: RefCell<Vec<Weak<VideoOutput>>>,
    process: RefCell<Option<gio::Subprocess>>,
    ended: Cell<bool>,
    position: Cell<u64>,
}

impl Player {
    fn new(clip: Clip) -> Rc<Self> {
        Rc::new(Self {
            clip,
            outputs: RefCell::default(),
            process: RefCell::new(None),
            ended: Cell::new(false),
            position: Cell::new(0),
        })
    }

    fn sync(self: &Rc<Self>) {
        let active = {
            let mut outputs = self.outputs.borrow_mut();
            outputs.retain(|output| output.strong_count() != 0);
            outputs
                .iter()
                .filter_map(Weak::upgrade)
                .any(|output| output.active.get())
        };
        if active {
            self.start();
        } else if let Some(process) = self.process.borrow_mut().take() {
            process.force_exit();
        }
    }

    fn start(self: &Rc<Self>) {
        if self.ended.get() || self.process.borrow().is_some() {
            return;
        }
        let position = self.position.get();
        let argv = self.clip.arguments(true, position);
        let argv: Vec<_> = std::iter::once(OsStr::new(FFMPEG))
            .chain(argv.iter().map(OsString::as_os_str))
            .collect();
        let process = gio::Subprocess::newv(
            &argv,
            gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
        );
        let Ok(process) = process else {
            self.ended.set(true);
            diagnostics::event("shell", "wallpaper_video_start_failed", 1);
            return;
        };
        let stream = process
            .stdout_pipe()
            .expect("video requested a stdout pipe");
        self.process.replace(Some(process.clone()));
        let weak = Rc::downgrade(self);
        let size = self.clip.frame_size();
        glib::spawn_future_local(async move {
            loop {
                let read = stream
                    .read_all_future(vec![0; size], glib::Priority::DEFAULT_IDLE)
                    .await;
                let Some(player) = weak.upgrade() else { return };
                if player.process.borrow().as_ref() != Some(&process) {
                    return;
                }
                let Ok((rgba, length, None)) = read else {
                    process.force_exit();
                    break;
                };
                if length != size {
                    break;
                }
                let texture = crate::wallpaper::ui::media_texture(Frame {
                    width: player.clip.width,
                    height: player.clip.height,
                    milliseconds: 0,
                    rec2100_pq: player.clip.pq,
                    rgba,
                });
                for output in player.outputs.borrow().iter().filter_map(Weak::upgrade) {
                    if output.active.get() {
                        output.picture.set_paintable(Some(&texture));
                    }
                }
                player
                    .position
                    .set(player.clip.next_frame(player.position.get()));
            }
            let _ = process.wait_future().await;
            if let Some(player) = weak.upgrade()
                && player.process.borrow().as_ref() == Some(&process)
            {
                player.process.borrow_mut().take();
                if player.clip.looped && position > 0 {
                    // Finish the sought segment once, then loop the complete source.
                    player.position.set(0);
                    player.start();
                } else {
                    player.ended.set(true);
                    if player.clip.looped {
                        diagnostics::event("shell", "wallpaper_video_stream_ended", 1);
                    }
                }
            }
        });
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        if let Some(process) = self.process.get_mut().take() {
            process.force_exit();
        }
    }
}
