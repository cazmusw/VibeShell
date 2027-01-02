//! Active-generation evidence is anchored to the resolved immutable generation,
//! never a path or a version inferred from a draft. Read-only desktop records
//! require their own .desktop file to resolve to the reported store output.
use super::*;
use std::{collections::BTreeSet, path::PathBuf};
const STORE: &str = "/nix/store";
fn valid_store(p: &Path) -> bool {
    valid_store_at(p, Path::new(STORE))
}
fn valid_store_at(p: &Path, store: &Path) -> bool {
    let Some(n) = p.strip_prefix(store).ok().and_then(Path::to_str) else {
        return false;
    };
    let Some((hash, name)) = n.split_once('-') else {
        return false;
    };
    hash.len() == 32
        && hash
            .bytes()
            .all(|b| b"0123456789abcdfghijklmnpqrsvwxyz".contains(&b))
        && !name.is_empty()
        && !name.contains(['/', '\n'])
}
// A desktop Exec name is never authority. The *canonical regular desktop
// file* must belong to exactly this output's application share directory.
fn resolve_desktop(filename: &Path, store: &Path) -> Option<(PathBuf, PathBuf)> {
    let p = filename.canonicalize().ok()?;
    let mut parts = p.strip_prefix(store).ok()?.components();
    let out = store.join(parts.next()?.as_os_str());
    if !valid_store_at(&out, store)
        || parts.next()?.as_os_str() != "share"
        || parts.next()?.as_os_str() != "applications"
        || parts.next().is_none()
        || p.extension().and_then(|s| s.to_str()) != Some("desktop")
        || !p.is_file()
    {
        return None;
    }
    Some((p, out))
}
pub(super) fn recheck_desktop(path: &Path) -> bool {
    resolve_desktop(path, Path::new(STORE)).is_some_and(|(exact, _)| exact == path)
}
fn select_launcher(
    rows: &V,
    desktops: &[V],
    section: &str,
    key: &str,
    id: &str,
) -> Result<PathBuf> {
    if id.is_empty() {
        return Err("desktop entry is unavailable".into());
    }
    let mut matching = rows
        .as_array()
        .ok_or("invalid inventory")?
        .iter()
        .filter(|r| r["section"] == section && r["key"] == key);
    let row = matching
        .next()
        .ok_or("application identity no longer exists")?;
    if matching.next().is_some()
        || row["active"] != true
        || !row["desktop_ids"]
            .as_array()
            .is_some_and(|ids| ids.iter().any(|d| d == id))
    {
        return Err("desktop entry has no verified active application identity".into());
    }
    let paths = desktops
        .iter()
        .filter(|d| d["id"] == id)
        .map(|d| d["immutable_file"].as_str())
        .collect::<BTreeSet<_>>();
    if paths.len() != 1 {
        return Err("desktop entry is ambiguous or unavailable".into());
    }
    paths
        .into_iter()
        .next()
        .flatten()
        .map(PathBuf::from)
        .ok_or_else(|| "desktop entry is not an immutable regular file".into())
}
fn current_generation() -> Option<PathBuf> {
    let generation = Path::new("/run/current-system").canonicalize().ok()?;
    valid_store(&generation).then_some(generation)
}
fn live() -> (V, V, V, Option<PathBuf>) {
    let unknown = || (json!({}), V::Null, V::Null, None);
    let Some(generation) = current_generation() else {
        return unknown();
    };
    let Some(active) = limited(&generation.join("etc/mosaic-updater/provenance.json"))
        .and_then(|s| serde_json::from_str::<V>(&s).ok())
    else {
        return unknown();
    };
    let Ok(sw) = generation.join("sw").canonicalize() else {
        return unknown();
    };
    if !valid_store(&sw) {
        return unknown();
    }
    let Some(sw) = sw.to_str() else {
        return unknown();
    };
    let Ok(refs) = command::run(
        "nix-store",
        &["--query", "--references", sw],
        None,
        Duration::from_secs(20),
    ) else {
        return unknown();
    };
    let mut bound = BTreeSet::new();
    for sec in [
        "packages",
        "appImages",
        "local",
        "editor",
        "shell",
        "runtime",
        "updater",
    ] {
        let v = &active[sec];
        let matched = |row: &V| {
            row["inActiveComposition"] == true
                && row["moduleBindings"]
                    .as_array()
                    .is_some_and(|a| !a.is_empty())
        };
        for obj in v
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
            .chain(std::iter::once(v))
        {
            if matched(obj) {
                if let Some(p) = obj["storePath"]
                    .as_str()
                    .filter(|s| valid_store(Path::new(s)))
                {
                    bound.insert(p);
                }
            }
        }
    }
    let matched = if bound.is_empty() {
        V::Null
    } else {
        command::run(
            "nix-store",
            &["--query", "--requisites", generation.to_str().unwrap()],
            None,
            Duration::from_secs(20),
        )
        .ok()
        .map_or(V::Null, |out| {
            json!(out
                .lines()
                .filter(|s| bound.contains(s))
                .collect::<Vec<_>>())
        })
    };
    if current_generation().as_ref() != Some(&generation) {
        return unknown();
    }
    (
        active,
        json!(refs.lines().collect::<Vec<_>>()),
        matched,
        Some(generation),
    )
}
fn project(doc: &V) -> Result<V> {
    let mut view = json!({"packages":{},"local":{},"choices":{},"appImages":[]});
    for (k, v) in doc["applications"]
        .as_object()
        .ok_or("format-2 applications required")?
    {
        let kind = v["type"].as_str().ok_or("missing record type")?;
        if let Some(ch) = v.get("channelOverride") {
            view["choices"][k] = ch.clone()
        }
        match kind {
            "appimage" | "editor" => {
                let mut o = v.as_object().ok_or("invalid app")?.clone();
                o.insert("name".into(), json!(k));
                if kind == "editor" {
                    view["editor"] = V::Object(o)
                } else {
                    view["appImages"].as_array_mut().unwrap().push(V::Object(o));
                }
            }
            "shell" | "runtime" | "updater" => {
                view[kind] = v.clone();
            }
            "selection" => view["choices"][k] = v["source"].clone(),
            "local" => view["local"][k] = v.clone(),
            _ => view["packages"][k] = v.clone(),
        }
    }
    Ok(view)
}
struct Evidence {
    rows: V,
    desktops: Vec<V>,
    generation: Option<PathBuf>,
}
fn evidence(root: &Path, saved: &V, draft: &V) -> Result<Evidence> {
    let s = snapshot(root)?;
    let saved_doc = mosaic_updater_storage::project_files::read_manifest(s.path())
        .map_err(|_| "invalid snapshot manifest")?;
    if mosaic_updater_core::project::Project::parse(&saved_doc)?.document() != saved {
        return Err("saved project changed: reload before inventory".into());
    }
    let desired=eval(&s,"mosaicApplications",Some("app: builtins.intersectAttrs { packages=null; local=null; appImages=null; editor=null; shell=null; } app"));
    let diagnostic = desired.as_ref().err().cloned();
    let (active, refs, module_refs, generation) = live();
    let profile = profile();
    let profiles = active_profile(&profile)
        .into_iter()
        .map(|(k, _)| json!({"id":k,"source":"nix profile"}))
        .collect::<Vec<_>>();
    let mut desktops = vec![];
    for app in desktop::apps()? {
        let (file, out) = app
            .file
            .and_then(|n| resolve_desktop(Path::new(&n), Path::new(STORE)))
            .and_then(|(file, out)| {
                Some((
                    file.into_os_string().into_string().ok()?,
                    out.into_os_string().into_string().ok()?,
                ))
            })
            .map_or((None, None), |(file, out)| (Some(file), Some(out)));
        // Match the desktop source and fields used by the legacy GUI. Do not
        // attach a launcher to an output unless both identities are immutable.
        desktops.push(json!({"id":app.id,"title":app.legacy[1],"source":"desktop","outPath":out,"immutable_file":file}));
    }
    let mut rows = mosaic_updater_core::evaluate(
        json!({"op":"inventory","saved":project(saved)?,"draft":project(draft)?,"desired":desired.unwrap_or(json!({})),"active":active,"refs":refs,"module_refs":module_refs,"desktops":desktops,"profiles":profiles}),
    )?;
    if let Some(e) = diagnostic {
        for row in rows.as_array_mut().ok_or("invalid inventory")? {
            row["diagnostic"] = json!(e);
        }
    }
    verify(&s)?;
    if generation
        .as_ref()
        .is_some_and(|g| current_generation().as_ref() != Some(g))
    {
        return Err("active generation changed: retry".into());
    }
    Ok(Evidence {
        rows,
        desktops,
        generation,
    })
}
pub(super) fn read(root: &Path, saved: &V, draft: &V) -> Result<V> {
    Ok(evidence(root, saved, draft)?.rows)
}
pub(super) fn verified_desktop(
    root: &Path,
    saved: &V,
    draft: &V,
    section: &str,
    key: &str,
    id: &str,
) -> Result<PathBuf> {
    let e = evidence(root, saved, draft)?;
    let path = select_launcher(&e.rows, &e.desktops, section, key, id)?;
    if !recheck_desktop(&path) || e.generation.is_none() || current_generation() != e.generation {
        return Err("desktop entry or active generation is no longer verified".into());
    }
    Ok(path)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_entry_requires_share_applications_regular_desktop() {
        let tmp = tempfile::tempdir().unwrap();
        let store = tmp.path().join("store");
        let out = store.join("00000000000000000000000000000000-app");
        let entries = out.join("share/applications/nested");
        fs::create_dir_all(&entries).unwrap();
        fs::create_dir_all(out.join("bin")).unwrap();
        let exact = entries.join("demo.desktop");
        fs::write(
            &exact,
            b"[Desktop Entry]\nType=Application\nName=Demo\nExec=false\n",
        )
        .unwrap();
        let alias = tmp.path().join("profile.desktop");
        std::os::unix::fs::symlink(&exact, &alias).unwrap();
        assert_eq!(resolve_desktop(&alias, &store), Some((exact, out.clone())));
        let wrong_dir = out.join("bin/demo.desktop");
        let wrong_suffix = entries.join("demo.txt");
        let directory = entries.join("directory.desktop");
        let outside = tmp.path().join("untrusted.desktop");
        let escaped = entries.join("outside.desktop");
        fs::write(&wrong_dir, b"").unwrap();
        fs::write(&wrong_suffix, b"").unwrap();
        fs::create_dir(&directory).unwrap();
        fs::write(&outside, b"").unwrap();
        std::os::unix::fs::symlink(&outside, &escaped).unwrap();
        for p in [
            wrong_dir,
            wrong_suffix,
            directory,
            escaped,
            entries.join("missing.desktop"),
        ] {
            assert!(
                resolve_desktop(&p, &store).is_none(),
                "accepted non-launcher: {p:?}"
            );
        }
    }
    #[test]
    fn launcher_requires_exact_active_row_and_unique_canonical_filename() {
        let p = "/nix/store/00000000000000000000000000000000-app/share/applications/demo.desktop";
        let id = "demo.desktop";
        let mut rows = json!([{"section":"packages","key":"demo","active":true,"desktop_ids":[id]},
                             {"section":"external","key":"other","active":null,"desktop_ids":[id]}]);
        let mut desktops = vec![json!({"id":id,"immutable_file":p})];
        assert_eq!(
            select_launcher(&rows, &desktops, "packages", "demo", id).unwrap(),
            Path::new(p)
        );
        for (s, k, i) in [
            ("external", "other", id),
            ("packages", "other", id),
            ("packages", "demo", "lookalike.desktop"),
        ] {
            assert!(select_launcher(&rows, &desktops, s, k, i).is_err());
        }
        // A duplicate with the same exact path is harmless, but a different
        // path or an unverified shadow makes the desktop ID non-authoritative.
        desktops.push(desktops[0].clone());
        assert!(select_launcher(&rows, &desktops, "packages", "demo", id).is_ok());
        desktops[1]["immutable_file"] = V::Null;
        assert!(select_launcher(&rows, &desktops, "packages", "demo", id).is_err());
        desktops[1]["immutable_file"] = json!(
            "/nix/store/00000000000000000000000000000001-other/share/applications/demo.desktop"
        );
        assert!(select_launcher(&rows, &desktops, "packages", "demo", id).is_err());
        desktops.pop();
        rows[0]["active"] = V::Null;
        assert!(select_launcher(&rows, &desktops, "packages", "demo", id).is_err());
        rows[0]["active"] = json!(true);
        let duplicate = rows[0].clone();
        rows.as_array_mut().unwrap().push(duplicate);
        assert!(select_launcher(&rows, &desktops, "packages", "demo", id).is_err());
    }
    #[test]
    fn no_partial_store_subtree() {
        for p in [
            "/tmp/foo",
            "/nix/store/ab-demo",
            "/nix/store/00000000000000000000000000000000-a/bin",
            "/nix/store/0000000000000000000000000000000e-a",
        ] {
            assert!(!valid_store(Path::new(p)))
        }
        assert!(valid_store(Path::new(
            "/nix/store/00000000000000000000000000000000-good"
        )))
    }
    #[test]
    fn records_retain_identity() {
        let v = json!({"applications":{"x":{"type":"package","channelOverride":"unstable","future":"large"},"a":{"type":"appimage"},"i":{"type":"editor"},"mosaic-shell-tools":{"type":"shell"}}});
        let a = project(&v).unwrap();
        assert_eq!(a["choices"]["x"], "unstable");
        assert_eq!(a["appImages"][0]["name"], "a");
        assert_eq!(a["editor"]["name"], "i");
        assert_eq!(a["packages"]["x"]["future"], "large");
    }
}
