use serde::Deserialize;
use serde_json::{json, Value as V};
use std::collections::{BTreeMap, BTreeSet, HashSet};

type Key<'a> = (&'a str, &'a str);
type Rows<'a> = BTreeMap<Key<'a>, &'a V>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    saved: V,
    draft: V,
    changed_entries: Option<Vec<(String, String)>>,
    desired: V,
    active: V,
    refs: Option<HashSet<String>>,
    module_refs: Option<HashSet<String>>,
    desktops: Vec<V>,
    profiles: Vec<V>,
}

fn obj(v: &V) -> impl Iterator<Item = (&str, &V)> {
    v.as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.as_str(), v))
}
fn entries(doc: &V) -> Rows<'_> {
    let mut m = Rows::new();
    if doc.as_object().is_some_and(|o| {
        !o.is_empty()
            && o.values()
                .all(|v| matches!(v.as_str(), Some("stable" | "unstable")))
    }) {
        m.extend(obj(doc).map(|(k, v)| (("choices", k), v)));
        return m;
    }
    for sec in ["packages", "choices", "local"] {
        m.extend(obj(&doc[sec]).map(|(k, v)| ((sec, k), v)));
    }
    for app in doc["appImages"].as_array().into_iter().flatten() {
        if let Some(key) = app["name"].as_str() {
            m.insert(("appImages", key), app);
        }
    }
    for (sec, default) in [
        ("editor", "idea"),
        ("shell", "mosaic-shell-tools"),
        ("runtime", "proton-wineland"),
        ("updater", "mosaic-updater"),
    ] {
        if doc[sec].is_object() {
            m.insert(
                (sec, doc[sec]["name"].as_str().unwrap_or(default)),
                &doc[sec],
            );
        }
    }
    m
}
fn projection(doc: &V) -> Vec<(Key<'_>, &V)> {
    let mut ordered = Vec::new();
    for sec in ["packages", "local", "appImages"] {
        for (k, v) in obj(&doc[sec]).filter(|(_, v)| v.is_object()) {
            ordered.push(((v["section"].as_str().unwrap_or(sec), k), v));
        }
    }
    for (sec, default) in [
        ("editor", "idea"),
        ("shell", "mosaic-shell-tools"),
        ("runtime", "proton-wineland"),
        ("updater", "mosaic-updater"),
    ] {
        if doc[sec].is_object() {
            ordered.push((
                (sec, doc[sec]["key"].as_str().unwrap_or(default)),
                &doc[sec],
            ));
        }
    }
    ordered
}
fn select<'a>(m: &Rows<'a>, key: Key<'_>) -> &'a V {
    m.get(&key)
        .copied()
        .or_else(|| {
            if key.0 == "choices" {
                m.get(&("packages", key.1))
                    .filter(|r| r["selectedByChoice"] == true)
                    .copied()
            } else {
                None
            }
        })
        .unwrap_or(&V::Null)
}
fn store_path(v: &V) -> Option<&str> {
    let path = v.get("storePath").unwrap_or(&v["outPath"]).as_str()?;
    let (hash, suffix) = path.strip_prefix("/nix/store/")?.split_once('-')?;
    (hash.len() == 32
        && hash
            .bytes()
            .all(|c| b"0123456789abcdfghijklmnpqrsvwxyz".contains(&c))
        && !suffix.is_empty()
        && !suffix.contains(['/', '\n']))
    .then_some(path)
}
pub fn rows(req: Request) -> Result<V, String> {
    let baseline = entries(&req.saved);
    let proposed = entries(&req.draft);
    let known: BTreeSet<_> = baseline.keys().chain(proposed.keys()).copied().collect();
    let changed: Option<BTreeSet<Key>> = req.changed_entries.as_ref().map(|entries| {
        entries
            .iter()
            .map(|(s, k)| (s.as_str(), k.as_str()))
            .collect()
    });
    if changed.as_ref().is_some_and(|set| !set.is_subset(&known)) {
        return Err("invalid inventory change identity".into());
    }
    let resolved: Rows = projection(&req.desired).into_iter().collect();
    let ordered_live = projection(&req.active);
    let live: Rows = ordered_live.iter().copied().collect();
    let mut by_path: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for item in &req.desktops {
        if let (Some(path), Some(id)) = (
            item["outPath"].as_str(),
            item["id"].as_str().filter(|s| !s.is_empty()),
        ) {
            by_path.entry(path).or_default().insert(id);
        }
    }
    let mut matched = BTreeSet::new();
    let mut result = Vec::new();
    let mut id_count = 0usize;
    let mut ids = |path: Option<&str>| -> Result<Vec<&str>, String> {
        let set = path.and_then(|p| by_path.get(p));
        id_count = id_count.saturating_add(set.map_or(0, BTreeSet::len));
        if id_count > 100_000 {
            return Err("too many launcher associations".into());
        }
        let ids: Vec<_> = set.into_iter().flatten().copied().collect();
        matched.extend(ids.iter().copied());
        Ok(ids)
    };
    for &(sec, key) in &known {
        let b = baseline.get(&(sec, key));
        let d = proposed.get(&(sec, key));
        let e = *d.or(b).ok_or("missing manifest entry")?;
        let a = select(&live, (sec, key));
        let p = select(&resolved, (sec, key));
        let p = if p["section"] == sec || (sec == "choices" && p["selectedByChoice"] == true) {
            p
        } else {
            &V::Null
        };
        let attr = e
            .get("attribute")
            .or_else(|| p.get("attribute"))
            .cloned()
            .unwrap_or_else(|| json!(key));
        let source = if e.is_object() {
            e.get("source").unwrap_or(&p["source"])
        } else {
            e
        };
        let identity = a["section"].as_str() == Some(p["section"].as_str().unwrap_or(sec))
            && a["attribute"] == attr
            && a["source"].as_str().is_some_and(|s| !s.is_empty());
        let path = store_path(a).filter(|_| identity);
        let direct = path.is_some_and(|s| req.refs.as_ref().is_some_and(|r| r.contains(s)))
            && a["inSystemProfile"] == true;
        let module = path.is_some_and(|s| req.module_refs.as_ref().is_some_and(|r| r.contains(s)))
            && a["moduleBindings"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
            && a["inActiveComposition"] == true;
        let verified = direct || module;
        let active = if verified {
            Some(true)
        } else if identity && a["inActiveComposition"] == false {
            Some(false)
        } else {
            None
        };
        let launcher_ids = ids(path.filter(|_| verified))?;
        result.push(json!({"section":sec,"key":key,"attribute":attr,"source":source,
            "declared":b.is_some(),"drafted":changed.as_ref().map_or_else(||b!=d || sec=="packages"&&baseline.get(&("choices",key))!=proposed.get(&("choices",key)),|set|set.contains(&(sec,key))),
            "present_in_draft":d.is_some(),"active":active,
            "provenance":if direct{"active-generation"}else if module{"module"}else{"unverified"},
            "module_bindings":if module{a["moduleBindings"].clone()}else{json!([])},
            "active_source":verified.then_some(&a["source"]),"version":verified.then_some(&a["desiredVersion"]),
            "configured_version":p["desiredVersion"],"source_changed":verified&&p.is_object()&&a["source"]!=p["source"],
            "editable":true,"desktop_ids":launcher_ids}));
    }
    let mut seen = BTreeSet::new();
    for (key, _) in &ordered_live {
        if known.contains(key) || !seen.insert(*key) {
            continue;
        }
        let a = live[key];
        let path = store_path(a);
        if a["inSystemProfile"] != true
            || !path.is_some_and(|s| req.refs.as_ref().is_some_and(|r| r.contains(s)))
        {
            continue;
        }
        let launcher_ids = ids(path)?;
        result.push(json!({"section":"system","key":key.1,"attribute":a["attribute"],"source":a["source"],
            "declared":false,"drafted":false,"active":true,"provenance":"system-profile","version":a["desiredVersion"],
            "editable":false,"desktop_ids":launcher_ids}));
    }
    for app in &req.desktops {
        if let Some(id) = app["id"].as_str().filter(|s| !s.is_empty()) {
            if !matched.insert(id) {
                continue;
            }
            result.push(json!({"section":"external","key":id,"attribute":null,"source":app["source"],
                "declared":false,"drafted":false,"active":null,"provenance":"external-desktop","version":null,
                "editable":false,"desktop_ids":[id],"title":app.get("title").cloned().unwrap_or_else(||json!(id))}));
        }
    }
    for app in &req.profiles {
        result.push(json!({"section":"user-profile","key":app["id"].as_str().ok_or("missing profile ID")?,"attribute":null,
            "source":app["source"],"declared":false,"drafted":false,"active":null,"provenance":"user-profile",
            "version":null,"editable":false,"desktop_ids":[]}));
    }
    Ok(V::Array(result))
}
