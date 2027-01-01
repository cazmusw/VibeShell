use crate::{
    actions::{self, Op},
    table::{self, Row},
};
use gtk::{glib, prelude::*};
const OPS: [Op; 19] = [
    Op::Details,
    Op::OtherView,
    Op::Service,
    Op::Gpu,
    Op::CopyPid,
    Op::CopyPath,
    Op::CopyCommand,
    Op::Folder,
    Op::Children,
    Op::OpenFiles,
    Op::Connections,
    Op::Environment,
    Op::Nice,
    Op::Affinity,
    Op::Pause,
    Op::Resume,
    Op::Terminate,
    Op::Kill,
    Op::Tree,
];
pub fn items(win: &gtk::ApplicationWindow, sel: &gtk::MultiSelection) -> gtk::Popover {
    let pinned = std::rc::Rc::new(std::cell::RefCell::new(None::<Row>));
    let source = sel.downgrade();
    let target = pinned.clone();
    let pop = gtk::Popover::new();
    pop.connect_show(move |_| {
        *target.borrow_mut() = source.upgrade().and_then(|s| table::selected_row(&s));
    });
    pop.add_css_class("task-menu");
    let box_ = gtk::Box::new(gtk::Orientation::Vertical, 2);
    for op in OPS {
        let b = gtk::Button::with_label(actions::name(op));
        if let Some(lbl) = b.child().and_downcast::<gtk::Label>() {
            lbl.set_xalign(0.);
        }
        let w = win.downgrade();
        let target = pinned.clone();
        let p = pop.downgrade();
        b.connect_clicked(move |_| {
            if let Some(p) = p.upgrade() {
                p.popdown();
            }
            if let Some(w) = w.upgrade()
                && let Some(proc) = target.borrow().as_ref()
            {
                actions::invoke_with_count(&w, &proc.process, op, proc.members);
            }
        });
        let weak = b.downgrade();
        let s = sel.downgrade();
        pop.connect_show(move |_| {
            if let Some(b) = weak.upgrade() {
                b.set_sensitive(
                    s.upgrade()
                        .and_then(|s| table::selected_process(&s))
                        .is_some_and(|p| actions::available(op, &p)),
                );
            }
        });
        box_.append(&b);
    }
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .max_content_height(420)
        .propagate_natural_height(true)
        .child(&box_)
        .build();
    pop.set_child(Some(&scroll));
    pop
}
pub fn install(label: &gtk::Label, item: &gtk::ListItem) {
    let click = gtk::GestureClick::new();
    click.set_button(3);
    let weak = item.downgrade();
    click.connect_pressed(move |gesture, _, x, y| {
        let Some(row) = weak.upgrade() else { return };
        let Some(obj) = row.item().and_downcast::<glib::BoxedAnyObject>() else {
            return;
        };
        let _ = obj.borrow::<Row>();
        let Some(cell) = gesture.widget() else { return };
        let Some(view) = cell
            .ancestor(gtk::ColumnView::static_type())
            .and_downcast::<gtk::ColumnView>()
        else {
            return;
        };
        let Some(win) = cell.root().and_downcast::<gtk::ApplicationWindow>() else {
            return;
        };
        let Some(point) = cell.compute_point(&view, &gtk::graphene::Point::new(x as f32, y as f32))
        else {
            return;
        };
        let Some(s) = view.model().and_downcast::<gtk::MultiSelection>() else {
            return;
        };
        s.select_item(row.position(), true);
        gesture.set_state(gtk::EventSequenceState::Claimed);
        let pop = items(&win, &s);
        pop.set_parent(&view);
        pop.set_pointing_to(Some(&gtk::gdk::Rectangle::new(
            point.x() as i32,
            point.y() as i32,
            1,
            1,
        )));
        pop.connect_closed(|p| p.unparent());
        pop.popup();
    });
    label.add_controller(click);
}
