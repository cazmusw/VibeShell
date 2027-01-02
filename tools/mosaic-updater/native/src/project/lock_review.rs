//! Validate the complete, reviewed provider lock proposal against the exact
//! original bytes. Only one existing direct pin may change, not graph/source
//! identity, executable recipe data, unrelated pins or arbitrary file paths.
//! This is an offline structural check, not a claim of provider authenticity;
//! Nix verifies content-addressed inputs during the separate private check.
use super::*;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinChange {
    pub input: String,
    pub source: String,
    pub reference: Option<String>,
    pub before_rev: String,
    pub after_rev: String,
    pub before_nar_hash: String,
    pub after_nar_hash: String,
    pub before_sha: String,
    pub after_sha: String,
}
pub struct ReviewedLock {
    bytes: Vec<u8>,
    pin: PinChange,
}
impl ReviewedLock {
    pub fn candidate(&self) -> &[u8] {
        &self.bytes
    }
    pub fn change(&self) -> &PinChange {
        &self.pin
    }
}
fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str, String> {
    v.get(k)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Missing or invalid {k}"))
}
pub fn review(raw: &[u8], proposal: &Value, document: &Value) -> Result<ReviewedLock, String> {
    verify_lock(raw)?;
    let old = strict_json::decode(raw)?;
    if proposal.as_object().is_none_or(|v| v.len() != 5)
        || proposal["file"] != "flake.lock"
        || proposal["path"].as_array().is_none_or(|p| !p.is_empty())
        || proposal["baseline_sha256"] != hash(raw)
        || proposal["before"] != old
    {
        return Err("Lock proposal is stale or outside the reviewed file".into());
    }
    let candidate = &proposal["after"];
    let result = bytes(candidate)?;
    verify_lock(&result)?;
    let root = text(&old, "root")?;
    let inputs = old["nodes"][root]["inputs"]
        .as_object()
        .ok_or("Missing root inputs")?;
    // This review supports direct root pins only. A follows array could
    // resolve indirectly to the selected node through another input; do not
    // invent a graph resolver or implicitly update an independent alias.
    if inputs.values().any(|v| !v.is_string()) {
        return Err("Indirect root aliases cannot be reviewed as a single-pin update".into());
    }
    let nodes = old["nodes"].as_object().ok_or("Missing lock nodes")?;
    let mut changes = nodes
        .iter()
        .filter(|(k, v)| candidate["nodes"].get(*k) != Some(*v));
    let (node, before) = changes.next().ok_or("No changed lock pin")?;
    if changes.next().is_some() || node == root {
        return Err("Proposal changes multiple or root nodes".into());
    }
    let after = &candidate["nodes"][node];
    let mut direct = inputs.iter().filter(|(_, key)| key.as_str() == Some(node));
    let (input, _) = direct.next().ok_or("Not a direct pinned input")?;
    if !key_ok(input) || direct.next().is_some() {
        return Err("Pin is aliased or has an invalid name".into());
    }
    // An independent alias to this exact node must not be changed by one
    // selected input. Transitive follows of the root label are expected.
    for (name, n) in nodes {
        if let Some(ins) = n["inputs"].as_object() {
            for (k, v) in ins {
                if name == root && k == input {
                    continue;
                }
                if v.as_str() == Some(node)
                    || name == root
                        && v.as_array()
                            .is_some_and(|p| p.first().and_then(Value::as_str) == Some(input))
                {
                    return Err("Pin is shared by another selected source".into());
                }
            }
        }
    }
    let current = &before["locked"];
    let next = &after["locked"];
    let original = &before["original"];
    if current["owner"] != original["owner"]
        || current["repo"] != original["repo"]
        || original.get("rev").is_some()
    {
        return Err("Expected an existing branch/default-branch pin".into());
    }
    let source = format!("{}/{}", text(original, "owner")?, text(original, "repo")?);
    let reference = original
        .get("ref")
        .map(|_| text(original, "ref"))
        .transpose()?;
    if input == "vibeshell" {
        let shell = &document["applications"]["mosaic-shell-tools"];
        if shell["type"] != "shell"
            || reference.is_none_or(str::is_empty)
            || shell["ref"].as_str() != reference
            || ![
                source.clone(),
                format!("github:{source}"),
                format!("https://github.com/{source}"),
            ]
            .iter()
            .any(|s| shell["repo"].as_str() == Some(s))
        {
            return Err("Shell proposal does not match the declared source and branch".into());
        }
    } else if original["repo"] != "nixpkgs" {
        return Err("Only a declared nixpkgs or shell pin may be proposed".into());
    }
    let mut expected = old.clone();
    expected["nodes"][node]["locked"] = next.clone();
    if expected != *candidate {
        return Err("Proposal changes the lock graph or other data".into());
    }
    let old_fields = current.as_object().ok_or("Invalid current pin")?;
    let fields = next.as_object().ok_or("Invalid proposed pin")?;
    for k in old_fields.keys().chain(fields.keys()) {
        if !matches!(k.as_str(), "rev" | "narHash" | "lastModified" | "revCount")
            && current.get(k) != next.get(k)
        {
            return Err("Proposal changes the locked origin or unsupported data".into());
        }
    }
    for k in ["lastModified", "revCount"] {
        if fields.get(k).is_some_and(|n| n.as_u64().is_none()) {
            return Err("Invalid pin metadata".into());
        }
    }
    let old_time = current["lastModified"]
        .as_u64()
        .ok_or("Current pin has unknown timestamp")?;
    let new_time = next["lastModified"]
        .as_u64()
        .ok_or("Candidate pin has unknown timestamp")?;
    if new_time < old_time {
        return Err("Candidate pin timestamp predates current pin".into());
    }
    let before_rev = text(current, "rev")?;
    let after_rev = text(next, "rev")?;
    if before_rev == after_rev {
        return Err("A proposal must advance a revision, not relabel an existing hash".into());
    }
    let pin = PinChange {
        input: input.clone(),
        source,
        reference: reference.map(str::to_owned),
        before_rev: before_rev.to_owned(),
        after_rev: after_rev.to_owned(),
        before_nar_hash: text(current, "narHash")?.to_owned(),
        after_nar_hash: text(next, "narHash")?.to_owned(),
        before_sha: hash(raw),
        after_sha: hash(&result),
    };
    Ok(ReviewedLock { bytes: result, pin })
}
