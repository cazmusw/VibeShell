//! Downloads view in the existing Mosaic Windows dialog workflow.
//! Never send paths to the cleanup command: only opaque, freshly reviewed IDs.
use crate::{contract, ui::Ui};
use serde_json::Value;
use std::{path::Path, process::Command};

pub(crate) fn tool() -> Option<&'static str> {
    [
        option_env!("MOSAIC_WINDOWS_CATALOG").unwrap_or(""),
        "/run/current-system/sw/bin/mosaic-windows-catalog",
        "/nix/var/nix/profiles/system/sw/bin/mosaic-windows-catalog",
    ]
    .into_iter()
    .find(|p| Path::new(p).is_absolute() && Path::new(p).is_file())
}
fn call(tool: &str, args: &[&str]) -> Result<Value, String> {
    let o = Command::new(tool)
        .arg("--downloads")
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(String::from_utf8_lossy(&o.stderr)
            .chars()
            .filter(|c| !c.is_control())
            .take(600)
            .collect());
    }
    serde_json::from_slice(&o.stdout).map_err(|e| e.to_string())
}
fn string<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
fn short(s: &str, n: usize) -> String {
    let mut chars = s.chars().filter(|c| !c.is_control());
    let mut t = chars.by_ref().take(n).collect::<String>();
    if chars.next().is_some() {
        t.push('…')
    }
    t
}
fn state(ui: Ui, s: &str) -> &str {
    match s {
        "installed" => ui.t("Установлен", "Installed"),
        "unused" => ui.t("Не используется", "Unused"),
        "completed" => ui.t("Завершена", "Complete"),
        "active" => ui.t("Активна", "Active"),
        "cancel-requested" => ui.t("Запрошена отмена", "Cancellation requested"),
        "cancelled" => ui.t("Отменена", "Cancelled"),
        "failed" => ui.t("Ошибка", "Failed"),
        "trashed" => ui.t("В корзине", "In Trash"),
        "deleted" => ui.t("Удалён", "Deleted"),
        "needs-verification" => ui.t("Завершение не подтверждено", "Completion unverified"),
        _ => s,
    }
}
fn kind(ui: Ui, k: &str) -> &str {
    match k {
        "installer" => ui.t("установщик", "installer"),
        "portable" => ui.t("переносимый", "portable"),
        "temporary" => ui.t("временный", "temporary"),
        "part" => ui.t("часть комплекта", "part"),
        "unknown" => ui.t("не определён", "unknown"),
        _ => k,
    }
}
fn checked(ui: Ui, rows: &[Value], suggest: bool) -> Result<Option<Vec<String>>, String> {
    if rows.is_empty() {
        ui.show(
            ui.t("Загрузок не найдено.", "No matching downloads."),
            false,
        );
        return Ok(None);
    }
    let mut c = ui.cmd("--list");
    c.args([
        "--checklist",
        "--print-column=2",
        "--hide-column=2",
        "--separator=|",
        "--width=1040",
        "--height=550",
    ])
    .arg(format!(
        "--text={}",
        ui.t(
            "Загрузки: отметьте файлы. Ничего не удаляется без просмотра и подтверждения.",
            "Downloads: select files. Nothing is removed without review and confirmation."
        )
    ));
    for h in [
        "",
        "ID",
        ui.t("Имя", "Name"),
        ui.t("Состояние", "State"),
        ui.t("Размер (Б)", "Bytes"),
        ui.t("Занято (Б)", "Allocated bytes"),
        ui.t("Источник", "Source"),
        ui.t("Тип", "Type"),
        ui.t("Дата Unix", "Unix time"),
        ui.t("Путь", "Path"),
        ui.t("Программа / комплект", "App / group"),
    ] {
        c.arg(format!("--column={h}"));
    }
    c.arg("--");
    for v in rows {
        c.arg(if suggest && v["suggested"] == true {
            "TRUE"
        } else {
            "FALSE"
        })
        .arg(string(v, "id"))
        .arg(short(string(v, "name"), 128))
        .arg(state(ui, string(v, "state")))
        .arg(v["size"].to_string())
        .arg(v["allocatedBytes"].to_string())
        .arg(format!(
            "{}: {}",
            if v["scope"] == "managed" {
                ui.t("Mosaic", "Mosaic")
            } else {
                ui.t("Внешний", "External")
            },
            short(string(v, "origin"), 100)
        ))
        .arg(kind(ui, string(v, "kind")))
        .arg(v["mtime"].to_string())
        .arg(short(string(v, "path"), 350))
        .arg(format!(
            "{} / {}",
            short(string(v, "relatedApp"), 64),
            short(string(v, "partGroup"), 64)
        ));
    }
    let o = c.output().map_err(|e| e.to_string())?;
    if o.status.code() == Some(1) {
        return Ok(None);
    }
    if !o.status.success() {
        return Err("Downloads checklist failed".into());
    }
    let v = String::from_utf8(o.stdout).map_err(|e| e.to_string())?;
    let mut picked = vec![];
    for id in v.trim_end().split('|').filter(|s| !s.is_empty()) {
        if !contract::uuid(id)
            || !rows.iter().any(|r| r["id"] == id)
            || picked.iter().any(|i| i == id)
        {
            return Err("Unknown or duplicate selection".into());
        }
        picked.push(id.to_owned())
    }
    Ok(Some(picked))
}
fn review(ui: Ui, tool: &str, ids: &[String], action: &str) -> Result<(), String> {
    let mut args = vec!["preview"];
    args.extend(ids.iter().map(String::as_str));
    let p = call(tool, &args)?;
    let rows = p["rows"].as_array().ok_or("Malformed preview")?;
    if rows.len() != ids.len() || rows.iter().zip(ids).any(|(r, i)| r["id"] != i.as_str()) {
        return Err("Selection changed".into());
    }
    let portable = rows.iter().any(|r| r["portableWarning"] == true);
    let header=match action{"trash"=>ui.t("Переместить выбранные файлы в корзину? На диске освободится 0 Б.","Move selected files to Trash? Space immediately freed: 0 bytes."),"hide"=>ui.t("Только убрать записи из истории? Файлы останутся на диске.","Forget these history records only? Files will stay on disk."),"permanent"=>ui.t("Безвозвратно удалить выбранные файлы в обход корзины? Восстановление не гарантировано.","Permanently delete the selected files without Trash? Recovery is not guaranteed."),_=>return Err("Invalid action".into())};
    let mut view = format!(
        "{header}\n{} {} Б\n",
        ui.t("Размер доступных файлов:", "Eligible file size:"),
        p["eligibleLogicalBytes"].as_str().unwrap_or("?")
    );
    for r in rows {
        view.push_str(&format!(
            "\n{} · {} B · {} · {}",
            string(r, "path"),
            r["size"],
            state(ui, string(r, "state")),
            ui.t(
                if r["identityMatches"] == true {
                    "совпадает"
                } else {
                    "недоступен/изменён"
                },
                if r["identityMatches"] == true {
                    "verified"
                } else {
                    "missing/changed"
                }
            )
        ))
    }
    if view.len() > 64000 {
        return Err(ui
            .t(
                "Выберите меньше файлов для полного просмотра.",
                "Select fewer files for a full review.",
            )
            .into());
    }
    if !ui.ask(&view)? {
        return Ok(());
    }
    if portable && action!="hide" && !ui.ask(ui.t("Переносимая или нераспознанная программа может состоять только из этого файла. Удалить саму программу?","A portable or unrecognized application may be this file itself. Remove the program file?"))?{return Ok(())}
    let flag = match (action, portable) {
        ("permanent", true) => "--confirm-permanent-portable",
        ("permanent", false) => "--confirm-permanent",
        ("trash", true) => "--confirm-portable",
        _ => "--confirm",
    };
    let mut args = vec![action, flag];
    args.extend(rows.iter().map(|r| string(r, "approval")));
    let uncertain = ui.t(
        "Не удалось подтвердить результаты по каждому файлу. Некоторые файлы уже могли измениться. Проверьте историю и папку; повторное удаление не предложено.",
        "Could not verify per-file results. Some files may already have changed. Check the history and folder; no further deletion is offered.",
    );
    let v = call(tool, &args).map_err(|e| format!("{uncertain}\n{e}"))?;
    let results = v["results"].as_array().ok_or(uncertain)?;
    // Never attribute a short, reordered, duplicate or substituted response to
    // the reviewed paths, or derive a permanent retry from ambiguous results.
    if results.len() != ids.len()
        || results
            .iter()
            .zip(ids)
            .any(|(r, id)| r["id"] != id.as_str() || !r["ok"].is_boolean())
    {
        return Err(uncertain.into());
    }
    let mut lines = vec![];
    for (r, which) in results.iter().zip(rows) {
        lines.push(format!(
            "{}: {}",
            string(which, "path"),
            if r["ok"] == true {
                match string(r, "outcome") {
                    "trashed" => ui.t("в корзине; освобождено 0 Б", "in Trash; 0 bytes freed"),
                    "deleted" => ui.t(
                        "удалён; фактически освобождённый объём не измерен",
                        "deleted; actually freed space not measured",
                    ),
                    "hidden" => ui.t(
                        "запись скрыта, файл сохранён",
                        "history hidden; file retained",
                    ),
                    _ => "?",
                }
            } else {
                r["reason"]
                    .as_str()
                    .or(r["warning"].as_str())
                    .unwrap_or("unknown error")
            }
        ));
    }
    ui.show(&lines.join("\n"), results.iter().any(|r| r["ok"] != true));
    if action == "trash" {
        let retry: Vec<String> = results
            .iter()
            .filter(|r| r["ok"] == false && r["canOfferPermanent"] == true)
            .filter_map(|r| r["id"].as_str())
            .filter(|id| ids.iter().any(|i| i == id))
            .map(str::to_owned)
            .collect();
        if !retry.is_empty() && ui.ask(ui.t("Корзина недоступна для части выбранных файлов. Отдельно просмотреть безвозвратное удаление только этих файлов?","Trash is unavailable for some selected files. Review permanent deletion of only those files separately?"))? {
            review(ui,tool,&retry,"permanent")?;
        }
    }
    Ok(())
}
pub fn open(ui: Ui) -> Result<(), String> {
    let tool = tool().ok_or_else(|| {
        ui.t(
            "Не установлен нативный компонент загрузок Mosaic. Файлы не изменены.",
            "The native Mosaic Downloads component is not installed. No files were changed.",
        )
        .to_owned()
    })?;
    let mut query = String::new();
    let mut sort = "date";
    let mut page = 0usize;
    loop {
        let result = call(tool, &["list", &query, sort])?;
        let rows = result.as_array().ok_or("Malformed download history")?;
        let pages = rows.len().div_ceil(40).max(1);
        page = page.min(pages - 1);
        let title = format!(
            "{} · {} · {}/{}",
            ui.t("Загрузки", "Downloads"),
            rows.len(),
            page + 1,
            pages
        );
        let mut actions = vec![
            ("view", "Выбрать файлы…", "Select files…"),
            (
                "suggest",
                "Очистить завершённые загрузки…",
                "Review cleanup suggestions…",
            ),
            ("search", "Поиск…", "Search…"),
            ("size", "Сортировать по размеру", "Sort by size"),
            ("date", "Сортировать по дате", "Sort by date"),
            (
                "track",
                "Добавить запись о выбранном файле…",
                "Track a selected file…",
            ),
        ];
        if page + 1 < pages {
            actions.push(("next", "Следующая страница", "Next page"))
        }
        if page != 0 {
            actions.push(("prev", "Предыдущая страница", "Previous page"))
        }
        let Some(op) = ui.menu(&title, &actions)? else {
            return Ok(());
        };
        match op.as_str() {
            "next" => {
                page += 1;
                continue;
            }
            "prev" => {
                page -= 1;
                continue;
            }
            "size" => {
                sort = "size";
                page = 0;
                continue;
            }
            "date" => {
                sort = "date";
                page = 0;
                continue;
            }
            "search" => {
                let o = ui
                    .cmd("--entry")
                    .arg(format!(
                        "--text={}",
                        ui.t(
                            "Поиск по имени, пути, источнику или программе:",
                            "Search name, path, source or app:"
                        )
                    ))
                    .arg(format!("--entry-text={query}"))
                    .output()
                    .map_err(|e| e.to_string())?;
                if o.status.success() {
                    query = String::from_utf8(o.stdout)
                        .map_err(|e| e.to_string())?
                        .trim_end()
                        .to_owned();
                    page = 0
                }
                continue;
            }
            "track" => {
                if let Some(file) = ui.file()? {
                    let p = file.to_str().ok_or("Path is not UTF-8")?;
                    if ui.ask(&format!(
                        "{}\n{p}",
                        ui.t(
                            "Добавить только этот файл в историю? Он не будет запущен.",
                            "Track only this file? It will not be executed."
                        )
                    ))? {
                        call(
                            tool,
                            &["record", p, "unknown", "completed", "Manual", "", ""],
                        )?;
                    }
                }
                continue;
            }
            "view" | "suggest" => {}
            _ => return Err("Invalid downloads action".into()),
        }
        let Some(ids) = checked(
            ui,
            &rows[(page * 40).min(rows.len())..((page + 1) * 40).min(rows.len())],
            op == "suggest",
        )?
        else {
            continue;
        };
        if ids.is_empty() {
            continue;
        }
        let mut menu = vec![
            ("trash", "Переместить в корзину…", "Move to Trash…"),
            ("hide", "Убрать из истории…", "Forget history…"),
        ];
        if ids.len() == 1 {
            menu.push(("folder", "Открыть папку", "Open folder"));
            if rows
                .iter()
                .any(|r| r["id"] == ids[0] && r["state"] == "active")
            {
                menu.push((
                    "cancel",
                    "Запросить отмену загрузки",
                    "Request cancellation",
                ));
            }
        }
        let Some(action) = ui.menu(&title, &menu)? else {
            continue;
        };
        if action == "folder" {
            let v = call(tool, &["folder", &ids[0]])?;
            let uri = string(&v, "uri");
            if !uri.starts_with("file:///") {
                return Err("Invalid folder".into());
            }
            if !Command::new("xdg-open")
                .arg(uri)
                .status()
                .map_err(|e| e.to_string())?
                .success()
            {
                return Err("Folder viewer unavailable".into());
            }
        } else if action == "cancel" {
            if ui.ask(ui.t(
                "Запросить отмену? Частичный файл останется на диске.",
                "Request cancellation? The partial file stays on disk.",
            ))? {
                call(tool, &["cancel", &ids[0]])?;
                ui.show(ui.t("Запрос передан. Удаление недоступно до подтверждения остановки.","Cancellation requested. Removal is blocked until the producer confirms it stopped."),false)
            }
        } else {
            review(ui, tool, &ids, &action)?
        }
    }
}

