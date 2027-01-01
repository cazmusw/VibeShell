use crate::file_clipboard;
use gtk::{gdk, gio, glib, prelude::*};
use std::{cell::Cell, path::PathBuf, rc::Rc};

mod external;
pub use external::{CopyReceipt, external_copy_target, external_edge_scroll};
mod local_move;
mod move_target;
mod trace;
pub use move_target::{HintAnchor, move_source, move_target};

pub fn source(widget: &impl IsA<gtk::Widget>, files: impl Fn() -> Vec<gio::File> + 'static) {
    source_with_start(widget, files, |_, _| {});
}

#[doc(hidden)]
pub fn source_with_start(
    widget: &impl IsA<gtk::Widget>,
    files: impl Fn() -> Vec<gio::File> + 'static,
    begin: impl Fn(&gdk::Drag, &[gio::File]) + 'static,
) {
    source_with_offer(
        widget,
        files,
        |files| Some((file_clipboard::file_offer(files), None)),
        begin,
    );
}

fn source_with_offer(
    widget: &impl IsA<gtk::Widget>,
    files: impl Fn() -> Vec<gio::File> + 'static,
    prepare: impl Fn(&[gio::File]) -> Option<(gdk::ContentProvider, Option<gtk::Label>)> + 'static,
    begin: impl Fn(&gdk::Drag, &[gio::File]) + 'static,
) {
    // Claim a drag from an icon before the view starts a rubber band.
    let gesture = gtk::GestureDrag::new();
    let started = Rc::new(Cell::new(false));
    let reset = started.clone();
    gesture.connect_drag_begin(move |_, _, _| {
        trace::note("source.gesture-begin");
        reset.set(false);
    });
    gesture.connect_drag_update(move |gesture, dx, dy| {
        let (Some(widget), Some(device)) = (gesture.widget(), gesture.device()) else {
            return;
        };
        if started.get() || !widget.drag_check_threshold(0, 0, dx.round() as i32, dy.round() as i32)
        {
            return;
        }
        trace::note("source.threshold");
        let files = files();
        if files.is_empty() || files.iter().any(|file| file.path().is_none()) {
            trace::note("source.rejected-files");
            return;
        }
        let Some(surface) = widget.native().and_then(|native| native.surface()) else {
            trace::note("source.no-surface");
            return;
        };
        let Some((offer, hint)) = prepare(&files) else {
            trace::note("source.no-offer");
            return;
        };
        if let Some(drag) =
            gdk::Drag::begin(&surface, &device, &offer, gdk::DragAction::COPY, dx, dy)
        {
            trace::note(if hint.is_some() {
                "source.local-drag"
            } else {
                "source.public-drag"
            });
            started.set(true);
            gesture.set_state(gtk::EventSequenceState::Claimed);
            begin(&drag, &files);
            let icon = gtk::Image::from_icon_name("text-x-generic-symbolic");
            icon.set_pixel_size(32);
            let drag_icon = gtk::DragIcon::for_drag(&drag);
            if let Some(hint) = hint {
                let body = gtk::Box::new(gtk::Orientation::Horizontal, 4);
                body.append(&icon);
                body.append(&hint);
                drag_icon.set_child(Some(&body));
            } else {
                drag_icon.set_child(Some(&icon));
            }
            drag.connect_cancel(|drag, _| {
                trace::note("source.cancelled");
                drag.drop_done(false);
            });
            drag.connect_dnd_finished(|drag| {
                trace::note("source.finished");
                drag.drop_done(true);
            });
        } else {
            trace::note("source.begin-failed");
        }
    });
    widget.add_controller(gesture);
}

pub fn target<T: 'static>(
    widget: &impl IsA<gtk::Widget>,
    external_only: bool,
    destination: impl Fn() -> Option<T> + 'static,
    submit: impl Fn(T, Vec<PathBuf>) -> bool + 'static,
) {
    let destination = Rc::new(destination);
    let submit = Rc::new(submit);
    let target = gtk::DropTargetAsync::new(
        Some(gdk::ContentFormats::new(&[file_clipboard::URI_LIST])),
        gdk::DragAction::COPY,
    );
    let resolve = destination.clone();
    target.connect_accept(move |_, drop| {
        drop.actions().contains(gdk::DragAction::COPY)
            && (drop.formats().contain_mime_type(file_clipboard::URI_LIST)
                || drop.formats().contains_type(gdk::FileList::static_type()))
            && (!external_only || drop.drag().is_none())
            && resolve().is_some()
    });
    target.connect_drop(move |_, drop, _, _| {
        let Some(destination) = destination() else {
            return false;
        };
        let drop = drop.clone();
        let submit = submit.clone();
        glib::spawn_future_local(async move {
            let paths = file_clipboard::read_drop(&drop).await;
            let accepted = paths.is_ok_and(|paths| !paths.is_empty() && submit(destination, paths));
            drop.finish(if accepted {
                gdk::DragAction::COPY
            } else {
                gdk::DragAction::empty()
            });
        });
        true
    });
    widget.add_controller(target);
}
