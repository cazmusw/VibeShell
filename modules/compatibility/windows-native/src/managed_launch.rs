//! Candidate managed launch bridge; same v1 catalog and scope keys, no execution
//! via Python or host shell. Unknown identities are reviewed, never created here.
use crate::{check_file, classifier, exact_dir, lifecycle, open, schema, uid, R};
use mosaic_proton_launch::{
    launch_guarded, legacy_key,
    profile::{Family, Profile},
    require_user, Launch, Runner, Tools,
};
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::Value;
use std::{
    env,
    ffi::OsString,
    fs::{File, OpenOptions},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

#[derive(Default)]
struct Options {
    confirm: bool,
    install: bool,
    restart: bool,
    command: Option<String>,
    id: Option<String>,
    path: Option<PathBuf>,
    environment: Option<String>,
    runner: Option<Family>,
    approval: Option<String>,
    config: Option<String>,
}
fn family(s: &str) -> R<Family> {
    Ok(match s {
        "auto" => Family::Auto,
        "ge-proton" => Family::GeProton,
        "wineland" => Family::Wineland,
        "wine-stable" => Family::WineStable,
        "wine-staging" => Family::WineStaging,
        _ => return Err("unknown runtime family".into()),
    })
}
fn unique<T>(dst: &mut Option<T>, v: T) -> R<()> {
    if dst.replace(v).is_some() {
        Err("duplicate option".into())
    } else {
        Ok(())
    }
}
fn set(dst: &mut bool) -> R<()> {
    if *dst {
        Err("duplicate flag".into())
    } else {
        *dst = true;
        Ok(())
    }
}
fn parse(args: Vec<String>) -> R<(Tools, Options)> {
    let mut options = Options::default();
    let (mut wine, mut staging, mut claude, mut wineland) = (None, None, None, None);
    let mut pos = Vec::new();
    let mut it = args.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--" => {
                unique(
                    &mut options.path,
                    PathBuf::from(it.next().ok_or("missing literal file")?),
                )?;
                if it.next().is_some() {
                    return Err("unexpected file arguments".into());
                }
                break;
            }
            "--wine" => unique(
                &mut wine,
                PathBuf::from(it.next().ok_or("missing Wine path")?),
            )?,
            "--wine-staging" => unique(
                &mut staging,
                PathBuf::from(it.next().ok_or("missing staging path")?),
            )?,
            "--claude-installer" => unique(
                &mut claude,
                PathBuf::from(it.next().ok_or("missing dedicated installer path")?),
            )?,
            "--wineland" => unique(
                &mut wineland,
                PathBuf::from(it.next().ok_or("missing Wineland path")?),
            )?,
            "--restart" => set(&mut options.restart)?,
            "--confirm" => set(&mut options.confirm)?,
            "--install" => set(&mut options.install)?,
            "--runner" => unique(
                &mut options.runner,
                family(&it.next().ok_or("missing runner family")?)?,
            )?,
            "--environment" => unique(
                &mut options.environment,
                it.next().ok_or("missing environment ID")?,
            )?,
            "--approved-plan" => unique(
                &mut options.approval,
                it.next().ok_or("missing reviewed plan")?,
            )?,
            "--configuration" => unique(
                &mut options.config,
                it.next().ok_or("missing configuration")?,
            )?,
            "--inspect" | "--list" | "--migrate" | "--migrate-preview" | "--init-catalog"
            | "--backup-catalog" => unique(&mut options.command, arg)?,
            "--launch-id"
            | "--uninstall-id"
            | "--repair-id"
            | "--uninstall-preview"
            | "--repair-preview"
            | "--logs-id"
            | "--folder-id"
            | "--shortcut-id"
            | "--config-id"
            | "--rollback-id"
            | "--rescan-preview"
            | "--rescan-id"
            | "--retire-preview"
            | "--retire-id"
            | "--leftovers-id"
            | "--cleanup-id" => {
                unique(&mut options.id, it.next().ok_or("missing application ID")?)?;
                unique(&mut options.command, arg)?;
            }
            _ if arg.starts_with('-') => return Err("unknown or unsupported managed option".into()),
            _ => pos.push(PathBuf::from(arg)),
        }
    }
    if pos.len() == 6 {
        let path = pos.pop().unwrap();
        unique(&mut options.path, path)?
    }
    let [setpriv, umu, ge_proton, systemd_run, systemctl]: [PathBuf; 5] =
        pos.try_into().map_err(|_| "expected five runtime paths")?;
    if [&setpriv, &umu, &ge_proton, &systemd_run, &systemctl]
        .into_iter()
        .chain(
            [
                wine.as_ref(),
                staging.as_ref(),
                claude.as_ref(),
                wineland.as_ref(),
            ]
            .into_iter()
            .flatten(),
        )
        .any(|p| !p.is_absolute())
    {
        return Err("runtime paths must be absolute".into());
    }
    Ok((
        Tools {
            setpriv,
            umu,
            ge_proton,
            systemd_run,
            systemctl,
            wine,
            wine_staging: staging,
            claude_installer: claude,
            wineland,
        },
        options,
    ))
}
#[derive(Clone, Debug)]
struct Row {
    id: String,
    prefix: String,
    path: PathBuf,
    exe: PathBuf,
    signature: String,
    config: String,
    runner: String,
    stored_family: Option<String>,
    legacy: bool,
    status: String,
    last_launch: Option<i64>,
    uninstall: String,
}
impl Row {
    fn static_equal(&self, b: &Self) -> bool {
        self.id == b.id
            && self.prefix == b.prefix
            && self.path == b.path
            && self.exe == b.exe
            && self.signature == b.signature
            && self.config == b.config
            && self.runner == b.runner
            && self.stored_family == b.stored_family
            && self.legacy == b.legacy
            && self.uninstall == b.uninstall
    }
}
fn row(db: &Connection, id: &str) -> R<Row> {
    if !lifecycle::valid_id(id) {
        return Err("invalid registered application ID".into());
    }
    let r=db.query_row("SELECT a.id,a.prefix,p.path,a.executable,a.signature,a.config,a.runner,pr.runner,p.legacy,a.status,a.last_launch,a.uninstall FROM applications a JOIN prefixes p ON p.id=a.prefix LEFT JOIN prefix_runner pr ON pr.prefix=a.prefix WHERE a.id=?1",[id],|r|Ok(Row{id:r.get(0)?,prefix:r.get(1)?,path:PathBuf::from(r.get::<_,String>(2)?),exe:PathBuf::from(r.get::<_,String>(3)?),signature:r.get(4)?,config:r.get(5)?,runner:r.get(6)?,stored_family:r.get(7)?,legacy:r.get(8)?,status:r.get(9)?,last_launch:r.get(10)?,uninstall:r.get(11)?}))?;
    if !lifecycle::valid_id(&r.prefix)
        || !matches!(
            r.status.as_str(),
            "ready"
                | "installed"
                | "installer-finished"
                | "needs-discovery"
                | "cancelled"
                | "failed"
                | "uninstall-returned"
        )
    {
        return Err("application state is not a reviewed runnable v1 state".into());
    }
    Ok(r)
}
fn data_dir() -> R<PathBuf> {
    env::var_os("XDG_DATA_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or("missing XDG data home".into())
}
/// Under the exclusive v1 environment guard, verify every configured sibling
/// (even retired/status-stale records), and the current application's alternate
/// legacy namespace. A crashed owner may have released its flock but left a
/// user scope running. Only the exact scope guarded by launch_guarded is skipped.
fn verify_siblings(db: &Connection, t: &Tools, r: &Row, guarded_key: Option<&str>) -> R<()> {
    let mut stmt =
        db.prepare("SELECT id,executable FROM applications WHERE prefix=?1 ORDER BY id LIMIT 129")?;
    let rows: Vec<(String, String)> = stmt
        .query_map([&r.prefix], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    if rows.len() > 128 {
        return Err("too many sibling applications to verify".into());
    }
    let mut keys = std::collections::BTreeSet::new();
    for (id, exe) in rows {
        if !lifecycle::valid_id(&id) {
            return Err("invalid sibling app identity".into());
        }
        keys.insert(id);
        if r.legacy {
            let source = Path::new(&exe);
            if !source.is_absolute()
                || source.components().any(|c| {
                    matches!(
                        c,
                        std::path::Component::ParentDir | std::path::Component::CurDir
                    )
                })
            {
                return Err("unverified legacy scope source path".into());
            }
            keys.insert(legacy_key(source));
        }
    }
    if let Some(key) = guarded_key {
        keys.remove(key);
    }
    mosaic_proton_launch::scope_guard::require_inactive(&t.systemctl, &keys)
}
fn prefix_stamp(data: &Path, r: &Row) -> R<(u64, u64)> {
    let f = lifecycle::check_prefix(data, &r.path)?;
    let m = f.metadata()?;
    if m.mode() & 0o022 != 0 {
        return Err("environment directory is writable by other users".into());
    }
    Ok((m.dev(), m.ino()))
}
fn env_lock(root: &Path, prefix: &str, exclusive: bool) -> R<File> {
    let dir = lifecycle::private_child(&lifecycle::dir_at(root)?, ".locks")?;
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(lifecycle::fdpath(&dir).join(format!("env-{prefix}")))?;
    let m = f.metadata()?;
    if !m.is_file() || m.nlink() != 1 || m.uid() != uid() || m.mode() & 0o077 != 0 {
        return Err("unsafe environment guard".into());
    }
    if unsafe {
        libc::flock(
            f.as_raw_fd(),
            (if exclusive {
                libc::LOCK_EX
            } else {
                libc::LOCK_SH
            }) | libc::LOCK_NB,
        )
    } != 0
    {
        return Err("environment is busy".into());
    }
    Ok(f)
}
fn target_args(path: &Path, info: &Value, install: bool) -> R<Vec<OsString>> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let kind = info["kind"].as_str().ok_or("unclassified source")?;
    if kind == "unsupported" {
        return Err("unsupported image; nothing run".into());
    }
    if kind == "installer" && !install {
        return Err("choose Install explicitly for the recognized installer".into());
    }
    if install && !matches!(kind, "choice" | "installer") {
        return Err("selected action is not an installation".into());
    }
    let host = path.to_str().ok_or("non-UTF8 Windows source")?;
    let z = || format!("Z:{}", host.replace('/', "\\"));
    Ok(match ext.as_str() {
        "exe" if kind == "choice" || kind == "installer" => vec![path.as_os_str().into()],
        "msi" if kind == "installer" => vec!["msiexec".into(), "/i".into(), z().into()],
        "msp" if kind == "patch" => vec!["msiexec".into(), "/p".into(), z().into()],
        "reg" if kind == "registry" => vec!["regedit".into(), z().into()],
        // An unverified Shell Link can contain command-line payloads; do not execute
        // it as an unchecked shell association. Resolve and register its actual target.
        "lnk" => {
            return Err("review and register the resolved shortcut target before launching".into())
        }
        "bat" | "cmd"
            if kind == "script"
                && !host
                    .contains(['%', '!', '&', '|', '<', '>', '(', ')', '^', '"', '\r', '\n']) =>
        {
            vec!["cmd".into(), "/d".into(), "/c".into(), z().into()]
        }
        _ => {
            return Err(
                "format/extension mismatch, unsafe command path or unsupported operation".into(),
            )
        }
    })
}
fn event(db: &Connection, id: &str, message: &str) -> R<()> {
    db.execute(
        "INSERT INTO events(app,at,event) VALUES(?1,unixepoch(),?2)",
        params![id, message],
    )?;
    db.execute(
        "DELETE FROM events WHERE seq < (SELECT max(seq)-2048 FROM events)",
        [],
    )?;
    Ok(())
}
fn family_name(t: &Tools, r: &Runner) -> &'static str {
    match r {
        Runner::Wine(p) if t.wine_staging.as_ref() == Some(p) => "wine-staging",
        Runner::Wine(_) => "wine-stable",
        Runner::Proton(p) if t.wineland.as_ref() == Some(p) => "wineland",
        Runner::Proton(_) => "ge-proton",
    }
}
fn same_inode(path: &Path, stamp: (u64, u64)) -> R<()> {
    if check_file(path)? != stamp {
        return Err("catalog replaced; review again".into());
    }
    Ok(())
}
fn choose_id(db: &Connection, a: &Options) -> R<String> {
    if let Some(id) = &a.id {
        if a.path.is_some() || a.environment.is_some() {
            return Err("cannot override registered file or environment".into());
        }
        return Ok(id.clone());
    }
    let file = a.path.as_ref().ok_or("choose a registered Windows file")?;
    let source = lifecycle::external_source(file)?;
    let (signature, _) = lifecycle::sample(&source)?;
    let mut st=db.prepare("SELECT id FROM applications WHERE executable=?1 AND signature=?2 AND status NOT IN('retired','removed') AND (?3 IS NULL OR prefix=?3) ORDER BY id LIMIT 2")?;
    let xs: Vec<String> = st
        .query_map(
            params![
                file.to_str().ok_or("invalid path")?,
                signature,
                a.environment
            ],
            |r| r.get(0),
        )?
        .collect::<rusqlite::Result<_>>()?;
    match xs.as_slice(){[id]=>Ok(id.clone()),_=>Err("source unregistered or ambiguous; review --identity-preview and explicitly select an environment before launch".into())}
}
fn read_source(r: &Row, a: &Options) -> R<(File, lifecycle::Stamp, Value, Vec<OsString>)> {
    let source = lifecycle::external_source(&r.exe)?;
    let (signature, stamp) = lifecycle::sample(&source)?;
    if signature != r.signature {
        return Err("registered source changed; review its identity before launching".into());
    }
    let info = classifier::inspect_pinned(&r.exe, &source)?;
    let argv = target_args(&r.exe, &info, a.install)?;
    // Registration and a successful launch bind exact sampled identity. Only
    // the already-reviewed GUI executable can be opened via its existing shortcut.
    let familiar = info["suggestion"] == "launch"
        && info["kind"] == "choice"
        && (r.status == "installed" || (r.status == "ready" && r.last_launch.is_some()));
    if !a.confirm && (!familiar || a.install || a.restart || a.runner.is_some()) {
        return Err(
            "confirm the classified file/source and selected environment before execution".into(),
        );
    }
    Ok((source, stamp, info, argv))
}
fn launch(t: Tools, a: Options) -> R<i32> {
    require_user()?;
    let operation = a.command.as_deref().unwrap_or("--launch-id");
    let maintenance = matches!(operation, "--repair-id" | "--uninstall-id");
    if a.config.is_some()
        || maintenance
            && (!a.confirm || a.approval.is_none() || a.install || a.restart || a.runner.is_some())
        || !maintenance && a.approval.is_some()
    {
        return Err("confirmation, file, runner or plan does not match launch operation".into());
    }
    // Do not change environment state or create new catalog rows by running a file.
    let data = data_dir()?;
    let root = data.join("mosaic/windows");
    exact_dir(&root, true)?;
    let path = root.join("applications.db");
    let dbid = check_file(&path)?;
    let db = open(&path, false)?;
    schema(&db)?;
    let id = choose_id(&db, &a)?;
    let r = row(&db, &id)?;
    let prefix_id = prefix_stamp(&data, &r)?;
    let profile = Profile::parse(&r.config)?;
    let source = if maintenance {
        None
    } else {
        Some(read_source(&r, &a)?)
    };
    let args = if let Some((_, _, _, argv)) = &source {
        argv.clone()
    } else {
        crate::maintenance::approved(
            &db,
            &data,
            &id,
            operation == "--repair-id",
            a.approval
                .as_deref()
                .ok_or("missing approved maintenance plan")?,
        )?
    };
    let special = !maintenance
        && r.exe.file_name().and_then(|x| x.to_str()).is_some_and(|s| {
            ["loliland.exe", "claude setup.exe", "claudesetup.exe"]
                .contains(&s.to_ascii_lowercase().as_str())
        });
    let fallback =
        r.stored_family
            .as_deref()
            .map(family)
            .transpose()?
            .or(if r.legacy && !special {
                Some(
                    if r.path
                        .parent()
                        .and_then(Path::file_name)
                        .is_some_and(|x| x == "windows-wine")
                    {
                        Family::WineStable
                    } else {
                        Family::GeProton
                    },
                )
            } else if r.runner == "wine-stable" && !special {
                Some(Family::WineStable)
            } else {
                None
            });
    // Maintenance must use the recorded environment, not a filename-based
    // bootstrapper (notably Claude's dedicated installer wrapper).
    let request = a.runner.unwrap_or(profile.family());
    let request = if maintenance && request == Family::Auto {
        fallback.ok_or(
            "the environment's runner is unknown; select and save it before reviewing maintenance",
        )?
    } else {
        request
    };
    let runner = t.select(request, fallback, &r.exe)?;
    let selected_family = family_name(&t, &runner);
    let version = match &runner {
        Runner::Wine(p) | Runner::Proton(p) => {
            p.to_str().ok_or("non-UTF8 runtime path")?.to_owned()
        }
    };
    let risky = maintenance
        || a.install
        || source
            .as_ref()
            .is_some_and(|(_, _, i, _)| i["kind"] != "choice");
    // A runner override for an already-used prefix must not run side by
    // side with applications using a different engine.
    let exclusive = risky
        || r.stored_family
            .as_ref()
            .is_some_and(|f| f != selected_family);
    if risky && a.restart {
        return Err("cannot restart a maintenance or installation operation".into());
    }
    // Lock the original v1 environment identity. Read-only application launches
    // share this guard; installation/maintenance/registry writes take it exclusively.
    let _env = env_lock(&root, &r.prefix, exclusive)?;
    let oldroot = data.join("mosaic-shell/windows-proton");
    let old_root_present = match oldroot.symlink_metadata() {
        Ok(_) => true,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e.into()),
    };
    let (lock_dir, key) = if r.legacy && old_root_present {
        exact_dir(&oldroot, true)?;
        lifecycle::private_child(&lifecycle::dir_at(&oldroot)?, ".locks")?;
        (oldroot.join(".locks"), legacy_key(&r.exe))
    } else {
        (root.join(".locks"), id.clone())
    };
    let cwd = if maintenance && !r.exe.parent().is_some_and(Path::is_dir) {
        r.path.clone()
    } else if maintenance {
        r.exe.parent().unwrap().into()
    } else {
        profile
            .cwd()
            .unwrap_or(r.exe.parent().ok_or("missing working directory")?)
            .to_owned()
    };
    let maintenance_args = maintenance.then(|| args.clone());
    let argv = profile.arguments(args, a.install, maintenance);
    let plan = Launch {
        exe: r.exe.clone(),
        prefix: r.path.clone(),
        lock_dir,
        key,
        argv,
        cwd,
        profile,
        runner,
        restart: a.restart,
        wait_for_descendants: true,
    };
    let label = if a.install {
        "install"
    } else if maintenance {
        if operation == "--repair-id" {
            "repair"
        } else {
            "uninstall"
        }
    } else {
        "launch"
    };
    let run = launch_guarded(
        &t,
        &plan,
        |starting, _active| {
            same_inode(&path, dbid)?;
            let mut fresh = open(&path, true)?;
            let tx = fresh.transaction_with_behavior(TransactionBehavior::Immediate)?;
            schema(&tx)?;
            let current = row(&tx, &id)?;
            let restart_established = r.stored_family.is_none()
                && current.stored_family.as_deref() == Some(selected_family);
            let mut compare = current.clone();
            if restart_established {
                compare.stored_family = None;
            }
            if !r.static_equal(&compare) || prefix_stamp(&data, &current)? != prefix_id {
                return Err("catalog target, runtime or environment changed; review again".into());
            }
            if exclusive {
                // For an explicit restart the current active scope is the only
                // allowed stop target. Before spawn verify its inactivity too.
                // Run the potentially slow manager probes before final source
                // and maintenance revalidation, never after it.
                verify_siblings(&tx, &t, &current, (!starting).then_some(plan.key.as_str()))?;
            }
            if let Some((source, stamp, info, args)) = &source {
                let (next, next_stamp, next_info, next_args) = read_source(&current, &a)?;
                if lifecycle::stamp(source)? != *stamp
                    || lifecycle::stamp(&next)? != *stamp
                    || *stamp != next_stamp
                    || *info != next_info
                    || *args != next_args
                {
                    return Err("classified source changed before launch".into());
                }
            }
            if let Some(argv) = &maintenance_args {
                if crate::maintenance::approved(
                    &tx,
                    &data,
                    &id,
                    operation == "--repair-id",
                    a.approval
                        .as_deref()
                        .ok_or("missing approved maintenance plan")?,
                )? != *argv
                {
                    return Err("reviewed maintenance argv changed".into());
                }
            }
            if starting {
                // Commit the first attempted engine before spawning: a failed
                // bootstrapper may already have modified the prefix. This is
                // family selection, not evidence that installation succeeded.
                if !maintenance {
                    tx.execute(
                        "INSERT OR IGNORE INTO prefix_runner VALUES(?1,?2)",
                        params![r.prefix, selected_family],
                    )?;
                }
                event(&tx, &id, &format!("requested {label}"))?
            }
            tx.commit()?;
            Ok(())
        },
        |status| {
            same_inode(&path, dbid)?;
            let mut fresh = open(&path, true)?;
            let tx = fresh.transaction_with_behavior(TransactionBehavior::Immediate)?;
            schema(&tx)?;
            let current = row(&tx, &id)?;
            // Never apply completion to a replacement app, moved profile or changed source.
            if current.prefix != r.prefix
                || current.exe != r.exe
                || current.signature != r.signature
                || prefix_stamp(&data, &current)? != prefix_id
            {
                return Err("catalog identity changed during execution; result not applied".into());
            }
            let state = if status != 0 {
                if current.config == r.config && current.runner == r.runner {
                    let previous: Option<String> = tx.query_row(
                        "SELECT previous FROM applications WHERE id=?1",
                        [&id],
                        |r| r.get(0),
                    )?;
                    if let Some(raw) = previous {
                        let prev = Profile::parse(&raw)?;
                        let fam = match prev.family() {
                            Family::Auto => "auto",
                            Family::Wineland => "wineland",
                            Family::GeProton => "ge-proton",
                            Family::WineStable => "wine-stable",
                            Family::WineStaging => "wine-staging",
                        };
                        tx.execute("UPDATE applications SET config=previous,previous=NULL,runner=?1 WHERE id=?2",params![fam,id])?;
                    }
                }
                if [130, 143, 1602].contains(&status) {
                    "cancelled"
                } else {
                    "failed"
                }
            } else {
                tx.execute(
                    "INSERT OR IGNORE INTO prefix_runner VALUES(?1,?2)",
                    params![r.prefix, selected_family],
                )?;
                tx.execute(
                    "UPDATE applications SET last_launch=unixepoch(),runner_version=?1 WHERE id=?2",
                    params![version, id],
                )?;
                if let Some(requested) = a.runner {
                    if current.config == r.config && current.runner == r.runner {
                        let name = match requested {
                            Family::Auto => "auto",
                            Family::GeProton => "ge-proton",
                            Family::Wineland => "wineland",
                            Family::WineStable => "wine-stable",
                            Family::WineStaging => "wine-staging",
                        };
                        let mut cfg: Value = serde_json::from_str(&r.config)?;
                        if cfg["runner"] != name {
                            cfg["runner"] = name.into();
                            tx.execute("UPDATE applications SET previous=config,config=?1,runner=?2 WHERE id=?3",params![cfg.to_string(),name,id])?;
                        }
                    }
                }
                if operation == "--uninstall-id" {
                    // A successful maintenance exit is not proof of uninstallation.
                    // Preserve shortcuts and registered state for reviewed discovery.
                    "uninstall-returned"
                } else if operation == "--repair-id" || a.install {
                    "needs-discovery"
                } else if current.status == "installed" {
                    "installed"
                } else {
                    "ready"
                }
            };
            tx.execute(
                "UPDATE applications SET status=?1 WHERE id=?2",
                params![state, id],
            )?;
            event(&tx, &id, state)?;
            tx.commit()?;
            Ok(())
        },
    )?;
    Ok(run)
}
pub fn dispatch(args: Vec<String>) -> R<i32> {
    let (tools, opts) = parse(args)?;
    let command = opts.command.as_deref().unwrap_or("--launch-id");
    if matches!(command, "--launch-id" | "--repair-id" | "--uninstall-id") {
        return launch(tools, opts);
    }
    if opts.install || opts.restart || opts.runner.is_some() || opts.environment.is_some() {
        return Err("unrelated launch flags on catalog operation".into());
    }
    let mut converted = vec![command.to_owned()];
    if let Some(id) = opts.id {
        converted.push(id)
    }
    if opts.confirm {
        converted.push("--confirm".into())
    }
    if let Some(approval) = opts.approval {
        converted.extend(["--approved-plan".into(), approval])
    }
    if let Some(config) = opts.config {
        converted.extend(["--configuration".into(), config])
    }
    if let Some(path) = opts.path {
        if command != "--inspect" {
            return Err("unexpected file in this catalog command".into());
        }
        converted.extend([
            "--".into(),
            path.to_str().ok_or("invalid source path")?.into(),
        ]);
    }
    let value = if matches!(
        command,
        "--uninstall-preview"
            | "--repair-preview"
            | "--retire-preview"
            | "--retire-id"
            | "--leftovers-id"
            | "--cleanup-id"
    ) {
        crate::maintenance::command(&converted)?
    } else {
        crate::run_args(converted)?
    };
    println!("{value}");
    Ok(0)
}
