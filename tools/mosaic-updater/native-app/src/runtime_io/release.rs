//! Read-only update discovery. The project is never the cwd for Nix updates.
//! Frozen proposals must be reviewed before a separately confirmed transaction.
use super::*;
use mosaic_updater_core::project::{digest_bytes, Edit, Project};
use mosaic_updater_storage::project_files::{read_lock, read_manifest};
use std::sync::atomic::{AtomicBool, Ordering};
mod channel;
mod providers;
#[cfg(test)]
mod tests;
const SCHEMA: &[u8] = include_bytes!("../../../resources/package-sources.schema.json");
const MANIFEST: &str = "settings/package-sources.json";
fn unavailable(s: &str) -> String {
    format!("unavailable: {s}")
}
fn running(c: &AtomicBool) -> Result<()> {
    if c.load(Ordering::Acquire) {
        Err("cancelled".into())
    } else {
        Ok(())
    }
}
fn proposal(file: &str, path: V, before: &V, after: &V, raw: &[u8]) -> V {
    json!({"file":file,"path":path,"before":before,"after":after,"baseline_sha256":digest_bytes(raw)})
}
/// One synchronous, cancellable query. Caller owns per-target generations/status history.
pub fn check(root: &Path, kind: &str, target: &str, cancel: &AtomicBool) -> Result<V> {
    running(cancel)?;
    match kind {
        "release" if !providers::supported(target) => {
            return Err(unavailable("no release provider"))
        }
        "shell" if target != "vibeshell" => return Err(unavailable("unknown shell input")),
        "channel" if !source(target) => return Err(unavailable("invalid channel")),
        "release" | "shell" | "channel" => {}
        _ => return Err(unavailable("unknown update type")),
    }
    let s = snapshot(root)?;
    let raw = read_manifest(s.path()).map_err(|_| "missing saved manifest")?;
    let lock = read_lock(s.path()).map_err(|_| "missing saved lock")?;
    let doc = Project::parse(&raw)?.with_lock(&lock)?;
    if doc.checked_content(SCHEMA, s.path())? != raw {
        return Err("validation changed the saved manifest".into());
    }
    running(cancel)?;
    verify(&s)?;
    let mut result = if kind == "release" {
        let (path, before) = providers::target(doc.document(), target)?;
        let current = before
            .get("expectedVersion")
            .or_else(|| before.get("version"))
            .and_then(V::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| unavailable("unknown current version"))?;
        let upstream = providers::discover(target, doc.document(), cancel)?;
        let status = mosaic_updater_core::evaluate(
            json!({"op":"release_status","current":current,"latest":upstream.version}),
        )?;
        let delta = if status == "same" {
            vec![]
        } else {
            let fields = upstream.pin(target, s.path(), cancel)?;
            let mut after = before.clone();
            for (k, v) in fields.as_object().ok_or("invalid pin")? {
                after[k] = v.clone()
            }
            if before.get("url").is_some() {
                after["url"] = json!(upstream.url)
            }
            let p = proposal(MANIFEST, path, &before, &after, &raw);
            // Reject unsupported recipe shapes before presenting a stageable suggestion.
            let mut staged = doc;
            stage_release(&mut staged, &p)?;
            staged.checked_content(SCHEMA, s.path())?;
            vec![p]
        };
        json!({"status":status,"current":current,"latest":upstream.version,"url":upstream.url,"affected":[{"key":target}],"changes":delta})
    } else {
        channel::compare(&s, doc.document(), kind == "shell", target, cancel)?
    };
    running(cancel)?;
    verify(&s)?;
    result["kind"] = json!(kind);
    result["target"] = json!(target);
    Ok(result)
}
/// Stage just one reviewed manifest proposal on the authoritative in-memory
/// model. Check the original bytes AND current queued record; no disk writes.
pub fn stage_release(model: &mut Project, p: &V) -> Result<bool> {
    let path = p["path"].as_array().ok_or("invalid update path")?;
    let key = match path.first().and_then(V::as_str) {
        Some("runtime") => "proton-wineland",
        Some("editor") => "idea",
        Some("packages" | "appImages") => path
            .get(1)
            .and_then(V::as_str)
            .ok_or("invalid update key")?,
        _ => return Err("not a manifest release".into()),
    };
    let (expected, live) = providers::target(model.document(), key)?;
    if p["file"] != MANIFEST
        || p["path"] != expected
        || p["baseline_sha256"] != digest_bytes(model.baseline())
        || p["before"] != live
    {
        return Err("stale or invalid release proposal".into());
    }
    let before = live.as_object().ok_or("invalid current record")?;
    let after = p["after"].as_object().ok_or("invalid candidate record")?;
    let delta: Vec<_> = after
        .iter()
        .filter(|(k, v)| before.get(*k) != Some(*v))
        .map(|(k, _)| k)
        .collect();
    providers::validate_delta(
        key,
        &model.document()["applications"][key],
        before,
        after,
        &delta,
    )?;
    let keys = mosaic_updater_core::evaluate(
        json!({"op":"validate_manifest_update","path":path,"baseline_matches":true,"record_matches":true,"before_keys":before.keys().collect::<Vec<_>>(),"after_keys":after.keys().collect::<Vec<_>>(),"changed_keys":delta}),
    )?;
    if keys["ok"] != true {
        return Err("invalid release fields".into());
    }
    let mut fields = Map::new();
    for k in keys["value"].as_array().ok_or("invalid release response")? {
        let k = k.as_str().ok_or("invalid release key")?;
        fields.insert(
            k.into(),
            after.get(k).ok_or("missing paired field")?.clone(),
        );
    }
    if fields.is_empty() {
        return Ok(false);
    }
    model.apply(Edit::SetRelease {
        key: key.into(),
        values: V::Object(fields),
    })
}
