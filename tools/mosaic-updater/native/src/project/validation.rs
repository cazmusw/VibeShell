//! Apply the bundled, finite version-2 schema; never resolve external schema
//! references. The only path-valued checks inspect metadata (not file bytes).
use super::*;
use regex::Regex;
use std::path::Path;
struct Rules<'a> {
    schema: &'a Value,
    regex: BTreeMap<String, Regex>,
}
impl Rules<'_> {
    fn check(&mut self, rule: &Value, v: &Value, p: &str) -> Result<(), String> {
        let bad = || format!("Invalid value at {p}");
        if let Some(r) = rule["$ref"].as_str() {
            let k = r.strip_prefix("#/$defs/").ok_or_else(bad)?;
            let node = self.schema["$defs"].get(k).ok_or_else(bad)?;
            return self.check(node, v, p);
        }
        if rule.get("const").is_some_and(|x| x != v)
            || rule["enum"].as_array().is_some_and(|a| !a.contains(v))
        {
            return Err(bad());
        }
        match rule["type"].as_str() {
            Some("string") if !v.is_string() => return Err(bad()),
            Some("array") if !v.is_array() => return Err(bad()),
            Some("object") if !v.is_object() => return Err(bad()),
            Some("integer")
                if v.as_number()
                    .is_none_or(|n| n.to_string().contains(['e', 'E', '.'])) =>
            {
                return Err(bad())
            }
            None | Some("string" | "array" | "object" | "integer") => {}
            _ => return Err("Unsupported schema rule".into()),
        }
        if let Some(s) = v.as_str() {
            if s.chars().count() < (rule["minLength"].as_u64().unwrap_or(0) as usize)
                || s.chars().count() > (rule["maxLength"].as_u64().unwrap_or(65536) as usize)
            {
                return Err(bad());
            }
            if let Some(pat) = rule["pattern"].as_str() {
                if !self.regex.contains_key(pat) {
                    let reg = Regex::new(pat).map_err(|_| "Unsupported bundled pattern")?;
                    self.regex.insert(pat.into(), reg);
                }
                if !self.regex[pat].is_match(s) {
                    return Err(bad());
                }
            }
        }
        if let Some(o) = v.as_object() {
            if rule["required"].as_array().is_some_and(|arr| {
                arr.iter()
                    .any(|k| !k.as_str().is_some_and(|k| o.contains_key(k)))
            }) {
                return Err(bad());
            }
            for (k, el) in o {
                if let Some(n) = rule["properties"]
                    .get(k)
                    .or_else(|| rule.get("additionalProperties"))
                {
                    self.check(n, el, &format!("{p}.{k}"))?
                }
                if let Some(n) = rule.get("propertyNames") {
                    if n["not"]["enum"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|v| v == k))
                    {
                        return Err(bad());
                    }
                    self.check(n, &Value::String(k.to_owned()), p)?
                }
            }
            if let Some(all) = rule["allOf"].as_array() {
                for c in all {
                    if c["if"]["properties"]["type"]["const"] == v["type"] {
                        self.check(&c["then"], v, p)?
                    }
                }
            }
        }
        if let (Some(a), Some(n)) = (v.as_array(), rule.get("items")) {
            for (i, el) in a.iter().enumerate() {
                self.check(n, el, &format!("{p}[{i}]"))?
            }
        }
        Ok(())
    }
}
fn views(doc: &Value) -> Result<Value, String> {
    let mut out = doc.clone();
    let apps = out
        .as_object_mut()
        .unwrap()
        .shift_remove("applications")
        .unwrap();
    out["packages"] = json!({});
    for (k, rec) in apps.as_object().unwrap() {
        let mut r = rec.clone();
        let t = r.as_object_mut().unwrap().shift_remove("type").unwrap();
        let t = t.as_str().unwrap();
        if let Some(c) = r.as_object_mut().unwrap().shift_remove("channelOverride") {
            out["choices"][k] = c;
        }
        match t {
            "package" | "appimageOverride" | "archive" | "github" | "fetchzip" | "tarball"
            | "sourceOverride" | "binaryRecipe" => {
                if t != "package" {
                    r["type"] = if t == "appimageOverride" {
                        "appimage"
                    } else {
                        t
                    }
                    .into()
                }
                out["packages"][k] = r
            }
            "selection" => out["choices"][k] = r["source"].clone(),
            "local" => out["local"][k] = r,
            "shell" | "runtime" | "updater" => out[t] = r,
            "editor" => {
                r["name"] = k.clone().into();
                out[t] = r
            }
            "appimage" => {
                r["name"] = k.clone().into();
                out.as_object_mut()
                    .unwrap()
                    .entry("appImages")
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .unwrap()
                    .push(r)
            }
            _ => return Err("Unknown application type".into()),
        }
    }
    Ok(out)
}
fn relative(v: &str) -> bool {
    !v.is_empty()
        && !v.contains('\\')
        && v.split('/')
            .all(|c| !matches!(c, "" | "." | "..") && !c.chars().any(char::is_control))
}
fn url(v: &Value, tokens: &[&str]) -> bool {
    let Some(s) = v.as_str() else { return false };
    let Some(t) = s.strip_prefix("https://") else {
        return false;
    };
    let authority = t.split(['/', '?', '#']).next().unwrap_or("");
    let mut ret = s.to_string();
    for token in tokens {
        ret = ret.replace(token, "v")
    }
    !authority.is_empty()
        && !authority.contains('@')
        && !s.contains('\\')
        && !s.chars().any(|c| c.is_control() || c.is_whitespace())
        && !ret.contains(['{', '}'])
}
fn check_input(root: &Path, p: &str) -> bool {
    if !relative(p) || !p.starts_with("modules/") || !p.ends_with(".nix") {
        return false;
    }
    let mut path = root.to_path_buf();
    for part in p.split('/') {
        path.push(part);
        match std::fs::symlink_metadata(&path) {
            Ok(m) if m.file_type().is_symlink() => return false,
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return false,
            _ => {}
        }
    }
    true
}
pub(super) fn verified(project: &Project, schema: &[u8], root: &Path) -> Result<(), String> {
    let schema = strict_json::decode(schema)?;
    if schema
        .pointer("/properties/formatVersion/const")
        .and_then(Value::as_u64)
        != Some(2)
        || !schema["$defs"]["views"].is_object()
    {
        return Err("Missing bundled version-2 schema".into());
    }
    let doc = views(&project.doc)?;
    let mut r = Rules {
        schema: &schema,
        regex: BTreeMap::new(),
    };
    r.check(&schema, &project.doc, "project")?;
    r.check(&schema["$defs"]["views"], &doc, "project")?;
    let mut roles = BTreeMap::<&str, usize>::new();
    let apps = project.doc["applications"].as_object().unwrap();
    for (k, a) in apps {
        let bad = || format!("Invalid source, recipe or relationships for applications.{k}");
        if let Some(role) = a.get("role").and_then(Value::as_str) {
            *roles.entry(role).or_default() += 1
        }
        if a.get("channelOverride").is_some() && !queue::choice_allowed(a) {
            return Err(bad());
        }
        for f in ["source", "builderSource"] {
            if let Some(v) = a.get(f) {
                if !v
                    .as_str()
                    .is_some_and(|s| project.channels.iter().any(|c| c == s))
                {
                    return Err(bad());
                }
            }
        }
        if let Some(g) = a.get("group") {
            if !g.as_str().is_some_and(queue::label) {
                return Err(bad());
            }
        }
        match a["type"].as_str() {
            Some("local")
                if a.get("recipe").is_some()
                    || !url(&a["urlTemplate"], &["{version}", "{name}", "{toolName}"]) =>
            {
                return Err(bad())
            }
            Some("sourceOverride") if a["recipe"] != "pkgs/by-name/ch/chatgpt/package.nix" => {
                return Err(bad())
            }
            Some("binaryRecipe") if a["recipe"] != "pkgs/by-name/lm/lmstudio/linux.nix" => {
                return Err(bad())
            }
            _ => {}
        }
        if let Some(patches) = a.get("patches") {
            if !patches.as_object().is_some_and(|m| {
                m.values().all(|l| {
                    l.as_array().is_some_and(|a| {
                        a.iter().all(|p| {
                            matches!(
                                p.as_str(),
                                Some(
                                    "patches/labwc-force-close.patch"
                                        | "patches/labwc-auto-fullscreen.patch"
                                )
                            )
                        })
                    })
                })
            }) {
                return Err(bad());
            }
        }
        if a.get("arguments")
            .is_some_and(|v| v != &json!({"codex":null}))
        {
            return Err(bad());
        }
        if let Some(v) = a.get("replace") {
            if !v.as_object().is_some_and(|o| {
                o.len() == 2
                    && v["from"] == "{toolName}"
                    && v["to"].as_str().is_some_and(|s| {
                        !s.is_empty()
                            && s.len() <= 100
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
                    })
            }) {
                return Err(bad());
            }
        }
        if a.get("toolNameTemplate")
            .is_some_and(|v| v != "{version}-x86_64")
        {
            return Err(bad());
        }
        for f in ["urlTemplate", "changelogTemplate"] {
            if let Some(v) = a.get(f) {
                let tokens: &[&str] = if matches!(a["type"].as_str(), Some("appimage" | "editor")) {
                    &["{name}", "{version}"]
                } else {
                    &["{version}", "{toolName}"]
                };
                if !url(v, tokens) {
                    return Err(bad());
                }
            }
        }
        for p in ["/release/url", "/release/src/url"] {
            if a.pointer(p).is_some_and(|v| !url(v, &[])) {
                return Err(bad());
            }
        }
    }
    if roles
        .iter()
        .any(|(k, n)| *n > 1 && !matches!(*k, "fonts" | "printers"))
        || (doc.get("shell").is_some()
            || project.base["applications"]
                .as_object()
                .unwrap()
                .values()
                .any(|v| v["role"] == "compositor"))
            && !roles.contains_key("compositor")
    {
        return Err("Required singleton role missing or duplicated".into());
    }
    if let Some(s) = doc["shell"]["ref"].as_str() {
        if s.is_empty()
            || !s.as_bytes()[0].is_ascii_alphanumeric()
            || s.contains("..")
            || s.contains("//")
            || s.ends_with(['.', '/'])
            || s.ends_with(".lock")
            || !s
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_./+-".contains(&b))
        {
            return Err("Invalid shell ref".into());
        }
    }
    for sec in ["modules", "desktopModules"] {
        if let Some(arr) = doc[sec].as_array() {
            for m in arr {
                if !m["path"].as_str().is_some_and(|p| check_input(root, p)) {
                    return Err("Invalid module path".into());
                }
            }
        }
    }
    Ok(())
}
