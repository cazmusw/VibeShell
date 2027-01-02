//! Browse results from `mosaicPackageSearch { source; packages; details=true; }`.
//! A store path or `protected=false` from this query is not proof of installation,
//! absence, successful build, ownership or permission to apply a plan.
use super::*;
#[derive(Clone, Debug)]
pub struct SearchBinding {
    source: String,
    attrs: BTreeSet<String>,
    generation: String,
    arch: String,
    manifest_hash: String,
    lock_hash: String,
}
#[derive(Default, Debug)]
pub struct SearchMerge {
    pub mapped: Vec<String>,
    pub skipped: BTreeMap<String, String>,
}
/// Capture this on the trusted side *before* evaluating the exact fixed query
/// on the isolated, protected snapshot. Never accept a binding from IPC.
pub fn bind_search(
    e: &TrustedEvidence,
    source: &str,
    attrs: &[String],
) -> Result<SearchBinding, String> {
    if !coherent(e)
        || !key_ok(source)
        || attrs.is_empty()
        || attrs.len() > 24
        || attrs.iter().any(|a| !key_ok(a))
    {
        return Err("invalid-search-binding".into());
    }
    let allowed: BTreeSet<_> = attrs.iter().cloned().collect();
    if allowed.len() != attrs.len() {
        return Err("duplicate-query-attribute".into());
    }
    crate::project::verify_lock(e.lock_bytes.as_bytes())?;
    let lock = strict_value(e.lock_bytes.as_bytes())?;
    let node = &lock["nodes"];
    let root = lock["root"].as_str().ok_or("invalid-root-input")?;
    let input = match source {
        "stable" => "nixpkgs",
        "unstable" => "nixpkgs-unstable",
        v => v,
    };
    let pin = node[root]["inputs"][input]
        .as_str()
        .and_then(|k| node.get(k))
        .ok_or("unknown-or-indirect-channel")?;
    if pin["locked"]["type"] != "github"
        || pin["original"]["repo"] != "nixpkgs"
        || pin["locked"]["repo"] != "nixpkgs"
    {
        return Err("not-a-package-channel".into());
    }
    Ok(SearchBinding {
        source: source.into(),
        attrs: allowed,
        generation: e.generation.clone(),
        arch: e.architecture.clone(),
        manifest_hash: digest_bytes(e.manifest_bytes.as_bytes()),
        lock_hash: digest_bytes(e.lock_bytes.as_bytes()),
    })
}
/// Merge availability for one explicit source without silently substituting
/// another channel or assigning default groups. An incomplete page has no
/// effect; row-level unavailable/ambiguous results have explicit reasons.
pub fn merge_search_details(
    doc: &Value,
    e: &mut TrustedEvidence,
    b: &SearchBinding,
    raw: &[u8],
) -> Result<SearchMerge, String> {
    if !coherent(e)
        || e.generation != b.generation
        || e.architecture != b.arch
        || digest_bytes(e.manifest_bytes.as_bytes()) != b.manifest_hash
        || digest_bytes(e.lock_bytes.as_bytes()) != b.lock_hash
        || strict_value(e.manifest_bytes.as_bytes())? != *doc
    {
        return Err("stale-search-binding".into());
    }
    let apps = applications(doc)?;
    let parsed = strict_value(raw)?;
    let rows = parsed.as_object().ok_or("invalid-search-response")?;
    if rows.len() != b.attrs.len() || rows.keys().any(|k| !b.attrs.contains(k)) {
        return Err("unexpected-search-page".into());
    }
    let mut report = SearchMerge::default();
    let mut staged = Vec::new();
    for (attr, r) in rows {
        let available = r["available"].as_bool().ok_or("missing-availability")?;
        if !r["protected"].is_boolean() || !r["grouped"].is_boolean() {
            return Err("invalid-search-metadata".into());
        }
        let mut owner = None;
        for (id, record) in apps {
            let (_, s, a) = identity(id, record);
            if s == b.source && a == attr {
                if owner.is_some() {
                    owner = Some("");
                    break;
                }
                owner = Some(id);
            }
        }
        let id = match owner {
            Some("") => {
                report
                    .skipped
                    .insert(attr.clone(), "multiple-declarative-owners".into());
                continue;
            }
            Some(id) => id,
            None => attr.as_str(),
        };
        if let Some(r) = apps.get(id) {
            let (k, s, a) = identity(id, r);
            if s != b.source || a != attr {
                report
                    .skipped
                    .insert(attr.clone(), "stable-id-conflict".into());
                continue;
            }
            if k != "package" {
                report
                    .skipped
                    .insert(attr.clone(), "managed-special-recipe".into());
                continue;
            }
        }
        let old = e.entries.get(id);
        if old.is_some_and(|c| c.source != b.source || c.attribute != *attr || c.kind != "package")
        {
            report
                .skipped
                .insert(attr.clone(), "source-selection-required".into());
            continue;
        }
        if !available {
            let why = match r["reason"].as_str() {
                Some("not-a-package") => "not-a-package",
                Some("unsupported-platform") => "unsupported-platform",
                Some("broken") => "broken",
                Some("evaluation-failed") => "evaluation-failed",
                _ => "unavailable",
            };
            report.skipped.insert(attr.clone(), why.into());
            if old.is_none() {
                continue;
            }
        }
        if available
            && (!r["reason"].is_null()
                || !r["version"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s.len() <= 256)
                || !r["storePath"].as_str().is_some_and(store_path))
        {
            return Err("missing-package-details".into());
        }
        // Preserve observed generation and separately known external providers. Any
        // search refresh invalidates prior candidate-specific authorization, absence
        // probes and prepared updater material for this row, even if names coincide.
        let mut c = Entry {
            kind: "package".into(),
            source: b.source.clone(),
            attribute: attr.clone(),
            architecture: e.architecture.clone(),
            title: old
                .filter(|x| !x.title.is_empty())
                .map(|x| x.title.clone())
                .or_else(|| r["pname"].as_str().map(str::to_owned))
                .unwrap_or_else(|| attr.clone()),
            active: old.and_then(|c| c.active.clone()),
            required_by: old.map(|c| c.required_by.clone()).unwrap_or_default(),
            external_providers: old
                .map(|c| c.external_providers.clone())
                .unwrap_or_default(),
            description: r["description"].as_str().map(str::to_owned),
            ..Default::default()
        };
        if available {
            c.version = r["version"].as_str().map(str::to_owned);
            c.store_path = r["storePath"].as_str().map(str::to_owned);
            report.mapped.push(id.into());
        }
        staged.push((id.to_string(), c));
    }
    for (id, c) in staged {
        e.entries.insert(id, c);
    }
    Ok(report)
}
