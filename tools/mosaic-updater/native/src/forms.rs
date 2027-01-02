//! Typed, data-only recipe form operations. No filesystem, package execution or activation.
use serde_json::{json, Map, Number, Value};
use std::str::FromStr;

const COMMON: &[&str] = &[
    "source",
    "group",
    "attribute",
    "expectedVersion",
    "role",
    "priority",
    "order",
    "program",
    "requires",
    "mimeTypes",
];
const RELEASE: &[&str] = &[
    "version",
    "expectedVersion",
    "hash",
    "sha256",
    "archiveHash",
    "url",
    "buildNumber",
    "src",
];

fn fields(kind: &str) -> Option<&'static [&'static str]> {
    Some(match kind {
        "nixpkgs" => &[],
        "appimage" => &["release.version", "release.url", "release.hash"],
        "archive" => &[
            "release.version",
            "release.buildNumber",
            "release.url",
            "release.hash",
        ],
        "github" => &[
            "repo",
            "release.version",
            "release.hash",
            "patch-version",
            "patch-files",
        ],
        "fetchzip" => &["archiveHash", "urlTemplate", "changelogTemplate"],
        "tarball" => &[
            "archiveHash",
            "urlTemplate",
            "toolNameTemplate",
            "replace.from",
            "replace.to",
        ],
        "sourceOverride" => &[
            "builderSource",
            "recipe",
            "arguments",
            "release.version",
            "release.src.url",
            "release.src.hash",
        ],
        "binaryRecipe" => &[
            "builderSource",
            "recipe",
            "release.version",
            "release.url",
            "release.hash",
        ],
        _ => return None,
    })
}

fn trim(s: &str) -> &str {
    // Match str.strip(), including the four additional ASCII information separators.
    s.trim_matches(|c: char| c.is_whitespace() || ('\u{001c}'..='\u{001f}').contains(&c))
}

fn words(s: &str) -> Vec<&str> {
    s.split(',').map(trim).filter(|s| !s.is_empty()).collect()
}

fn integer(s: &str) -> Option<Number> {
    // Decimal digits have been normalized to ASCII by the Unicode-aware GTK adapter.
    // Validate Python base-ten underscores/signs without ever converting via f64 or i64.
    let negative = s.starts_with('-');
    let body = s.strip_prefix(['+', '-']).unwrap_or(s);
    if !body
        .split('_')
        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let digits = body.replace('_', "");
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some(Number::from(0));
    }
    Number::from_str(&format!("{}{digits}", if negative { "-" } else { "" })).ok()
}

fn fail(code: &str) -> Value {
    json!({"ok":false,"code":code})
}
fn ok(value: Value) -> Value {
    json!({"ok":true,"value":value})
}
const BAD: &str = "invalid form request";

fn typed(kind: &str, raw: &Map<String, Value>) -> Result<Value, String> {
    let Some(specific) = fields(kind) else {
        return Ok(fail("schema"));
    };
    if raw
        .keys()
        .any(|field| !COMMON.contains(&field.as_str()) && !specific.contains(&field.as_str()))
    {
        return Ok(fail("schema"));
    }
    if raw.values().any(|value| !value.is_string()) {
        return Err(BAD.into());
    }
    let mut result = Map::new();
    let get = |key: &str| trim(raw.get(key).and_then(Value::as_str).unwrap_or(""));
    let patch = get("patch-version");
    let files = get("patch-files");
    if patch.is_empty() != files.is_empty() {
        return Ok(fail("patch_pair"));
    }
    if !patch.is_empty() {
        result.insert("patches".into(), json!({patch:words(files)}));
    }
    for (field, v) in raw {
        let s = trim(v.as_str().ok_or(BAD)?);
        if s.is_empty() || matches!(field.as_str(), "patch-version" | "patch-files") {
            continue;
        }
        let value = match field.as_str() {
            "priority" | "order" => match integer(s) {
                Some(n) => Value::Number(n),
                None => return Ok(json!({"ok":false,"code":"integer","field":field})),
            },
            "arguments" if s == "codex = null" => json!({"codex":null}),
            "arguments" => return Ok(fail("arguments")),
            "requires" | "mimeTypes" => json!(words(s)),
            _ => Value::String(s.into()),
        };
        let mut obj = &mut result;
        let mut parts = field.split('.').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                obj.insert(part.into(), value);
                break;
            }
            obj = obj
                .entry(part)
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
                .ok_or(BAD)?;
        }
    }
    Ok(ok(Value::Object(result)))
}

