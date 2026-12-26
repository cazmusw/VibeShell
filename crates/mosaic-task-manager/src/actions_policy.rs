use super::{Op, Process, confirm, name, processes, show_text, t};
use gtk::{gio, glib, prelude::*};
pub(super) fn show(win: &gtk::ApplicationWindow, p: &Process, op: Op, level: i32, mask: &str) {
    let title = name(op);
    let dialog = gtk::Window::builder()
        .transient_for(win)
        .modal(true)
        .title(title)
        .default_width(430)
        .build();
    dialog.add_css_class("mosaic-surface");
    let area = gtk::Box::new(gtk::Orientation::Vertical, 8);
    area.set_margin_top(16);
    area.set_margin_bottom(16);
    area.set_margin_start(16);
    area.set_margin_end(16);
    let target = format!("{} · PID {}", p.name, p.identity.pid);
    area.append(&crate::workbench::caption(&target));
    area.append(&crate::workbench::caption(t(
        "Изменяется только главный поток. Остальные потоки сохранят свои значения.",
        "Only the main thread changes; other threads keep their values.",
    )));
    let value = gtk::Entry::new();
    let (label, initial) = if matches!(op, Op::Nice) {
        (
            t("Nice (от −20 до 19)", "Nice (−20 to 19)"),
            level.to_string(),
        )
    } else {
        (
            t(
                "Логические CPU (например 0,2-3)",
                "Logical CPUs (e.g. 0,2-3)",
            ),
            mask.to_owned(),
        )
    };
    value.set_text(&initial);
    value.update_property(&[gtk::accessible::Property::Label(label)]);
    area.append(&crate::workbench::caption(label));
    area.append(&value);
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bar.set_halign(gtk::Align::End);
    let cancel = gtk::Button::with_label(t("Отмена", "Cancel"));
    let apply = gtk::Button::with_label(t("Продолжить…", "Continue…"));
    bar.append(&cancel);
    bar.append(&apply);
    area.append(&bar);
    dialog.set_child(Some(&area));
    let wd = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = wd.upgrade() {
            d.close()
        }
    });
    let wd = dialog.downgrade();
    let window = win.downgrade();
    let id = p.identity;
    apply.connect_clicked(move |_| {
        let (Some(d), Some(w)) = (wd.upgrade(), window.upgrade()) else {
            return;
        };
        let text = value.text().trim().to_owned();
        let nice = if matches!(op, Op::Nice) {
            match text.parse::<i32>() {
                Ok(n) if (-20..=19).contains(&n) => Some(n),
                _ => {
                    show_text(
                        &w,
                        title,
                        t(
                            "Введите целое число от −20 до 19.",
                            "Enter an integer from −20 to 19.",
                        ),
                    );
                    return;
                }
            }
        } else {
            None
        };
        if text.is_empty() {
            show_text(
                &w,
                title,
                t("Укажите непустой список CPU.", "Enter a nonempty CPU list."),
            );
            return;
        }
        d.close();
        let detail = format!("{target}\n{label}: {initial} → {text}");
        glib::spawn_future_local(async move {
            if !confirm(&w, title, &detail).await {
                return;
            }
            match gio::spawn_blocking(move || {
                processes::set_managed_policy(id, nice, nice.is_none().then_some(text.as_str()))
            })
            .await
            {
                Ok(Ok(())) => {}
                Ok(Err(e)) => show_text(
                    &w,
                    t("Изменение не выполнено", "Change failed"),
                    &e.to_string(),
                ),
                Err(_) => show_text(&w, title, t("Операция прервана", "Operation interrupted")),
            }
        });
    });
    dialog.present();
}
#[cfg(test)]
#[path = "actions_policy_gui_tests.rs"]
mod gui_tests;