/// Track only files explicitly selected from supported download roots. A
/// canonicalized symlink is never silently enrolled for future cleanup.
pub struct Receipt {
    tool: &'static str,
    id: String,
    token: String,
    path: String,
    install: bool,
    before: Option<Vec<(String, i64)>>,
    started: i64,
}
fn installs(path: &str) -> Option<Vec<(String, i64)>> {
    let rows = crate::service::get(&["--list"]).ok()?;
    Some(
        rows.as_array()?
            .iter()
            .filter(|r| r["executable"] == path && r["status"] == "installer-finished")
            .filter_map(|r| Some((r["id"].as_str()?.to_owned(), r["last_launch"].as_i64()?)))
            .collect(),
    )
}
fn tracking_warning(ui: Ui, reason: &str) {
    ui.show(
        &format!("{}: {reason}\n{}", ui.t(
            "Не удалось начать учёт загрузки",
            "Download tracking could not start",
        ), ui.t(
            "Запуск продолжится без новой подтверждённой записи. Очистка после этого запуска не будет предложена.",
            "Launch will continue without a new verified history record. No cleanup will be offered for this launch.",
        )), false,
    );
}

fn history_unknown(ui: Ui, reason: &str) -> String {
    format!(
        "{}: {reason}",
        ui.t(
            "Не удалось проверить историю загрузок; запуск без учёта заблокирован.",
            "Download history could not be verified; untracked launch blocked.",
        )
    )
}

