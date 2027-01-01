use crate::{
    display_values::{mem, pct},
    locale::{state, t},
    processes::{self, Process, ProcessSignal},
    table::{Table, selected_process},
    workbench::show_text,
};
use gtk::{gio, glib, prelude::*};
#[derive(Clone, Copy)]
pub enum Op {
    Details,
    OtherView,
    CopyPid,
    CopyPath,
    Nice,
    Affinity,
    Service,
    Gpu,
    CopyCommand,
    Folder,
    OpenFiles,
    Connections,
    Environment,
    Children,
    Pause,
    Resume,
    Terminate,
    Kill,
    Tree,
}
pub fn name(op: Op) -> &'static str {
    match op {
        Op::OtherView => t("В другом представлении", "Show in other view"),
        Op::Details => t("Свойства", "Properties"),
        Op::Gpu => t("Клиенты GPU и видеопамять", "GPU clients and memory"),
        Op::Service => t("Перейти к службе", "Go to service"),
        Op::CopyPath => t("Копировать путь", "Copy executable path"),
        Op::Nice => t("Изменить приоритет…", "Change priority…"),
        Op::Affinity => t("Привязка к CPU…", "CPU affinity…"),
        Op::CopyPid => t("Копировать PID", "Copy PID"),
        Op::CopyCommand => t("Копировать командную строку", "Copy command line"),
        Op::Folder => t("Открыть расположение", "Open file location"),
        Op::OpenFiles => t("Открытые файлы", "Open files"),
        Op::Connections => t("Соединения", "Connections"),
        Op::Environment => t(
            "Окружение (скрытые значения)",
            "Environment (values redacted)",
        ),
        Op::Children => t("Дочерние процессы", "Child processes"),
        Op::Pause => t("Приостановить…", "Suspend…"),
        Op::Resume => t("Возобновить…", "Resume…"),
        Op::Terminate => t("Завершить…", "End process…"),
        Op::Kill => t("Завершить принудительно…", "Force quit…"),
        Op::Tree => t("Завершить дерево…", "End process tree…"),
    }
}
pub fn available(op: Op, p: &Process) -> bool {
    match op {
        Op::Pause => p.can_terminate && p.state != "Остановлен",
        Op::Resume => p.can_terminate && p.state == "Остановлен",
        Op::Terminate | Op::Kill | Op::Tree => p.can_terminate,
        Op::CopyCommand | Op::Environment | Op::Gpu => p.own,
        Op::Service => p.service.is_some(),
        Op::Nice | Op::Affinity => p.can_terminate && processes::is_managed(p.identity),
        _ => true,
    }
}
pub fn invoke(win: &gtk::ApplicationWindow, p: &Process, op: Op) {
    invoke_with_count(win, p, op, 1)
}
pub(super) fn invoke_with_count(
    win: &gtk::ApplicationWindow,
    p: &Process,
    op: Op,
    group_count: usize,
) {
    if !available(op, p) {
        return;
    }
    let w = win.clone();
    let p = p.clone();
    glib::spawn_future_local(async move {
        let id = p.identity;
        let title = name(op);
        let err = |e: String| show_text(&w, t("Действие не выполнено", "Action failed"), &e);
        match op {
            Op::OtherView => {
                if matches!(
                    gio::spawn_blocking(move || processes::same_identity(id)).await,
                    Ok(true)
                ) {
                    gio::prelude::ActionGroupExt::activate_action(
                        &w,
                        "show-related-row",
                        Some(&(id.pid, id.start_time).to_variant()),
                    );
                } else {
                    err(t("Процесс завершился", "The process has exited").into());
                }
            }
            Op::Gpu => match gio::spawn_blocking(move || processes::gpu_details(id)).await {
                Ok(Ok(text)) => show_text(&w, title, &text),
                Ok(Err(e)) => err(e.to_string()),
                Err(_) => err(t("Данные GPU недоступны", "GPU details unavailable").into()),
            },
            Op::Service => {
                match gio::spawn_blocking(move || processes::confirmed_service(id)).await {
                    Ok(Ok(s)) => gio::prelude::ActionGroupExt::activate_action(
                        &w,
                        "related-service",
                        Some(&(s.system, s.unit).to_variant()),
                    ),
                    Ok(Err(e)) => err(e.to_string()),
                    Err(_) => {
                        err(t("Не удалось определить службу", "Unable to identify service").into())
                    }
                }
            }
            Op::Nice | Op::Affinity => {
                match gio::spawn_blocking(move || processes::managed_policy(id)).await {
                    Ok(Ok((nice, mask))) => policy::show(&w, &p, op, nice, &mask),
                    Ok(Err(e)) => err(e.to_string()),
                    Err(_) => err(t("Задача недоступна", "Task unavailable").into()),
                }
            }
            Op::CopyPath => match gio::spawn_blocking(move || processes::executable(id)).await {
                Ok(Ok(path)) => match path.to_str() {
                    Some(s) => w.clipboard().set_text(s),
                    None => err(t(
                        "Путь нельзя представить текстом UTF-8",
                        "Path cannot be represented as UTF-8 text",
                    )
                    .into()),
                },
                Ok(Err(e)) => err(e.to_string()),
                Err(_) => err(t("Путь недоступен", "Path unavailable").into()),
            },
            Op::CopyPid => match gio::spawn_blocking(move || processes::same_identity(id)).await {
                Ok(true) => w.clipboard().set_text(&id.pid.to_string()),
                _ => err(t("Процесс завершился", "Process exited").into()),
            },
            Op::Details | Op::CopyCommand | Op::Folder => {
                let details = gio::spawn_blocking(move || processes::properties(id)).await;
                let d = match details {
                    Ok(Ok(d)) => d,
                    Ok(Err(e)) => {
                        err(e.to_string());
                        return;
                    }
                    Err(_) => return,
                };
                match op {
                    Op::CopyCommand => {
                        if d.argv.is_empty() {
                            err(t(
                                "Полная команда в UTF-8 недоступна: процесс завершился, доступ ограничен или превышен лимит чтения.",
                                "A complete UTF-8 command is unavailable: the process exited, access is restricted, or the read limit was reached.",
                            )
                            .into());
                        } else {
                            let shell = d
                                .argv
                                .iter()
                                .map(|arg| glib::shell_quote(arg).to_string_lossy().into_owned())
                                .collect::<Vec<_>>()
                                .join(" ");
                            w.clipboard().set_text(&shell);
                        }
                    }
                    Op::Folder => {
                        let found =
                            gio::spawn_blocking(move || processes::executable_on_disk(id)).await;
                        let path = match found {
                            Ok(Ok(path)) => path,
                            _ => {
                                err(t(
                                    "Исполняемый файл удалён, заменён или недоступен.",
                                    "The executable was deleted, replaced or is not accessible.",
                                )
                                .into());
                                return;
                            }
                        };
                        let uri = gio::File::for_path(&path).uri().to_string();
                        let result = async {
                            let bus = gio::bus_get_future(gio::BusType::Session).await?;
                            bus.call_future(
                                Some("org.freedesktop.FileManager1"),
                                "/org/freedesktop/FileManager1",
                                "org.freedesktop.FileManager1",
                                "ShowItems",
                                Some(&(vec![uri], "").to_variant()),
                                None,
                                gio::DBusCallFlags::NONE,
                                3500,
                            )
                            .await
                        }
                        .await;
                        if let Err(e) = result {
                            err(format!(
                                "{}: {}\n{}",
                                t(
                                    "Файловый менеджер не выделил файл",
                                    "The file manager could not select the file"
                                ),
                                e,
                                path.display()
                            ));
                        }
                    }
                    _ => {
                        let text = format!(
                            "PID {}   PPID {}\n{}  ·  {}\nCPU {}   RAM {}   VM {}\n{} {}   Nice {}   FD {}\nCPU affinity: {}\n{}: {} s\n{}: {}\nCgroup: {}",
                            p.identity.pid,
                            p.parent,
                            p.user,
                            state(p.state),
                            pct(p.cpu),
                            mem(p.rss_kib),
                            mem(p.vm_kib),
                            t("Потоки", "Threads"),
                            p.threads,
                            p.nice,
                            d.fds.map(|v| v.to_string()).unwrap_or_else(|| "—".into()),
                            d.cpu_allowed.unwrap_or_else(|| "—".into()),
                            t("Время работы", "Elapsed"),
                            d.elapsed_seconds
                                .map(|v| v.to_string())
                                .unwrap_or_else(|| "—".into()),
                            t("Путь", "Path"),
                            d.executable
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|| "—".into()),
                            d.cgroup.unwrap_or_else(|| "—".into())
                        );
                        let note = if processes::is_managed(id) {
                            t(
                                "Меню позволяет изменить nice и привязку к CPU главного потока этой задачи.",
                                "The menu can change this task’s main-thread nice value and CPU affinity.",
                            )
                        } else {
                            t(
                                "Для этого процесса планирование доступно только при запуске. Для безопасного изменения на ходу запустите задачу из этого экземпляра диспетчера: Linux применяет nice и привязку к CPU по номеру потока, который может быть использован повторно.",
                                "For this process, scheduling can only be set at launch. To change it safely while running, start the task from this instance of Task Manager: Linux changes nice and CPU affinity by a reusable thread ID.",
                            )
                        };
                        properties_ui::show(&w, &p, &format!("{text}\n\n{note}"));
                    }
                }
            }
            Op::OpenFiles | Op::Connections | Op::Environment | Op::Children => {
                let result = gio::spawn_blocking(move || match op {
                    Op::OpenFiles => processes::open_files(id),
                    Op::Connections => processes::connections(id),
                    Op::Environment => processes::environment_summary(id),
                    _ => {
                        let rows = processes::snapshot()?;
                        if !rows.iter().any(|p| p.identity == id) {
                            return Err(std::io::Error::from(std::io::ErrorKind::NotFound));
                        }
                        Ok(rows
                            .iter()
                            .filter(|p| p.parent == id.pid)
                            .map(|p| format!("{}  ·  PID {}", p.name, p.identity.pid))
                            .collect())
                    }
                })
                .await;
                match result {
                    Ok(Ok(data)) => show_text(
                        &w,
                        &format!("{title} · PID {}", id.pid),
                        &if data.is_empty() {
                            t("Записей нет.", "No entries.").to_owned()
                        } else {
                            data.join("\n")
                        },
                    ),
                    Ok(Err(e)) => err(e.to_string()),
                    Err(_) => {}
                }
            }
            Op::Tree => {
                let targets = match gio::spawn_blocking(move || {
                    processes::tree_targets(id, &processes::snapshot()?)
                })
                .await
                {
                    Ok(Ok(t)) => t,
                    Ok(Err(e)) => {
                        err(e.to_string());
                        return;
                    }
                    Err(_) => return,
                };
                let msg = format!(
                    "{} · PID {}\n{}: {}. {}",
                    p.name,
                    id.pid,
                    t("Процессов в дереве", "Processes in the tree"),
                    targets.len(),
                    t(
                        "Несохранённые данные могут быть потеряны.",
                        "Unsaved work may be lost."
                    )
                );
                if !confirm(&w, title, &msg).await {
                    return;
                }
                match gio::spawn_blocking(move || processes::terminate_tree(id, &targets)).await {
                    Ok(Ok(r)) => show_text(
                        &w,
                        title,
                        &format!(
                            "{}: {}. {}: {}.",
                            t("Сигнал отправлен", "Signalled"),
                            r.sent,
                            t("Пропущено", "Skipped"),
                            r.skipped
                        ),
                    ),
                    Ok(Err(e)) => err(e.to_string()),
                    Err(_) => {}
                }
            }
            _ => {
                let hint = match op {
                    Op::Resume => t(
                        "Процесс продолжит выполнение.",
                        "The process will continue.",
                    ),
                    Op::Pause => t(
                        "Приложение перестанет отвечать до возобновления.",
                        "The application will not respond until resumed.",
                    ),
                    _ => t(
                        "Несохранённые данные могут быть потеряны.",
                        "Unsaved work may be lost.",
                    ),
                };
                let detail = if matches!(op, Op::Terminate) {
                    format!("{}\n{hint}", end_target_detail(&p, group_count))
                } else {
                    format!("{} · PID {}\n{hint}", p.name, id.pid)
                };
                if !confirm(&w, title, &detail).await {
                    return;
                }
                let cmd = match op {
                    Op::Pause => ProcessSignal::Stop,
                    Op::Resume => ProcessSignal::Continue,
                    Op::Terminate => ProcessSignal::Terminate,
                    _ => ProcessSignal::Kill,
                };
                if let Ok(Err(e)) = gio::spawn_blocking(move || match cmd {
                    ProcessSignal::Terminate => processes::terminate(id, false),
                    ProcessSignal::Kill => processes::terminate(id, true),
                    _ => processes::signal(id, cmd),
                })
                .await
                {
                    err(e.to_string());
                }
            }
        }
    });
}
async fn confirm(w: &gtk::ApplicationWindow, title: &str, detail: &str) -> bool {
    let ask = gtk::AlertDialog::builder()
        .modal(true)
        .message(title)
        .detail(detail)
        .build();
    ask.set_buttons(&[t("Отмена", "Cancel"), t("Подтвердить", "Confirm")]);
    ask.set_cancel_button(0);
    ask.set_default_button(0);
    ask.choose_future(Some(w)).await == Ok(1)
}
fn end_target_detail(p: &Process, group_count: usize) -> String {
    let extra = if group_count > 1 {
        format!(
            "{} {group_count}. {}",
            t("Показано в группе:", "Displayed in group:"),
            t(
                "Цель: 1 процесс. Остальным участникам сигнал не отправляется.",
                "Target: 1 process. Other members will not be signalled."
            )
        )
    } else {
        t("Цель: 1 процесс.", "Target: 1 process.").to_owned()
    };
    format!("{} · PID {}\n{extra}", p.name, p.identity.pid)
}

