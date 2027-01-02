use super::*;
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub action: String,
    pub id: String,
    pub from_version: Option<String>,
    pub to_version: Option<String>,
    pub affected_ids: Vec<String>,
    pub input: Option<String>,
    pub from_path: Option<String>,
    pub to_path: Option<String>,
    pub external_providers: Vec<String>,
    pub removed_declaration: Option<Value>,
    pub protected_ids: Vec<String>,
}
/// Exact byte outputs stay daemon-side. Hashes refer to those bytes, not a
/// subsequently re-serialized representation. Review details have no authority.
#[derive(Debug)]
pub struct Prepared {
    pub generation: String,
    pub input_manifest_hash: String,
    pub result_manifest_hash: String,
    pub lock_hash: String,
    pub result_lock_hash: String,
    pub changes: Vec<Change>,
    pub source_impacts: BTreeMap<String, BTreeMap<String, Delta>>,
    pub result_manifest: Value,
    pub result_manifest_bytes: Vec<u8>,
    pub result_lock_bytes: Vec<u8>,
}
impl Prepared {
    pub fn still_current(&self, generation: &str, manifest: &[u8], lock: &[u8]) -> bool {
        self.generation == generation
            && digest_bytes(manifest) == self.input_manifest_hash
            && digest_bytes(lock) == self.lock_hash
    }
}
fn version(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.+:~".contains(&c))
}
fn hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
        || s.strip_prefix("sha256-").is_some_and(|s| {
            s.len() == 44
                && s.ends_with('=')
                && s[..43]
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"+/".contains(&c))
        })
}
/// Apply only approved *existing* pin fields. No settings, builder, commands,
/// filename, project path, hooks or provider URL can be injected by a client.
pub(super) fn patched(r: &Value, c: &Entry) -> Result<Value, String> {
    let v = c
        .version
        .as_deref()
        .filter(|v| version(v))
        .ok_or("unverified-version")?;
    if c.active
        .as_ref()
        .and_then(|a| a.version.as_deref())
        .is_none_or(|old| old == v)
        || !c.store_path.as_deref().is_some_and(store_path)
        || c.active
            .as_ref()
            .is_some_and(|a| c.store_path.as_ref() == Some(&a.store_path))
    {
        return Err("no-verified-version-change".into());
    }
    let patch = c
        .release_patch
        .as_ref()
        .and_then(Value::as_object)
        .ok_or("missing-release-proposal")?;
    let mut next = r.clone();
    let nested = r["release"].is_object();
    let (vk, hk) = if nested {
        ("version", "hash")
    } else if r.get("expectedVersion").is_some() {
        ("expectedVersion", "archiveHash")
    } else {
        ("version", "sha256")
    };
    let object = if nested {
        &mut next["release"]
    } else {
        &mut next
    };
    if patch.get(vk).and_then(Value::as_str) != Some(v)
        || !patch.get(hk).and_then(Value::as_str).is_some_and(hash)
        || object[hk] == patch[hk]
    {
        return Err("incomplete-release-proposal".into());
    }
    for key in ["buildNumber", "url"] {
        if object.get(key).is_some() && !patch.contains_key(key) {
            return Err("incomplete-release-proposal".into());
        }
    }
    for (k, val) in patch {
        let s = val.as_str().ok_or("invalid-pin-field")?;
        if object.get(k).is_none()
            || ![vk, hk, "buildNumber", "url"].contains(&k.as_str())
            || k == "buildNumber" && !version(s)
            || k == "url"
                && (!s.starts_with("https://")
                    || s.len() > 4096
                    || s.bytes().any(|b| !(0x21..=0x7e).contains(&b)))
        {
            return Err("unsupported-pin-field".into());
        }
        object[k] = val.clone();
    }
    if nested && r.get("expectedVersion").is_some() {
        next["expectedVersion"] = Value::from(v)
    }
    Ok(next)
}
/// Client actions are only `(type, stable ID)`. All facts, candidate recipes,
/// source impact and ownership come from the server. No disk reads or writes.
pub fn prepare(
    doc: &Value,
    e: &TrustedEvidence,
    actions: &[(String, String)],
) -> Result<Prepared, String> {
    if !coherent(e) {
        return Err("unverified-generation".into());
    }
    let raw = e.manifest_bytes.as_bytes();
    let lock = e.lock_bytes.as_bytes();
    if strict_value(raw)? != *doc {
        return Err("stale-manifest".into());
    }
    crate::project::verify_lock(lock)?;
    if actions.len() > 1024 {
        return Err("queue-too-large".into());
    }
    let apps = applications(doc)?;
    let mut net = BTreeMap::<&str, &str>::new();
    for (action, id) in actions {
        if !key_ok(id)
            || !ACTIONS.contains(&action.as_str())
            || !(apps.contains_key(id) || e.entries.contains_key(id))
        {
            return Err("invalid-action-or-id".into());
        }
        let op = action.as_str();
        match op {
            "install" if apps.contains_key(id) => {
                if net.get(id.as_str()) == Some(&"remove") {
                    net.remove(id.as_str());
                }
            }
            "remove" if !apps.contains_key(id) => {
                net.remove(id.as_str());
            }
            _ => {
                net.insert(id, op);
            }
        }
    }
    // A flake input change expands to an independently confirmed whole-profile
    // operation. Even disjoint ordinary actions cannot ride that consent.
    let source_review = net.values().any(|op| *op == "update-source");
    if source_review && net.iter().any(|(_, op)| *op != "update-source") {
        return Err("separate-source-review-required".into());
    }
    let listing = cards(doc, e)?;
    let by_id: BTreeMap<_, _> = listing.iter().map(|row| (row.id.as_str(), row)).collect();
    let mut result = doc.clone();
    let mut changes = vec![];
    let mut locks: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut source_impacts = BTreeMap::new();
    // Deliberately refuse to combine independently-reviewed postimages. A composed
    // lock change needs a newly evaluated complete profile, not a fieldwise merge.
    let mut planned_identities = BTreeSet::new();
    let mut planned_paths = BTreeSet::new();
    for (&id, &op) in &net {
        let row = by_id[id];
        let c = e
            .entries
            .get(id)
            .ok_or_else(|| format!("{id}:unverified-entry"))?;
        if !row.actions.iter().any(|v| v == op) {
            return Err(format!(
                "{id}:{}",
                row.blocked
                    .iter()
                    .find(|b| b.action == op)
                    .map(|b| b.reason.as_str())
                    .unwrap_or("not-permitted")
            ));
        }
        let is_protected = matches!(c.kind.as_str(), "editor" | "runtime" | "updater" | "shell")
            || !row.required_by.is_empty()
            || doc["applications"][id].get("role").is_some()
            || doc["applications"][id].get("program").is_some();
        if is_protected && net.len() != 1 && !source_review {
            return Err("separate-protected-plan-required".into());
        }
        let mut affected = vec![id.to_string()];
        let mut input = None;
        let mut removed = None;
        let mut protected_ids = Vec::new();
        match op {
            "install" => {
                if !planned_identities.insert((&c.source, &c.attribute))
                    || !planned_paths.insert(c.store_path.as_deref().ok_or("missing-install-path")?)
                {
                    return Err("duplicate-install-identity".into());
                }
                result["applications"][id] =
                    policy::candidate_record(id, c).ok_or("missing-install-record")?;
            }
            "remove" => {
                removed = result["applications"]
                    .as_object_mut()
                    .ok_or("missing-applications")?
                    .shift_remove(id);
            }
            "update" if c.kind == "local" && c.update_state == "rebuild" => {}
            "update" => {
                result["applications"][id] = patched(&apps[id], c)?;
            }
            "update-source" => {
                let src = c.source_input.as_ref().ok_or("missing-input")?;
                let upd = e.source_updates.get(src).ok_or("missing-source-update")?;
                let reviewed = crate::project::lock_review::review(lock, &upd.proposal, doc)?;
                if &reviewed.change().input != src {
                    return Err("source-mismatch".into());
                }
                if net
                    .iter()
                    .any(|(i, a)| upd.affected.contains_key(*i) && *a != "update-source")
                {
                    return Err("overlapping-source-impact".into());
                }
                if locks.contains_key(src) {
                    continue;
                }
                if !locks.is_empty() {
                    return Err("combined-source-review-required".into());
                }
                locks.insert(src.clone(), reviewed.candidate().to_vec());
                protected_ids = policy::protected_impacts(upd, doc, e)?
                    .into_iter()
                    .collect();
                source_impacts.insert(src.clone(), upd.affected.clone());
                affected = upd.affected.keys().cloned().collect();
                input = Some(src.clone());
            }
            _ => return Err("invalid-action".into()),
        }
        changes.push(Change {
            action: op.into(),
            id: id.into(),
            from_version: row.actual_version.clone(),
            to_version: if op == "remove" {
                None
            } else {
                c.version.clone()
            },
            affected_ids: affected,
            input,
            from_path: row.store_path.clone(),
            to_path: if op == "remove" {
                None
            } else {
                c.store_path.clone()
            },
            external_providers: row.external_providers.clone(),
            removed_declaration: removed,
            protected_ids,
        });
    }
    let result_manifest_bytes = if result == *doc {
        raw.to_vec()
    } else {
        let mut b = serde_json::to_vec_pretty(&result).map_err(|e| e.to_string())?;
        b.push(b'\n');
        if b.len() > crate::project::MAX_BYTES {
            return Err("manifest-too-large".into());
        }
        b
    };
    let result_lock_bytes = locks.into_values().next().unwrap_or_else(|| lock.to_vec());
    Ok(Prepared {
        generation: e.generation.clone(),
        input_manifest_hash: digest_bytes(raw),
        result_manifest_hash: digest_bytes(&result_manifest_bytes),
        lock_hash: digest_bytes(lock),
        result_lock_hash: digest_bytes(&result_lock_bytes),
        changes,
        source_impacts,
        result_manifest: result,
        result_manifest_bytes,
        result_lock_bytes,
    })
}
