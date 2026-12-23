//! Panoramic outputs with identical dimensions/settings consume one running browser.
use super::{Spec, Worker};
use crate::wallpaper::ui::texture;
use gtk::{gdk, gio, glib};
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

thread_local! {static PANORAMAS:RefCell<Vec<Weak<Hub>>>=const{RefCell::new(Vec::new())};}
pub(in crate::wallpaper) struct Player {
    picture: gtk::Picture,
    hub: Rc<Hub>,
    active: Cell<bool>,
}
struct Hub {
    spec: Spec,
    outputs: RefCell<Vec<Weak<Player>>>,
    worker: RefCell<Option<Worker>>,
    timer: RefCell<Option<glib::SourceId>>,
    running: Cell<bool>,
    generation: Cell<u64>,
    latest: RefCell<Option<gdk::MemoryTexture>>,
}
impl Player {
    pub(in crate::wallpaper) fn preview_pointer(
        &self,
        kind: &str,
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
    ) {
        if self.helper_pid().is_some()
            && let Some(w) = self.hub.worker.borrow().as_ref()
        {
            let _ = w
                .pointer
                .try_send(serde_json::json!({"kind":kind,"x":x,"y":y,"dx":dx,"dy":dy}));
        }
    }
    pub(in crate::wallpaper) fn helper_pid(&self) -> Option<u32> {
        if !self.active.get() {
            return None;
        }
        self.hub
            .worker
            .borrow()
            .as_ref()
            .filter(|w| !w.finished())
            .map(|w| w.pid)
    }
    pub(in crate::wallpaper) fn kind_str(&self) -> &'static str {
        match self.hub.spec.kind {
            crate::wallpaper::engine::ProjectKind::Web => "web",
            _ => "scene2d",
        }
    }
    pub(in crate::wallpaper) fn new(picture: gtk::Picture, spec: Spec, worker: Worker) -> Rc<Self> {
        let shared = spec
            .panorama
            .then(|| {
                PANORAMAS.with(|h| {
                    let mut list = h.borrow_mut();
                    list.retain(|p| p.strong_count() > 0);
                    list.iter()
                        .filter_map(Weak::upgrade)
                        .find(|p| p.spec == spec)
                })
            })
            .flatten();
        let hub = shared.unwrap_or_else(|| {
            let h = Rc::new(Hub {
                spec,
                outputs: RefCell::default(),
                worker: RefCell::new(Some(worker)),
                timer: RefCell::default(),
                running: Cell::new(false),
                generation: Cell::new(0),
                latest: RefCell::default(),
            });
            if h.spec.panorama {
                PANORAMAS.with(|v| v.borrow_mut().push(Rc::downgrade(&h)));
            }
            h
        });
        let p = Rc::new(Self {
            picture,
            hub: hub.clone(),
            active: Cell::new(false),
        });
        hub.outputs.borrow_mut().push(Rc::downgrade(&p));
        p
    }
    pub(in crate::wallpaper) fn animate(self: &Rc<Self>, enabled: bool) {
        if enabled
            && !self.active.replace(true)
            && let Some(t) = self.hub.latest.borrow().as_ref()
        {
            self.picture.set_paintable(Some(t));
        }
        if !enabled {
            self.active.set(false);
        }
        self.hub.refresh();
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.active.set(false);
        self.hub.refresh();
    }
}
impl Hub {
    fn present(&self, t: Option<gdk::MemoryTexture>) {
        self.outputs.borrow_mut().retain(|p| p.strong_count() > 0);
        for out in self
            .outputs
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .filter(|p| p.active.get())
        {
            out.picture.set_paintable(t.as_ref());
        }
        self.latest.replace(t);
    }
    fn refresh(self: &Rc<Self>) {
        let enabled = self
            .outputs
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .any(|p| p.active.get());
        if !enabled {
            self.running.set(false);
            self.generation.set(self.generation.get().wrapping_add(1));
            if let Some(t) = self.timer.borrow_mut().take() {
                t.remove();
            }
            self.worker.borrow_mut().take();
            return;
        }
        if self.running.replace(true) {
            return;
        }
        if self.worker.borrow().is_some() {
            self.tick();
            return;
        }
        let generation = self.generation.get();
        let spec = self.spec.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || Worker::start(&spec)).await;
            let Some(s) = weak.upgrade() else { return };
            if !s.running.get() || s.generation.get() != generation {
                return;
            }
            if let Ok(Ok((worker, first))) = result {
                s.present(Some(texture(first)));
                s.worker.replace(Some(worker));
                s.tick();
            } else {
                s.running.set(false);
                let web = s
                    .outputs
                    .borrow()
                    .iter()
                    .find_map(Weak::upgrade)
                    .is_some_and(|p| p.kind_str() == "web");
                crate::diagnostics::event(
                    "shell",
                    if web {
                        "wallpaper_web_restart_failed"
                    } else {
                        "wallpaper_scene_restart_failed"
                    },
                    1,
                );
            }
        });
    }
    fn tick(self: &Rc<Self>) {
        if let Some(w) = self.worker.borrow().as_ref() {
            w.enable_audio();
        }
        let weak = Rc::downgrade(self);
        self.timer.replace(Some(glib::timeout_add_local(
            Duration::from_millis(1000u64.div_ceil(self.spec.fps.clamp(1, 120).into())),
            move || {
                let Some(p) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                if let Some(w) = p.worker.borrow().as_ref() {
                    if let Some(f) = w.take() {
                        p.present(Some(texture(f)));
                    }
                    if w.finished() {
                        p.present(None);
                        p.timer.borrow_mut().take();
                        p.running.set(false);
                        return glib::ControlFlow::Break;
                    }
                }
                glib::ControlFlow::Continue
            },
        )));
    }
}
impl Drop for Hub {
    fn drop(&mut self) {
        if let Some(t) = self.timer.get_mut().take() {
            t.remove();
        }
    }
}
