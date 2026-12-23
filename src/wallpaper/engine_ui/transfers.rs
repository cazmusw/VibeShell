//! Native transfer queue for private Mosaic-owned library copies, distinct from Steam transfers.
use super::super::engine::transfers::{self, Progress};
use super::*;
use std::{
    collections::VecDeque,
    sync::{Arc, atomic::Ordering},
    time::Instant,
};
struct Job {
    path: PathBuf,
    p: Arc<Progress>,
    label: gtk::Label,
    bar: gtk::ProgressBar,
    pause: gtk::Button,
    cancel: gtk::Button,
    retry: gtk::Button,
}
pub struct Queue {
    pub page: gtk::Box,
    rows: gtk::Box,
    enqueue: gtk::Button,
    pending: RefCell<VecDeque<Rc<Job>>>,
    active: RefCell<Option<Rc<Job>>>,
    count: Cell<usize>,
}
impl Drop for Queue {
    fn drop(&mut self) {
        if let Some(job) = self.active.borrow_mut().take() {
            job.p.cancel()
        }
    }
}
impl Queue {
    pub fn new() -> Rc<Self> {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 6);
        pad(&page, 8);
        page.append(&note(t("Личные копии Mosaic. Здесь показаны фактические байты локального копирования; передачами Workshop управляет Steam. При закрытии окна незавершённые копии отменяются.","Mosaic-owned copies. Progress is measured for local file copies only; Steam manages Workshop transfers. Closing this window cancels unfinished copies.")));
        let enqueue = action(t("Скопировать медиафайл…", "Copy media into library…"));
        enqueue.set_halign(gtk::Align::Start);
        page.append(&enqueue);
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 8);
        page.append(&scroller(&rows));
        Rc::new(Self {
            page,
            rows,
            enqueue,
            pending: Default::default(),
            active: Default::default(),
            count: Cell::new(0),
        })
    }
    pub fn bind(self: &Rc<Self>, app: &Rc<App>) {
        let queue = Rc::downgrade(self);
        let weak = Rc::downgrade(app);
        self.enqueue.connect_clicked(move |b| {
            let queue = queue.clone();
            let weak = weak.clone();
            let anchor = b.clone().upcast();
            glib::spawn_future_local(async move {
                let got = super::super::ui::pick_file(
                    anchor,
                    t("Скопировать медиафайл", "Copy media file"),
                    t("Медиа", "Media"),
                    &[
                        "jpeg", "jpg", "png", "apng", "gif", "webp", "avif", "mp4", "mkv", "mov",
                        "m4v", "webm",
                    ],
                )
                .await;
                if let (Some(q), Some(app)) = (queue.upgrade(), weak.upgrade()) {
                    match got {
                        Ok(Some(p)) => q.add(&app, p),
                        Err(e) => app.status.set_text(&e),
                        Ok(None) => (),
                    }
                }
            });
        });
    }
    fn add(self: &Rc<Self>, app: &Rc<App>, path: PathBuf) {
        if self.count.get() >= 64 {
            app.status.set_text(t(
                "Закройте и откройте окно после 64 операций.",
                "Reopen the window after 64 transfers.",
            ));
            return;
        }
        self.count.set(self.count.get() + 1);
        let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
        row.add_css_class("mosaic-card");
        pad(&row, 8);
        row.append(&note(
            &path.file_name().unwrap_or_default().to_string_lossy(),
        ));
        let label = note(t("В очереди", "Queued"));
        row.append(&label);
        let bar = gtk::ProgressBar::new();
        row.append(&bar);
        let buttons = actions();
        let pause = action(t("Пауза", "Pause"));
        let cancel = action(t("Отмена", "Cancel"));
        let retry = action(t("Повторить", "Retry"));
        pause.set_sensitive(false);
        retry.set_visible(false);
        for b in [&pause, &cancel, &retry] {
            add(&buttons, b)
        }
        row.append(&buttons);
        self.rows.append(&row);
        let j = Rc::new(Job {
            path,
            p: Arc::new(Progress::default()),
            label,
            bar,
            pause,
            cancel,
            retry,
        });
        let p = j.p.clone();
        j.pause.connect_clicked(move |b| {
            if p.control.load(Ordering::Relaxed) == 1 {
                p.resume();
                b.set_label(t("Пауза", "Pause"))
            } else {
                p.pause();
                b.set_label(t("Продолжить", "Resume"))
            }
        });
        let p = j.p.clone();
        let label = j.label.downgrade();
        j.cancel.connect_clicked(move |b| {
            p.cancel();
            b.set_sensitive(false);
            if let Some(l) = label.upgrade() {
                l.set_text(t("Отмена", "Cancelling"))
            }
        });
        let weak = Rc::downgrade(self);
        let a = Rc::downgrade(app);
        let path = j.path.clone();
        j.retry.connect_clicked(move |b| {
            if let (Some(q), Some(app)) = (weak.upgrade(), a.upgrade()) {
                b.set_sensitive(false);
                q.add(&app, path.clone());
            }
        });
        self.pending.borrow_mut().push_back(j);
        self.next(app)
    }
    fn next(self: &Rc<Self>, app: &Rc<App>) {
        if self.active.borrow().is_some() {
            return;
        }
        let Some(j) = self.pending.borrow_mut().pop_front() else {
            return;
        };
        if j.p.control.load(Ordering::Relaxed) == 2 {
            j.label.set_text(t("Отменено", "Cancelled"));
            j.retry.set_visible(true);
            self.next(app);
            return;
        }
        self.active.replace(Some(j.clone()));
        j.pause.set_sensitive(true);
        let (p, path, index) = (j.p.clone(), j.path.clone(), app.config.clone());
        let began = Instant::now();
        let weak = Rc::downgrade(self);
        let a = Rc::downgrade(app);
        let pj = Rc::downgrade(&j);
        let active = Rc::new(Cell::new(true));
        let running = active.clone();
        glib::timeout_add_local(Duration::from_millis(180), move || {
            let Some(job) = pj.upgrade().filter(|_| running.get()) else {
                return glib::ControlFlow::Break;
            };
            let n = job.p.bytes.load(Ordering::Relaxed);
            let total = job.p.total.load(Ordering::Relaxed);
            if total > 0 {
                let rate = (n as f64 / began.elapsed().as_secs_f64().max(0.001)) as u64;
                let paused = job.p.control.load(Ordering::Relaxed) == 1;
                job.bar.set_fraction(n as f64 / total as f64);
                let extra = if paused {
                    t("Пауза", "Paused").into()
                } else if rate > 0 {
                    format!(
                        "{} / s · {} s",
                        glib::format_size(rate),
                        total.saturating_sub(n) / rate
                    )
                } else {
                    String::new()
                };
                job.label.set_text(&format!(
                    "{} / {} · {extra}",
                    glib::format_size(n),
                    glib::format_size(total)
                ));
            }
            glib::ControlFlow::Continue
        });
        glib::spawn_future_local(async move {
            let r = gio::spawn_blocking(move || {
                transfers::copy_local(&path, &transfers::managed_root(), &index, &p)
            })
            .await;
            active.set(false);
            let (Some(q), Some(app)) = (weak.upgrade(), a.upgrade()) else {
                return;
            };
            j.pause.set_sensitive(false);
            j.cancel.set_sensitive(false);
            match r {
                Ok(Ok(_)) => {
                    j.bar.set_fraction(1.0);
                    j.label.set_text(&format!(
                        "{} · {}",
                        t("Скопировано в библиотеку", "Copied to library"),
                        glib::format_size(j.p.bytes.load(Ordering::Relaxed))
                    ));
                    app.refresh();
                }
                Ok(Err(e)) => {
                    j.label.set_text(&e.to_string());
                    j.retry.set_visible(true);
                }
                Err(_) => {
                    j.label
                        .set_text(t("Копирование прервано", "Copy interrupted"));
                    j.retry.set_visible(true);
                }
            }
            q.active.take();
            q.next(&app);
        });
    }
}