/// A grouped projection isn't necessarily a process tree. Never turn its root
/// into a bulk operation; tree termination has its own explicit preview.
pub fn end_button(window: &gtk::ApplicationWindow, table: &Table) -> gtk::Button {
    let b = gtk::Button::with_label(t("Завершить задачу", "End task"));
    b.set_sensitive(false);
    let bind = |b: &gtk::Button, s: &gtk::MultiSelection| {
        let row = crate::table::selected_row(s);
        let reason = match &row {
            Some(r) if r.process.can_terminate => end_target_detail(&r.process, r.members),
            Some(_) => t(
                "Процесс защищён или нет прав на отправку сигнала.",
                "Protected process or insufficient permission to signal.",
            )
            .to_owned(),
            None => t("Выберите один процесс.", "Select one process.").to_owned(),
        };
        b.set_sensitive(row.is_some_and(|r| available(Op::Terminate, &r.process)));
        b.set_tooltip_text(Some(&reason));
        b.update_property(&[gtk::accessible::Property::Description(&reason)]);
    };
    bind(&b, &table.selection);
    let weak = b.downgrade();
    table.selection.connect_selection_changed(move |s, _, _| {
        if let Some(b) = weak.upgrade() {
            bind(&b, s)
        }
    });
    let w = window.downgrade();
    let sel = table.selection.downgrade();
    b.connect_clicked(move |_| {
        if let Some(w) = w.upgrade()
            && let Some(s) = sel.upgrade()
            && let Some(row) = crate::table::selected_row(&s)
        {
            invoke_with_count(&w, &row.process, Op::Terminate, row.members);
        }
    });
    b
}
pub fn footer(window: &gtk::ApplicationWindow, table: &Table) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    b.add_css_class("actions");
    let status = gtk::Label::builder()
        .xalign(0.)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .label(t("Выберите процесс", "Select a process"))
        .build();
    b.append(&status);
    let expand = gtk::Button::with_label(t("Группа", "Group"));
    expand.set_tooltip_text(Some(t(
        "Развернуть или свернуть группу",
        "Expand or collapse group",
    )));
    expand.set_sensitive(false);
    let tab = table.clone();
    expand.connect_clicked(move |_| {
        tab.toggle_group();
    });
    b.append(&expand);
    let menu = gtk::MenuButton::builder()
        .label(t("Действия", "Actions"))
        .build();
    menu.set_sensitive(false);
    b.append(&menu);
    let buttons = crate::menu::items(window, &table.selection);
    menu.set_popover(Some(&buttons));
    let tab = table.downgrade();
    let weak = window.downgrade();
    table.view.connect_activate(move |_, idx| {
        let Some(tab) = tab.upgrade() else { return };
        tab.selection.select_item(idx, true);
        if !tab.toggle_group()
            && let Some(p) = selected_process(&tab.selection)
            && let Some(w) = weak.upgrade()
        {
            invoke(&w, &p, Op::Details);
        }
    });
    let status = status.downgrade();
    let exp = expand.downgrade();
    let menu = menu.downgrade();
    table.selection.connect_selection_changed(move |s, _, _| {
        let row = crate::table::selected_row(s);
        if let Some(m) = menu.upgrade() {
            m.set_sensitive(row.is_some());
        }
        if let Some(e) = exp.upgrade() {
            e.set_sensitive(row.as_ref().is_some_and(|r| r.members > 1 && !r.nested));
        }
        if let Some(l) = status.upgrade() {
            l.set_text(&row.map_or_else(
                || {
                    let n = s.selection().size();
                    if n > 1 {
                        format!(
                            "{}: {n}",
                            t("Выбрано процессов и групп", "Selected processes and groups")
                        )
                    } else {
                        t("Выберите процесс", "Select a process").into()
                    }
                },
                |r| {
                    format!(
                        "{} · PID {}{}",
                        r.process.name,
                        r.process.identity.pid,
                        if r.process.can_terminate {
                            ""
                        } else {
                            t(" · Только просмотр", " · Read only")
                        }
                    )
                },
            ));
        }
    });
    b
}