fn untracked(ui: Ui, tool: &str, path: &str, cause: &str) -> Result<Option<Receipt>, String> {
    // The failed enrollment did not grant a producer token. Continue only
    // when an authoritative, complete history reports no current row, or
    // a previous unverified attempt remains protected (terminal trash/deletion
    // tombstones cannot remove this file either). Do not use the advisory
    // `eligible` flag alone: a stale or currently busy row may become eligible.
    let v = call(tool, &["list", "", "name"])
        .map_err(|e| history_unknown(ui, &format!("{cause}; {e}")))?;
    let rows = v.as_array().ok_or_else(|| history_unknown(ui, cause))?;
    if rows.iter().any(|r| {
        !r["path"].is_string()
            || !r["state"].is_string()
            || !r["eligible"].is_boolean()
            || !contract::uuid(string(r, "id"))
    }) {
        return Err(history_unknown(ui, cause));
    }
    if rows.iter().any(|r| {
        r["path"] == path
            && (r["eligible"] != false
                || !matches!(
                    string(r, "state"),
                    "needs-verification" | "trashed" | "deleted"
                ))
    }) {
        return Err(format!("{}: {cause}", ui.t(
            "В истории есть активная или потенциально удаляемая запись. Запуск без учёта заблокирован; проверьте исходную запись.",
            "Download history has an active or potentially removable record. Untracked launch blocked; review the original record.",
        )));
    }
    tracking_warning(ui, cause);
    Ok(None)
}