fn as_list(v: &Value) -> Option<Vec<&str>> {
    v.as_array()?.iter().map(Value::as_str).collect()
}
fn rendered(rec: &Map<String, Value>, path: &str) -> Result<String, &'static str> {
    let display = match path {
        "arguments" if rec.get("arguments") == Some(&json!({"codex":null})) => {
            "codex = null".into()
        }
        "arguments" => String::new(),
        "patch-version" | "patch-files" => {
            let Some(patches) = rec
                .get("patches")
                .and_then(Value::as_object)
                .filter(|p| p.len() == 1)
            else {
                return Ok(String::new());
            };
            let (version, files) = patches.iter().next().expect("exactly one version");
            if path == "patch-version" {
                version.clone()
            } else if let Some(paths) = as_list(files) {
                paths.join(", ")
            } else {
                return Err("list_values");
            }
        }
        _ => {
            let mut keys = path.split('.');
            let value = keys
                .next()
                .and_then(|first| rec.get(first))
                .and_then(|v| keys.try_fold(v, |v, k| v.as_object()?.get(k)));
            match value {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Bool(b)) => if *b { "True" } else { "False" }.into(),
                Some(Value::Number(n)) => {
                    let s = n.to_string();
                    if s.contains(['.', 'e', 'E']) {
                        String::new()
                    } else {
                        s
                    }
                }
                Some(v @ Value::Array(_)) => {
                    if let Some(list) = as_list(v) {
                        list.join(", ")
                    } else {
                        return Err("list_values");
                    }
                }
                _ => String::new(),
            }
        }
    };
    Ok(display)
}

fn companion_keys(section: &str, before: &[&str], changed: &[&str]) -> Vec<&'static str> {
    let (trigger, companions): (&[&str], &[&'static str]) = if section == "shell" {
        (&["rev", "narHash", "repo", "ref"], &["rev", "narHash"])
    } else {
        (RELEASE, RELEASE)
    };
    if !trigger.iter().any(|key| changed.contains(key)) {
        return vec![];
    }
    companions
        .iter()
        .copied()
        .filter(|key| before.contains(key) && !changed.contains(key))
        .collect()
}

fn manifest(req: &Value) -> Result<Value, String> {
    use std::collections::BTreeSet;
    if !req["baseline_matches"].as_bool().ok_or(BAD)? {
        return Ok(fail("stale_snapshot"));
    }
    let Some(path) = as_list(&req["path"]) else {
        return Ok(fail("update_path"));
    };
    let section = match path.as_slice() {
        ["editor"] => "editor",
        ["runtime"] => "runtime",
        ["shell"] => "shell",
        ["packages", key] | ["packages", key, "release"] if !key.is_empty() => "packages",
        ["appImages", key] if !key.is_empty() => "appImages",
        _ => return Ok(fail("update_path")),
    };
    if !req["record_matches"].as_bool().ok_or(BAD)? {
        return Ok(fail("changed_record"));
    }
    let before = as_list(&req["before_keys"]).ok_or(BAD)?;
    let after = as_list(&req["after_keys"]).ok_or(BAD)?;
    let mut changed = as_list(&req["changed_keys"]).ok_or(BAD)?;
    let before_set = BTreeSet::from_iter(before.iter().copied());
    let after_set = BTreeSet::from_iter(after.iter().copied());
    let changed_set = BTreeSet::from_iter(changed.iter().copied());
    if before_set.len() != before.len()
        || after_set.len() != after.len()
        || changed_set.len() != changed.len()
        || !changed_set.is_subset(&after_set)
        || after_set
            .difference(&before_set)
            .any(|added| !changed_set.contains(added))
    {
        return Err(BAD.into());
    }
    if !before_set.is_subset(&after_set) {
        return Ok(fail("removed_field"));
    }
    changed.extend(companion_keys(section, &before, &changed));
    Ok(ok(json!(changed)))
}

pub fn evaluate(op: &str, req: &Value) -> Result<Value, String> {
    let obj = req.as_object().ok_or(BAD)?;
    let checked = |allowed: &[&str]| {
        obj.keys()
            .all(|key| key == "op" || allowed.contains(&key.as_str()))
    };
    if obj.get("op").is_some_and(|v| v.as_str() != Some(op)) {
        return Err(BAD.into());
    }
    match op {
        "typed_values" if checked(&["recipe_kind", "raw"]) => typed(
            req["recipe_kind"].as_str().ok_or(BAD)?,
            req["raw"].as_object().ok_or(BAD)?,
        ),
        "field_value" if checked(&["record", "path"]) => Ok(
            match rendered(
                req["record"].as_object().ok_or(BAD)?,
                req["path"].as_str().ok_or(BAD)?,
            ) {
                Ok(s) => ok(Value::String(s)),
                Err(code) => fail(code),
            },
        ),
        "field_values" if checked(&["fields"]) => {
            let inputs = req["fields"].as_object().ok_or(BAD)?;
            let mut out = Map::with_capacity(inputs.len());
            for (path, projection) in inputs {
                match rendered(projection.as_object().ok_or(BAD)?, path) {
                    Ok(s) => {
                        out.insert(path.clone(), Value::String(s));
                    }
                    Err(code) => return Ok(fail(code)),
                }
            }
            Ok(ok(Value::Object(out)))
        }
        "paired_release" if checked(&["section", "before_keys", "change_keys"]) => {
            let before = as_list(&req["before_keys"]).ok_or(BAD)?;
            let changed = as_list(&req["change_keys"]).ok_or(BAD)?;
            let add = companion_keys(req["section"].as_str().ok_or(BAD)?, &before, &changed);
            Ok(ok(json!(add)))
        }
        "validate_manifest_update"
            if checked(&[
                "path",
                "baseline_matches",
                "record_matches",
                "before_keys",
                "after_keys",
                "changed_keys",
            ]) =>
        {
            manifest(req)
        }
        _ => Err(BAD.into()),
    }
}
