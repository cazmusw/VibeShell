//! External apps offer a COPY of real files. A lazy Archive URI list may be
//! hours of extracted bytes away; neither a hover nor reading its list counts
//! as publication. Keep the Wayland drop alive until the transfer report.
use super::{file_clipboard, gdk, gio, glib};
use crate::file_transfer::DropDirectory;
use gtk::prelude::*;
use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

pub struct CopyReceipt(Option<gdk::Drop>);
impl CopyReceipt {
    pub fn finish(mut self, copied: bool) {
        if let Some(drop) = self.0.take() {
            drop.finish(if copied {
                gdk::DragAction::COPY
            } else {
                gdk::DragAction::empty()
            });
        }
    }
}
impl Drop for CopyReceipt {
    fn drop(&mut self) {
        if let Some(drop) = self.0.take() {
            drop.finish(gdk::DragAction::empty());
        }
    }
}

#[derive(Default)]
struct Hover {
    path: Option<PathBuf>,
    timer: Option<glib::SourceId>,
}

pub fn external_copy_target<T: 'static>(
    widget: &impl IsA<gtk::Widget>,
    resolve: impl Fn(f64, f64) -> Option<(PathBuf, T)> + 'static,
    enter_folder: Option<fn(T, &std::path::Path)>,
    submit: impl Fn(T, PathBuf, DropDirectory, Vec<PathBuf>, CopyReceipt) + 'static,
) -> Rc<dyn Fn()> {
    let owner = widget.upcast_ref::<gtk::Widget>();
    let ctrl = gtk::DropTargetAsync::new(
        Some(gdk::ContentFormats::new(&[file_clipboard::URI_LIST])),
        gdk::DragAction::COPY,
    );
    let resolve = Rc::new(resolve);
    let submit = Rc::new(submit);
    let hover = Rc::new(RefCell::new(Hover::default()));
    let clear: Rc<dyn Fn()> = {
        let hover = hover.clone();
        let weak = owner.downgrade();
        Rc::new(move || {
            let mut h = hover.borrow_mut();
            if let Some(timer) = h.timer.take() {
                timer.remove();
            }
            h.path = None;
            if let Some(w) = weak.upgrade() {
                w.remove_css_class("files-external-copy-target");
            }
        })
    };
    ctrl.connect_accept(|_, drop| {
        drop.drag().is_none()
            && drop.actions().contains(gdk::DragAction::COPY)
            && drop.formats().contain_mime_type(file_clipboard::URI_LIST)
    });
    let motion = {
        let clear = clear.clone();
        let hover = hover.clone();
        let resolve = resolve.clone();
        move |ctrl: &gtk::DropTargetAsync, _: &gdk::Drop, x: f64, y: f64| {
            let Some((path, _)) = resolve(x, y) else {
                clear();
                return gdk::DragAction::empty();
            };
            if hover.borrow().path.as_ref() != Some(&path) {
                clear();
                hover.borrow_mut().path = Some(path.clone());
                if let Some(enter) = enter_folder {
                    if let Some(widget) = ctrl.widget() {
                        widget.add_css_class("files-external-copy-target");
                    }
                    let lookup = resolve.clone();
                    let state = hover.clone();
                    let timer =
                        glib::timeout_add_local_once(Duration::from_millis(600), move || {
                            state.borrow_mut().timer.take();
                            let still_here = state.borrow().path.as_ref() == Some(&path);
                            if still_here
                                && let Some((current, tab)) = lookup(x, y)
                                && path == current
                            {
                                enter(tab, &path);
                            }
                        });
                    hover.borrow_mut().timer = Some(timer);
                }
            }
            gdk::DragAction::COPY
        }
    };
    let enter = motion.clone();
    ctrl.connect_drag_enter(enter);
    ctrl.connect_drag_motion(motion);
    let leave = clear.clone();
    ctrl.connect_drag_leave(move |_, _| leave());
    let unmap = clear.clone();
    owner.connect_unmap(move |_| unmap());
    let reset = clear.clone();
    ctrl.connect_drop(move |_, drop, x, y| {
        let previous = hover.borrow().path.clone();
        reset();
        let Some((path, _)) = resolve(x, y) else {
            return false;
        };
        if previous.as_ref() != Some(&path) || drop.drag().is_some() {
            return false;
        }
        let drop = drop.clone();
        let resolve = resolve.clone();
        let submit = submit.clone();
        glib::spawn_future_local(async move {
            let receipt = CopyReceipt(Some(drop.clone()));
            let captured = path.clone();
            let Ok(Ok(guard)) =
                gio::spawn_blocking(move || DropDirectory::capture(&captured)).await
            else {
                return;
            };
            let Ok(sources) = file_clipboard::read_drop(&drop).await else {
                return;
            };
            if !sources.is_empty()
                && let Some((now, tab)) = resolve(x, y)
                && now == path
            {
                submit(tab, path, guard, sources, receipt);
            }
        });
        true
    });
    owner.add_controller(ctrl);
    clear
}

