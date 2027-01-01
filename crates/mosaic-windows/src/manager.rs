use crate::{contract, installer, service, ui::Ui};
use serde_json::{Value, json};
use std::process::Command;

fn attr<'a>(row: &'a Value, k: &str) -> &'a str {
    row[k].as_str().unwrap_or("")
}
fn details(ui: Ui, row: &Value) -> String {
    [
        ("name", "Название", "Name"),
        ("version", "Версия", "Version"),
        ("publisher", "Издатель", "Publisher"),
        ("runner", "Движок", "Runner"),
        (
            "runner_version",
            "Использованный путь движка",
            "Last runner path",
        ),
        ("executable", "Программа", "Executable"),
        ("prefix_path", "Окружение", "Environment"),
        ("status", "Состояние", "State"),
        ("size", "Размер (байт)", "Size (bytes)"),
        ("installed", "Установлено (Unix)", "Installed (Unix)"),
        (
            "last_launch",
            "Последний запуск (Unix)",
            "Last launch (Unix)",
        ),
    ]
    .iter()
    .map(|(k, r, e)| {
        format!(
            "{}: {}",
            ui.t(r, e),
            if row[*k].is_null() || row[*k] == "" {
                "—".into()
            } else if let Some(s) = row[*k].as_str() {
                s.to_owned()
            } else {
                row[*k].to_string()
            }
        )
    })
    .collect::<Vec<_>>()
    .join("\n")
}
pub fn open(ui: Ui) -> Result<(), String> {
    let rows = service::get(&["--list"])?;
    let rows = rows.as_array().ok_or("Invalid application inventory")?;
    let mut options = vec![
        ("downloads".into(), ui.t("Загрузки", "Downloads").into()),
        (
            "native".into(),
            ui.t(
                "Нативный каталог Windows (отдельный режим проверки)…",
                "Native Windows catalog (separate review mode)…",
            )
            .into(),
        ),
        (
            "open".into(),
            ui.t("Открыть файл Windows…", "Open Windows file…").into(),
        ),
        (
            "import".into(),
            ui.t(
                "Найти программы в прежних окружениях…",
                "Import programs from legacy environments…",
            )
            .into(),
        ),
    ];
    for r in rows {
        let id = attr(r, "id");
        if contract::uuid(id) && r["status"] != "retired" && r["status"] != "removed" {
            options.push((
                id.into(),
                format!(
                    "{} · {} · {}",
                    attr(r, "name"),
                    attr(r, "version"),
                    attr(r, "status")
                ),
            ));
        }
    }
    let Some(id) = ui.choose(ui.t("Windows-приложения", "Windows applications"), &options)?
    else {
        return Ok(());
    };
    if id == "native" {
        return crate::native::open(ui);
    }
    if id == "downloads" {
        return crate::downloads::open(ui);
    }
    if id == "open" {
        if let Some(path) = ui.file()? {
            installer::file(ui, &path, None, false)?
        }
        return Ok(());
    }
    if id == "import" {
        if ui.ask(ui.t("Зарегистрировать программы в существующих префиксах? Файлы не будут перенесены или удалены.","Import applications in existing prefixes? No files will be moved or deleted."))?{let n=service::get(&["--confirm","--migrate"])?;ui.show(&format!("{}: {}",ui.t("Зарегистрировано","Registered"),n["imported"]),false)}
        return Ok(());
    }
    let row = rows
        .iter()
        .find(|r| r["id"] == id)
        .ok_or("Unknown application")?;
    let mut actions = vec![
        ("launch", "Запустить", "Launch"),
        ("props", "Свойства", "Properties"),
        ("logs", "Журнал операций", "Operation log"),
        (
            "update",
            "Обновить оригинальным установщиком…",
            "Update using original installer…",
        ),
        (
            "compat",
            "Настройки совместимости…",
            "Compatibility settings…",
        ),
        ("folder", "Открыть диск C:", "Open C: drive"),
        ("menu", "Добавить в меню", "Add to applications menu"),
        (
            "desktop",
            "Создать ярлык на рабочем столе",
            "Create desktop shortcut",
        ),
        (
            "discover",
            "Найти установленные программы",
            "Discover installed programs",
        ),
    ];
    if row["status"] == "uninstall-returned" {
        actions.push((
            "cleanup",
            "Просмотреть остатки…",
            "Review verified leftovers…",
        ));
    }
    if !row["previous"].is_null() {
        actions.push((
            "rollback",
            "Восстановить предыдущие настройки",
            "Restore previous settings",
        ))
    }
    if !attr(row, "uninstall").is_empty() {
        actions.push((
            "uninstall",
            "Штатное удаление…",
            "Use original uninstaller…",
        ));
        if attr(row, "uninstall").to_lowercase().contains("msiexec") {
            actions.push(("repair", "Восстановить через MSI…", "Repair using MSI…"));
        }
    }
    if row["legacy"] == 0 {
        actions.push((
            "retire",
            "Архивировать личное окружение…",
            "Retire private environment to backup…",
        ))
    }
    let Some(action) = ui.menu(&details(ui, row), &actions)? else {
        return Ok(());
    };
    match action.as_str() {
        "launch" => service::run(&["--launch-id", &id], ui)?,
        "props" => ui.show(&details(ui, row), false),
        "logs" => {
            let events = service::get(&["--logs-id", &id])?;
            let lines = events
                .as_array()
                .ok_or("Invalid log")?
                .iter()
                .map(|e| format!("{} · {}", e["at"], e["event"].as_str().unwrap_or("")))
                .collect::<Vec<_>>()
                .join("\n");
            ui.show(
                if lines.is_empty() {
                    ui.t("Журнал пуст", "No recorded operations")
                } else {
                    &lines
                },
                false,
            );
        }
        "cleanup" => {
            let plan = service::get(&["--leftovers-id", &id])?;
            if ui.ask(&format!(
                "{}\n{} · {} B",
                ui.t(
                    "Переместить только этот проверенный остаток в резервную копию?",
                    "Move only this verified leftover to backup?"
                ),
                plan["file"],
                plan["size"]
            ))? {
                let res = service::get(&["--confirm", "--cleanup-id", &id])?;
                ui.show(
                    &format!("{}: {}", ui.t("Резервная копия", "Backup"), res["backup"]),
                    false,
                )
            }
        }
        "update" => {
            if let Some(file) = ui.file()? {
                installer::file(ui, &file, Some(attr(row, "prefix")), true)?
            }
        }
        "compat" => compat(ui, row)?,
        "folder" => {
            let data = service::get(&["--folder-id", &id])?;
            let uri = data["uri"]
                .as_str()
                .filter(|s| s.starts_with("file:///"))
                .ok_or("Invalid URI")?;
            let s = Command::new("xdg-open")
                .arg(uri)
                .status()
                .map_err(|e| e.to_string())?;
            if !s.success() {
                return Err(s.to_string());
            }
        }
        "uninstall" => {
            let p = service::get(&["--uninstall-preview", &id])?;
            if ui.ask(&format!(
                "{}\n{}",
                ui.t(
                    "Запустить штатный деинсталлятор?",
                    "Run original uninstaller?"
                ),
                p["command"]
            ))? {
                service::run(
                    &[
                        "--confirm",
                        "--uninstall-id",
                        &id,
                        "--approved-plan",
                        p["approval"].as_str().ok_or("Missing approval")?,
                    ],
                    ui,
                )?
            }
        }
        "repair" => {
            let p = service::get(&["--repair-preview", &id])?;
            if ui.ask(&format!(
                "{}\n{}",
                ui.t("Запустить восстановление MSI?", "Run MSI repair?"),
                p["command"]
            ))? {
                service::run(
                    &[
                        "--confirm",
                        "--repair-id",
                        &id,
                        "--approved-plan",
                        p["approval"].as_str().ok_or("Missing approval")?,
                    ],
                    ui,
                )?;
            }
        }
        "retire" => {
            let p = service::get(&["--retire-preview", &id])?;
            if ui.ask(&format!("{}\n{}",ui.t("Убрать личное окружение из меню и переместить его в резервную копию? Файлы останутся на диске.","Remove the private environment from the menu and move it to backups? Files remain on disk."),p["prefix"]))?{let r=service::get(&["--confirm","--retire-id",&id])?;ui.show(&format!("{}: {}",ui.t("Резервная копия","Backup"),r["backup"]),false)}
        }
        "menu" | "desktop" | "discover" | "rollback" => {
            let flag = match action.as_str() {
                "menu" => "--shortcut-id",
                "desktop" => "--desktop-id",
                "discover" => "--rescan-id",
                _ => "--rollback-id",
            };
            if ui.ask(ui.t(
                "Применить выбранное действие к этому приложению?",
                "Apply the selected action to this application?",
            ))? {
                let _ = service::get(&["--confirm", flag, &id])?;
            }
        }
        _ => return Err("Unknown action".into()),
    }
    Ok(())
}
fn compat(ui: Ui, row: &Value) -> Result<(), String> {
    let mut conf: Value = serde_json::from_str(attr(row, "config")).map_err(|e| format!("{e}"))?;
    let Some(choice) = ui.menu(
        ui.t("Параметр совместимости", "Compatibility option"),
        &[
            ("runner", "Движок", "Runner"),
            ("display", "Wayland или XWayland", "Wayland or XWayland"),
            ("dxvk", "DXVK", "DXVK"),
            ("vkd3d", "VKD3D-Proton", "VKD3D-Proton"),
            ("logging", "Журнал", "Logging"),
        ],
    )?
    else {
        return Ok(());
    };
    let choices: Vec<(String, String)> = match choice.as_str() {
        "runner" => contract::RUNNERS
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
        "display" => ["auto", "wayland", "xwayland"]
            .iter()
            .map(|x| (x.to_string(), x.to_string()))
            .collect(),
        "logging" => ["default", "quiet", "debug"]
            .iter()
            .map(|x| (x.to_string(), x.to_string()))
            .collect(),
        _ => [
            ("default", ui.t("По умолчанию", "Default")),
            ("off", ui.t("Отключить", "Off")),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect(),
    };
    let Some(value) = ui.choose(ui.t("Новое значение", "New value"), &choices)? else {
        return Ok(());
    };
    conf[&choice] = json!(value);
    if ui.ask(&format!(
        "{}: {} → {}?",
        choice,
        row.get(&choice)
            .and_then(|v| v.as_str())
            .unwrap_or("default"),
        value
    ))? {
        let _ = service::get(&[
            "--config-id",
            attr(row, "id"),
            "--confirm",
            "--configuration",
            &conf.to_string(),
        ])?;
    }
    Ok(())
}
