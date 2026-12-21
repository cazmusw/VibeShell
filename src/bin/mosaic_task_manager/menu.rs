use crate::{
    actions::{confirm_termination, details},
    processes::{self, Process},
};
use gtk::{gio, glib, prelude::*};

pub fn install(label: &gtk::Label, item: &gtk::ListItem) {
    let click = gtk::GestureClick::new();
    click.set_button(3);
    let weak = item.downgrade();
    click.connect_pressed(move |gesture, _, x, y| {
        let Some(row) = weak.upgrade() else { return };
        let Some(obj) = row.item().and_downcast::<glib::BoxedAnyObject>() else {
            return;
        };
        let Some(cell) = gesture.widget() else { return };
        let Some(table) = cell
            .ancestor(gtk::ColumnView::static_type())
            .and_downcast::<gtk::ColumnView>()
        else {
            return;
        };
        let Some(window) = cell.root().and_downcast::<gtk::ApplicationWindow>() else {
            return;
        };
        let Some(point) =
            cell.compute_point(&table, &gtk::graphene::Point::new(x as f32, y as f32))
        else {
            return;
        };
        let p = obj.borrow::<Process>().clone();
        if let Some(model) = table.model() {
            model.select_item(row.position(), true);
        }
        gesture.set_state(gtk::EventSequenceState::Claimed);
        show(&table, &window, p, point.x() as i32, point.y() as i32);
    });
    label.add_controller(click);
}

#[derive(Clone, Copy)]
enum Action {
    Details,
    Copy,
    Folder,
    End(bool),
}

fn show(view: &gtk::ColumnView, window: &gtk::ApplicationWindow, p: Process, x: i32, y: i32) {
    let pop = gtk::Popover::builder()
        .has_arrow(false)
        .position(gtk::PositionType::Bottom)
        .build();
    pop.add_css_class("task-menu");
    pop.set_parent(view);
    pop.set_pointing_to(Some(&gtk::gdk::Rectangle::new(x, y, 1, 1)));
    let items = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let heading = gtk::Label::builder()
        .label(format!("{}  ·  {}", p.name, p.identity.pid))
        .max_width_chars(32)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .xalign(0.)
        .css_classes(["dim-label"])
        .build();
    items.append(&heading);
    let folder = processes::executable(p.identity)
        .ok()
        .and_then(|path| path.parent().map(|p| p.to_owned()));
    for (action, title, enabled) in [
        (Action::Details, "Сведения", true),
        (Action::Copy, "Копировать PID", true),
        (
            Action::Folder,
            "Открыть расположение файла",
            folder.is_some(),
        ),
        (Action::End(false), "Завершить…", p.can_terminate),
        (
            Action::End(true),
            "Завершить принудительно…",
            p.can_terminate,
        ),
    ] {
        if matches!(action, Action::End(false)) {
            items.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        }
        let button = gtk::Button::with_label(title);
        if let Some(label) = button.child().and_downcast::<gtk::Label>() {
            label.set_xalign(0.);
        }
        button.set_sensitive(enabled);
        let win = window.downgrade();
        let popup = pop.downgrade();
        let process = p.clone();
        let folder = folder.clone();
        button.connect_clicked(move |_| {
            if let Some(menu) = popup.upgrade() {
                menu.popdown();
            }
            let Some(win) = win.upgrade() else { return };
            match action {
                Action::Details => details(&win, &process),
                Action::Copy => win.clipboard().set_text(&process.identity.pid.to_string()),
                Action::Folder => {
                    if let Some(path) = folder.clone() {
                        glib::spawn_future_local(async move {
                            let uri = gio::File::for_path(path).uri();
                            if gio::AppInfo::launch_default_for_uri_future(
                                &uri,
                                None::<&gio::AppLaunchContext>,
                            )
                            .await
                            .is_err()
                            {
                                gtk::AlertDialog::builder()
                                    .message("Не удалось открыть папку")
                                    .build()
                                    .show(Some(&win));
                            }
                        });
                    }
                }
                Action::End(force) => {
                    glib::spawn_future_local(confirm_termination(win, process.clone(), force));
                }
            }
        });
        items.append(&button);
    }
    pop.set_child(Some(&items));
    pop.connect_closed(|menu| menu.unparent());
    pop.popup();
}
