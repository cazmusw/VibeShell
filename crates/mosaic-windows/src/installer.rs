use crate::{contract, service, ui::Ui};
use serde_json::Value;
use std::ffi::OsStr;
use std::path::Path;

pub fn file(ui: Ui, path: &Path, environment: Option<&str>, updating: bool) -> Result<(), String> {
    let original = path;
    let path = path.canonicalize().map_err(|e| e.to_string())?;
    let info = service::get(&[OsStr::new("--inspect"), path.as_os_str()])?;
    let kind = info["kind"].as_str().ok_or("Unknown Windows file")?;
    let family = info["family"].as_str().unwrap_or("");
    let msg=format!("{}\n{}\n\n{}",path.display(),family,ui.t("Windows-программа получает доступ к файлам вашей учётной записи. Префикс Wine не является песочницей.","A Windows program can access files available to your account. A Wine prefix is not a sandbox."));
    let choices = if updating {
        vec![(
            "install",
            "Запустить оригинальное обновление или установку",
            "Run original updater or installer",
        )]
    } else if kind == "choice" {
        vec![
            (
                "run",
                "Запустить как переносимую программу",
                "Run as portable application",
            ),
            (
                "install",
                "Установить как приложение",
                "Install as application",
            ),
            (
                "env",
                "Добавить в существующее окружение",
                "Install in existing environment",
            ),
        ]
    } else if matches!(kind, "installer" | "patch") {
        vec![
            (
                "install",
                "Пройти оригинальный установщик",
                "Run original installer",
            ),
            (
                "env",
                "Выбрать существующее окружение",
                "Choose existing environment",
            ),
        ]
    } else {
        vec![
            ("run", "Открыть файл Windows", "Open Windows file"),
            (
                "env",
                "Открыть в существующем окружении",
                "Open in existing environment",
            ),
        ]
    };
    let Some(action) = ui.menu(&msg, &choices)? else {
        return Ok(());
    };
    let mut selected = environment.map(str::to_owned);
    if action == "env" || (kind == "patch" && selected.is_none()) {
        let rows = service::get(&["--list"])?;
        let choices = envs(&rows);
        if choices.is_empty() {
            return Err(ui
                .t(
                    "Нет зарегистрированных окружений. Сначала установите приложение.",
                    "No environments registered. Install an application first.",
                )
                .into());
        }
        let Some(id) = ui.choose(ui.t("Окружение назначения", "Target environment"), &choices)?
        else {
            return Ok(());
        };
        selected = Some(id);
    }
    let Some(runner) = ui.choose(
        ui.t("Движок для этого запуска", "Runner for this launch"),
        &contract::RUNNERS
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect::<Vec<_>>(),
    )?
    else {
        return Ok(());
    };
    let install = kind == "installer"
        || kind == "patch"
        || action == "install"
        || action == "env" && kind == "choice";
    if !ui.ask(&format!(
        "{}\n{}\n{}",
        ui.t(
            "Продолжить выбранную операцию?",
            "Proceed with this operation?"
        ),
        path.display(),
        runner
    ))? {
        return Ok(());
    }
    let args = contract::launch(&path, install, &runner, selected.as_deref())?;
    let receipt = crate::downloads::begin(ui, original, &path, kind, install)?;
    let result = service::run(&args, ui);
    if let Some(receipt) = receipt
        && let Err(reason) = receipt.finish(ui, result.is_ok())
    {
        ui.show(
            &format!(
                "{}: {reason}",
                ui.t(
                    "Не удалось обновить историю загрузок; проверьте состояние файла",
                    "Download history update failed; check file state"
                )
            ),
            true,
        );
    }
    result
}
fn envs(rows: &Value) -> Vec<(String, String)> {
    use std::collections::BTreeMap;
    let mut map = BTreeMap::new();
    for row in rows.as_array().into_iter().flatten() {
        let Some(id) = row["prefix"].as_str().filter(|v| contract::uuid(v)) else {
            continue;
        };
        if row["status"] == "retired" {
            continue;
        }
        map.entry(id.to_owned())
            .or_insert_with(|| format!("{} · {}", row["name"].as_str().unwrap_or("Windows"), id));
    }
    map.into_iter().collect()
}
