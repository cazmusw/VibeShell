use super::*;

pub(super) fn recipe(k: &str) -> bool {
    matches!(
        k,
        "appimage" | "github" | "tarball" | "archive" | "fetchzip" | "binaryRecipe"
    )
}
fn special(k: &str) -> bool {
    matches!(k, "editor" | "shell" | "updater" | "runtime")
}
fn actual<'a>(id: &str, c: &Entry, e: &'a TrustedEvidence) -> &'a str {
    if !coherent(e) {
        return "unknown";
    }
    if let Some(a) = &c.active {
        if a.id != id
            || a.source != c.source
            || a.attribute != c.attribute
            || !store_path(&a.store_path)
        {
            return "unknown";
        }
        if a.direct && e.direct_paths.contains(&a.store_path) {
            return "direct";
        }
        if !a.module_bindings.is_empty()
            && a.module_bindings.iter().all(|k| {
                e.module_paths
                    .get(k)
                    .is_some_and(|paths| paths.contains(&a.store_path))
            })
        {
            return "module";
        }
        return "unknown";
    }
    if c.owners_complete
        && c.absent_checked
        && c.store_path.as_ref().is_some_and(|s| {
            store_path(s)
                && !e.direct_paths.contains(s)
                && !e.module_paths.values().any(|paths| paths.contains(s))
        })
    {
        "absent"
    } else {
        "unknown"
    }
}
fn module_consumers(doc: &Value) -> Result<BTreeMap<String, BTreeSet<String>>, String> {
    let mut all = BTreeMap::<String, BTreeSet<String>>::new();
    for key in ["modules", "desktopModules"] {
        if let Some(v) = doc.get(key) {
            for m in v.as_array().ok_or("invalid-modules")? {
                let path = m["path"].as_str().ok_or("invalid-module")?;
                for x in m["requires"].as_array().ok_or("invalid-requires")? {
                    all.entry(x.as_str().ok_or("invalid-requirement")?.into())
                        .or_default()
                        .insert(path.into());
                }
            }
        }
    }
    Ok(all)
}
pub(super) fn candidate_record(id: &str, c: &Entry) -> Option<Value> {
    if !c.buildable
        || !c.schema_supported
        || !key_ok(id)
        || !key_ok(&c.attribute)
        || !key_ok(&c.source)
        || !c.store_path.as_deref().is_some_and(store_path)
    {
        return None;
    }
    if c.kind == "package" {
        let group = c.group.as_deref().filter(|s| {
            !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)
        })?;
        let mut v = serde_json::json!({"type":"package","source":c.source,"group":group});
        if c.attribute != id {
            v["attribute"] = serde_json::json!(c.attribute)
        }
        return Some(v);
    }
    if !(recipe(&c.kind) || c.kind == "local" && c.local_source_verified) {
        return None;
    }
    let v = c.template.as_ref()?;
    let (k, s, a) = identity(id, v);
    (k == c.kind && s == c.source && a == c.attribute).then(|| v.clone())
}
pub(super) fn protected_impacts(
    u: &SourceUpdate,
    doc: &Value,
    e: &TrustedEvidence,
) -> Result<BTreeSet<String>, String> {
    if !u.protected_ids.iter().all(|id| u.affected.contains_key(id)) {
        return Err("invalid-protected-source-impact".into());
    }
    let mut ids = u.protected_ids.clone();
    let required = module_consumers(doc)?;
    for id in u.affected.keys() {
        let r = &doc["applications"][id];
        if r["type"].as_str().is_some_and(special)
            || r.get("role").is_some()
            || r.get("program").is_some()
            || required.contains_key(id)
            || e.entries.get(id).is_some_and(|x| {
                !x.required_by.is_empty()
                    || x.active
                        .as_ref()
                        .is_some_and(|a| !a.module_bindings.is_empty())
            })
        {
            ids.insert(id.clone());
        }
    }
    Ok(ids)
}
fn reason(
    action: &str,
    id: &str,
    r: Option<&Value>,
    c: &Entry,
    card: &Card,
    e: &TrustedEvidence,
    doc: &Value,
) -> Option<&'static str> {
    let fact = card.actual.as_str();
    let k = card.kind.as_str();
    if !c.schema_supported || !key_ok(id) || !key_ok(&c.source) || !key_ok(&c.attribute) {
        return Some("unsupported-record");
    }
    if matches!(
        k,
        "sourceOverride" | "appimageOverride" | "selection" | "source-only"
    ) {
        return Some("attached-source-not-an-application");
    }
    if k != "package" && !recipe(k) && k != "local" && !special(k) {
        return Some("unsupported-type");
    }
    if fact == "unknown" {
        return Some("unverified-state");
    }
    if !c.owners_complete {
        return Some("ownership-unverified");
    }
    let protected = special(k)
        || r.is_some_and(|v| v.get("role").is_some() || v.get("program").is_some())
        || !card.required_by.is_empty()
        || fact == "module";
    if card.management == "dependency" {
        return Some("not-a-managed-direct-installation");
    }
    if !card.duplicate_ids.is_empty() {
        return Some("multiple-declarative-owners");
    }
    if c.architecture != e.architecture || !c.buildable {
        return Some("unsupported-platform-or-build");
    }
    if k == "local" && !c.local_source_verified {
        return Some("local-source-unverified");
    }
    match action {
        "install" => {
            if r.is_some() {
                Some("already-declared")
            } else if fact != "absent" || !card.external_providers.is_empty() {
                Some("already-provided")
            } else if protected {
                Some("required-component")
            } else if candidate_record(id, c).is_none() {
                Some("unverified-recipe")
            } else {
                None
            }
        }
        "remove" => {
            if protected {
                Some("required-component")
            } else if r.is_none() || fact != "direct" {
                Some("not-a-managed-direct-installation")
            } else {
                None
            }
        }
        "update" | "update-source" => {
            if r.is_none() || !matches!(fact, "direct" | "module") {
                return Some("not-a-managed-installation");
            }
            if !matches!(card.update_state.as_str(), "available" | "rebuild") {
                return Some("no-verified-update");
            }
            if protected && !c.separate_plan_reviewed {
                return Some("separate-protected-plan-required");
            }
            if let Some(input) = &c.source_input {
                if action != "update-source" {
                    return Some("shared-source-review-required");
                }
                let Some(update) = e.source_updates.get(input) else {
                    return Some("source-impact-unavailable");
                };
                let protected = match protected_impacts(update, doc, e) {
                    Ok(v) => v,
                    Err(_) => return Some("invalid-protected-source-impact"),
                };
                if !protected.is_empty() && !c.separate_plan_reviewed {
                    return Some("separate-protected-plan-required");
                }
                let endpoints_match = update.affected.get(id).is_some_and(|d| {
                    d.from_path == card.store_path
                        && d.from_version == card.actual_version
                        && d.to_path == c.store_path
                        && d.to_version == c.version
                        && d.from_path.is_some()
                        && d.to_path.is_some()
                });
                if !endpoints_match
                    || !key_ok(input)
                    || !update.complete
                    || !update.affected.contains_key(id)
                    || update.affected.is_empty()
                    || update.affected.iter().any(|(i, d)| {
                        !key_ok(i)
                            || d.from_path == d.to_path
                            || !d
                                .from_path
                                .iter()
                                .chain(d.to_path.iter())
                                .all(|s| store_path(s))
                    })
                {
                    return Some("source-impact-incomplete");
                }
                if crate::project::lock_review::review(
                    e.lock_bytes.as_bytes(),
                    &update.proposal,
                    doc,
                )
                .map_or(true, |x| x.change().input != *input)
                {
                    return Some("unverified-source-proposal");
                }
                None
            } else if action == "update-source" {
                Some("not-a-shared-source")
            } else if k == "local"
                && card.update_state == "rebuild"
                && c.store_path.as_deref().is_some_and(store_path)
                && c.active
                    .as_ref()
                    .is_some_and(|a| Some(&a.store_path) != c.store_path.as_ref())
            {
                None
            } else if !recipe(k) && !special(k) || plan::patched(r?, c).is_err() {
                Some("manual-update-required")
            } else {
                None
            }
        }
        _ => Some("invalid-action"),
    }
}
/// A missing/uncertain observation is never presented as a verified absence.
pub fn cards(doc: &Value, e: &TrustedEvidence) -> Result<Vec<Card>, String> {
    let apps = applications(doc)?;
    let mut out = Vec::new();
    let relations = module_consumers(doc)?;
    let bound = strict_value(e.manifest_bytes.as_bytes()).is_ok_and(|v| v == *doc);
    let ids: BTreeSet<_> = apps.keys().chain(e.entries.keys()).collect();
    if ids.len() > 100_000 {
        return Err("too-many-applications".into());
    }
    let mut aliases: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for (id, r) in apps {
        let (_, s, a) = identity(id, r);
        aliases
            .entry((s.into(), a.into()))
            .or_default()
            .insert(id.clone());
    }
    let mut path_owners: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (id, c) in &e.entries {
        if !apps.contains_key(id) {
            continue;
        }
        if let Some(a) = &c.active {
            if store_path(&a.store_path) {
                path_owners.entry(&a.store_path).or_default().insert(id);
            }
        }
    }
    let missing = Entry::default();
    for id in ids {
        let r = apps.get(id);
        let c = e.entries.get(id).unwrap_or(&missing);
        let (k, s, a) = r
            .map(|r| identity(id, r))
            .unwrap_or((&c.kind, &c.source, &c.attribute));
        let matched = bound && k == c.kind && s == c.source && a == c.attribute;
        let fact = if matched { actual(id, c, e) } else { "unknown" };
        let active = c
            .active
            .as_ref()
            .filter(|_| matches!(fact, "direct" | "module"));
        let mut required = relations.get(id).cloned().unwrap_or_default();
        required.extend(c.required_by.iter().cloned());
        if let Some(v) = active {
            required.extend(v.module_bindings.iter().cloned());
        }
        let mut dup: BTreeSet<_> = aliases
            .get(&(s.to_string(), a.to_string()))
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        for path in c
            .active
            .iter()
            .map(|a| &a.store_path)
            .chain(c.store_path.iter())
        {
            if let Some(owners) = path_owners.get(path.as_str()) {
                dup.extend(owners);
            }
        }
        dup.remove(id.as_str());
        let duplicate_ids = dup.into_iter().map(str::to_string).collect();
        let management = if matches!(
            k,
            "sourceOverride" | "appimageOverride" | "selection" | "source-only"
        ) {
            "attached-source"
        } else if !required.is_empty()
            || special(k)
            || fact == "module"
            || r.is_some_and(|v| v.get("role").is_some() || v.get("program").is_some())
        {
            "mandatory"
        } else if k == "package"
            && r.is_some_and(|v| v.get("group").is_none() && v.get("channelOverride").is_none())
        {
            "dependency"
        } else if fact == "direct" && r.is_some() {
            "managed"
        } else if !c.external_providers.is_empty() {
            "external"
        } else if r.is_none() && fact == "absent" {
            "available"
        } else {
            "unknown"
        };
        let mut card = Card {
            id: id.clone(),
            title: r
                .and_then(|v| v["title"].as_str())
                .or_else(|| (!c.title.is_empty()).then_some(c.title.as_str()))
                .unwrap_or(id)
                .into(),
            kind: k.into(),
            source: s.into(),
            attribute: a.into(),
            description: c.description.clone(),
            available_version: matched.then(|| c.version.clone()).flatten(),
            declared: r.is_some(),
            actual: fact.into(),
            management: management.into(),
            actual_version: active.and_then(|v| v.version.clone()),
            store_path: active.map(|a| a.store_path.clone()),
            external_providers: c.external_providers.clone(),
            required_by: required.into_iter().collect(),
            duplicate_ids,
            expected: None,
            actions: vec![],
            blocked: vec![],
            update_state: if matched
                && matches!(
                    c.update_state.as_str(),
                    "available" | "none" | "manual" | "failed" | "rebuild"
                ) {
                c.update_state.clone()
            } else {
                "unchecked".into()
            },
        };
        for op in ACTIONS {
            if let Some(why) = reason(op, id, r, c, &card, e, doc) {
                card.blocked.push(Blocked {
                    action: op.into(),
                    reason: why.into(),
                })
            } else {
                card.actions.push(op.into())
            }
        }
        out.push(card);
    }
    Ok(out)
}

/// Overlay a *reviewed expectation*, not a successful installation. Does not
/// change declaration, observed provenance, or available version on any card.
pub fn preview_cards(doc: &Value, e: &TrustedEvidence, p: &Prepared) -> Result<Vec<Card>, String> {
    if !coherent(e)
        || !p.still_current(
            &e.generation,
            e.manifest_bytes.as_bytes(),
            e.lock_bytes.as_bytes(),
        )
        || strict_value(e.manifest_bytes.as_bytes())? != *doc
    {
        return Err("stale-preview".into());
    }
    let mut rows = cards(doc, e)?;
    let mut expected = BTreeMap::new();
    for change in &p.changes {
        for id in &change.affected_ids {
            expected.insert(id.as_str(), change.action.as_str());
        }
    }
    for c in &mut rows {
        c.expected = expected.get(c.id.as_str()).map(|x| x.to_string());
    }
    Ok(rows)
}
