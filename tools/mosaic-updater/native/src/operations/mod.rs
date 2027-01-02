//! Pure, data-only transaction planning. `TrustedEvidence` is supplied by the
//! privileged daemon, never by its IPC client. None of these methods authorizes
//! or switches a system; plan content must be revalidated before use.
mod search;
pub use search::{bind_search, merge_search_details, SearchBinding, SearchMerge};
mod generation;
pub use generation::{load_current, GenerationInputs};
mod plan;
mod policy;
use crate::project::{digest_bytes, key_ok, strict_value};
pub use plan::{prepare, Change, Prepared};
pub use policy::{cards, preview_cards};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct TrustedEvidence {
    pub manifest_bytes: String,
    pub lock_bytes: String,
    pub generation: String,
    pub observed_generation: String,
    pub profile_generation: String,
    pub catalog_generation: String,
    pub architecture: String,
    pub direct_paths: BTreeSet<String>,
    pub module_paths: BTreeMap<String, BTreeSet<String>>,
    pub entries: BTreeMap<String, Entry>,
    pub source_updates: BTreeMap<String, SourceUpdate>,
}
#[derive(Default, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Entry {
    pub source: String,
    pub attribute: String,
    pub kind: String,
    pub architecture: String,
    pub title: String,
    pub version: Option<String>,
    pub store_path: Option<String>,
    pub schema_supported: bool,
    pub buildable: bool,
    pub owners_complete: bool,
    pub absent_checked: bool,
    pub group: Option<String>,
    pub required_by: Vec<String>,
    pub external_providers: Vec<String>,
    pub active: Option<Active>,
    pub update_state: String,
    pub description: Option<String>,
    pub source_input: Option<String>,
    pub template: Option<Value>,
    pub release_patch: Option<Value>,
    pub local_source_verified: bool,
    pub separate_plan_reviewed: bool,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Active {
    pub id: String,
    pub source: String,
    pub attribute: String,
    pub store_path: String,
    pub version: Option<String>,
    pub direct: bool,
    pub module_bindings: Vec<String>,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceUpdate {
    pub protected_ids: BTreeSet<String>,
    pub complete: bool,
    pub proposal: Value,
    pub affected: BTreeMap<String, Delta>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Delta {
    pub from_version: Option<String>,
    pub to_version: Option<String>,
    pub from_path: Option<String>,
    pub to_path: Option<String>,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Blocked {
    pub action: String,
    pub reason: String,
}
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Card {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub source: String,
    pub attribute: String,
    pub description: Option<String>,
    pub available_version: Option<String>,
    pub declared: bool,
    pub actual: String,
    pub management: String,
    pub actual_version: Option<String>,
    pub store_path: Option<String>,
    pub external_providers: Vec<String>,
    pub required_by: Vec<String>,
    pub duplicate_ids: Vec<String>,
    pub expected: Option<String>,
    pub actions: Vec<String>,
    pub blocked: Vec<Blocked>,
    pub update_state: String,
}
fn store_path(s: &str) -> bool {
    let Some((hash, name)) = s
        .strip_prefix("/nix/store/")
        .and_then(|s| s.split_once('-'))
    else {
        return false;
    };
    hash.len() == 32
        && hash
            .bytes()
            .all(|c| b"0123456789abcdfghijklmnpqrsvwxyz".contains(&c))
        && !name.is_empty()
        && name.len() <= 211
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-._?=".contains(&b))
}
fn applications(doc: &Value) -> Result<&Map<String, Value>, String> {
    if doc["formatVersion"] != 2
        || ["packages", "choices", "local", "appImages"]
            .iter()
            .any(|k| doc.get(*k).is_some())
    {
        return Err("invalid-format".into());
    }
    doc["applications"]
        .as_object()
        .ok_or("missing-applications".into())
}
fn coherent(e: &TrustedEvidence) -> bool {
    store_path(&e.generation)
        && e.generation == e.observed_generation
        && e.generation == e.profile_generation
        && e.generation == e.catalog_generation
        && !e.architecture.is_empty()
}
fn identity<'a>(id: &'a str, r: &'a Value) -> (&'a str, &'a str, &'a str) {
    let k = r["type"].as_str().unwrap_or("unknown");
    let s = r["channelOverride"]
        .as_str()
        .or_else(|| r["source"].as_str())
        .unwrap_or(match k {
            "appimage" | "editor" => "upstream",
            "local" => "local",
            "shell" => "vibeshell",
            _ => "stable",
        });
    let a = r["attribute"].as_str().unwrap_or_else(|| {
        if k == "shell" {
            r["package"].as_str().unwrap_or(id)
        } else {
            id
        }
    });
    (k, s, a)
}
const ACTIONS: [&str; 4] = ["install", "remove", "update", "update-source"];
