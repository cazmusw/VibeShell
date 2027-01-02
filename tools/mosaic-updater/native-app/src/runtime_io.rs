//! Blocking adapters: call on a worker thread. Every project-facing Nix eval
//! uses one bounded, private snapshot of the installed allowlist, fixed outputs,
//! pure evaluation and no writable lock. Nothing here activates a generation.
mod command;
mod desktop;
#[cfg(test)]
mod tests;
use mosaic_updater_storage::snapshot::Snapshot;
use serde_json::{json, Map, Value as V};
use std::{fs, io::Read, path::Path, time::Duration};
type Result<T> = std::result::Result<T, String>;
const NIX: &[&str] = &[
    "--extra-experimental-features",
    "nix-command flakes",
    "--option",
    "accept-flake-config",
    "false",
    "--option",
    "allow-import-from-derivation",
    "false",
    "--option",
    "pure-eval",
    "true",
];
fn snapshot(root: &Path) -> Result<Snapshot> {
    let inputs: Vec<String> =
        serde_json::from_slice(include_bytes!("../../resources/transaction-inputs.json"))
            .map_err(|_| "invalid installed input list")?;
    let s = Snapshot::capture(root, &inputs)
        .map_err(|e| format!("source snapshot refused ({:?})", e.kind()))?;
    let lock = mosaic_updater_storage::project_files::read_lock(s.path())
        .map_err(|_| "cannot read snapshot lock")?;
    mosaic_updater_core::project::verify_lock(&lock)?;
    Ok(s)
}
fn verify(s: &Snapshot) -> Result<()> {
    s.verify()
        .map_err(|_| "project changed: please retry".into())
}
fn eval(s: &Snapshot, out: &str, expr: Option<&str>) -> Result<V> {
    let target = format!("path:.#{out}");
    let mut args = NIX.to_vec();
    args.extend([
        "eval",
        "--no-update-lock-file",
        "--no-write-lock-file",
        "--json",
        &target,
    ]);
    if let Some(e) = expr {
        args.extend(["--apply", e]);
    }
    let data = command::run("nix", &args, Some(s.path()), Duration::from_secs(180))?;
    serde_json::from_str(&data).map_err(|_| "nix: invalid JSON".into())
}
fn attr(s: &str) -> bool {
    s.len() <= 512
        && s.split('.').all(|c| {
            !c.is_empty()
                && c.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b))
        })
}
fn source(s: &str) -> bool {
    (1..=81).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphabetic()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
fn channels(s: &Snapshot, requested: Option<&str>) -> Result<Vec<String>> {
    let ctx = eval(
        s,
        "mosaicApplications",
        Some("x: { inherit (x) system channels; }"),
    )?;
    let all = ctx["channels"]
        .as_object()
        .ok_or("missing pinned channels")?;
    let mut names: Vec<_> =
        requested.map_or_else(|| all.keys().cloned().collect(), |c| vec![c.into()]);
    names.sort();
    if !ctx["system"].is_string()
        || names.is_empty()
        || names.iter().any(|k| {
            !source(k)
                || !all
                    .get(k)
                    .and_then(|v| v["revision"].as_str())
                    .is_some_and(|p| p.len() == 40 && p.bytes().all(|b| b.is_ascii_hexdigit()))
        })
    {
        return Err("unknown or unpinned channel".into());
    }
    Ok(names)
}
fn query(
    s: &Snapshot,
    channel: &str,
    prefix: &str,
    names: Option<&[String]>,
    details: bool,
) -> Result<V> {
    if !source(channel)
        || !prefix.is_empty() && !attr(prefix)
        || names.is_some_and(|n| n.len() > 24 || n.iter().any(|k| !attr(k)))
    {
        return Err("invalid package query".into());
    }
    let mut expr = format!("search: search {{ source = \"{channel}\";");
    if !prefix.is_empty() {
        expr.push_str(&format!(" prefix = \"{prefix}\";"));
    }
    if let Some(keys) = names {
        expr.push_str(" packages = [ ");
        for k in keys {
            expr.push_str(&format!("\"{k}\" "));
        }
        expr.push_str("];");
    }
    if details {
        expr.push_str(" details = true;");
    }
    expr.push_str(" }");
    eval(s, "mosaicPackageSearch", Some(&expr))
}
pub fn catalog_page(
    root: &Path,
    q: &str,
    channel: Option<&str>,
    offset: usize,
    limit: usize,
) -> Result<V> {
    let raw = q.trim();
    let q = raw.strip_prefix("pkgs.").unwrap_or(raw);
    if !(1..=24).contains(&limit) {
        return Err("invalid page size".into());
    }
    if q.is_empty() {
        return Ok(json!({"rows":[],"next_offset":null}));
    }
    if !attr(q) {
        return Err("invalid package name".into());
    }
    let s = snapshot(root)?;
    let sources = channels(&s, channel)?;
    let (prefix, term) = q.rsplit_once('.').unwrap_or(("", q));
    let mut groups = Vec::new();
    for c in &sources {
        groups.push(query(&s, c, prefix, None, false)?)
    }
    let ranked = mosaic_updater_core::evaluate(
        json!({"op":"rank","prefix":prefix,"term":term,"names":groups,"offset":offset,"limit":limit}),
    )?;
    let names: Vec<String> =
        serde_json::from_value(ranked["attributes"].clone()).map_err(|_| "invalid rank result")?;
    let mut data = Vec::new();
    if !names.is_empty() {
        for c in &sources {
            data.push(query(&s, c, "", Some(&names), false)?);
        }
    }
    let mut rows = Vec::new();
    for n in names {
        let mut versions = Map::new();
        let mut unavailable = Map::new();
        let mut preferred = None;
        let mut protected = false;
        let mut grouped = false;
        for (c, d) in sources.iter().zip(&data) {
            let a = &d[&n];
            let version = a["version"].as_str().unwrap_or("");
            versions.insert(c.clone(), json!(version));
            if a["available"].as_bool().unwrap_or(!version.is_empty()) {
                if preferred.is_none() || c == "stable" {
                    preferred = Some(c)
                }
            } else {
                unavailable.insert(c.clone(), a["reason"].clone());
            }
            protected |= a["protected"] == true;
            grouped |= a["grouped"] == true;
        }
        rows.push(json!({"attribute":n,"versions":versions,"preferred":preferred,"protected":protected,"grouped":grouped,"unavailable":unavailable}));
    }
    verify(&s)?;
    Ok(json!({"rows":rows,"next_offset":ranked["next_offset"]}))
}
pub fn catalog_card(root: &Path, name: &str, channel: &str) -> Result<V> {
    if !attr(name) || !source(channel) {
        return Err("invalid package card".into());
    }
    let s = snapshot(root)?;
    channels(&s, Some(channel))?;
    let obj = query(&s, channel, "", Some(&[name.into()]), true)?;
    let mut card = obj[name].as_object().cloned().ok_or("package not found")?;
    let path = card
        .get("storePath")
        .or_else(|| card.get("outPath"))
        .cloned()
        .unwrap_or(V::Null);
    for (k, v) in [
        ("attribute", json!(name)),
        ("source", json!(channel)),
        ("outPath", path),
    ] {
        card.insert(k.into(), v);
    }
    verify(&s)?;
    Ok(V::Object(card))
}
fn profile() -> V {
    let mut args = NIX.to_vec();
    args.extend(["profile", "list", "--json"]);
    command::run("nix", &args, None, Duration::from_secs(15))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(V::Null)
}
fn active_profile(p: &V) -> Vec<(String, &V)> {
    let entries = &p["elements"];
    let pairs: Vec<_> = if let Some(map) = entries.as_object() {
        map.iter().map(|(k, v)| (k.clone(), v)).collect()
    } else {
        entries
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect()
    };
    pairs
        .into_iter()
        .filter(|(_, v)| v["active"].as_bool().unwrap_or(true))
        .collect()
}
fn assemble(
    conf: &V,
    refs: &[String],
    profile: &V,
    proton: Option<&str>,
    shell: Option<&str>,
    desktops: Vec<[String; 5]>,
) -> Result<V> {
    let mut paths: Vec<_> = refs.iter().map(String::as_str).collect();
    for (_, p) in active_profile(profile) {
        paths.extend(
            p["storePaths"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(V::as_str),
        )
    }
    let paths: Vec<_> = paths
        .into_iter()
        .filter_map(|p| Path::new(p).file_name()?.to_str())
        .collect();
    let mut installed: Vec<[String; 2]> = serde_json::from_value(mosaic_updater_core::evaluate(
        json!({"op":"legacy_versions","paths":paths}),
    )?)
    .map_err(|_| "invalid installed rows")?;
    for (name, version, allow_new) in [
        ("proton-ge-bin", proton, true),
        ("mosaic-shell-tools", shell, false),
    ] {
        if let Some(v) = version {
            if let Some(row) = installed.iter_mut().find(|row| row[0] == name) {
                row[1] = v.into()
            } else if allow_new {
                installed.push([name.into(), v.into()])
            }
        }
    }
    let mut configured = Vec::new();
    for (k, v) in conf.as_object().ok_or("invalid configured catalogue")? {
        if let Some(version) = v["version"].as_str() {
            configured.push([
                k.as_str(),
                v["title"].as_str().ok_or("invalid package title")?,
                version,
                v["source"].as_str().ok_or("invalid package source")?,
            ]);
        }
    }
    let pairs = mosaic_updater_core::evaluate(
        json!({"op":"legacy_items","installed":installed,"configured":configured,"desktops":desktops}),
    )?;
    Ok(V::Array(
        pairs
            .as_array()
            .ok_or("invalid item rows")?
            .iter()
            .map(|p| p[1].clone())
            .collect(),
    ))
}
fn limited(path: &Path) -> Option<String> {
    use std::os::unix::fs::OpenOptionsExt;
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .ok()?;
    let m = f.metadata().ok()?;
    if !m.is_file() || m.len() > 8 * 1024 * 1024 {
        return None;
    }
    let mut v = vec![];
    f.take(8 * 1024 * 1024 + 1).read_to_end(&mut v).ok()?;
    if v.len() > 8 * 1024 * 1024 {
        return None;
    }
    Some(String::from_utf8_lossy(&v).into_owned())
}
fn proton_version(raw: &str) -> Option<&str> {
    for (_, part) in raw
        .match_indices("/nix/store/")
        .map(|(i, m)| (i, &raw[i + m.len()..]))
    {
        if let Some((hash, name)) = part.split_once('-') {
            if !hash.is_empty()
                && hash
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            {
                if let Some(v) = name
                    .strip_prefix("proton-ge-bin-")
                    .and_then(|s| s.split_once("-steamcompattool"))
                    .map(|x| x.0)
                    .filter(|s| {
                        s.starts_with("GE-Proton")
                            && s.len() > 8
                            && !s.chars().any(|c| c == '/' || c.is_whitespace())
                    })
                {
                    return Some(v);
                }
            }
        }
    }
    None
}
pub fn list_json(root: &Path) -> Result<V> {
    let s = snapshot(root)?;
    let configured = eval(&s, "mosaicUpdaterCatalog", None)?;
    let sw = Path::new("/run/current-system/sw");
    let resolved = sw.canonicalize().unwrap_or_else(|_| sw.into());
    let refs = command::run(
        "nix-store",
        &[
            "--query",
            "--references",
            resolved.to_str().ok_or("invalid profile path")?,
        ],
        None,
        Duration::from_secs(180),
    )?;
    let refs = refs.lines().map(str::to_owned).collect::<Vec<_>>();
    let profile = profile();
    let exe = limited(&sw.join("bin/mosaic-umu-run"));
    let active = limited(Path::new("/etc/mosaic-updater/catalog.json"))
        .and_then(|s| serde_json::from_str::<V>(&s).ok())
        .unwrap_or(V::Null);
    let result = assemble(
        &configured,
        &refs,
        &profile,
        exe.as_deref().and_then(proton_version),
        active["mosaic-shell-tools"]["version"].as_str(),
        desktop::apps()?.into_iter().map(|a| a.legacy).collect(),
    )?;
    verify(&s)?;
    Ok(result)
}
mod active;
pub fn inventory(root: &Path, saved: &V, draft: &V) -> Result<V> {
    active::read(root, saved, draft)
}
/// Recompute the active inventory in a worker at the user's explicit launch
/// request. Return only an exact immutable desktop filename; never launch here.
pub fn verified_desktop(
    root: &Path,
    saved: &V,
    draft: &V,
    section: &str,
    key: &str,
    id: &str,
) -> Result<std::path::PathBuf> {
    active::verified_desktop(root, saved, draft, section, key, id)
}
/// On the UI thread, immediately before loading the exact Gio filename.
pub fn recheck_desktop(path: &Path) -> bool {
    active::recheck_desktop(path)
}
mod preflight;
pub use preflight::Checked;

pub mod release;
