//! Private same-process move. Public URI and FileList offers remain COPY-only:
//! no clipboard mutation, and no foreign drag source is ever told to delete.
use super::trace::{check, note};
use super::{file_clipboard, local_move::MoveSelection, source_with_offer};
use crate::files_locale::tr;
use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    io,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

#[derive(Clone, glib::Boxed)]
#[boxed_type(name = "MosaicFilesLocalMove")]
struct LocalDrag(Rc<Payload>);
struct Payload {
    files: Arc<MoveSelection>,
    hint: gtk::Label,
    owner: glib::WeakRef<gtk::Widget>,
    claimed: Cell<bool>,
}

impl Payload {
    fn hint(&self, message: Option<&str>) {
        let n = self.files.sources.len();
        let text = match (n, message) {
            (1, None) => String::new(),
            (1, Some(message)) => message.to_owned(),
            (n, None) => format!("×{n}"),
            (n, Some(message)) => format!("×{n}  {message}"),
        };
        self.hint.set_text(&text);
        self.hint.set_visible(!text.is_empty());
    }
    fn show(&self, widget: &gtk::Widget, path: &Path) {
        if let Some(previous) = self.owner.upgrade() {
            self.clear(&previous);
        }
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        let message = format!("{}: {name}", tr("Переместить в"));
        self.owner.set(Some(widget));
        widget.add_css_class("files-move-target");
        widget.update_property(&[gtk::accessible::Property::Description(&message)]);
        widget.announce(&message, gtk::AccessibleAnnouncementPriority::Medium);
        self.hint(Some(&message));
        note("target.hint-shown");
    }
    fn clear(&self, widget: &gtk::Widget) {
        if self.owner.upgrade().as_ref() == Some(widget) {
            self.owner.set(None);
            widget.remove_css_class("files-move-target");
            widget.reset_property(gtk::AccessibleProperty::Description);
            self.hint(None);
            note("target.hint-cleared");
        }
    }
}

pub fn move_source(widget: &impl IsA<gtk::Widget>, files: impl Fn() -> Vec<gio::File> + 'static) {
    source_with_offer(
        widget,
        files,
        |files| {
            // GIO may expose a filesystem path for a non-native GVfs URI.
            // Retain its old external offer without authorizing a local move.
            if files.iter().any(|f| !f.is_native()) {
                return Some((file_clipboard::file_offer(files), None));
            }
            let selection =
                MoveSelection::new(files.iter().map(|f| f.path()).collect::<Option<_>>()?)?;
            let hint = gtk::Label::new(None);
            hint.add_css_class("files-drag-hint");
            hint.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            hint.set_max_width_chars(40);
            let payload = Rc::new(Payload {
                files: Arc::new(selection),
                hint: hint.clone(),
                owner: glib::WeakRef::new(),
                claimed: Cell::new(false),
            });
            payload.hint(None);
            Some((
                gdk::ContentProvider::new_union(&[
                    gdk::ContentProvider::for_value(&LocalDrag(payload).to_value()),
                    file_clipboard::file_offer(files),
                ]),
                Some(hint),
            ))
        },
        |_, _| {},
    );
}

fn local(drop: &gdk::Drop) -> Option<LocalDrag> {
    let Some(drag) = drop.drag() else {
        note("target.no-local-drag");
        return None;
    };
    let Ok(value) = drag.content().value(LocalDrag::static_type()) else {
        note("target.no-private-value");
        return None;
    };
    value.get().ok()
}

fn wants_move(controller: &gtk::DropTargetAsync, drop: &gdk::Drop) -> bool {
    // DND events may carry no modifiers. GDK exposes the effective modifier
    // state on the seat's keyboard, not on the pointing device.
    let mods = controller.current_event_state()
        | drop
            .device()
            .seat()
            .keyboard()
            .map_or_else(gdk::ModifierType::empty, |k| k.modifier_state());
    !mods.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK)
}