#[path = "actions_policy.rs"]
mod policy;

/// Display exactly the already validated target argv. Cancellation never reaches the launcher.
pub(crate) async fn confirm_elevated(
    w: &gtk::ApplicationWindow,
    target: &[std::ffi::OsString],
) -> bool {
    let title = t("Запуск от имени администратора", "Run as administrator");
    let display = target
        .iter()
        .map(|a| glib::shell_quote(a).to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    let dialog=gtk::AlertDialog::builder().modal(true).message(title).detail(format!("{}\n\n{display}",t("Эта программа и её аргументы будут переданы системному агенту авторизации для запуска от root. Проверьте программу и каждый аргумент.","This program and its arguments will be submitted to the system authorization agent to run as root. Verify the program and every argument."))).build();
    dialog.set_buttons(&[
        t("Отмена", "Cancel"),
        t("Запросить авторизацию", "Request authorization"),
    ]);
    dialog.set_default_button(0);
    dialog.set_cancel_button(0);
    dialog.choose_future(Some(w)).await == Ok(1)
}

#[cfg(test)]
mod end_tests {
    use super::*;
    #[test]
    fn top_action_describes_exactly_one_root_not_an_implicit_group_kill() {
        let p = crate::table::stress::fixture(18);
        let text = end_target_detail(&p, 5);
        assert!(text.contains("PID 18") && text.contains('5') && text.contains('1'));
    }
    #[test]
    fn suspend_and_resume_follow_observed_state_not_sampler_pause() {
        let mut p = crate::table::stress::fixture(18);
        p.can_terminate = true;
        assert!(available(Op::Pause, &p) && !available(Op::Resume, &p));
        p.state = "Остановлен";
        assert!(available(Op::Resume, &p) && !available(Op::Pause, &p));
        p.can_terminate = false;
        assert!(!available(Op::Resume, &p));
    }
}

#[path = "actions_properties.rs"]
mod properties_ui;
