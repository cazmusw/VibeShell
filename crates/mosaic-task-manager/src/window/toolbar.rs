use crate::{locale::t, workbench};
use gtk::{gio, glib, prelude::*};
pub(super) struct Toolbar {
    pub count: gtk::Label,
    pub speed: gtk::DropDown,
    pub pause: gtk::ToggleButton,
    pub refresh: gtk::Button,
}
impl Toolbar {
    pub(super) fn append_to(content: &gtk::Box, window: &gtk::ApplicationWindow) -> Self {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        row.add_css_class("task-instruments");
        let count = gtk::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        count.add_css_class("task-readout");
        row.append(&count);
        let speed = gtk::DropDown::from_strings(&[
            t("250 мс", "250 ms"),
            t("500 мс", "500 ms"),
            t("1 с", "1 s"),
            t("2 с", "2 s"),
            t("5 с", "5 s"),
            t("Вручную", "Manual"),
        ]);
        let name = t("Интервал измерений", "Sampling interval");
        speed.set_tooltip_text(Some(name));
        speed.update_property(&[gtk::accessible::Property::Label(name)]);
        row.append(&speed);
        let pause = gtk::ToggleButton::new();
        pause.set_icon_name("media-playback-pause-symbolic");
        let name = t("Приостановить измерения", "Pause monitoring");
        pause.set_tooltip_text(Some(name));
        pause.update_property(&[gtk::accessible::Property::Label(name)]);
        row.append(&pause);
        let refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
        let name = t("Обновить (F5)", "Refresh (F5)");
        refresh.set_tooltip_text(Some(name));
        refresh.update_property(&[gtk::accessible::Property::Label(name)]);
        row.append(&refresh);
        let run = gtk::Button::from_icon_name("list-add-symbolic");
        let name = t("Запустить новую задачу", "Run new task");
        run.set_tooltip_text(Some(name));
        run.update_property(&[gtk::accessible::Property::Label(name)]);
        let weak = window.downgrade();
        run.connect_clicked(move |_| {
            if let Some(win) = weak.upgrade() {
                launch_dialog(&win)
            }
        });
        row.append(&run);
        content.append(&row);
        Self {
            count,
            speed,
            pause,
            refresh,
        }
    }
}
fn launch_dialog(win: &gtk::ApplicationWindow) {
    let dialog = gtk::Window::builder()
        .transient_for(win)
        .modal(true)
        .title(t("Новая задача", "Run new task"))
        .default_width(430)
        .build();
    dialog.add_css_class("mosaic-surface");
    let area = gtk::Box::new(gtk::Orientation::Vertical, 8);
    dialog.set_child(Some(&area));
    area.set_spacing(8);
    area.set_margin_start(16);
    area.set_margin_end(16);
    area.set_margin_top(12);
    area.set_margin_bottom(12);
    area.append(&workbench::caption(t(
        "Команда и аргументы. Команда запускается напрямую, без оболочки.",
        "Program and arguments. The program runs directly, without a shell.",
    )));
    let cmd = gtk::Entry::builder()
        .placeholder_text("program --option \"two words\"")
        .activates_default(true)
        .build();
    cmd.update_property(&[gtk::accessible::Property::Label(t("Команда", "Command"))]);
    area.append(&cmd);
    let cwd = gtk::Entry::builder()
        .placeholder_text(t(
            "Рабочий каталог (необязательно)",
            "Working directory (optional)",
        ))
        .build();
    cwd.update_property(&[gtk::accessible::Property::Label(t(
        "Рабочий каталог",
        "Working directory",
    ))]);
    area.append(&cwd);
    let more = gtk::Expander::builder()
        .label(t("Параметры запуска", "Launch options"))
        .build();
    let options = gtk::Box::new(gtk::Orientation::Vertical, 6);
    more.set_child(Some(&options));
    let use_nice = gtk::CheckButton::with_label(t(
        "Задать nice только для новой задачи",
        "Set nice for the new task only",
    ));
    let nice = gtk::SpinButton::with_range(-20., 19., 1.);
    nice.set_sensitive(false);
    nice.set_value(0.);
    nice.update_property(&[gtk::accessible::Property::Label(t(
        "Значение nice",
        "Nice value",
    ))]);
    use_nice
        .bind_property("active", &nice, "sensitive")
        .sync_create()
        .build();
    options.append(&use_nice);
    options.append(&nice);
    let cpus = gtk::Entry::new();
    cpus.set_placeholder_text(Some(t(
        "Логические CPU: например 0,2-3",
        "Logical CPUs, e.g. 0,2-3",
    )));
    cpus.update_property(&[gtk::accessible::Property::Label(t(
        "Разрешённые CPU новой задачи",
        "Allowed CPUs for the new task",
    ))]);
    options.append(&cpus);
    let allowed = workbench::caption(t(
        "Пустое поле CPU: наследовать маску.",
        "Leave CPUs blank to inherit the current mask.",
    ));
    options.append(&allowed);
    area.append(&more);
    let elevated = gtk::CheckButton::with_label(t(
        "Запросить права администратора через Polkit",
        "Request administrator privileges through Polkit",
    ));
    elevated.set_tooltip_text(Some(t("Требуется абсолютный путь к установленной программе. Рабочий каталог и планирование не передаются.","Requires an absolute path to an installed executable. Working directory and scheduling options are not passed.")));
    let opts = more.downgrade();
    let dir_input = cwd.downgrade();
    elevated.connect_toggled(move |b| {
        if let Some(opts) = opts.upgrade() {
            opts.set_sensitive(!b.is_active());
        }
        if let Some(entry) = dir_input.upgrade() {
            entry.set_sensitive(!b.is_active());
        }
    });
    area.append(&elevated);
    let weak_hint = allowed.downgrade();
    glib::spawn_future_local(async move {
        let value = gio::spawn_blocking(crate::processes::allowed_cpus).await;
        if let (Ok(Ok(cpu)), Some(h)) = (value, weak_hint.upgrade()) {
            h.set_text(&format!("{}: {cpu}", t("Допустимые CPU", "Available CPUs")));
        }
    });

    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bar.set_halign(gtk::Align::End);
    let cancel = gtk::Button::with_label(t("Отмена", "Cancel"));
    let go = gtk::Button::with_label(t("Запустить", "Run"));
    go.add_css_class("suggested-action");
    bar.append(&cancel);
    bar.append(&go);
    area.append(&bar);
    dialog.set_default_widget(Some(&go));
    let wd = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = wd.upgrade() {
            d.close();
        }
    });
    let wd = dialog.downgrade();
    let weak = win.downgrade();
    let initial = cmd.clone();
    go.connect_clicked(move |_| {
        let Some(d) = wd.upgrade() else { return };
        let Ok(argv) = glib::shell_parse_argv(cmd.text().as_str()) else {
            if let Some(w) = weak.upgrade() {
                workbench::show_text(
                    &w,
                    t("Некорректная команда", "Invalid command"),
                    t(
                        "Проверьте кавычки и аргументы.",
                        "Check the quotation marks and arguments.",
                    ),
                );
            }
            return;
        };
        if argv.is_empty() {
            return;
        }
        if elevated.is_active() {
            if let Some(window) = weak.upgrade() {
                d.close();
                glib::spawn_future_local(elevated_launch(window, argv));
            }
            return;
        }
        let dir = cwd.text().trim().to_owned();
        if !dir.is_empty() && !std::path::Path::new(&dir).is_absolute() {
            if let Some(w) = weak.upgrade() {
                workbench::show_text(
                    &w,
                    t("Некорректный каталог", "Invalid directory"),
                    t("Укажите абсолютный путь.", "Enter an absolute path."),
                );
            }
            return;
        }
        let cpus = cpus.text().trim().to_owned();
        let nice = use_nice.is_active().then(|| nice.value_as_int());
        d.close();
        let weak = weak.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                crate::processes::launch_task(
                    &argv,
                    (!dir.is_empty()).then(|| std::path::Path::new(&dir)),
                    nice,
                    (!cpus.is_empty()).then_some(cpus.as_str()),
                )
            })
            .await;
            if let Ok(Err(e)) = result
                && let Some(w) = weak.upgrade()
            {
                workbench::show_text(
                    &w,
                    t("Не удалось запустить задачу", "Could not launch task"),
                    &e.to_string(),
                );
            }
        });
    });
    dialog.present();
    initial.grab_focus();
}

