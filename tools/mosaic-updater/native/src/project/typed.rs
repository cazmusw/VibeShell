//! Typed, data-only application and release operations. On-disk extension fields
//! are never reconstructed or injected by form input.
use super::*;
pub(super) const COMMON: &[&str] = &[
    "source",
    "group",
    "attribute",
    "expectedVersion",
    "role",
    "priority",
    "order",
    "mimeTypes",
    "requires",
    "program",
    "title",
];
pub(super) const RELEASE: &[&str] = &["version", "url", "hash", "buildNumber", "src"];
fn extra(kind: &str) -> Result<&'static [&'static str], String> {
    Ok(match kind {
        "nixpkgs" => &[],
        "appimage" | "archive" => &["release"],
        "github" => &["repo", "release", "patches"],
        "fetchzip" => &["archiveHash", "urlTemplate", "changelogTemplate"],
        "tarball" => &["archiveHash", "urlTemplate", "toolNameTemplate", "replace"],
        "sourceOverride" => &["builderSource", "recipe", "arguments", "release"],
        "binaryRecipe" => &["builderSource", "recipe", "release"],
        _ => return Err("Unknown package type".into()),
    })
}
pub(super) fn form_kind(rec: &Value) -> Option<&str> {
    Some(match rec["type"].as_str()? {
        "package" => "nixpkgs",
        "appimageOverride" => "appimage",
        k @ ("archive" | "github" | "fetchzip" | "tarball" | "sourceOverride" | "binaryRecipe") => {
            k
        }
        _ => return None,
    })
}
pub(super) fn pinned(r: &Value) -> bool {
    r["type"] != "package"
        || [
            "expectedVersion",
            "archiveHash",
            "attribute",
            "release",
            "recipe",
        ]
        .iter()
        .any(|k| r.get(*k).is_some())
}
fn object(v: &Value) -> Result<&Obj, String> {
    v.as_object().ok_or_else(|| "Expected form object".into())
}
fn source_shape(v: &Value) -> bool {
    v.as_object().is_some_and(|m| {
        m.len() == 2
            && m.get("url").is_some_and(Value::is_string)
            && m.get("hash").is_some_and(Value::is_string)
    })
}
fn common(k: &str, v: &Value, channels: &[String]) -> bool {
    match k {
        "source" | "builderSource" => v.as_str().is_some_and(|s| channels.iter().any(|c| c == s)),
        "priority" | "order" => v
            .as_number()
            .is_some_and(|n| !n.to_string().contains(['e', 'E', '.'])),
        "group" => v.as_str().is_some_and(queue::label),
        "requires" | "mimeTypes" => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
        "attribute" => v.as_str().is_some_and(key_ok),
        _ => v.is_string(),
    }
}
fn copy_release_fields(target: &mut Value, fields: &Obj) -> Result<(), String> {
    if !target.is_object() {
        return Err("Existing release is not an object".into());
    }
    for (k, v) in fields {
        if k == "src" {
            if !source_shape(v) {
                return Err("Source needs an exact URL/hash pair".into());
            }
            let src = target
                .as_object_mut()
                .unwrap()
                .entry("src")
                .or_insert_with(|| json!({}))
                .as_object_mut()
                .ok_or("Existing release source is not an object")?;
            src.extend(v.as_object().unwrap().clone())
        } else {
            target[k] = v.clone()
        }
    }
    Ok(())
}
pub(super) fn set_type(
    rec: &mut Value,
    kind: &str,
    fields: &Value,
    channels: &[String],
) -> Result<(), String> {
    let specific = extra(kind)?;
    for (k, v) in object(fields)? {
        if COMMON.contains(&k.as_str())
            || k == "builderSource" && specific.contains(&"builderSource")
        {
            if !common(k, v, channels) {
                return Err(format!("Invalid field {k}"));
            }
        } else if !specific.contains(&k.as_str()) {
            return Err(format!("Unknown field {k}"));
        }
        if k == "release" {
            let vals = object(v)?;
            if vals
                .iter()
                .any(|(k, v)| !RELEASE.contains(&k.as_str()) || k != "src" && !v.is_string())
            {
                return Err("Unknown or invalid release field".into());
            }
            let r = rec
                .as_object_mut()
                .unwrap()
                .entry("release")
                .or_insert_with(|| json!({}));
            copy_release_fields(r, vals)?;
        } else {
            rec[k] = v.clone();
        }
    }
    rec["type"] = match kind {
        "nixpkgs" => "package",
        "appimage" => "appimageOverride",
        s => s,
    }
    .into();
    Ok(())
}
pub(super) fn edit_fields(
    rec: &mut Value,
    fields: &Value,
    channels: &[String],
) -> Result<(), String> {
    let vals = object(fields)?;
    if vals.is_empty() {
        return Err("Empty field edit".into());
    }
    for (k, v) in vals {
        if !COMMON.contains(&k.as_str()) {
            return Err("Unsupported field edit".into());
        }
        if k == "source"
            && (rec.get("channelOverride").is_some() || pinned(rec) && rec.get(k) != Some(v))
        {
            return Err("A separate choice or pinned package protects its source".into());
        }
        if v.is_null() && k != "source" {
            rec.as_object_mut().unwrap().shift_remove(k);
        } else if common(k, v, channels) {
            rec[k] = v.clone()
        } else {
            return Err(format!("Invalid field {k}"));
        }
    }
    Ok(())
}
fn section(r: &Value) -> Option<(&str, &str, bool, &'static [&'static str])> {
    if let Some(k) = form_kind(r) {
        return match k {
            "fetchzip" | "tarball" => {
                Some(("packages", k, false, &["expectedVersion", "archiveHash"]))
            }
            "appimage" | "archive" | "github" | "sourceOverride" | "binaryRecipe" => {
                Some(("packages", k, true, RELEASE))
            }
            _ => None,
        };
    }
    Some(match r["type"].as_str()? {
        "appimage" => (
            "appImages",
            "",
            false,
            &["version", "sha256", "category", "title", "urlTemplate"],
        ),
        "editor" => (
            "editor",
            "",
            false,
            &[
                "version",
                "sha256",
                "category",
                "title",
                "buildNumber",
                "mimeTypes",
                "urlTemplate",
            ],
        ),
        "runtime" => ("runtime", "", false, &["version", "sha256"]),
        // The shell pin is owned by flake.lock, not manifest.json.
        "shell" => ("shell", "", false, &["package"]),
        _ => return None,
    })
}
pub(super) fn release(r: &mut Value, values: &Value) -> Result<(), String> {
    let vals = object(values)?;
    let (sec, kind, nested, keys) = section(r).ok_or("Not a release record")?;
    if vals.is_empty()
        || vals.iter().any(|(k, v)| {
            !keys.contains(&k.as_str())
                || match k.as_str() {
                    "src" => !source_shape(v),
                    "mimeTypes" => !v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
                    _ => !v.is_string(),
                }
        })
    {
        return Err("Unsupported release field/value; shell pins belong in flake.lock".into());
    }
    let target = if nested { &r["release"] } else { &*r };
    let old = object(target)?;
    let changed: Vec<_> = vals
        .iter()
        .filter(|(k, v)| old.get(*k) != Some(*v))
        .map(|(k, _)| k)
        .collect();
    let expected = (sec == "packages")
        .then(|| r.get("expectedVersion"))
        .flatten()
        .map(|e| Some(e) == old.get("version"));
    let sub: Vec<_> = vals.keys().collect();
    let rsp = crate::evaluate(
        json!({"op":"release_plan","section":sec,"kind":kind,"record_present":true,
        "record_fields":old.keys().collect::<Vec<_>>(),"submitted":sub,"changed":changed,"expected_matches":expected,"valid_src":values.get("src").is_some_and(source_shape)}),
    )?;
    if let Some(code) = rsp["error"].as_str() {
        return Err(format!("Release edit rejected ({code}): {}", rsp["fields"]));
    }
    if rsp["sync_expected"]
        .as_bool()
        .ok_or("Incomplete release plan")?
    {
        r["expectedVersion"] = values["version"].clone()
    }
    let t = if nested { &mut r["release"] } else { r };
    copy_release_fields(t, vals)
}
/// Read just the editable URL/hash pair, preserving any unknown source members on merge.
fn known_release(v: &Value, keys: &[&str]) -> Obj {
    keys.iter()
        .filter_map(|&k| {
            let x = v.get(k)?;
            let value = if k == "src" {
                Value::Object(
                    ["url", "hash"]
                        .iter()
                        .filter_map(|&f| x.get(f).map(|v| (f.to_owned(), v.clone())))
                        .collect(),
                )
            } else {
                x.clone()
            };
            Some((k.into(), value))
        })
        .collect()
}
/// Reconstruct same-kind edits from a candidate without copying its opaque fields.
pub(super) fn replay_record(r: &mut Value, b: &Value, channels: &[String]) -> Result<(), String> {
    let kind = form_kind(b);
    if form_kind(r) != kind {
        let k = kind.ok_or("Cannot change application class")?;
        if form_kind(r).is_none() || r.get("channelOverride").is_some() {
            return Err("Not a permitted type conversion".into());
        }
        let mut f = Obj::new();
        for field in COMMON.iter().chain(extra(k)?) {
            if let Some(value) = b.get(*field) {
                if r.get(*field) != Some(value) {
                    f.insert(
                        (*field).into(),
                        if *field == "release" {
                            Value::Object(known_release(value, RELEASE))
                        } else {
                            value.clone()
                        },
                    );
                }
            }
        }
        set_type(r, k, &Value::Object(f), channels)?;
    }
    if let Some(k) = kind {
        // The advanced form may alter the current handler without changing its
        // type. It still cannot remove an inactive field or edit a release via
        // this shortcut: linked release values are reconstructed below.
        let mut f = Obj::new();
        for &field in extra(k)? {
            if matches!(field, "release" | "archiveHash") {
                continue;
            }
            if let Some(value) = b.get(field) {
                if r.get(field) != Some(value) {
                    f.insert(field.to_owned(), value.clone());
                }
            }
        }
        if !f.is_empty() {
            if r.get("channelOverride").is_some() {
                return Err("Clear the separate choice first".into());
            }
            set_type(r, k, &Value::Object(f), channels)?;
        }
    }
    if let Some((_, _, nested, keys)) = section(b) {
        let t = if nested { &b["release"] } else { b };
        let old = if nested { &r["release"] } else { &*r };
        let values = known_release(t, keys);
        if known_release(old, keys) != values {
            release(r, &Value::Object(values))?;
        }
    }
    if kind.is_some() {
        let mut changed = Obj::new();
        for &field in COMMON {
            if r.get(field) != b.get(field) {
                changed.insert(field.into(), b.get(field).cloned().unwrap_or(Value::Null));
            }
        }
        if !changed.is_empty() {
            edit_fields(r, &Value::Object(changed), channels)?;
        }
    }
    Ok(())
}
