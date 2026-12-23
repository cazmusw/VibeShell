use super::{actions, commands, shell::Window, tr};
use gtk::{gio, glib, prelude::*};
use mosaic_archive::backend::{self, Change};
use std::rc::Rc;
pub fn open(w: &Rc<Window>) {
    let Some(snapshot) = actions::identity(w) else {
        return;
    };
    let win = w.win.clone();
    let weak = Rc::downgrade(w);
    let dialog=gtk::AlertDialog::builder().message(commands::title("sync")).detail(tr("Выберите ПОЛНЫЙ набор для корня ZIP. Отсутствующие записи попадут в список удаления. До просмотра плана архив не изменится.","Choose the COMPLETE desired ZIP root. Entries absent from the source set will be listed for removal. No change is made until you review the plan.")).buttons([tr("Отмена","Cancel"),tr("Файлы…","Files…"),tr("Папки…","Folders…")]).cancel_button(0).default_button(0).build();
    glib::spawn_future_local(async move {
        let result = dialog.choose_future(Some(&win)).await;
        let picker = gtk::FileDialog::new();
        let ls = match result {
            Ok(1) => picker.open_multiple_future(Some(&win)).await,
            Ok(2) => picker.select_multiple_folders_future(Some(&win)).await,
            _ => return,
        };
        let Ok(ls) = ls else { return };
        let sources = ls
            .iter::<gio::File>()
            .flatten()
            .filter_map(|f| f.path())
            .collect::<Vec<_>>();
        if sources.is_empty() {
            return;
        }
        let Some(w) = weak.upgrade() else { return };
        let (path, inputs) = (snapshot.1.clone(), sources.clone());
        let parent = w.win.clone();
        let (tx, rx) = async_channel::bounded(1);
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let running = gtk::Window::builder()
            .title(tr("Построение плана", "Preparing plan"))
            .transient_for(&parent)
            .modal(true)
            .default_width(260)
            .build();
        running.add_css_class("mosaic-surface");
        let stop =
            gtk::Button::with_label(tr("Отменить предварительный просмотр", "Cancel preview"));
        running.set_child(Some(&stop));
        let screen = running.downgrade();
        let cc = cancel.clone();
        stop.connect_clicked(move |_| {
            cc.store(true, std::sync::atomic::Ordering::Release);
            if let Some(s) = screen.upgrade() {
                s.close();
            }
        });
        let cc = cancel.clone();
        running.connect_close_request(move |_| {
            cc.store(true, std::sync::atomic::Ordering::Release);
            glib::Propagation::Proceed
        });
        running.present();
        std::thread::spawn(move || {
            let _ = tx.send_blocking(backend::sync_plan(&path, &inputs, &cancel));
        });
        let result = rx.recv().await;
        running.close();
        let Ok(result) = result else { return };
        let plan = match result {
            Ok(p) => p,
            Err(e) => {
                w.notice(&e.to_string());
                return;
            }
        };
        let count = plan.added.len() + plan.replaced.len() + plan.removed.len();
        if count == 0 {
            w.notice(tr(
                "Наборы уже совпадают",
                "The source and archive already match",
            ));
            return;
        }
        let form = gtk::Window::builder()
            .title(commands::title("sync"))
            .transient_for(&parent)
            .modal(true)
            .default_width(660)
            .default_height(440)
            .build();
        form.add_css_class("mosaic-surface");
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let lines = gtk::TextView::builder()
            .editable(false)
            .cursor_visible(true)
            .monospace(true)
            .build();
        let mut report = format!("{}\n", snapshot.1.display());
        for (label, names) in [
            (tr("Добавить", "Add"), &plan.added),
            (tr("Заменить", "Replace"), &plan.replaced),
            (tr("Удалить", "Delete"), &plan.removed),
        ] {
            report.push_str(&format!("\n{label}: {}\n", names.len()));
            for n in names {
                report.push_str(&format!("{n:?}\n"));
            }
        }
        lines.buffer().set_text(&report);
        lines.update_property(&[gtk::accessible::Property::Label(tr(
            "Полный план изменений",
            "Complete change plan",
        ))]);
        body.append(
            &gtk::ScrolledWindow::builder()
                .child(&lines)
                .vexpand(true)
                .build(),
        );
        let apply = gtk::Button::with_label(tr(
            "Применить указанные изменения",
            "Apply the listed changes",
        ));
        let back = gtk::Button::with_label(tr("Отмена", "Cancel"));
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.append(&back);
        row.append(&apply);
        body.append(&row);
        form.set_child(Some(&body));
        let f = form.downgrade();
        back.connect_clicked(move |_| {
            if let Some(w) = f.upgrade() {
                w.close();
            }
        });
        let state = std::cell::RefCell::new(Some((snapshot, sources, plan)));
        let f = form.downgrade();
        apply.connect_clicked(move |_| {
            if let Some((snapshot, sources, confirmed)) = state.take() {
                if let Some(w) = weak.upgrade() {
                    actions::update(&w, snapshot, Change::Synchronize { sources, confirmed });
                }
                if let Some(win) = f.upgrade() {
                    win.close();
                }
            }
        });
        form.present();
        back.grab_focus();
    });
}
