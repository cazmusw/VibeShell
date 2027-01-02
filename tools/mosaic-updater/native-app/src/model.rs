//! Native projections. Never infer installation from a manifest declaration.
use mosaic_updater_core::project::Project;
use mosaic_updater_storage::project_files::{read_lock, read_manifest};
use serde_json::Value;
use std::path::{Path, PathBuf};
pub enum Recovery {
    None,
    Pending(Project),
    Blocked(String),
}
pub fn state_home() -> Result<PathBuf, String> {
    let path = std::env::var_os("XDG_STATE_HOME")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|v| PathBuf::from(v).join(".local/state")))
        .ok_or("Missing private state directory")?;
    if !path.is_absolute() {
        return Err("Private state directory is not absolute".into());
    }
    Ok(path)
}
pub struct Loaded {
    pub plan_id: String,
    pub history: Option<Result<Vec<Value>, String>>,
    pub saved: Value,
    pub lock: Vec<u8>,
    pub checked: Option<Box<dyn crate::BuildPlan>>,
    pub recovery: Recovery,
    pub root: PathBuf,
    pub project: Project,
    pub pins: Vec<(String, String)>,
    pub channels: Vec<String>,
}
pub fn load(root: &Path) -> Result<Loaded, String> {
    let raw = read_manifest(root).map_err(|e| e.to_string())?;
    let lock = read_lock(root).map_err(|e| e.to_string())?;
    let project = Project::parse(&raw)?.with_lock(&lock)?;
    let v: Value = serde_json::from_slice(&lock).map_err(|e| e.to_string())?;
    let entries = v["root"]
        .as_str()
        .and_then(|id| v["nodes"][id]["inputs"].as_object());
    let mut pins = Vec::new();
    let mut channels = Vec::new();
    for (name, node) in entries.into_iter().flatten() {
        if let Some(id) = node.as_str() {
            if let Some(lock) = v["nodes"][id]["locked"].as_object() {
                pins.push((
                    safe(name),
                    serde_json::to_string_pretty(lock).map_err(|e| e.to_string())?,
                ));
                if let Some(c) = match name.as_str() {
                    "nixpkgs" => Some("stable"),
                    "nixpkgs-unstable" => Some("unstable"),
                    s if lock.get("repo").and_then(Value::as_str) == Some("nixpkgs") => Some(s),
                    _ => None,
                } {
                    channels.push(c.to_string());
                }
            }
        }
    }
    let saved_draft = || -> Result<Option<Project>, String> {
        let mut candidate = Project::parse(&raw)?.with_lock(&lock)?;
        Ok(
            if crate::project_workflow::load_draft(root, &state_home()?, &mut candidate)? {
                Some(candidate)
            } else {
                None
            },
        )
    };
    let recovery = match saved_draft() {
        Ok(Some(p)) => Recovery::Pending(p),
        Ok(None) => Recovery::None,
        Err(e) => Recovery::Blocked(e),
    };
    Ok(Loaded {
        plan_id: String::new(),
        history: None,
        saved: project.document().clone(),
        lock,
        checked: None,
        recovery,
        root: root.to_path_buf(),
        project,
        pins,
        channels,
    })
}
// Display-only. Never pass a transformed string back as a command target.
pub fn safe(s: &str) -> String {
    s.replace('\0', "␀")
}
pub fn is_package(v: &Value) -> bool {
    matches!(
        v["type"].as_str(),
        Some(
            "package"
                | "github"
                | "appimageOverride"
                | "archive"
                | "fetchzip"
                | "tarball"
                | "sourceOverride"
                | "binaryRecipe"
        )
    )
}
pub fn groups(doc: &Value) -> Vec<&str> {
    doc["applications"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, r)| is_package(r))
        .filter_map(|(_, r)| r["group"].as_str())
        .filter(|g| !g.is_empty())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}
pub fn filter_allows(doc: &Value, attribute: &str, filter: Option<&str>) -> bool {
    let Some(want) = filter else { return true };
    let mut matched = doc["applications"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, r)| {
            is_package(r) && r["attribute"].as_str().unwrap_or(k.as_str()) == attribute
        })
        .filter_map(|(_, r)| r["group"].as_str())
        .filter(|g| !g.is_empty());
    if want.is_empty() {
        matched.next().is_none()
    } else {
        matched.any(|g| g == want)
    }
}
pub fn group_cells(doc: &Value) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for (key, v) in doc["applications"].as_object().into_iter().flatten() {
        if !matches!(
            v["type"].as_str(),
            Some(
                "package"
                    | "github"
                    | "appimageOverride"
                    | "archive"
                    | "fetchzip"
                    | "tarball"
                    | "sourceOverride"
                    | "binaryRecipe"
            )
        ) {
            continue;
        }
        out.push(key.to_owned());
        for field in ["group", "role"] {
            let name = v[field].as_str().unwrap_or("");
            if name.contains('\0') {
                return Err("NUL in a group or role name".into());
            }
            out.extend([
                if v[field].is_string() {
                    "1".into()
                } else {
                    "0".into()
                },
                name.to_owned(),
            ]);
        }
    }
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn filter_uses_effective_attribute_not_record_key() {
        let d = json!({"applications":{"two":{"type":"github","attribute":"vlc","group":"media"},"vlc":{"type":"local","group":"not-a-package"},"one":{"type":"package","attribute":"vlc","group":"other"},"dark":{"type":"package","group":""}}});
        assert_eq!(groups(&d), vec!["media", "other"]);
        assert!(filter_allows(&d, "vlc", Some("media")));
        assert!(filter_allows(&d, "vlc", Some("other")));
        assert!(!filter_allows(&d, "vlc", Some("")));
        assert!(filter_allows(&d, "missing", Some("")));
        assert!(filter_allows(&d, "dark", None));
        assert!(!filter_allows(&d, "two", Some("media")));
    }
    #[test]
    fn page_search_real_ids_and_nonpackage_groups() {
        let v = json!({"applications":{"x":{"type":"local","group":"work"},"a":{"type":"package","group":"Work"},"b":{"type":"package","role":""}}});
        assert_eq!(
            group_cells(&v).unwrap(),
            ["a", "1", "Work", "0", "", "b", "0", "", "1", ""]
        );
        assert!(
            group_cells(&json!({"applications":{"x":{"type":"package","role":"a\0b"}}})).is_err()
        );
    }
}
