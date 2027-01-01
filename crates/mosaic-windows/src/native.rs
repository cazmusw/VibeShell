//! Opt-in native catalog review and registration only. The ordinary launcher
//! is intentionally not called from this view, including on failure.
use crate::{contract, downloads, ui::Ui};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    process::Command,
};

const MAX_REVIEW: usize = 48_000;
fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str, String> {
    v[k].as_str()
        .ok_or_else(|| format!("Invalid native response: {k}"))
}
fn list<'a>(v: &'a Value, k: &str) -> Result<&'a [Value], String> {
    v[k].as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| format!("Invalid native response: {k}"))
}
fn id(v: &Value, k: &str) -> Result<String, String> {
    let x = text(v, k)?;
    if contract::uuid(x) {
        Ok(x.into())
    } else {
        Err("Invalid native UUID".into())
    }
}
fn approval(v: &Value) -> Result<&str, String> {
    let t = text(v, "approval")?;
    if t.len() == 64
        && t.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(t)
    } else {
        Err("Invalid native approval".into())
    }
}
fn vis(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                c.escape_default().collect::<Vec<_>>()
            } else {
                vec![c]
            }
        })
        .collect()
}
fn field(v: &Value, k: &str) -> Result<String, String> {
    Ok(vis(text(v, k)?))
}
fn append(buf: &mut String, s: &str) -> Result<(), String> {
    if buf.len().saturating_add(s.len()) > MAX_REVIEW {
        return Err("The complete native plan is too large to review here; choose a narrower operation. No approval was sent.".into());
    }
    buf.push_str(s);
    Ok(())
}
fn path(v: &Value, k: &str) -> Result<String, String> {
    let p = text(v, k)?;
    if !Path::new(p).is_absolute() {
        return Err("Invalid native path".into());
    }
    Ok(vis(p))
}
#[derive(Clone, Copy)]
struct Catalog {
    bin: &'static str,
    ui: Ui,
}
impl Catalog {
    fn open(ui: Ui) -> Result<Self, String> {
        let bin = downloads::tool().ok_or_else(|| {
            ui.t(
                "Нативный каталог недоступен. Старый launcher не будет вызван.",
                "Native catalog unavailable. The legacy launcher will not be invoked.",
            )
            .to_owned()
        })?;
        Ok(Self { bin, ui })
    }
    fn get(self, args: &[&str]) -> Result<Value, String> {
        let o = Command::new(self.bin)
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if !o.status.success() {
            let s = String::from_utf8_lossy(&o.stderr);
            return Err(format!("{}: {}",self.ui.t("Нативная операция не подтверждена; проверьте каталог и резервные копии перед повтором. Старый launcher не вызывался.","Native operation did not confirm success; review the catalog and backups before retrying. No legacy fallback."),s.chars().filter(|c|!c.is_control()||*c=='\n').take(1500).collect::<String>()));
        }
        if o.stdout.len() > 8 * 1024 * 1024 {
            return Err("Native response exceeds review limit".into());
        }
        serde_json::from_slice(&o.stdout).map_err(|e| format!("Unverified native response: {e}"))
    }
    fn rows(self) -> Result<Vec<Value>, String> {
        let v = self.get(&["--list"])?;
        let rows = v.as_array().ok_or("Invalid native application inventory")?;
        let mut ids = BTreeSet::new();
        for r in rows {
            if !ids.insert(id(r, "id")?) {
                return Err("Duplicate native application ID".into());
            }
            id(r, "prefix")?;
            path(r, "prefix_path")?;
            text(r, "status")?;
            text(r, "name")?;
        }
        Ok(rows.clone())
    }
    fn say(self, s: &str) {
        self.ui.show(s, false)
    }
}