pub fn move_target<T: 'static>(
    widget: &impl IsA<gtk::Widget>,
    resolve: impl Fn() -> Option<(PathBuf, T)> + 'static,
    submit: impl Fn(T, io::Result<(PathBuf, Vec<PathBuf>)>) -> bool + 'static,
) -> Rc<dyn Fn()> {
    let widget = widget.upcast_ref::<gtk::Widget>();
    let target = gtk::DropTargetAsync::new(
        Some(gdk::ContentFormats::for_type(LocalDrag::static_type())),
        gdk::DragAction::COPY,
    );
    let resolve = Rc::new(resolve);
    let submit = Rc::new(submit);
    let hovered = Rc::new(RefCell::new(None::<(PathBuf, LocalDrag)>));
    let clear: Rc<dyn Fn()> = {
        let hovered = hovered.clone();
        let weak = widget.downgrade();
        Rc::new(move || {
            if let Some((_, drag)) = hovered.borrow_mut().take()
                && let Some(widget) = weak.upgrade()
            {
                drag.0.clear(&widget);
            }
        })
    };
    target.connect_accept(|_, drop| {
        let accepted = local(drop).is_some();
        note(if accepted {
            "target.accept-private"
        } else {
            "target.reject-private"
        });
        accepted
    });
    let motion = {
        let hovered = hovered.clone();
        let clear = clear.clone();
        let resolve = resolve.clone();
        move |controller: &gtk::DropTargetAsync, drop: &gdk::Drop, _: f64, _: f64| {
            if check(wants_move(controller, drop), "target.modifiers-denied")
                && let (Some((path, _)), Some(drag), Some(widget)) = (
                    resolve().or_else(|| {
                        note("target.not-a-ready-folder");
                        None
                    }),
                    local(drop),
                    controller.widget(),
                )
                && check(!drag.0.claimed.get(), "target.already-claimed")
                && check(drag.0.files.allows(&path), "target.selection-denied")
            {
                if !hovered
                    .borrow()
                    .as_ref()
                    .is_some_and(|(p, d)| p == &path && Rc::ptr_eq(&d.0, &drag.0))
                {
                    clear();
                    drag.0.show(&widget, &path);
                    hovered.replace(Some((path, drag)));
                }
                gdk::DragAction::COPY
            } else {
                clear();
                gdk::DragAction::empty()
            }
        }
    };
    let enter = motion.clone();
    target.connect_drag_enter(move |c, d, x, y| {
        note("target.enter");
        enter(c, d, x, y)
    });
    target.connect_drag_motion(motion);
    let leave = clear.clone();
    target.connect_drag_leave(move |_, _| leave());
    let on_unmap = clear.clone();
    widget.connect_unmap(move |_| on_unmap());
    let on_drop = clear.clone();
    target.connect_drop(move |controller, drop, _, _| {
        note("target.drop");
        let hovered = hovered.borrow().clone();
        on_drop();
        let (Some((hover_path, previous)), Some((path, _)), Some(drag)) =
            (hovered, resolve(), local(drop))
        else {
            return false;
        };
        if !Rc::ptr_eq(&drag.0, &previous.0)
            || path != hover_path
            || !wants_move(controller, drop)
            || !drag.0.files.allows(&path)
            || drag.0.claimed.replace(true)
        {
            return false;
        }
        let files = drag.0.files.clone();
        let requested = path.clone();
        let drop = drop.clone();
        let resolve = resolve.clone();
        let submit = submit.clone();
        glib::spawn_future_local(async move {
            let checked = gio::spawn_blocking(move || files.check_destination(&requested)).await;
            let accepted = resolve().is_some_and(|(now, owner)| {
                now == path
                    && submit(
                        owner,
                        checked
                            .unwrap_or_else(|_| Err(io::Error::other("folder check interrupted")))
                            .map(|dir| (dir, drag.0.files.sources.clone())),
                    )
            });
            drop.finish(if accepted {
                gdk::DragAction::COPY
            } else {
                gdk::DragAction::empty()
            });
        });
        true
    });
    widget.add_controller(target);
    clear
}
