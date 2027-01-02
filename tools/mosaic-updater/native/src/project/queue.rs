use super::*;
#[derive(Clone, Debug)]
pub enum Edit {
    /// Form uses "nixpkgs" and "appimage"; on disk these are "package" and
    /// "appimageOverride", never the independent AppImage application type.
    AddTyped {
        key: String,
        kind: String,
        fields: Value,
    },
    ChangeType {
        key: String,
        kind: String,
        fields: Value,
    },
    EditFields {
        key: String,
        fields: Value,
    },
    SetRelease {
        key: String,
        values: Value,
    },
    AddPackage {
        key: String,
        source: String,
        group: String,
    },
    RemovePackage {
        key: String,
    },
    SetChoice {
        key: String,
        source: String,
    },
    ResetChoice {
        key: String,
    },
    PromoteChoice {
        key: String,
        group: String,
    },
    RenameGroup {
        old: String,
        new: String,
    },
    SetSettings {
        key: String,
        settings: Value,
    },
}
fn channel(v: &str) -> bool {
    matches!(v, "stable" | "unstable")
}
fn pkg(r: &Value) -> bool {
    matches!(
        r["type"].as_str(),
        Some(
            "package"
                | "appimageOverride"
                | "archive"
                | "github"
                | "fetchzip"
                | "tarball"
                | "sourceOverride"
                | "binaryRecipe"
        )
    )
}
pub(super) fn choice_allowed(r: &Value) -> bool {
    r.get("group").is_some() && promotable(r)
}
fn promotable(r: &Value) -> bool {
    r["type"] == "package"
        && ![
            "expectedVersion",
            "archiveHash",
            "attribute",
            "release",
            "recipe",
            "role",
        ]
        .iter()
        .any(|k| r.get(*k).is_some())
}
pub(super) fn label(v: &str) -> bool {
    static NON_PRINTABLE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    !v.is_empty()
        && v.trim() == v
        && v.chars().count() <= 128
        && !NON_PRINTABLE
            .get_or_init(|| {
                regex::Regex::new(r"[\p{C}\p{Z}&&[^ ]]").expect("fixed Unicode properties")
            })
            .is_match(v)
}
fn key(k: &str) -> Result<(), String> {
    if key_ok(k) {
        Ok(())
    } else {
        Err("Invalid application ID".into())
    }
}
fn settings_shape(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, x)| b.get(k).is_some_and(|y| settings_shape(x, y)))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| settings_shape(x, y))
        }
        (Value::Number(a), Value::Number(b)) => {
            a.to_string().contains(['.', 'e', 'E']) == b.to_string().contains(['.', 'e', 'E'])
        }
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}
pub(super) fn apply(doc: &mut Value, edit: Edit, channels: &[String]) -> Result<(), String> {
    let apps = doc["applications"]
        .as_object_mut()
        .ok_or("Missing applications")?;
    match edit {
        Edit::AddTyped {
            key: k,
            kind,
            fields,
        } => {
            key(&k)?;
            if apps.contains_key(&k) {
                return Err("Duplicate application ID".into());
            }
            let mut r = json!({});
            typed::set_type(&mut r, &kind, &fields, channels)?;
            apps.insert(k, r);
        }
        Edit::ChangeType {
            key: k,
            kind,
            fields,
        } => {
            key(&k)?;
            let r = apps
                .get_mut(&k)
                .filter(|r| pkg(r))
                .ok_or("Not an editable package")?;
            if r.get("channelOverride").is_some() {
                return Err("Reset the separate choice before changing type".into());
            }
            if typed::form_kind(r) == Some(&kind)
                && fields
                    .get("source")
                    .is_some_and(|s| Some(s) != r.get("source"))
                && typed::pinned(r)
            {
                return Err(
                    "Pinned package source change requires a distinct reviewed type".into(),
                );
            }
            typed::set_type(r, &kind, &fields, channels)?;
        }
        Edit::EditFields { key: k, fields } => {
            key(&k)?;
            let r = apps
                .get_mut(&k)
                .filter(|v| pkg(v))
                .ok_or("Not an editable package")?;
            typed::edit_fields(r, &fields, channels)?;
        }
        Edit::SetRelease { key: k, values } => {
            key(&k)?;
            let r = apps.get_mut(&k).ok_or("Unknown release record")?;
            typed::release(r, &values)?;
        }
        Edit::AddPackage {
            key: k,
            source,
            group,
        } => {
            key(&k)?;
            if !channels.contains(&source) || !label(&group) || apps.contains_key(&k) {
                return Err("Invalid source, group or duplicate ID".into());
            }
            apps.insert(k, json!({"type":"package","source":source,"group":group}));
        }
        Edit::RemovePackage { key: k } => {
            key(&k)?;
            if !apps.get(&k).is_some_and(pkg) {
                return Err("Not an editable package".into());
            }
            apps.shift_remove(&k);
        }
        Edit::SetChoice { key: k, source } => {
            key(&k)?;
            if !channel(&source) {
                return Err("Unknown override".into());
            }
            match apps.get_mut(&k) {
                Some(r) if choice_allowed(r) => r["channelOverride"] = source.into(),
                Some(r) if r["type"] == "selection" => r["source"] = source.into(),
                None => {
                    apps.insert(k, json!({"type":"selection","source":source}));
                }
                _ => return Err("Pinned or unknown record".into()),
            }
        }
        Edit::ResetChoice { key: k } => {
            key(&k)?;
            let r = apps.get_mut(&k).ok_or("No override")?;
            if r["type"] == "selection" {
                apps.shift_remove(&k);
            } else if r
                .as_object_mut()
                .unwrap()
                .shift_remove("channelOverride")
                .is_none()
            {
                return Err("No override".into());
            }
        }
        Edit::PromoteChoice { key: k, group } => {
            key(&k)?;
            if !label(&group) {
                return Err("Invalid group".into());
            }
            let r = apps.get_mut(&k).ok_or("No override")?;
            let source = if r["type"] == "selection" {
                r["source"].clone()
            } else if promotable(r) {
                r.as_object_mut()
                    .unwrap()
                    .shift_remove("channelOverride")
                    .ok_or("No override")?
            } else {
                return Err("Pinned entry".into());
            };
            r["type"] = "package".into();
            r["source"] = source;
            r["group"] = group.into();
        }
        Edit::RenameGroup { old, new } => {
            if !label(&old) || !label(&new) {
                return Err("Invalid group".into());
            }
            for r in apps.values_mut().filter(|r| pkg(r) && r["group"] == old) {
                r["group"] = new.clone().into()
            }
        }
        Edit::SetSettings { key: k, settings } => {
            key(&k)?;
            let r = apps.get_mut(&k).ok_or("Unknown record")?;
            if !settings.is_object() || !settings_shape(&r["settings"], &settings) {
                return Err("Settings fields and types must match".into());
            }
            r["settings"] = settings;
        }
    }
    Ok(())
}
/// A preview is not authority: reconstruct allowed fields from baseline rather
/// than feeding a saved draft's document directly into a filesystem writer.
pub(super) fn allowed_delta(base: &Value, next: &Value, channels: &[String]) -> Result<(), String> {
    let mut check = base.clone();
    let aa = base["applications"].as_object().ok_or("Invalid baseline")?;
    let bb = next["applications"]
        .as_object()
        .ok_or("Invalid candidate")?;
    for (k, b) in bb {
        let a = aa.get(k);
        if a == Some(b) {
            continue;
        }
        let string = |r: &Value, f: &str| {
            r[f].as_str()
                .map(str::to_owned)
                .ok_or("Missing string field")
        };
        if a.is_none() {
            match b["type"].as_str() {
                _ if typed::form_kind(b).is_some() => {
                    let kind = typed::form_kind(b).unwrap().to_owned();
                    let mut fields = b.as_object().unwrap().clone();
                    fields.shift_remove("type");
                    fields.shift_remove("channelOverride");
                    apply(
                        &mut check,
                        Edit::AddTyped {
                            key: k.clone(),
                            kind,
                            fields: Value::Object(fields),
                        },
                        channels,
                    )?;
                }
                Some("selection") => apply(
                    &mut check,
                    Edit::SetChoice {
                        key: k.clone(),
                        source: string(b, "source")?,
                    },
                    channels,
                )?,
                _ => return Err("Unsupported addition in draft".into()),
            }
        }
        let curr = &check["applications"][k];
        if curr["type"] == "selection" && b["type"] == "package" {
            apply(
                &mut check,
                Edit::PromoteChoice {
                    key: k.clone(),
                    group: string(b, "group")?,
                },
                channels,
            )?;
        }
        if check["applications"][k]["type"] == "selection"
            && b["type"] == "selection"
            && check["applications"][k]["source"] != b["source"]
        {
            apply(
                &mut check,
                Edit::SetChoice {
                    key: k.clone(),
                    source: string(b, "source")?,
                },
                channels,
            )?
        }
        if check["applications"][k].get("channelOverride") != b.get("channelOverride") {
            let e = if b.get("channelOverride").is_some() {
                Edit::SetChoice {
                    key: k.clone(),
                    source: string(b, "channelOverride")?,
                }
            } else if b.get("source") != check["applications"][k].get("source")
                && b.get("source") == check["applications"][k].get("channelOverride")
            {
                Edit::PromoteChoice {
                    key: k.clone(),
                    group: string(b, "group")?,
                }
            } else {
                Edit::ResetChoice { key: k.clone() }
            };
            apply(&mut check, e, channels)?;
        }
        typed::replay_record(&mut check["applications"][k], b, channels)?;
        if check["applications"][k].get("settings") != b.get("settings") {
            apply(
                &mut check,
                Edit::SetSettings {
                    key: k.clone(),
                    settings: b["settings"].clone(),
                },
                channels,
            )?;
        }
    }
    for (k, a) in aa {
        if !bb.contains_key(k) {
            apply(
                &mut check,
                if a["type"] == "selection" {
                    Edit::ResetChoice { key: k.clone() }
                } else {
                    Edit::RemovePackage { key: k.clone() }
                },
                channels,
            )?
        }
    }
    if check != *next {
        return Err("Draft modifies fields outside the editor".into());
    }
    Ok(())
}
/// For a conversion/promotion, unknown and inactive data remain on the record.
/// A reverse operation may also need to clear newly introduced typed fields.
/// Prove the *forward* transition for that exact pair instead of admitting
/// arbitrary field removal (and do not extend this exception to deleted records).
pub(super) fn allowed_reverse(
    current: &Value,
    before: &Value,
    channels: &[String],
) -> Result<(), String> {
    let mut baseline = current.clone();
    for (key, earlier) in before["applications"]
        .as_object()
        .ok_or("Invalid prior document")?
    {
        let Some(now) = current["applications"].get(key) else {
            continue;
        };
        if earlier["type"] == now["type"] {
            continue;
        }
        let single = |record: &Value| {
            let mut out = json!({"formatVersion":2,"applications":{}});
            out["applications"][key] = record.clone();
            out
        };
        allowed_delta(&single(earlier), &single(now), channels)?;
        baseline["applications"][key] = earlier.clone();
    }
    allowed_delta(&baseline, before, channels)
}