pub fn begin(
    ui: Ui,
    original: &Path,
    p: &Path,
    kind: &str,
    install: bool,
) -> Result<Option<Receipt>, String> {
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else {
        return Ok(None);
    };
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    if !(p.starts_with(home.join("Downloads"))
        || p.starts_with(data.join("mosaic/windows/downloads")))
    {
        return Ok(None);
    }
    let path = p.to_str().ok_or("Download name cannot be represented")?;
    let Some(tool) = tool() else {
        let reason = ui.t(
            "Нативный компонент загрузок не установлен",
            "Native Downloads component is not installed",
        );
        // Preserve the legacy launcher on installations that have never had
        // a download ledger. An existing or unreadable ledger cannot be
        // assumed safe merely because the native component is unavailable.
        match data
            .join("mosaic/windows/download-history-v1.json")
            .symlink_metadata()
        {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                tracking_warning(ui, reason);
                return Ok(None);
            }
            _ => return Err(history_unknown(ui, reason)),
        }
    };
    if original != p {
        return untracked(
            ui,
            tool,
            path,
            ui.t(
                "Для регистрации требуется исходный абсолютный путь без ссылок",
                "Enrollment requires the original absolute path without links",
            ),
        );
    }
    let install = install && kind == "installer";
    let k = if install {
        "installer"
    } else if kind == "choice" {
        "portable"
    } else {
        "unknown"
    };
    let before = if install { installs(path) } else { None };
    let v = match call(
        tool,
        &["record", path, k, "active", "Mosaic Windows", "", ""],
    ) {
        Ok(v)
            if contract::uuid(string(&v, "id")) && contract::uuid(string(&v, "producerToken")) =>
        {
            v
        }
        Ok(_) => return untracked(ui, tool, path, "Invalid download enrollment receipt"),
        Err(e) => return untracked(ui, tool, path, &e),
    };
    Ok(Some(Receipt {
        tool,
        id: string(&v, "id").into(),
        token: string(&v, "producerToken").into(),
        path: path.into(),
        install,
        before,
        started: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs() as i64,
    }))
}
fn new_verified(before: &[(String, i64)], after: &[(String, i64)], start: i64) -> bool {
    // If two operations share the same coarse timestamp we cannot distinguish
    // them: deliberately decline the post-install suggestion.
    after.iter().any(|(id, at)| {
        contract::uuid(id) && *at >= start && !before.iter().any(|(old, t)| old == id && t >= at)
    })
}
impl Receipt {
    pub fn finish(self, ui: Ui, success: bool) -> Result<(), String> {
        let verified = self.install
            && success
            && self.before.as_ref().is_some_and(|prior| {
                installs(&self.path).is_some_and(|post| new_verified(prior, &post, self.started))
            });
        let next = if verified {
            "installed"
        } else if success && !self.install {
            "completed"
        } else {
            "needs-verification"
        };
        call(self.tool, &["settle", &self.id, &self.token, next])?;
        if !verified {
            return Ok(());
        }
        let o = ui
            .cmd("--list")
            .args([
                "--checklist",
                "--print-column=2",
                "--hide-column=2",
                "--column=",
                "--column=ID",
            ])
            .arg(format!(
                "--column={}",
                ui.t("После установки", "After installation")
            ))
            .args([
                "--",
                "FALSE",
                "trash",
                ui.t(
                    "Переместить установщик в корзину",
                    "Move installer to Trash",
                ),
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if o.status.success() && o.stdout == b"trash\n" {
            review(ui, self.tool, &[self.id], "trash")?
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ambiguous_exit_is_not_confirmed_install() {
        let id = "6e1ca3cf-f58d-4027-8fd5-d99404cad1ba".to_owned();
        let old = vec![(id.clone(), 30)];
        assert!(!new_verified(&old, &old, 30));
        assert!(!new_verified(&old, &[(id.clone(), 31)], 32));
        assert!(new_verified(&old, &[(id, 31)], 31));
        assert!(!new_verified(&[], &[], 31));
    }
}
