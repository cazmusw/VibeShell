//! Exactly one bounded frame-clock subscription per canvas, none while idle.
use gtk::{gdk, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

pub(super) struct Playback {
    now: Cell<f64>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
    surface_watch: RefCell<Option<(gdk::Toplevel, glib::SignalHandlerId)>>,
}

fn visible(area: &gtk::DrawingArea) -> bool {
    if !area.is_mapped() || area.width() <= 0 || area.height() <= 0 {
        return false;
    }
    if area
        .native()
        .and_then(|n| n.surface())
        .and_downcast::<gdk::Toplevel>()
        .is_some_and(|s| s.state().contains(gdk::ToplevelState::MINIMIZED))
    {
        return false;
    }
    let mut parent = area.parent();
    while let Some(p) = parent {
        if p.is::<gtk::ScrolledWindow>()
            && !area.compute_bounds(&p).is_some_and(|b| {
                b.x() + b.width() > 0.
                    && b.y() + b.height() > 0.
                    && b.x() < p.width() as f32
                    && b.y() < p.height() as f32
            })
        {
            return false;
        }
        parent = p.parent();
    }
    true
}
impl Playback {
    pub(super) fn bind(area: &gtk::DrawingArea) -> Rc<Self> {
        let this = Rc::new(Self {
            now: Cell::new(f64::INFINITY),
            tick: RefCell::new(None),
            surface_watch: RefCell::new(None),
        });
        let state = this.clone();
        area.connect_unmap(move |a| state.stop(a));
        this
    }
    pub(super) fn time(&self) -> f64 {
        self.now.get()
    }
    fn unwatch(&self) {
        if let Some((surface, id)) = self.surface_watch.borrow_mut().take() {
            surface.disconnect(id);
        }
    }
    pub(super) fn stop(&self, a: &gtk::DrawingArea) {
        self.unwatch();
        if let Some(id) = self.tick.borrow_mut().take() {
            id.remove();
        }
        self.now.set(f64::INFINITY);
        a.queue_draw();
    }
    pub(super) fn play(self: &Rc<Self>, a: &gtk::DrawingArea, total: f64, reduced: bool) -> bool {
        self.stop(a);
        if reduced || !visible(a) || !a.settings().is_gtk_enable_animations() {
            return false;
        }
        // A minimized compositor can stop delivering frames altogether. Drop
        // the callback immediately on GDK state notification, not on restore.
        if let Some(surface) = a
            .native()
            .and_then(|n| n.surface())
            .and_downcast::<gdk::Toplevel>()
        {
            let weak = Rc::downgrade(self);
            let canvas = a.downgrade();
            let id = surface.connect_notify_local(Some("state"), move |s, _| {
                if s.state().contains(gdk::ToplevelState::MINIMIZED)
                    && let (Some(state), Some(area)) = (weak.upgrade(), canvas.upgrade())
                {
                    state.stop(&area);
                }
            });
            self.surface_watch.replace(Some((surface, id)));
        }
        self.now.set(0.);
        let first = Cell::new(None::<i64>);
        let state = self.clone();
        let id = a.add_tick_callback(move |area, c| {
            let at = c.frame_time();
            let start = first.get().unwrap_or(at);
            first.set(Some(start));
            let elapsed = ((at - start) as f64 / 1000.).max(0.);
            let active =
                elapsed < total && visible(area) && area.settings().is_gtk_enable_animations();
            state.now.set(if active { elapsed } else { f64::INFINITY });
            area.queue_draw();
            if active {
                glib::ControlFlow::Continue
            } else {
                state.tick.borrow_mut().take();
                state.unwatch();
                glib::ControlFlow::Break
            }
        });
        *self.tick.borrow_mut() = Some(id);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    fn spin(seconds: f64) {
        let until = Instant::now() + Duration::from_secs_f64(seconds);
        let ctx = glib::MainContext::default();
        while Instant::now() < until {
            while ctx.iteration(false) {}
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    /// Run only inside tests/platform/settings_preview_clock.py's private native session.
    #[test]
    #[ignore = "requires private headless Wayland; use the isolated preview clock runner"]
    fn native_tick_stops_on_idle_scroll_unmap_and_reduced_motion() {
        let run = std::env::var("XDG_RUNTIME_DIR").unwrap();
        assert_eq!(std::env::var("MOSAIC_PRIVATE_CLOCK").as_deref(), Ok("1"));
        assert_eq!(std::env::var("WLR_BACKENDS").as_deref(), Ok("headless"));
        assert!(run.starts_with("/tmp/mosaic-preview-clock-") && run.ends_with("/run"));
        assert_eq!(
            std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap(),
            format!("unix:path={run}/bus")
        );
        gtk::init().unwrap();
        let win = gtk::Window::builder()
            .default_width(420)
            .default_height(240)
            .build();
        let sc = gtk::ScrolledWindow::new();
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let a = gtk::DrawingArea::builder()
            .content_height(120)
            .hexpand(true)
            .build();
        let rest = gtk::Box::new(gtk::Orientation::Vertical, 0);
        rest.set_size_request(-1, 1800);
        content.append(&a);
        content.append(&rest);
        sc.set_child(Some(&content));
        win.set_child(Some(&sc));
        let p = Playback::bind(&a);
        let count = Rc::new(Cell::new(0usize));
        let counted = count.clone();
        let times = Rc::new(RefCell::new(Vec::<i64>::new()));
        let stamps = times.clone();
        a.set_draw_func(move |w, c, sw, sh| {
            if let Some(clock) = w.frame_clock() {
                stamps.borrow_mut().push(clock.frame_time());
            }
            c.rectangle(0., 0., f64::from(sw), f64::from(sh));
            c.set_source_rgb(0.1, 0.2, 0.3);
            let _ = c.fill();
            counted.set(counted.get() + 1);
        });
        win.present();
        spin(0.2);
        assert!(visible(&a));
        times.borrow_mut().clear();
        // Replays replace (not stack) callbacks, then decay to zero subscriptions.
        for _ in 0..15 {
            assert!(p.play(&a, 440., false));
        }
        spin(0.60);
        assert!(p.tick.borrow().is_none() && p.surface_watch.borrow().is_none());
        let draws = count.get();
        spin(0.17);
        assert_eq!(count.get(), draws);
        let ts = times.borrow();
        let mut delta: Vec<_> = ts
            .windows(2)
            .map(|p| p[1] - p[0])
            .filter(|d| *d > 0)
            .collect();
        delta.sort_unstable();
        assert!(delta.len() > 2);
        eprintln!(
            "headless GDK frame times: n={}, median {} µs, p95 {} µs, maximum {} µs; idle draws 0",
            delta.len(),
            delta[delta.len() / 2],
            delta[(delta.len() - 1) * 95 / 100],
            delta[delta.len() - 1]
        );
        drop(ts);
        assert!(p.play(&a, 4500., false));
        sc.vadjustment().set_value(1300.);
        spin(0.15);
        assert!(!visible(&a) && p.tick.borrow().is_none());
        assert!(!p.play(&a, 4500., false));
        sc.vadjustment().set_value(0.);
        spin(0.1);
        assert!(p.play(&a, 4500., false));
        a.set_visible(false);
        spin(0.05);
        assert!(p.tick.borrow().is_none());
        a.set_visible(true);
        spin(0.08);
        assert!(!p.play(&a, 4500., true));
        assert!(p.play(&a, 4500., false));
        win.minimize();
        spin(0.25);
        if a.native()
            .and_then(|n| n.surface())
            .and_downcast::<gdk::Toplevel>()
            .is_some_and(|s| s.state().contains(gdk::ToplevelState::MINIMIZED))
        {
            assert!(p.tick.borrow().is_none());
            eprintln!("GDK MINIMIZED observed; no active tick");
        } else {
            eprintln!("compositor did not expose MINIMIZED; no minimize claim");
        }
        win.close();
        spin(0.05);
        assert!(p.tick.borrow().is_none());
    }
}
