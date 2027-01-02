//! Data-only core. All OS, Nix and privilege boundaries stay outside this crate.
mod forms;
mod inventory;
mod legacy_inventory;
mod release_plan;
mod updates;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Rank {
        prefix: String,
        term: String,
        offset: usize,
        limit: usize,
        names: Vec<Vec<Value>>,
    },
    Inventory(Box<inventory::Request>),
    ReleasePlan(release_plan::Request),
    ReleaseStatus {
        current: String,
        latest: String,
    },
    Affected {
        old: serde_json::Map<String, Value>,
        new: serde_json::Map<String, Value>,
    },
}

pub fn evaluate(input: Value) -> Result<Value, String> {
    if let Some(op @ ("legacy_versions" | "legacy_items")) = input["op"].as_str() {
        return legacy_inventory::evaluate(op, &input);
    }
    if let Some(
        op @ ("typed_values"
        | "field_value"
        | "field_values"
        | "paired_release"
        | "validate_manifest_update"),
    ) = input["op"].as_str()
    {
        return forms::evaluate(op, &input);
    }
    match serde_json::from_value(input).map_err(|_| "invalid data-engine request")? {
        Request::Rank {
            prefix,
            term,
            offset,
            limit,
            names,
        } => rank(&prefix, &term, offset, limit, names),
        Request::Inventory(req) => inventory::rows(*req),
        Request::ReleasePlan(req) => release_plan::evaluate(req),
        Request::ReleaseStatus { current, latest } => {
            Ok(json!(updates::classification(&current, &latest)))
        }
        Request::Affected { old, new } => Ok(updates::affected(&old, &new)),
    }
}
fn component(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'+' | b'-'))
}
fn rank(
    prefix: &str,
    term: &str,
    offset: usize,
    limit: usize,
    groups: Vec<Vec<Value>>,
) -> Result<Value, String> {
    if !(1..=24).contains(&limit)
        || !component(term)
        || prefix.len() + term.len() > 512
        || (!prefix.is_empty() && !prefix.split('.').all(component))
    {
        return Err("invalid search page".into());
    }
    let term = term.to_ascii_lowercase();
    let mut ranked = BTreeSet::new();
    for n in groups
        .iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|n| component(n))
    {
        let fold = n.to_ascii_lowercase();
        if fold.contains(&term) {
            ranked.insert((fold != term, !fold.starts_with(&term), n.len(), fold, n));
        }
    }
    let next = offset.checked_add(limit).filter(|end| *end < ranked.len());
    let attrs: Vec<_> = ranked
        .iter()
        .skip(offset)
        .take(limit)
        .map(|(_, _, _, _, name)| {
            if prefix.is_empty() {
                name.to_string()
            } else {
                format!("{prefix}.{name}")
            }
        })
        .collect();
    Ok(json!({"attributes":attrs,"next_offset":next}))
}

pub mod project;

pub mod operations;
