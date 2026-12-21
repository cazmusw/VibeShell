use super::*;

pub(super) struct Previews {
    jobs: async_channel::Sender<Capture>,
    results: async_channel::Receiver<(Capture, Option<Vec<u8>>)>,
    worker: std::thread::JoinHandle<()>,
    timer: glib::SourceId,
}

impl Previews {
    pub(super) fn start(state: &Rc<Picker>, dialog: &gtk::Window) -> Self {
        let (jobs, queue) = async_channel::bounded(FIRST_PREVIEWS);
        let (send, results) = async_channel::bounded(FIRST_PREVIEWS);
        let mapped = Arc::new(AtomicBool::new(false));
        let worker = std::thread::spawn({
            let mapped = mapped.clone();
            move || {
                while let Ok(capture) = queue.recv_blocking() {
                    if send.is_closed() {
                        break;
                    }
                    let data = match &capture {
                        Capture::Monitor(name) if !mapped.load(Ordering::Relaxed) => {
                            dock_preview::capture_source("-o", name)
                        }
                        Capture::Window(id) => dock_preview::capture(id),
                        Capture::Monitor(_) => None,
                    };
                    if send.send_blocking((capture, data)).is_err() {
                        break;
                    }
                }
            }
        });

        let monitors: Vec<_> = state
            .screens
            .cards
            .iter()
            .filter(|card| card.tile.is_sensitive())
            .take(FIRST_PREVIEWS)
            .collect();
        for card in &monitors {
            let _ = jobs.try_send(card.source.capture.clone());
        }

        let timer = glib::timeout_add_local(Duration::from_millis(75), {
            let state = Rc::downgrade(state);
            let dialog = dialog.clone();
            let results = results.clone();
            let jobs = jobs.clone();
            let mut pending = monitors.len();
            let mut attempted = HashSet::new();
            let mut in_flight = false;
            let started = std::time::Instant::now();
            let mut last_refresh = started;
            move || {
                let Some(state) = state.upgrade() else {
                    return glib::ControlFlow::Continue;
                };
                while let Ok((capture, bytes)) = results.try_recv() {
                    match capture {
                        Capture::Monitor(_) => pending = pending.saturating_sub(1),
                        Capture::Window(_) => in_flight = false,
                    }
                    if let Some(card) = state.card(&capture).filter(|card| card.tile.is_sensitive())
                        && let Some(texture) = bytes.and_then(dock_preview::texture)
                    {
                        card.picture.set_paintable(Some(&texture));
                    }
                }
                if !mapped.load(Ordering::Relaxed)
                    && (pending == 0 || started.elapsed() > Duration::from_millis(650))
                {
                    mapped.store(true, Ordering::Relaxed);
                    dialog.present();
                }

                if !in_flight && state.stack.visible_child_name().as_deref() == Some(INPUT_WINDOWS)
                {
                    let fresh = state.windows.cards.iter().find(|card| {
                        card.tile.is_sensitive() && !attempted.contains(&card.source.capture)
                    });
                    let chosen = state
                        .chosen()
                        .filter(|_| last_refresh.elapsed() >= Duration::from_secs(2));
                    let target = fresh.map(|card| &card.source).or(chosen);
                    if let Some(target) = target
                        && jobs.try_send(target.capture.clone()).is_ok()
                    {
                        attempted.insert(target.capture.clone());
                        in_flight = true;
                        last_refresh = std::time::Instant::now();
                    }
                }
                glib::ControlFlow::Continue
            }
        });
        Self {
            jobs,
            results,
            worker,
            timer,
        }
    }

    pub(super) fn stop(self) {
        self.timer.remove();
        self.jobs.close();
        self.results.close();
        let _ = self.worker.join();
    }
}
