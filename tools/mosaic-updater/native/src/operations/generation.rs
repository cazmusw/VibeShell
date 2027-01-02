//! Adapt the actual Nix `mosaicApplications` and `mosaicUpdaterCatalog`
//! projections. Both must come from the same **resolved** active toplevel.
//! Store existence, titles and profile closure membership are not direct refs.
use super::*;

pub struct GenerationInputs<'a> {
    pub manifest: &'a [u8],
    pub lock: &'a [u8],
    pub provenance: &'a [u8],
    pub catalog: &'a [u8],
    pub generation: &'a str,
    pub observed_generation: &'a str,
    pub profile_generation: &'a str,
    pub catalog_generation: &'a str,
    pub direct_paths: Option<&'a BTreeSet<String>>,
    pub module_paths: Option<&'a BTreeMap<String, BTreeSet<String>>>,
}
fn strings(v: &Value) -> Option<Vec<String>> {
    v.as_array()?
        .iter()
        .map(|x| x.as_str().map(str::to_owned))
        .collect()
}
/// Produces *observed* rows, not protected policy or hypothetical updates. No
/// mutating operation is enabled by merely loading this generation. The daemon
/// may enrich entries with independently verified candidate/ownership evidence.
/// Invalid JSON/envelope fails; incomplete/inconsistent rows remain unknown.
pub fn load_current(i: GenerationInputs<'_>) -> Result<(Value, TrustedEvidence), String> {
    let m = strict_value(i.manifest)?;
    let apps = applications(&m)?;
    let p = strict_value(i.provenance)?;
    let c = strict_value(i.catalog)?;
    let cat = c.as_object().ok_or("invalid-generation-catalog")?;
    let arch = p["system"]
        .as_str()
        .filter(|s| key_ok(s))
        .ok_or("invalid-generation-architecture")?;
    if p["formatVersion"] != 1 {
        return Err("unknown-provenance-version".into());
    }
    crate::project::verify_lock(i.lock)?;
    let mut e = TrustedEvidence {
        manifest_bytes: std::str::from_utf8(i.manifest)
            .map_err(|_| "invalid-manifest")?
            .into(),
        lock_bytes: std::str::from_utf8(i.lock)
            .map_err(|_| "invalid-lock")?
            .into(),
        architecture: arch.into(),
        generation: i.generation.into(),
        observed_generation: i.observed_generation.into(),
        profile_generation: i.profile_generation.into(),
        catalog_generation: i.catalog_generation.into(),
        direct_paths: i.direct_paths.cloned().unwrap_or_default(),
        module_paths: i.module_paths.cloned().unwrap_or_default(),
        ..Default::default()
    };
    for (id, r) in apps {
        if !key_ok(id) {
            continue;
        }
        let (k, s, a) = identity(id, r);
        let (section, expected_type) = match k {
            "appimage" => ("appImages", "appimage"),
            "editor" => ("editor", "archive"),
            "shell" => ("shell", "shell"),
            "local" => ("local", "local"),
            "updater" => ("updater", "updater"),
            "runtime" => ("runtime", "runtime"),
            "package" => ("packages", "nixpkgs"),
            "selection" => ("choices", "nixpkgs"),
            "appimageOverride" => ("packages", "appimage"),
            _ if policy::recipe(k) || k == "sourceOverride" => ("packages", k),
            _ => continue,
        };
        let pr = match section {
            "packages" | "choices" => &p["packages"][id],
            "appImages" | "local" => &p[section][id],
            _ => &p[section],
        };
        let Some(catalog) = cat.get(id) else { continue };
        let selected = pr["selectedByChoice"] == true && matches!(k, "package" | "selection");
        let projected_section = if selected && pr["section"] == "choices" {
            "choices"
        } else {
            section
        };
        if pr["key"] != id.as_str()
            || pr["section"] != projected_section
            || pr["type"] != expected_type
            || pr["source"] != s
            || pr["attribute"] != a
        {
            continue;
        }
        let Some(path) = pr["storePath"].as_str().filter(|s| store_path(s)) else {
            continue;
        };
        let version = pr["desiredVersion"].as_str().filter(|v| !v.is_empty());
        let Some(cv) = catalog["version"].as_str().filter(|v| !v.is_empty()) else {
            continue;
        };
        let Some(cs) = catalog["source"].as_str() else {
            continue;
        };
        let source_ok = if k == "local" {
            cs == r["repo"].as_str().unwrap_or("local")
        } else {
            cs == s
                || p["channels"][s]["input"] == cs
                || cs == "upstream" && k != "package" && k != "selection" && r["title"].is_string()
        };
        let version_ok = version == Some(cv)
            || (k == "shell"
                && cv.len() >= 7
                && cv.bytes().all(|b| b.is_ascii_hexdigit())
                && pr["revision"]
                    .as_str()
                    .is_some_and(|r| r.len() == 40 && r.starts_with(cv)));
        if !source_ok || !version_ok {
            continue;
        }
        let mut required_by = strings(&pr["modules"]).unwrap_or_default();
        if let Some(role) = pr["role"].as_str() {
            required_by.push(format!("role:{role}"))
        }
        let modules = match pr.get("moduleBindings") {
            None => vec![],
            Some(v) => match strings(v) {
                Some(v) => v,
                None => continue,
            },
        };
        let modules = if pr["inActiveComposition"] == true {
            modules
        } else {
            vec![]
        };
        let true_direct = pr["direct"] == true && pr["inSystemProfile"] == true;
        let active = Some(Active {
            id: id.clone(),
            source: s.into(),
            attribute: a.into(),
            store_path: path.into(),
            version: version.map(str::to_owned),
            direct: true_direct,
            module_bindings: modules,
        });
        e.entries.insert(
            id.clone(),
            Entry {
                source: s.into(),
                attribute: a.into(),
                kind: k.into(),
                architecture: arch.into(),
                title: catalog["title"].as_str().unwrap_or(id).into(),
                store_path: Some(path.into()),
                required_by,
                active,
                ..Default::default()
            },
        );
    }
    Ok((m, e))
}
