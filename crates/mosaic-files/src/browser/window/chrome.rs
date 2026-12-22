use crate::{locale::tr, tab::icon_button};
use gtk::{gdk, glib, prelude::*};

pub(super) fn notebook() -> (gtk::Notebook, gtk::WindowHandle) {
    let notebook = gtk::Notebook::builder()
        .show_border(false)
        .scrollable(true)
        .hexpand(true)
        .vexpand(true)
        .build();
    notebook.add_css_class("files-tabs");
    // Keep a native move target before the first tab, even when tabs overflow.
    let left = gtk::WindowHandle::new();
    left.set_cursor_from_name(Some("grab"));
    let grip = gtk::DrawingArea::builder().content_width(26).build();
    grip.set_draw_func(|_, ctx, w, h| {
        ctx.set_source_rgba(0.78, 0.84, 0.94, 0.7);
        for x in [-2.5, 2.5] {
            for y in [-5., 0., 5.] {
                ctx.arc(
                    f64::from(w) / 2. + x,
                    f64::from(h) / 2. + y,
                    1.15,
                    0.,
                    std::f64::consts::TAU,
                );
                let _ = ctx.fill();
            }
        }
    });
    left.set_child(Some(&grip));
    notebook.set_action_widget(&left, gtk::PackType::Start);
    let handle = gtk::WindowHandle::new();
    let controls = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_size_request(62, -1);
    spacer.set_hexpand(true);
    controls.append(&spacer);
    controls.append(&gtk::WindowControls::new(gtk::PackType::End));
    handle.set_child(Some(&controls));
    notebook.set_action_widget(&handle, gtk::PackType::End);
    (notebook, handle)
}

pub(super) fn bind_add_tab(notebook: &gtk::Notebook) -> glib::WeakRef<gtk::Button> {
    // The last label owns the add button, including after a drag or tab close.
    let plus = icon_button("list-add-symbolic", tr("Новая вкладка (Ctrl+T)"));
    plus.add_css_class("flat");
    plus.add_css_class("files-add-tab");
    plus.set_action_name(Some("win.new-tab"));
    let add_button = plus.downgrade();
    let move_plus = move |book: &gtk::Notebook, _: &gtk::Widget, _: u32| {
        let last = book
            .nth_page(None)
            .and_then(|page| book.tab_label(&page))
            .and_downcast::<gtk::Box>();
        let old = plus.parent().and_downcast::<gtk::Box>();
        if old == last {
            return;
        }
        if let Some(old) = old {
            old.remove(&plus);
        }
        if let Some(last) = last {
            last.append(&plus);
        }
    };
    notebook.connect_page_added(move_plus.clone());
    notebook.connect_page_removed(move_plus.clone());
    notebook.connect_page_reordered(move_plus);
    add_button
}

pub(super) fn frame(
    notebook: &gtk::Notebook,
    handle: gtk::WindowHandle,
    add_button: glib::WeakRef<gtk::Button>,
) -> gtk::Overlay {
    // Only use the inside padding. GTK owns the outer resize border.
    let frame = gtk::Overlay::new();
    frame.set_child(Some(notebook));
    // GtkNotebook gives unused width to its tab strip, not the end action.
    // Recompute the native drag target whenever the tab layout changes.
    let title_drag = gtk::WindowHandle::new();
    frame.add_overlay(&title_drag);
    frame.connect_get_child_position(move |frame, child| {
        if child != &title_drag {
            return None;
        }
        let empty = gdk::Rectangle::new(0, 0, 0, 0);
        let Some(add) = add_button.upgrade().filter(|button| button.is_mapped()) else {
            return Some(empty);
        };
        let (Some(button), Some(end)) = (add.compute_bounds(frame), handle.compute_bounds(frame))
        else {
            return Some(empty);
        };
        let x = (button.x() + button.width()).ceil() as i32;
        Some(gdk::Rectangle::new(
            x,
            0,
            (end.x() as i32 - x).max(0),
            (end.y() + end.height()) as i32,
        ))
    });
    let edge = gtk::WindowHandle::new();
    edge.set_halign(gtk::Align::Start);
    edge.set_size_request(6, -1);
    edge.set_cursor_from_name(Some("grab"));
    frame.add_overlay(&edge);
    frame
}
