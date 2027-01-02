use super::*;
use mosaic_updater_core::project::{receipt_object, verify_lock};
use std::collections::{BTreeMap, BTreeSet};
fn eval_at(s: &Snapshot, out: &str, expr: &str, lock: Option<&str>, c: &AtomicBool) -> Result<V> {
    let mut args = NIX.to_vec();
    let target = format!("path:.#{out}");
    args.extend([
        "eval",
        "--json",
        "--no-write-lock-file",
        "--no-update-lock-file",
    ]);
    if let Some(lock) = lock {
        args.extend(["--reference-lock-file", lock])
    }
    args.extend([&target, "--apply", expr]);
    let v = command::run_cancel("nix", &args, Some(s.path()), Duration::from_secs(180), c)?;
    serde_json::from_str(&v).map_err(|_| "invalid package evaluation".into())
}
fn node<'a>(lock: &'a V, input: &str) -> Result<(&'a str, &'a V)> {
    let root = lock["root"].as_str().ok_or("invalid lock root")?;
    let key = lock["nodes"][root]["inputs"][input]
        .as_str()
        .ok_or_else(|| unavailable("input is missing or follows another source"))?;
    let val = lock["nodes"]
        .get(key)
        .filter(|v| v.is_object())
        .ok_or("missing input node")?;
    if key == root
        || val["locked"]["owner"] != val["original"]["owner"]
        || val["locked"]["repo"] != val["original"]["repo"]
    {
        return Err("unexpected pinned origin".into());
    }
    Ok((key, val))
}
/// Conservative single-input proposals. Never silently carry changes to
/// transitive/unknown or unrelated nodes into a user-approved update.
fn compare_locks(original: &V, candidate: &V, input: &str) -> Result<()> {
    let (a, old) = node(original, input)?;
    let (b, new) = node(candidate, input)?;
    if a != b || old["original"] != new["original"] {
        return Err("updated input changed origin".into());
    }
    let mut expected = original.clone();
    expected["nodes"][a]["locked"] = new["locked"].clone();
    if &expected != candidate {
        return Err("other lock fields changed; no single-input proposal".into());
    }
    let root = original["root"].as_str().ok_or("missing root")?;
    // Refuse an aliased target even when the new lock still has same structure.
    for (name, n) in original["nodes"].as_object().ok_or("missing nodes")? {
        if let Some(ins) = n["inputs"].as_object() {
            for (k, v) in ins {
                if (name != root || k != input)
                    && (v.as_str() == Some(a)
                        || v.as_array()
                            .is_some_and(|p| p.first().and_then(V::as_str) == Some(input)))
                {
                    // Transitive follows of the root input are expected to follow a
                    // user's chosen channel; independent root aliases are not.
                    if name == root || v.is_string() {
                        return Err(unavailable("source is shared with another input"));
                    }
                }
            }
        }
    }
    Ok(())
}
fn rows(s: &Snapshot, lock: Option<&str>, c: &AtomicBool) -> Result<V> {
    let app=eval_at(s,"mosaicApplications","app: builtins.intersectAttrs { packages=null; local=null; appImages=null; editor=null; shell=null; } app",lock,c)?;
    let mut result = Map::new();
    for sec in ["packages", "local", "appImages"] {
        if let Some(group) = app[sec].as_object() {
            for (k, en) in group {
                if en.is_object() {
                    let section = en["section"].as_str().unwrap_or(sec);
                    let key = if section == "packages" {
                        k.clone()
                    } else {
                        format!("{section}:{k}")
                    };
                    result.insert(key, en.clone());
                }
            }
        }
    }
    for (sec, default) in [("editor", "idea"), ("shell", "mosaic-shell-tools")] {
        if let Some(row) = app.get(sec).filter(|v| v.is_object()) {
            let name = row["key"].as_str().unwrap_or(default);
            result.insert(format!("{sec}:{name}"), row.clone());
        }
    }
    let ps=eval_at(s,"nixosConfigurations.nixos.config.environment.systemPackages","ps: map (p: { name=p.pname or p.name; storePath=p.outPath; version=p.version or null; }) ps",lock,c)?;
    let mut sets: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();
    for row in ps.as_array().ok_or("invalid system packages")? {
        let name = row["name"].as_str().ok_or("missing package name")?;
        let (paths, versions) = sets.entry(format!("system:{name}")).or_default();
        paths.insert(
            row["storePath"]
                .as_str()
                .ok_or("missing package path")?
                .into(),
        );
        if let Some(v) = row["version"].as_str() {
            versions.insert(v.into());
        }
    }
    for (k, (p, v)) in sets {
        result.insert(k, json!({"storePath":p,"desiredVersion":v}));
    }
    Ok(V::Object(result))
}
pub(super) fn compare(s: &Snapshot, doc: &V, shell: bool, key: &str, c: &AtomicBool) -> Result<V> {
    let original = read_lock(s.path()).map_err(|_| "missing saved lock")?;
    verify_lock(&original)?;
    let old = receipt_object(&original)?;
    let input = if shell {
        "vibeshell".into()
    } else {
        let ctx = eval_at(s, "mosaicApplications", "app: app.channels", None, c)?;
        let mut choices = ctx
            .as_object()
            .ok_or("invalid channel registry")?
            .iter()
            .filter(|(k, data)| k.as_str() == key || data["input"] == key);
        let id = choices
            .next()
            .and_then(|(_, v)| v["input"].as_str())
            .filter(|s| source(s))
            .ok_or_else(|| unavailable("not a pinned channel"))?;
        if choices.next().is_some() {
            return Err(unavailable("ambiguous channel"));
        }
        id.to_owned()
    };
    let (_, before) = node(&old, &input)?;
    if shell {
        let r = &before["original"];
        let pair = format!(
            "{}/{}",
            r["owner"].as_str().ok_or("invalid shell owner")?,
            r["repo"].as_str().ok_or("invalid shell repo")?
        );
        let x = &doc["applications"]["mosaic-shell-tools"];
        if r["type"] != "github"
            || r["ref"].as_str().is_none_or(str::is_empty)
            || x["ref"] != r["ref"]
            || !([
                pair.clone(),
                format!("github:{pair}"),
                format!("https://github.com/{pair}"),
            ]
            .iter()
            .any(|v| x["repo"].as_str() == Some(v)))
        {
            return Err("configured shell branch does not match the lock".into());
        }
    }
    // Both stores are private, bounded copies. Nix reads the verified stage,
    // updating only the existing lock in a second disposable snapshot.
    let head = providers::verified_head(before, c)?;
    let target = snapshot(s.path())?;
    let lockpath = target.path().join("flake.lock");
    let path = lockpath.to_str().ok_or("invalid private snapshot path")?;
    let mut args = NIX.to_vec();
    args.extend([
        "flake",
        "update",
        "--refresh",
        "--flake",
        "path:.",
        "--output-lock-file",
        path,
        &input,
    ]);
    command::run_cancel("nix", &args, Some(s.path()), Duration::from_secs(240), c)?;
    let raw = read_lock(target.path()).map_err(|_| "missing candidate lock")?;
    verify_lock(&raw)?;
    let new = receipt_object(&raw)?;
    compare_locks(&old, &new, &input)?;
    let (_, after) = node(&new, &input)?;
    providers::verify_forward(before, &after["locked"], &head, c)?;
    let changed = new != old;
    let affected = if shell || !changed {
        json!([])
    } else {
        let before = rows(s, None, c)?;
        let after = rows(s, Some(path), c)?;
        mosaic_updater_core::evaluate(json!({"op":"affected","old":before,"new":after}))?
    };
    if read_lock(target.path()).map_err(|_| "candidate lock disappeared")? != raw {
        return Err("candidate changed during evaluation".into());
    }
    let mut changes = vec![];
    if changed {
        changes.push(proposal("flake.lock", json!([]), &old, &new, &original))
    }
    Ok(
        json!({"status":if changed{"changed"}else{"same"},"current":before["locked"]["rev"],"latest":after["locked"]["rev"],"narHash":after["locked"]["narHash"],"changes":changes,"affected":affected}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unrelated_changes_never_accepted() {
        let node = json!({"original":{"owner":"demo","repo":"shell"},"locked":{"owner":"demo","repo":"shell","rev":"old"}});
        let old = json!({"root":"root","nodes":{"root":{"inputs":{"vibeshell":"vibeshell","home-manager":"home-manager"}},"vibeshell":node,"home-manager":node}});
        let mut new = old.clone();
        new["nodes"]["vibeshell"]["locked"]["rev"] = json!("a".repeat(40));
        assert!(compare_locks(&old, &new, "vibeshell").is_ok());
        new["nodes"]["home-manager"]["locked"]["rev"] = json!("b".repeat(40));
        assert!(compare_locks(&old, &new, "vibeshell").is_err());
        new = old.clone();
        new["nodes"]["vibeshell"]["locked"]["repo"] = json!("other");
        assert!(compare_locks(&old, &new, "vibeshell").is_err())
    }
}