pub fn open(ui: Ui) -> Result<(), String> {
    let cat = Catalog::open(ui)?;
    let rows = cat.rows()?;
    let mut actions = vec![
        (
            "init".into(),
            ui.t(
                "Инициализация каталога v1…",
                "Initialize native v1 catalog…",
            )
            .into(),
        ),
        (
            "migrate".into(),
            ui.t(
                "Импорт прежних окружений с предпросмотром…",
                "Review legacy environment import…",
            )
            .into(),
        ),
        (
            "identity".into(),
            ui.t(
                "Зарегистрировать файл с выбором среды (без запуска)…",
                "Register file with selected environment (no launch)…",
            )
            .into(),
        ),
        (
            "restore".into(),
            ui.t(
                "Восстановить окружение по журналу…",
                "Restore environment by journal…",
            )
            .into(),
        ),
        (
            "restore-file".into(),
            ui.t(
                "Восстановить один файл по журналу…",
                "Restore one file by journal…",
            )
            .into(),
        ),
    ];
    for r in &rows {
        actions.push((
            id(r, "id")?,
            format!(
                "{} · {} · {}",
                field(r, "name")?,
                field(r, "status")?,
                id(r, "id")?
            ),
        ));
    }
    let Some(choice)=ui.choose(ui.t("Нативный каталог Windows · отдельный режим проверки; запуск Windows здесь недоступен. Обычный launcher не изменён.","Native Windows catalog · separate review mode; Windows execution unavailable here. Ordinary launcher unchanged."),&actions)? else{return Ok(())};
    match choice.as_str() {
        "init" => {
            if ui.ask(ui.t("Инициализировать нативный каталог v1? Существующий каталог не перезаписывается; программы не запускаются.","Initialize the native catalog v1? Existing catalog is not overwritten; no programs launch."))?{let v=cat.get(&["--init-catalog","--confirm"])?;let b=v["initialized"].as_bool().ok_or("Catalog initialization result unverified")?;cat.say(if b{ui.t("Каталог инициализирован","Catalog initialized")}else{ui.t("Каталог уже существовал; сохранён","Catalog already present; preserved")});}
            Ok(())
        }
        "migrate" => import(cat, None),
        "identity" => identity(cat, &rows),
        "restore" => restore(cat, false),
        "restore-file" => restore(cat, true),
        _ => app(
            cat,
            rows.iter()
                .find(|r| r["id"] == choice)
                .ok_or("Unknown application")?,
        ),
    }
}
fn import(cat: Catalog, row: Option<&Value>) -> Result<(), String> {
    let ui = cat.ui;
    let appid = row.map(|r| id(r, "id")).transpose()?;
    let preview = if let Some(a) = appid.as_deref() {
        cat.get(&["--rescan-preview", a])?
    } else {
        cat.get(&["--migrate-preview"])?
    };
    let token = approval(&preview)?;
    let prefixes = list(&preview, "prefixes")?;
    let entries = list(&preview, "entries")?;
    let mut view = ui
        .t(
            "Импортировать только метаданные? Файлы не перемещаются и программы не запускаются.",
            "Import metadata only? No files are moved and no programs launch.",
        )
        .to_owned();
    append(
        &mut view,
        &format!(
            "\n{}: {} · {}: {}",
            ui.t("Среды", "Environments"),
            prefixes.len(),
            ui.t("Программы", "Applications"),
            entries.len()
        ),
    )?;
    let mut known = BTreeMap::new();
    for p in prefixes {
        let t = p
            .as_array()
            .filter(|t| t.len() == 3)
            .ok_or("Invalid environment preview")?;
        let name = t[0]
            .as_str()
            .filter(|s| Path::new(s).is_absolute())
            .ok_or("Invalid environment path")?;
        let registered = if t[1].is_null() {
            ui.t("новая запись", "new record")
        } else {
            t[1].as_str()
                .filter(|s| contract::uuid(s))
                .ok_or("Invalid environment ID")?
        };
        if let Some(r) = row
            && (prefixes.len() != 1 || t[1] != r["prefix"] || t[0] != r["prefix_path"])
        {
            return Err("Selected environment changed; reopen native catalog".into());
        }
        if known.insert(name, &t[1]).is_some() {
            return Err("Duplicate environment preview".into());
        }
        append(
            &mut view,
            &format!(
                "\n\n{}: {} · {}",
                ui.t("Среда", "Environment"),
                vis(name),
                registered
            ),
        )?;
    }
    if row.is_some() && prefixes.len() != 1 {
        return Err("Selected environment missing from rescan".into());
    }
    for e in entries {
        if known.get(text(e, "prefix")?) != Some(&&e["existing_prefix"]) {
            return Err("Application is outside previewed environments".into());
        }
        let existing = if e["existing_app"].is_null() {
            ui.t("новая запись", "new record").into()
        } else {
            id(e, "existing_app")?
        };
        append(
            &mut view,
            &format!(
                "\n\n{} · {} · {}\n{}: {}\n{}: {}\n{}: {}\n{}: {}",
                field(e, "name")?,
                field(e, "version")?,
                existing,
                ui.t("Издатель", "Publisher"),
                field(e, "publisher")?,
                ui.t("Программа", "Executable"),
                path(e, "executable")?,
                ui.t("Среда", "Environment"),
                path(e, "prefix")?,
                ui.t("Источник метаданных", "Metadata source"),
                path(e, "origin")?
            ),
        )?;
        let size = if e["size"].is_null() {
            ui.t("неизвестен", "unknown").into()
        } else {
            e["size"]
                .as_i64()
                .ok_or("Invalid recorded size")?
                .to_string()
        };
        append(
            &mut view,
            &format!(
                "\n{}: {}\n{}: {}\n{}: {}",
                ui.t("Размер из метаданных (Б)", "Recorded size (bytes)"),
                size,
                ui.t("Значок из метаданных", "Recorded icon"),
                field(e, "icon")?,
                ui.t(
                    "Деинсталлятор (только метаданные)",
                    "Uninstaller (metadata only)"
                ),
                field(e, "uninstall")?
            ),
        )?;
    }
    if !ui.ask(&view)? {
        return Ok(());
    }
    let r = if let Some(a) = appid.as_deref() {
        cat.get(&["--rescan-id", a, "--confirm", "--approved-plan", token])?
    } else {
        cat.get(&["--migrate", "--confirm", "--approved-plan", token])?
    };
    let (a, t, p) = (
        r["added"].as_u64(),
        r["imported"].as_u64(),
        r["preserved"].as_u64(),
    );
    let (Some(a), Some(t), Some(p)) = (a, t, p) else {
        return Err("Import result unverified; review catalog before retry".into());
    };
    if a.checked_add(p) != Some(t) || t != entries.len() as u64 {
        return Err("Import result count mismatch; review catalog before retry".into());
    }
    let backup = if r["backup"].is_null() {
        if a != 0 {
            return Err("Import backup result unverified".into());
        }
        ui.t("не требуется", "not required").into()
    } else {
        path(&r, "backup")?
    };
    cat.say(&format!(
        "{}: {a}\n{}: {p}\n{}: {backup}",
        ui.t("Добавлено", "Added"),
        ui.t("Сохранено", "Preserved"),
        ui.t("Резервная копия БД", "Catalog backup")
    ));
    Ok(())
}
fn envs(rows: &[Value]) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    for r in rows {
        if matches!(text(r, "status")?, "retired" | "removed") {
            continue;
        }
        let key = id(r, "prefix")?;
        let value = text(r, "prefix_path")?.to_owned();
        if let Some(old) = map.insert(key, value.clone())
            && old != value
        {
            return Err("Conflicting environment paths".into());
        }
    }
    Ok(map)
}
fn identity_description(ui: Ui, plan: &Value, file_path: &str) -> Result<String, String> {
    let cls = &plan["classification"];
    let mut s = format!(
        "{}: {}\n{}: {} · {}",
        ui.t("Выбранный файл", "Selected file"),
        vis(file_path),
        ui.t("Распознавание", "Classification"),
        field(cls, "kind")?,
        field(cls, "family")?
    );
    for c in list(plan, "candidates")? {
        append(
            &mut s,
            &format!(
                "\n{}: {} · {} · {} · {}",
                ui.t("Совпадение", "Match"),
                id(c, "id")?,
                id(c, "prefix")?,
                path(c, "executable")?,
                field(c, "state")?
            ),
        )?;
    }
    for p in list(plan, "legacy_paths")? {
        let p = p.as_str().ok_or("Invalid legacy path")?;
        append(
            &mut s,
            &format!(
                "\n{}: {}",
                ui.t(
                    "Прежнее окружение; отдельный импорт",
                    "Legacy environment; separate import"
                ),
                vis(p)
            ),
        )?;
    }
    Ok(s)
}
fn identity(cat: Catalog, rows: &[Value]) -> Result<(), String> {
    let ui = cat.ui;
    let Some(file) = ui.file()? else {
        return Ok(());
    };
    let file = file
        .to_str()
        .filter(|s| Path::new(s).is_absolute())
        .ok_or("Expected absolute Windows file path")?;
    let first = cat.get(&["--identity-preview", "--", file])?;
    if first["action"] != "choose-environment"
        || !first["approval"].is_null()
        || !first["selected"].is_null()
    {
        return Err("Invalid environment choice preview".into());
    }
    let environments = envs(rows)?;
    let mut opts = vec![(
        "new".into(),
        ui.t("Новая личная среда", "New private environment").into(),
    )];
    opts.extend(
        environments
            .iter()
            .map(|(id, p)| (id.clone(), format!("{} · {}", id, vis(p)))),
    );
    let Some(choice) = ui.choose(
        &format!(
            "{}\n{}",
            ui.t(
                "Выберите окружение (не запуск)",
                "Choose an environment (no launch)"
            ),
            identity_description(ui, &first, file)?
        ),
        &opts,
    )?
    else {
        return Ok(());
    };
    let args: Vec<&str> = if choice == "new" {
        vec!["--new-environment"]
    } else {
        vec!["--environment", &choice]
    };
    let mut request = vec!["--identity-preview"];
    request.extend(&args);
    request.extend(["--", file]);
    let p = cat.get(&request)?;
    if p["action"] != "register" || p["selected"] != choice {
        return Err("Native environment selection changed".into());
    }
    let token = approval(&p)?;
    let description = if choice == "new" {
        ui.t(
            "Новая личная среда (новый UUID, без переноса файлов)",
            "New private environment (new UUID, no file moves)",
        )
        .into()
    } else {
        let current = envs(&cat.rows()?)?;
        let expected = environments
            .get(&choice)
            .ok_or("Unknown selected environment")?;
        if current.get(&choice) != Some(expected) {
            return Err("Environment path changed; reopen catalog".into());
        }
        format!("{} · {}", choice, vis(expected))
    };
    let view=format!("{}\n{}\n{}",ui.t("Зарегистрировать без запуска Windows? Это не установка и не проверка работы программы.","Register without running Windows? This is not installation or a test of the program."),description,identity_description(ui,&p,file)?);
    if view.len() > MAX_REVIEW {
        return Err("Native identity plan is too large to review".into());
    }
    if !ui.ask(&view)? {
        return Ok(());
    }
    let mut request = vec!["--identity", "--confirm", "--approved-plan", token];
    request.extend(args);
    request.extend(["--", file]);
    let r = cat.get(&request)?;
    let app = id(&r, "id")?;
    let pref = id(&r, "prefix")?;
    if choice != "new" && pref != choice {
        return Err(
            "Native registration result mismatches reviewed selection; review catalog".into(),
        );
    }
    let reused = r["reused"]
        .as_bool()
        .ok_or("Unverified registration result")?;
    cat.say(&format!(
        "{}\n{}: {app}\n{}: {pref}\n{}: {reused}\n{}",
        ui.t(
            "Запись зарегистрирована; программа не установлена этим действием и не запущена.",
            "Catalog record registered; not installed or launched by this action."
        ),
        ui.t("Программа", "Application"),
        ui.t("Среда", "Environment"),
        ui.t("Существующий UUID", "Reused UUID"),
        path(&r, "backup")?
    ));
    Ok(())
}
fn app(cat: Catalog, row: &Value) -> Result<(), String> {
    let ui = cat.ui;
    let app = id(row, "id")?;
    let Some(action) = ui.menu(
        &format!(
            "{}: {}\n{}: {}\n{}: {}\n{}",
            ui.t("Программа", "Application"),
            field(row, "name")?,
            ui.t(
                "Состояние записи (не подтверждает работу scope)",
                "Recorded state (not proof of live scope)"
            ),
            field(row, "status")?,
            ui.t("Среда", "Environment"),
            path(row, "prefix_path")?,
            app
        ),
        &[
            (
                "rescan",
                "Предпросмотр поиска приложений в этой среде…",
                "Review discovery in this environment…",
            ),
            (
                "uninstall",
                "План деинсталлятора (только просмотр)…",
                "Uninstaller plan (read-only)…",
            ),
            (
                "repair",
                "План восстановления MSI (только просмотр)…",
                "MSI repair plan (read-only)…",
            ),
            (
                "retire",
                "Предпросмотр архивации среды…",
                "Review environment backup…",
            ),
            (
                "leftovers",
                "Предпросмотр переноса одного остатка…",
                "Review single leftover backup…",
            ),
        ],
    )?
    else {
        return Ok(());
    };
    match action.as_str() {
        "rescan" => import(cat, Some(row)),
        "uninstall" | "repair" => maintenance_read(cat, &app, &action),
        "retire" => retire(cat, &app),
        "leftovers" => leftovers(cat, &app),
        _ => Err("Unknown native action".into()),
    }
}
fn maintenance_read(cat: Catalog, app: &str, action: &str) -> Result<(), String> {
    let ui = cat.ui;
    let flag = if action == "uninstall" {
        "--uninstall-preview"
    } else {
        "--repair-preview"
    };
    let p = cat.get(&["--maintenance", flag, app])?;
    if p["application"] != app || p["operation"] != action {
        return Err("Maintenance preview mismatch".into());
    }
    approval(&p)?;
    let args = list(&p, "command")?;
    if args.is_empty() {
        return Err("Empty maintenance command".into());
    }
    let mut view=format!("{}\n{} · {}\n{}: {}\n{}: {}\n{}",ui.t("Только просмотр: запуск этого плана в нативном интерфейсе пока не поддержан. Программа Windows не запущена.","Read-only: execution of this plan is unavailable in the native view. No Windows process was launched."),field(&p,"name")?,app,ui.t("Среда","Environment"),path(&p,"prefix_path")?,ui.t("Действие","Operation"),action,field(&p,"warning")?);
    for (i, a) in args.iter().enumerate() {
        append(
            &mut view,
            &format!(
                "\n{} {i}: {}",
                ui.t("Аргумент", "Argument"),
                vis(a.as_str().ok_or("Invalid maintenance argument")?)
            ),
        )?;
    }
    cat.say(&view);
    Ok(())
}
fn apps_summary(ui: Ui, p: &Value, view: &mut String) -> Result<(), String> {
    for a in list(p, "applications")? {
        append(
            view,
            &format!(
                "\n{}: {} · {} · {}\n{}",
                ui.t("Связанная запись", "Associated record"),
                id(a, "id")?,
                field(a, "name")?,
                field(a, "status")?,
                field(a, "executable")?
            ),
        )?;
    }
    Ok(())
}
fn eligible(cat: Catalog, p: &Value, view: &str) -> Result<bool, String> {
    match p["eligible"].as_bool() {
        Some(true) => Ok(true),
        Some(false) => {
            cat.say(&format!(
                "{view}\n{}: {}",
                cat.ui.t("Действие недоступно", "Action unavailable"),
                field(p, "reason")?
            ));
            Ok(false)
        }
        None => Err("Unverified eligibility".into()),
    }
}
fn moved(cat: Catalog, r: &Value) -> Result<(), String> {
    let ui = cat.ui;
    cat.say(&format!(
        "{}\n{}: {}\n{}: {}\n{}: {}",
        ui.t(
            "Перенос в резервную копию подтверждён; файлы не удалены.",
            "Move to backup confirmed; files were not deleted."
        ),
        ui.t("Резервная копия", "Backup"),
        path(r, "backup")?,
        ui.t("Журнал восстановления", "Recovery journal"),
        id(r, "journal")?,
        ui.t("Копия каталога", "Catalog backup"),
        path(r, "database_backup")?
    ));
    Ok(())
}
fn retire(cat: Catalog, app: &str) -> Result<(), String> {
    let ui = cat.ui;
    let p = cat.get(&["--maintenance", "--retire-preview", app])?;
    if p["id"] != app {
        return Err("Retirement target changed".into());
    }
    let mut view=format!("{}\n{}\n{}",ui.t("Переместить всю среду в резервную копию? Файлы и сохранения (saves) останутся в резервной копии. Ярлыки и внешние установщики не удаляются. Служба проверит актуальные scope перед переносом.","Move the entire environment to backup? All files, including saves, remain in backup. External installers and shortcuts are not removed. The service will recheck live scopes before moving anything."),path(&p,"prefix")?,field(&p,"data")?);
    apps_summary(ui, &p, &mut view)?;
    if !eligible(cat, &p, &view)? {
        return Ok(());
    }
    let token = approval(&p)?;
    if ui.ask(&view)? {
        moved(
            cat,
            &cat.get(&[
                "--maintenance",
                "--retire-id",
                app,
                "--confirm",
                "--approved-plan",
                token,
            ])?,
        )?
    }
    Ok(())
}
fn leftovers(cat: Catalog, app: &str) -> Result<(), String> {
    let ui = cat.ui;
    let p = cat.get(&["--maintenance", "--leftovers-id", app])?;
    let token = approval(&p)?;
    let size = p["size"].as_u64().ok_or("Invalid leftover size")?;
    let view = format!(
        "{}\n{}\n{size} B\n{}",
        ui.t(
            "Переместить только этот проверенный файл в резервную копию? Без удаления. Служба проверит актуальные scope.",
            "Move only this verified file to backup? No deletion. The service will recheck live scopes."
        ),
        path(&p, "file")?,
        app
    );
    if ui.ask(&view)? {
        let r = cat.get(&[
            "--maintenance",
            "--cleanup-id",
            app,
            "--confirm",
            "--approved-plan",
            token,
        ])?;
        if r["bytes_moved"].as_u64() != Some(size) || r["bytes_reclaimed"].as_u64() != Some(0) {
            return Err("Leftover result unverified; inspect recovery journal".into());
        }
        moved(cat, &r)?
    }
    Ok(())
}
fn restore(cat: Catalog, file: bool) -> Result<(), String> {
    let ui = cat.ui;
    let o = ui
        .cmd("--entry")
        .arg(format!(
            "--text={}",
            ui.t("UUID журнала восстановления", "Recovery journal UUID")
        ))
        .output()
        .map_err(|e| e.to_string())?;
    if o.status.code() == Some(1) {
        return Ok(());
    }
    if !o.status.success() {
        return Err("Journal entry failed".into());
    }
    let id = String::from_utf8(o.stdout).map_err(|e| e.to_string())?;
    let id = id.trim_end();
    if !contract::uuid(id) {
        return Err("Invalid recovery journal UUID".into());
    }
    let (preview, apply, origin) = if file {
        ("--restore-file-preview", "--restore-file-id", "source")
    } else {
        ("--restore-preview", "--restore-id", "origin")
    };
    let p = cat.get(&["--maintenance", preview, id])?;
    let expected = text(&p, origin)?;
    let mut view = format!(
        "{}\n{}: {id}\n{}: {}\n{}: {}",
        ui.t(
            "Восстановить исходное расположение из этой резервной копии? Служба проверит актуальные scope.",
            "Restore the original location from this backup? The service will recheck live scopes."
        ),
        ui.t("Журнал", "Journal"),
        ui.t("Исходный путь", "Original path"),
        path(&p, origin)?,
        ui.t("Резервная копия", "Backup"),
        path(&p, "backup")?
    );
    if !file {
        apps_summary(ui, &p, &mut view)?;
        for k in [
            "at_origin",
            "at_backup",
            "database_before",
            "database_after",
        ] {
            let b = p[k].as_bool().ok_or("Invalid recovery state")?;
            append(&mut view, &format!("\n{k}: {b}"))?;
        }
    }
    if !eligible(cat, &p, &view)? {
        return Ok(());
    }
    let token = approval(&p)?;
    if ui.ask(&view)? {
        let r = cat.get(&[
            "--maintenance",
            apply,
            id,
            "--confirm",
            "--approved-plan",
            token,
        ])?;
        if r["restored"] != true || r["path"] != expected {
            return Err("Restore result unverified; inspect recovery journal".into());
        }
        let changed = r["changed"].as_bool().ok_or("Restore result unverified")?;
        cat.say(&format!(
            "{}\n{}",
            if changed {
                ui.t("Восстановление подтверждено", "Restore confirmed")
            } else {
                ui.t(
                    "Путь уже восстановлен; изменений нет",
                    "Already restored; no changes",
                )
            },
            path(&r, "path")?
        ))
    }
    Ok(())
}