fn velocity(height: i32, y: f64) -> f64 {
    let edge = (f64::from(height) / 4.0).clamp(1.0, 32.0);
    if !y.is_finite() || !(0.0..f64::from(height)).contains(&y) {
        return 0.0;
    }
    (if y < edge {
        y / edge - 1.0
    } else {
        ((y - f64::from(height) + edge) / edge).max(0.0)
    }) * 340.0
}

/// Observe, but do not claim, foreign file drags. A stationary pointer at an
/// edge keeps scrolling. Stop immediately on leave/unmap. No focus or selection change.
pub fn external_edge_scroll(scroll: &gtk::ScrolledWindow) {
    use std::cell::Cell;
    let motion = gtk::DropControllerMotion::new();
    motion.set_propagation_phase(gtk::PropagationPhase::Capture);
    let speed = Rc::new(Cell::new(0.0));
    let live = Rc::new(RefCell::new(None::<gtk::TickCallbackId>));
    let stop = {
        let speed = speed.clone();
        let live = live.clone();
        move || {
            speed.set(0.0);
            if let Some(id) = live.borrow_mut().take() {
                id.remove();
            }
        }
    };
    let update = {
        let scroll = scroll.downgrade();
        let speed = speed.clone();
        let live = live.clone();
        let stop = stop.clone();
        move |motion: &gtk::DropControllerMotion, _: f64, y: f64| {
            let Some(sc) = scroll.upgrade() else {
                return;
            };
            let allowed = motion.drop().is_some_and(|d| {
                d.drag().is_none()
                    && d.actions().contains(gdk::DragAction::COPY)
                    && d.formats().contain_mime_type(file_clipboard::URI_LIST)
            });
            let v = if allowed {
                velocity(sc.height(), y)
            } else {
                0.0
            };
            if v == 0.0 {
                stop();
                return;
            }
            speed.set(v);
            if live.borrow().is_some() {
                return;
            }
            let last = Cell::new(None);
            let speed = speed.clone();
            let id = sc.add_tick_callback(move |sc, frame| {
                let t = frame.frame_time();
                if let Some(prev) = last.replace(Some(t)) {
                    let dt = (t - prev).clamp(0, 50_000) as f64 / 1e6;
                    let a = sc.vadjustment();
                    let max = (a.upper() - a.page_size()).max(a.lower());
                    a.set_value((a.value() + dt * speed.get()).clamp(a.lower(), max));
                }
                glib::ControlFlow::Continue
            });
            live.replace(Some(id));
        }
    };
    motion.connect_enter(update.clone());
    motion.connect_motion(update);
    let leave = stop.clone();
    motion.connect_leave(move |_| leave());
    scroll.connect_unmap(move |_| stop());
    scroll.add_controller(motion);
}

#[cfg(test)]
#[test]
fn edge_scroll_rate_has_no_center_drift_and_stops_outside() {
    assert_eq!(velocity(400, 200.0), 0.0);
    assert_eq!(velocity(400, 32.0), 0.0);
    assert_eq!(velocity(400, -1.0), 0.0);
    assert_eq!(velocity(400, 400.0), 0.0);
    assert!((velocity(400, 16.0) + velocity(400, 384.0)).abs() < 0.001);
    assert_eq!(velocity(400, 0.0), -340.0);
    assert!(velocity(400, 399.0) > 320.0);
}
