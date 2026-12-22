use crate::{
    display_values::{mem, pct},
    processes::{self, Process},
    table::{Table, selected_process},
};
use gtk::{gio, glib, pango, prelude::*};

pub(super) fn footer(window: &gtk::ApplicationWindow, table: &Table) -> gtk::Box {
    let selection = &table.selection;
    let view = &table.view;
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    footer.add_css_class("actions");
    let status = gtk::Label::builder()
        .label("Выберите процесс")
        .xalign(0.)
        .ellipsize(pango::EllipsizeMode::End)
        .hexpand(true)
        .build();
    status.add_css_class("dim-label");
    footer.append(&status);
    let info = gtk::Button::with_label("Сведения");
    info.set_sensitive(false);
    info.connect_clicked({
        let weak = window.downgrade();
        let selection = selection.clone();
        move |_| {
            if let Some(window) = weak.upgrade()
                && let Some(p) = selected_process(&selection)
            {
                details(&window, &p);
            }
        }
    });
    view.connect_activate({
        let weak = window.downgrade();
        let selection = selection.clone();
        move |_, index| {
            selection.set_selected(index);
            if let Some(window) = weak.upgrade()
                && let Some(p) = selected_process(&selection)
            {
                details(&window, &p);
            }
        }
    });
    footer.append(&info);
    let terminate = gtk::Button::with_label("Завершить…");
    let kill = gtk::Button::with_label("Принудительно…");
    kill.add_css_class("danger");
    for (button, force) in [(&terminate, false), (&kill, true)] {
        button.set_sensitive(false);
        button.connect_clicked({
            let weak = window.downgrade();
            let selection = selection.clone();
            move |_| {
                if let Some(win) = weak.upgrade()
                    && let Some(p) = selected_process(&selection).filter(|p| p.can_terminate)
                {
                    glib::spawn_future_local(confirm_termination(win, p, force));
                }
            }
        });
        footer.append(button);
    }
    selection.connect_selected_item_notify(move |s| {
        let p = selected_process(s);
        let allowed = p.as_ref().is_some_and(|p| p.can_terminate);
        terminate.set_sensitive(allowed);
        kill.set_sensitive(allowed);
        info.set_sensitive(p.is_some());
        status.set_text(&p.map_or_else(
            || "Выберите процесс".into(),
            |p| {
                format!(
                    "{}  ·  PID {}{}",
                    p.name,
                    p.identity.pid,
                    if allowed {
                        ""
                    } else {
                        "  ·  Только просмотр"
                    }
                )
            },
        ));
    });
    footer
}

pub(super) fn details(window: &gtk::ApplicationWindow, p: &Process) {
    let exe = processes::executable(p.identity)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "Недоступно".into());
    let detail = format!(
        "PID {}   ·   Родительский PID {}\n{}   ·   {}\n\nЦП  {}      Память  {}\nПотоков  {}      Nice  {}\n\nИсполняемый файл\n{}",
        p.identity.pid,
        p.parent,
        p.user,
        p.state,
        pct(p.cpu),
        mem(p.rss_kib),
        p.threads,
        p.nice,
        exe
    );
    let dialog = gtk::AlertDialog::builder()
        .message(&p.name)
        .detail(detail)
        .modal(true)
        .build();
    dialog.set_buttons(&["Закрыть", "Копировать PID"]);
    dialog.set_cancel_button(0);
    dialog.set_default_button(0);
    let pid = p.identity.pid;
    let win = window.clone();
    glib::spawn_future_local(async move {
        if dialog.choose_future(Some(&win)).await == Ok(1) {
            win.clipboard().set_text(&pid.to_string());
        }
    });
}

pub(super) async fn confirm_termination(
    window: gtk::ApplicationWindow,
    process: Process,
    force: bool,
) {
    let dialog = gtk::AlertDialog::builder()
        .modal(true)
        .message(format!(
            "{} {} (PID {})?",
            if force {
                "Принудительно завершить"
            } else {
                "Завершить"
            },
            process.name,
            process.identity.pid
        ))
        .detail(if force {
            "Процесс остановится сразу. Несохранённые данные могут быть потеряны."
        } else {
            "Приложение получит запрос на завершение. Сохраните изменения перед закрытием."
        })
        .build();
    dialog.set_buttons(&[
        "Отмена",
        if force {
            "Завершить принудительно"
        } else {
            "Завершить"
        },
    ]);
    dialog.set_cancel_button(0);
    dialog.set_default_button(0);
    if dialog.choose_future(Some(&window)).await != Ok(1) {
        return;
    }

    let result = gio::spawn_blocking(move || processes::terminate(process.identity, force)).await;
    let error = match result {
        Ok(Ok(())) => return,
        Ok(Err(error)) => error.to_string(),
        Err(_) => "Не удалось выполнить запрос".to_owned(),
    };
    gtk::AlertDialog::builder()
        .modal(true)
        .message("Не удалось завершить процесс")
        .detail(error)
        .build()
        .show(Some(&window));
}
