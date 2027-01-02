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
                if !key_ok(input)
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
        let duplicate_ids = aliases
            .get(&(s.to_string(), a.to_string()))
            .into_iter()
            .flatten()
            .filter(|k| *k != id)
            .cloned()
            .collect();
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
