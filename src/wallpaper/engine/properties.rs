//! Original project definitions and separately stored, schema-checked scalar values.
//! Nothing from a manifest is evaluated as code. Unknown types never reach the renderer.
use super::{MANIFEST_LIMIT, library::update_json, read_regular};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io,
    path::{Path, PathBuf},
};

pub type Values = BTreeMap<String, Value>;
#[derive(Clone, Debug)]
pub enum Kind {
    Bool,
    Range {
        min: f64,
        max: f64,
        step: f64,
        digits: u32,
    },
    Color,
    Choices(Vec<(String, Value)>),
    Text,
    File,
    Group,
    End,
    Unsupported(String),
}
#[derive(Clone, Debug)]
pub struct Field {
    pub key: String,
    pub label: String,
    pub kind: Kind,
    pub default: Value,
    pub condition: String,
    order: (i64, i64),
}
#[derive(Debug)]
pub struct Schema {
    pub fields: Vec<Field>,
}
fn err(s: &str) -> io::Error {
    io::Error::other(s.to_string())
}
fn clean(s: &str, max: usize) -> bool {
    s.len() <= max && !s.chars().any(|c| c.is_control())
}
fn scalar(v: &Value) -> bool {
    v.is_boolean() || v.is_number() || v.as_str().is_some_and(|s| clean(s, 1024))
}
fn key(s: &str) -> bool {
    !s.is_empty() && s.len() <= 96 && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
pub fn color(s: &str) -> Option<[f64; 3]> {
    let v: Vec<_> = s
        .split_whitespace()
        .map(str::parse::<f64>)
        .collect::<Result<_, _>>()
        .ok()?;
    (v.len() == 3 && v.iter().all(|x| (0.0..=1.0).contains(x))).then(|| [v[0], v[1], v[2]])
}
impl Field {
    fn accepts(&self, v: &Value) -> bool {
        match &self.kind {
            Kind::Bool => v.is_boolean(),
            Kind::Text => v.as_str().is_some_and(|s| clean(s, 2048)),
            Kind::Range { min, max, step, .. } => v.as_f64().is_some_and(|x| {
                let units = (x - min) / step;
                x >= *min
                    && x <= *max
                    && (v == &self.default || (units - units.round()).abs() < 1e-6)
            }),
            Kind::Choices(opts) => opts.iter().any(|(_, candidate)| candidate == v),
            Kind::Color => v.as_str().is_some_and(|s| color(s).is_some()),
            // File paths stay relative to the project. No disclosure of the user's home path,
            // URLs, file grants or secret data via imported presets.
            Kind::File => v.as_str().is_some_and(|s| {
                s.is_empty()
                    || (clean(s, 512)
                        && !s.contains([':', '\\'])
                        && Path::new(s)
                            .components()
                            .all(|part| matches!(part, std::path::Component::Normal(_))))
            }),
            _ => false,
        }
    }
}
pub fn schema(manifest: &Path, locale: &str) -> io::Result<Schema> {
    let bytes = read_regular(manifest, MANIFEST_LIMIT)?;
    let v: Value =
        serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
            .map_err(io::Error::other)?;
    let defs = v.pointer("/general/properties").and_then(Value::as_object);
    let mut fields = Vec::new();
    if let Some(defs) = defs {
        if defs.len() > 192 {
            return Err(err("Too many project properties"));
        }
        let loc = &v["general"]["localization"];
        let translate = |s: &str| {
            let key = locale
                .split('.')
                .next()
                .unwrap_or(locale)
                .replace('_', "-")
                .to_ascii_lowercase();
            let lang = key.split('-').next().unwrap_or(&key);
            loc[&key][s]
                .as_str()
                .or_else(|| {
                    loc.as_object()?
                        .iter()
                        .find(|(k, _)| k.split('-').next() == Some(lang))?
                        .1[s]
                        .as_str()
                })
                .or_else(|| loc["en-us"][s].as_str())
                .unwrap_or(s)
                .chars()
                .filter(|c| !c.is_control())
                .take(200)
                .collect::<String>()
        };
        for (name, d) in defs {
            if !key(name) {
                continue;
            }
            let raw = d["type"].as_str().unwrap_or("unknown");
            let mut default = d["value"].clone();
            let kind = match raw {
                "bool" => Kind::Bool,
                "color" => Kind::Color,
                "textinput" => Kind::Text,
                "group" => Kind::Group,
                "groupend" => Kind::End,
                "file" => Kind::File,
                "slider"
                    if d["min"]
                        .as_f64()
                        .zip(d["max"].as_f64())
                        .is_some_and(|(lo, hi)| lo < hi && lo.abs() <= 1e9 && hi.abs() <= 1e9) =>
                {
                    let digits = d["precision"]
                        .as_u64()
                        .unwrap_or(if d["fraction"].as_bool() == Some(true) {
                            2
                        } else {
                            1
                        })
                        .saturating_sub(1)
                        .min(3) as u32;
                    let step = d["step"]
                        .as_f64()
                        .filter(|s| *s > 0.0 && s.is_finite())
                        .unwrap_or(10f64.powi(-(digits as i32)));
                    Kind::Range {
                        min: d["min"].as_f64().unwrap(),
                        max: d["max"].as_f64().unwrap(),
                        step,
                        digits,
                    }
                }
                "combo" => {
                    let opts: Vec<_> = d["options"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .take(128)
                        .filter(|o| scalar(&o["value"]))
                        .map(|o| {
                            (
                                translate(o["label"].as_str().unwrap_or("")),
                                o["value"].clone(),
                            )
                        })
                        .collect();
                    if (default.is_null() || default.as_str() == Some(""))
                        && let Some((_, first)) = opts.first()
                    {
                        default = first.clone()
                    }
                    Kind::Choices(opts)
                }
                other => Kind::Unsupported(other.chars().take(40).collect()),
            };
            let mut f = Field {
                key: name.clone(),
                label: translate(d["text"].as_str().unwrap_or(name)),
                kind,
                default,
                condition: d["condition"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(1024)
                    .collect(),
                order: (
                    d["order"].as_i64().unwrap_or(i64::MAX),
                    d["index"].as_i64().unwrap_or(i64::MAX),
                ),
            };
            if !matches!(f.kind, Kind::Group | Kind::End | Kind::Unsupported(_))
                && !f.accepts(&f.default)
            {
                f.kind = Kind::Unsupported(format!("{raw}: invalid default"));
            }
            fields.push(f);
        }
    }
    fields.sort_by_key(|f| f.order);
    Ok(Schema { fields })
}
impl Schema {
    pub fn defaults(&self) -> Values {
        self.fields
            .iter()
            .filter(|f| f.accepts(&f.default))
            .map(|f| (f.key.clone(), f.default.clone()))
            .collect()
    }
    pub fn checked(&self, manifest: &Path, values: &Values) -> io::Result<Values> {
        let mut result = self.defaults();
        for (k, v) in values {
            let Some(f) = self.fields.iter().find(|f| f.key == *k && f.accepts(v)) else {
                return Err(err(&format!("Invalid property: {k}")));
            };
            if let Kind::File = f.kind
                && let Some(s) = v.as_str()
                && !s.is_empty()
            {
                super::resolve_source(
                    manifest
                        .parent()
                        .ok_or_else(|| err("No project directory"))?,
                    Some(s),
                    |p| super::is_preview(p) || super::is_video(p),
                )?;
            }
            result.insert(k.clone(), v.clone());
        }
        // Validate file defaults too, even without overrides.
        for f in &self.fields {
            if let Kind::File = f.kind
                && let Some(s) = result.get(&f.key).and_then(Value::as_str)
                && !s.is_empty()
            {
                super::resolve_source(
                    manifest
                        .parent()
                        .ok_or_else(|| err("No project directory"))?,
                    Some(s),
                    |p| super::is_preview(p) || super::is_video(p),
                )?;
            }
        }
        Ok(result)
    }
}
const LIMIT: u64 = 2 * 1024 * 1024;
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    values: BTreeMap<PathBuf, Values>,
    outputs: BTreeMap<PathBuf, BTreeMap<String, Values>>,
}
fn state(path: &Path) -> io::Result<Settings> {
    match read_regular(path, LIMIT) {
        Ok(b) => serde_json::from_slice(&b).map_err(io::Error::other),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(e),
    }
}
pub fn settings_path() -> PathBuf {
    gtk::glib::user_config_dir().join("mosaic-shell/wallpaper-properties.json")
}
pub fn effective(manifest: &Path) -> io::Result<Values> {
    effective_for(manifest, None)
}
pub fn effective_for(manifest: &Path, output: Option<&str>) -> io::Result<Values> {
    effective_at(&settings_path(), manifest, output)
}
fn effective_at(path: &Path, manifest: &Path, output: Option<&str>) -> io::Result<Values> {
    let manifest = manifest.canonicalize()?;
    let mut cfg = state(path)?;
    let mut vals = cfg.values.remove(&manifest).unwrap_or_default();
    if let Some(name) = output
        && let Some(map) = cfg.outputs.get_mut(&manifest).and_then(|v| v.remove(name))
    {
        vals.extend(map)
    }
    schema(&manifest, "en-us")?.checked(&manifest, &vals)
}
pub fn save(path: &Path, manifest: &Path, values: &Values) -> io::Result<()> {
    save_for(path, manifest, None, values)
}
pub fn save_for(
    path: &Path,
    manifest: &Path,
    output: Option<&str>,
    values: &Values,
) -> io::Result<()> {
    if let Some(name) = output
        && (name.is_empty() || !clean(name, 192))
    {
        return Err(err("Invalid monitor name"));
    }
    let manifest = manifest.canonicalize()?;
    let schema = schema(&manifest, "en-us")?;
    let mut verified = schema.checked(&manifest, values)?;
    update_json(path, LIMIT, || {
        let mut cfg = state(path)?;
        if let Some(name) = output {
            let baseline = schema.checked(
                &manifest,
                &cfg.values.get(&manifest).cloned().unwrap_or_default(),
            )?;
            verified.retain(|k, v| baseline.get(k) != Some(v));
            let per = cfg.outputs.entry(manifest.clone()).or_default();
            if verified.is_empty() {
                per.remove(name);
            } else {
                per.insert(name.into(), verified);
            }
            if per.len() > 32 {
                return Err(err("Too many monitor overrides"));
            }
            if per.is_empty() {
                cfg.outputs.remove(&manifest);
            }
        } else {
            let defaults = schema.defaults();
            verified.retain(|k, v| defaults.get(k) != Some(v));
            if verified.is_empty() {
                cfg.values.remove(&manifest);
            } else {
                cfg.values.insert(manifest.clone(), verified);
            }
        }
        if cfg.values.len() > 512 || cfg.outputs.len() > 512 {
            return Err(err("Too many project overrides"));
        }
        Ok(cfg)
    })
    .map(|_| ())
}
/// A bounded expression interpreter, never JS. Unknown grammar is surfaced in the editor.
pub fn visible(expr: &str, v: &Values) -> Option<bool> {
    fn op(s: &str, ops: &[&str]) -> Option<(usize, usize)> {
        let mut depth = 0i32;
        let mut quote = None;
        let mut escape = false;
        for (i, c) in s.char_indices() {
            if quote.is_some() {
                if escape {
                    escape = false
                } else if c == '\\' {
                    escape = true
                } else if Some(c) == quote {
                    quote = None
                };
                continue;
            }
            if c == '"' || c == '\'' {
                quote = Some(c);
                continue;
            }
            if c == '(' {
                depth += 1;
                continue;
            }
            if c == ')' {
                depth -= 1;
                continue;
            }
            if depth == 0
                && let Some(test) = ops.iter().find(|x| s[i..].starts_with(**x))
            {
                return Some((i, test.len()));
            }
        }
        None
    }
    fn atom(s: &str, v: &Values) -> Option<Value> {
        let s = s.trim();
        if let Some(k) = s.strip_suffix(".value")
            && key(k)
        {
            return v.get(k).cloned();
        }
        if s.starts_with('\'')
            && s.len() >= 2
            && s.ends_with('\'')
            && !s[1..s.len() - 1].contains(['\'', '\\'])
        {
            return Some(Value::String(s[1..s.len() - 1].into()));
        }
        serde_json::from_str::<Value>(s).ok().filter(scalar)
    }
    fn eval(s: &str, v: &Values, left: u8) -> Option<bool> {
        if left == 0 {
            return None;
        }
        let s = s.trim();
        for ops in [
            &["||"][..],
            &["&&"],
            &["!==", "===", "!=", "==", "<=", ">=", "<", ">"],
        ] {
            if let Some((i, n)) = op(s, ops) {
                let a = &s[..i];
                let b = &s[i + n..];
                let name = &s[i..i + n];
                return match name {
                    "||" | "&&" => {
                        let (a, b) = (eval(a, v, left - 1)?, eval(b, v, left - 1)?);
                        Some(if name == "||" { a || b } else { a && b })
                    }
                    _ => {
                        let (a, b) = (atom(a, v)?, atom(b, v)?);
                        Some(match name {
                            "==" | "===" => a == b,
                            "!=" | "!==" => a != b,
                            "<" => a.as_f64()? < b.as_f64()?,
                            ">" => a.as_f64()? > b.as_f64()?,
                            "<=" => a.as_f64()? <= b.as_f64()?,
                            ">=" => a.as_f64()? >= b.as_f64()?,
                            _ => return None,
                        })
                    }
                };
            }
        }
        if let Some(inner) = s.strip_prefix('!') {
            return Some(!eval(inner, v, left - 1)?);
        }
        if let Some(inner) = s.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
            return eval(inner, v, left - 1);
        }
        atom(s, v)?.as_bool()
    }
    if expr.trim().is_empty() {
        Some(true)
    } else if expr.len() > 1024 {
        None
    } else {
        eval(expr, v, 16)
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preset {
    format: String,
    values: Values,
}
pub fn preset_text(values: &Values) -> io::Result<String> {
    serde_json::to_string_pretty(&Preset {
        format: "mosaic-wallpaper-properties-v1".into(),
        values: values.clone(),
    })
    .map_err(io::Error::other)
}
pub fn preset_values(s: &str, d: &Schema, manifest: &Path) -> io::Result<Values> {
    if s.len() > 256 * 1024 {
        return Err(err("Preset too large"));
    }
    let p: Preset = serde_json::from_str(s).map_err(io::Error::other)?;
    if p.format != "mosaic-wallpaper-properties-v1" {
        return Err(err("Unknown preset format"));
    }
    d.checked(manifest, &p.values)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn monitor_overrides_merge_with_inherited_shared_values() {
        let d = tempfile::tempdir().unwrap();
        let m = d.path().join("project.json");
        let cfg = d.path().join("props");
        std::fs::write(&m,r#"{"general":{"properties":{"enabled":{"type":"bool","value":false},"caption":{"type":"textinput","value":""}}}}"#).unwrap();
        let mut global = schema(&m, "en-us").unwrap().defaults();
        global.insert("caption".into(), "all".into());
        save(&cfg, &m, &global).unwrap();
        let mut panel = global.clone();
        panel.insert("enabled".into(), true.into());
        save_for(&cfg, &m, Some("DP-1"), &panel).unwrap();
        assert_eq!(effective_at(&cfg, &m, Some("DP-1")).unwrap(), panel);
        assert_eq!(effective_at(&cfg, &m, Some("DP-2")).unwrap(), global);
        global.insert("caption".into(), "changed".into());
        save(&cfg, &m, &global).unwrap();
        let e = effective_at(&cfg, &m, Some("DP-1")).unwrap();
        assert_eq!(e["caption"], "changed");
        assert_eq!(e["enabled"], true);
        save_for(&cfg, &m, Some("DP-1"), &global).unwrap();
        assert_eq!(effective_at(&cfg, &m, Some("DP-1")).unwrap(), global);
    }
}