async fn elevated_launch(w: gtk::ApplicationWindow, argv: Vec<std::ffi::OsString>) {
    let title = t("Запуск от имени администратора", "Run as administrator");
    let argv = match gio::spawn_blocking(move || crate::processes::elevated_argv(&argv)).await {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            workbench::show_text(&w, title, &e.to_string());
            return;
        }
        Err(_) => {
            workbench::show_text(
                &w,
                title,
                t("Подготовка прервана", "Preparation interrupted"),
            );
            return;
        }
    };
    if !crate::actions::confirm_elevated(&w, &argv[2..]).await {
        return;
    }
    let args = argv.iter().map(|a| a.as_os_str()).collect::<Vec<_>>();
    let result = match gio::Subprocess::newv(
        &args,
        gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE,
    ) {
        Ok(p) => p.wait_check_future().await,
        Err(e) => Err(e),
    };
    if let Err(e) = result {
        workbench::show_text(
            &w,
            t(
                "Программа не завершилась успешно",
                "Program did not complete successfully",
            ),
            &format!(
                "{}\n{}",
                t(
                    "Проверьте наличие графического агента Polkit. Авторизация могла быть отменена или программа вернула ошибку.",
                    "Check that a graphical Polkit agent is available. Authorization may have been cancelled or the program returned an error."
                ),
                e
            ),
        );
    }
}
