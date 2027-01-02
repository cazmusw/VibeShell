//! Unprivileged projection of versioned service evidence. No declarations or
//! store paths are promoted to active installation facts here.
use serde_json::Value;
use std::collections::BTreeMap;
pub type Queue = BTreeMap<String, String>;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tab {
    Catalog,
    Installed,
    Updates,
}
pub fn matches_tab(c: &Value, tab: Tab) -> bool {
    match tab {
        Tab::Catalog => true,
        Tab::Installed => {
            matches!(c["actual"].as_str(), Some("direct" | "module"))
                || c["externalProviders"]
                    .as_array()
                    .is_some_and(|p| p.iter().any(|e| e.as_str().is_some_and(|s| !s.is_empty())))
        }
        Tab::Updates => matches!(
            c["updateState"].as_str(),
            Some("available" | "manual" | "rebuild")
        ),
    }
}
pub fn id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && !s.chars().any(|c| c.is_control())
}
pub fn action(s: &str) -> bool {
    matches!(s, "install" | "remove" | "update" | "update-source")
}
pub fn accept(raw: &str) -> Result<Value, String> {
    if raw.len() > 8 * 1024 * 1024 {
        return Err("reply-too-large".into());
    }
    let v: Value = serde_json::from_str(raw).map_err(|_| "invalid-reply")?;
    if v["formatVersion"].as_u64() != Some(1) {
        return Err("incompatible-service".into());
    }
    match v["ok"].as_bool() {
        Some(true) => Ok(v),
        Some(false) => Err(v["code"]
            .as_str()
            .filter(|s| id(s))
            .unwrap_or("service-error")
            .to_owned()),
        None => Err("invalid-reply".into()),
    }
}
pub fn requested(q: &mut Queue, c: &Value, a: &str) -> Result<(), String> {
    let k = c["id"].as_str().filter(|k| id(k)).ok_or("invalid-id")?;
    if !action(a) {
        return Err("unsupported-action".into());
    }
    if matches!(
        (q.get(k).map(String::as_str), a),
        (Some("install"), "remove") | (Some("remove"), "install")
    ) {
        q.remove(k);
        return Ok(());
    }
    if !c["actions"]
        .as_array()
        .is_some_and(|v| v.iter().any(|x| x.as_str() == Some(a)))
    {
        return Err("action-unavailable".into());
    }
    if q.iter()
        .any(|(other, queued)| other != k && (queued == "update-source" || a == "update-source"))
    {
        return Err("shared-source-separate-plan".into());
    }
    if q.len() >= 256 && !q.contains_key(k) {
        return Err("queue-limit".into());
    }
    q.insert(k.into(), a.into());
    Ok(())
}
pub fn review(p: &Value) -> Result<&str, String> {
    let k = p["planId"]
        .as_str()
        .filter(|k| id(k))
        .ok_or("invalid-plan")?;
    let hashes = |f: &str| {
        p[f].as_object().is_some_and(|m| {
            !m.is_empty()
                && m.values()
                    .all(|v| v.as_str().is_some_and(|s| !s.is_empty()))
        })
    };
    if p["state"] != "prepared"
        || p["initiator"].as_u64().is_none()
        || p["expiresAt"].as_u64().is_none()
        || p["baseGeneration"].as_str().is_none_or(|v| v.is_empty())
        || !hashes("inputHashes")
        || !hashes("resultHashes")
        || p["changes"].as_array().is_none_or(|v| v.is_empty())
        || p["affectedPackages"]
            .as_array()
            .is_none_or(|v| v.is_empty())
    {
        return Err("incomplete-plan".into());
    }
    Ok(k)
}
pub fn stage(v: &Value, k: &str) -> Result<(String, bool), String> {
    if v["planId"].as_str() != Some(k) {
        return Err("plan-id-mismatch".into());
    }
    let s = v["state"].as_str().ok_or("invalid-state")?;
    let can_cancel = v["canCancel"].as_bool().ok_or("invalid-state")?;
    if !matches!(
        s,
        "prepared"
            | "building"
            | "committing"
            | "verifying"
            | "completed"
            | "cancelled"
            | "build-failed"
            | "rolled-back"
            | "recovery-required"
    ) || (can_cancel && !matches!(s, "prepared" | "building"))
    {
        return Err("invalid-state".into());
    }
    Ok((s.to_owned(), can_cancel))
}
pub fn cards(v: &Value) -> Result<&Vec<Value>, String> {
    let rows = v["cards"]
        .as_array()
        .filter(|r| r.len() <= 50000)
        .ok_or("trust-unavailable")?;
    let mut ids = std::collections::BTreeSet::new();
    for c in rows {
        let k = c["id"].as_str().filter(|k| id(k)).ok_or("invalid-card")?;
        if !ids.insert(k)
            || !matches!(
                c["actual"].as_str(),
                Some("direct" | "module" | "absent" | "unknown")
            )
            || ["source", "group"]
                .iter()
                .filter_map(|f| c[f].as_str())
                .any(|s| s.len() > 512 || s.chars().any(char::is_control))
            || !c["declared"].is_boolean()
            || !c["actions"].is_array()
        {
            return Err("invalid-card".into());
        }
    }
    Ok(rows)
}

/// Generation catalog is a read-only search aid, not current installation or
/// a trusted package plan. Do not copy any operation fields from the cache.
pub fn read_only_cards(cache: &Value, code: &str) -> Result<Value, String> {
    let obj = cache
        .as_object()
        .filter(|o| o.len() <= 50000)
        .ok_or("invalid-catalog")?;
    let mut cards = Vec::with_capacity(obj.len());
    for (k, v) in obj {
        if !id(k)
            || !v.is_object()
            || v["source"]
                .as_str()
                .is_some_and(|s| s.len() > 512 || s.chars().any(char::is_control))
        {
            return Err("invalid-catalog".into());
        }
        cards.push(serde_json::json!({"id":k,"title":v["title"].as_str().filter(|s|!s.is_empty()).unwrap_or(k),"source":v["source"].as_str(),"attribute":k,"catalogVersion":v["version"].as_str(),"availableVersion":null,"declared":null,"actual":"unknown","actualVersion":null,"externalProviders":[],"requiredBy":[],"expected":null,"actions":[],"updateState":"unchecked"}));
    }
    Ok(
        serde_json::json!({"formatVersion":1,"ok":true,"available":true,"canApply":false,"code":code,"catalogSnapshot":true,"cards":cards}),
    )
}
pub fn can_detach(status: &Result<(String, bool), String>, submitted_here: bool) -> bool {
    matches!(status,Ok((s,_)) if s=="prepared" && !submitted_here || matches!(s.as_str(),"cancelled"|"build-failed"|"rolled-back"|"completed"))
}

/// Nix output, not a child path or a free-form command.
pub fn output_name(path: &str) -> Option<&str> {
    let leaf = path.strip_prefix("/nix/store/")?;
    let (hash, n) = leaf.split_once('-')?;
    (hash.len() == 32
        && hash
            .bytes()
            .all(|b| b"0123456789abcdfghijklmnpqrsvwxyz".contains(&b))
        && !n.is_empty()
        && n.len() <= 211
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-._?=".contains(&b)))
    .then_some(n)
}

pub fn progress(state: Option<&str>) -> bool {
    matches!(state, Some("building" | "committing" | "verifying"))
}
pub fn changed(previous: Option<(&str, bool)>, next: &str, cancel: bool) -> bool {
    previous != Some((next, cancel))
}
