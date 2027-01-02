use super::*;
mod branch;
mod transport;
pub(super) use branch::{verified_head, verify_forward};
use transport::{fetch, ok};
const CRAFT: &[&str] = &[
    "deckcraft",
    "gridcraft",
    "wordcraft",
    "photocraft",
    "pdfcraft",
];
const CRAFT_URL:&str="https://github.com/storytold/{name}/releases/download/v{version}/{name}-{version}-linux-x86_64.AppImage";
const XPIPE_URL:&str="https://github.com/xpipe-io/xpipe/releases/download/{version}/xpipe-portable-linux-x86_64.tar.gz";
const GE_URL:&str="https://github.com/GloriousEggroll/proton-ge-custom/releases/download/{version}/{toolName}.tar.gz";
fn repo(name: &str) -> Option<String> {
    Some(match name {
        "labwc" => "labwc/labwc".into(),
        "xpipe" => "xpipe-io/xpipe".into(),
        "proton-ge-bin" => "GloriousEggroll/proton-ge-custom".into(),
        "proton-wineland" => "nanomatters/proton-salkim".into(),
        _ if CRAFT.contains(&name) => format!("storytold/{name}"),
        _ => return None,
    })
}
pub(super) fn supported(name: &str) -> bool {
    name == "idea" || repo(name).is_some()
}
fn scalar(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 63
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._+-".contains(&c))
}
fn decimal(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 40
        && s.split('.')
            .all(|c| !c.is_empty() && c.bytes().all(|b| b.is_ascii_digit()))
}
fn hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
fn sri(s: &str) -> bool {
    s.strip_prefix("sha256-")
        .and_then(|v| v.strip_suffix('='))
        .is_some_and(|s| {
            s.len() == 43
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+/".contains(&b))
        })
}
/// Return the legacy logical address, using exact format-2 record values.
pub(super) fn target(doc: &V, name: &str) -> Result<(V, V)> {
    let rec = &doc["applications"][name];
    let t = rec["type"]
        .as_str()
        .ok_or_else(|| unavailable("release record missing"))?;
    if rec
        .get("repo")
        .is_some_and(|v| v.as_str().is_none() || v.as_str() != repo(name).as_deref())
    {
        return Err(unavailable("recipe uses a different provider"));
    }
    if name == "labwc"
        && rec["repo"] == "labwc/labwc"
        && t == "github"
        && rec["release"].is_object()
    {
        return Ok((json!(["packages", name, "release"]), rec["release"].clone()));
    }
    let mut before = rec.as_object().ok_or("invalid recipe")?.clone();
    let path = match (name, t) {
        ("xpipe", "fetchzip")
            if rec["urlTemplate"] == XPIPE_URL && rec["archiveHash"].is_string() =>
        {
            json!(["packages", name])
        }
        ("proton-ge-bin", "tarball")
            if rec["urlTemplate"] == GE_URL
                && rec["toolNameTemplate"] == "{version}-x86_64"
                && rec["archiveHash"].is_string() =>
        {
            json!(["packages", name])
        }
        ("proton-wineland", "runtime") => {
            before.shift_remove("type");
            json!(["runtime"])
        }
        ("idea", "editor")
            if matches!(
                rec["urlTemplate"].as_str(),
                Some(
                    "https://download.jetbrains.com/idea/idea-{version}.tar.gz"
                        | "https://download.jetbrains.com/idea/ideaIU-{version}.tar.gz"
                )
            ) =>
        {
            before.shift_remove("type");
            before.insert("name".into(), json!(name));
            json!(["editor"])
        }
        (n, "appimage") if CRAFT.contains(&n) && rec["urlTemplate"] == CRAFT_URL => {
            before.shift_remove("type");
            before.insert("name".into(), json!(name));
            json!(["appImages", name])
        }
        _ => return Err(unavailable("unsupported or customized release recipe")),
    };
    Ok((path, V::Object(before)))
}
pub(super) fn validate_delta(
    name: &str,
    record: &V,
    before: &Map<String, V>,
    after: &Map<String, V>,
    diff: &[&String],
) -> Result<()> {
    let (version_key, hash_key, allowed): (&str, &str, &[&str]) = match name {
        "labwc" => ("version", "hash", &["version", "hash"]),
        "xpipe" | "proton-ge-bin" => (
            "expectedVersion",
            "archiveHash",
            &["expectedVersion", "archiveHash"],
        ),
        "idea" => ("version", "sha256", &["version", "sha256", "buildNumber"]),
        "proton-wineland" => ("version", "sha256", &["version", "sha256"]),
        _ if CRAFT.contains(&name) => ("version", "sha256", &["version", "sha256"]),
        _ => return Err(unavailable("no release provider")),
    };
    if diff.iter().any(|k| {
        !(allowed.contains(&k.as_str()) || k.as_str() == "url" && before.contains_key("url"))
    }) {
        return Err("unexpected release field".into());
    }
    if diff.is_empty() {
        return Ok(());
    }
    let v = after
        .get(version_key)
        .and_then(V::as_str)
        .filter(|s| scalar(s))
        .ok_or("invalid release version")?;
    let hash = after
        .get(hash_key)
        .and_then(V::as_str)
        .ok_or("missing release digest")?;
    if !(sri(hash) || !matches!(name, "xpipe" | "labwc") && hex(hash)) {
        return Err("invalid or wrong type of release digest".into());
    }
    if name == "idea"
        && !after
            .get("buildNumber")
            .and_then(V::as_str)
            .is_some_and(decimal)
    {
        return Err("invalid IDEA build".into());
    }
    if before.contains_key("url") {
        let url=match name{
            "labwc"=>format!("https://github.com/labwc/labwc/archive/refs/tags/{v}.tar.gz"),
            "xpipe"=>XPIPE_URL.replace("{version}",v),
            "proton-ge-bin"=>GE_URL.replace("{version}",v).replace("{toolName}",&format!("{v}-x86_64")),
            "proton-wineland"=>format!("https://github.com/nanomatters/proton-salkim/releases/download/wineland-{v}/proton-wineland-{v}-x86_64.tar.xz"),
            "idea"=>record["urlTemplate"].as_str().ok_or("missing IDEA source")?.replace("{version}",v),
            _=>CRAFT_URL.replace("{name}",name).replace("{version}",v)
        };
        if after.get("url").and_then(V::as_str) != Some(&url) {
            return Err("URL does not match the saved recipe".into());
        }
    }
    Ok(())
}
pub(super) struct Upstream {
    pub version: String,
    pub url: String,
    digest: String,
    build: Option<String>,
}
fn asset(name: &str, tag: &str) -> Result<(String, String)> {
    let version = if name == "proton-wineland" {
        let v = tag
            .strip_prefix("wineland-")
            .ok_or("unexpected Wineland tag")?;
        let (num, date) = v.rsplit_once('-').ok_or("unexpected Wineland date")?;
        if !decimal(num) || date.len() != 8 || !date.bytes().all(|b| b.is_ascii_digit()) {
            return Err("unexpected Wineland tag".into());
        }
        v
    } else {
        tag.strip_prefix('v').unwrap_or(tag)
    };
    if !scalar(version) || !scalar(tag) {
        return Err("invalid release tag".into());
    }
    let filename = match name {
        "labwc" => String::new(),
        "xpipe" => "xpipe-portable-linux-x86_64.tar.gz".into(),
        "proton-ge-bin" => format!("{tag}-x86_64.tar.gz"),
        "proton-wineland" => format!("proton-{tag}-x86_64.tar.xz"),
        _ => format!("{name}-{version}-linux-x86_64.AppImage"),
    };
    Ok((version.into(), filename))
}
fn github(name: &str, repo: &str, c: &AtomicBool) -> Result<Upstream> {
    let api = fetch(
        &format!("https://api.github.com/repos/{repo}/releases/latest"),
        c,
    )?;
    let base = format!("https://github.com/{repo}");
    let (tag, assets) = if api.code == 429 || api.code == 403 && api.remaining == "0" {
        let loc = fetch(&format!("{base}/releases/latest"), c)?;
        let tag = loc
            .effective
            .strip_prefix(&format!("{base}/releases/tag/"))
            .ok_or("unexpected GitHub redirect")?
            .to_owned();
        ok(loc)?;
        (tag, None)
    } else {
        let v: V = serde_json::from_str(&ok(api)?).map_err(|_| "invalid GitHub release JSON")?;
        let tag = v["tag_name"]
            .as_str()
            .ok_or("missing release tag")?
            .to_owned();
        (tag, Some(v["assets"].clone()))
    };
    let (version, file) = asset(name, &tag)?;
    if name == "labwc" {
        if tag != version {
            return Err(unavailable("tag differs from the labwc source recipe"));
        }
        return Ok(Upstream {
            version,
            url: format!("{base}/archive/refs/tags/{tag}.tar.gz"),
            digest: String::new(),
            build: None,
        });
    }
    let path = format!("/{repo}/releases/download/{tag}/{file}");
    let url = format!("https://github.com{path}");
    // Match exactly the URL which the recipe will fetch (even tags with a v
    // change the URL for some recipes).
    if ((name == "xpipe" || name == "proton-ge-bin") && tag != version)
        || (CRAFT.contains(&name) && tag != format!("v{version}"))
    {
        return Err(unavailable(
            "upstream tag differs from configured URL template",
        ));
    }
    let digest = if let Some(a) = assets {
        let mut matched = a
            .as_array()
            .ok_or("missing assets array")?
            .iter()
            .filter(|v| v["name"] == file);
        let item = matched
            .next()
            .ok_or_else(|| unavailable("Linux x86_64 artifact missing"))?;
        if matched.next().is_some() || item["browser_download_url"] != url {
            return Err("ambiguous or mismatched release artifact".into());
        }
        match item["digest"]
            .as_str()
            .and_then(|s| s.strip_prefix("sha256:"))
        {
            Some(s) if hex(s) => s.into(),
            Some(_) => return Err("invalid published digest".into()),
            None => String::new(),
        }
    } else {
        let body = ok(fetch(&format!("{base}/releases/expanded_assets/{tag}"), c)?)?;
        if !body.contains(&format!("href=\"{path}\"")) {
            return Err(unavailable("matching release asset not listed"));
        }
        String::new()
    };
    Ok(Upstream {
        version,
        url,
        digest,
        build: None,
    })
}
pub(super) fn discover(name: &str, doc: &V, c: &AtomicBool) -> Result<Upstream> {
    if let Some(repo) = repo(name) {
        return github(name, &repo, c);
    }
    if name != "idea" {
        return Err(unavailable("no provider"));
    }
    let body = ok(fetch(
        "https://data.services.jetbrains.com/products/releases?code=IIU&latest=true&type=release",
        c,
    )?)?;
    let v: V = serde_json::from_str(&body).map_err(|_| "invalid JetBrains JSON")?;
    let item = &v["IIU"][0];
    let ver = item["version"]
        .as_str()
        .filter(|s| scalar(s))
        .ok_or("invalid IDEA version")?;
    let build = item["build"]
        .as_str()
        .filter(|s| decimal(s))
        .ok_or("invalid IDEA build")?;
    let template = doc["applications"]["idea"]["urlTemplate"]
        .as_str()
        .ok_or("missing IDEA URL template")?;
    let url = template.replace("{version}", ver);
    let link = &item["downloads"]["linux"];
    // Do not hash one URL and pass that digest to a different recipe.
    if link["link"] != url {
        return Err(unavailable(
            "published Linux URL differs from configured IDEA template",
        ));
    }
    let checksum = format!("{url}.sha256");
    if link["checksumLink"] != checksum {
        return Err("unrecognized checksum URL".into());
    }
    let data = ok(fetch(&checksum, c)?)?;
    let d = data
        .split_whitespace()
        .next()
        .filter(|s| hex(s))
        .ok_or("invalid SHA-256 checksum")?;
    Ok(Upstream {
        version: ver.into(),
        url,
        digest: d.into(),
        build: Some(build.into()),
    })
}
impl Upstream {
    pub fn pin(&self, name: &str, stage: &Path, c: &AtomicBool) -> Result<V> {
        let unpack = matches!(name, "xpipe" | "labwc");
        let hash = if !unpack && hex(&self.digest) {
            self.digest.clone()
        } else {
            let mut args = NIX.to_vec();
            args.extend(["store", "prefetch-file", "--json"]);
            if unpack {
                args.extend(["--unpack", "--name", "source"])
            }
            args.push(&self.url);
            let out = command::run_cancel("nix", &args, Some(stage), Duration::from_secs(300), c)?;
            let info: V = serde_json::from_str(&out).map_err(|_| "invalid prefetch response")?;
            info["hash"]
                .as_str()
                .filter(|s| sri(s))
                .ok_or("prefetch did not return sha256")?
                .to_owned()
        };
        Ok(match name {
            "labwc" => json!({"version":self.version,"hash":hash}),
            "xpipe" | "proton-ge-bin" => json!({"expectedVersion":self.version,"archiveHash":hash}),
            "idea" => json!({"version":self.version,"sha256":hash,"buildNumber":self.build}),
            _ => json!({"version":self.version,"sha256":hash}),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_wrong_origin_before_launch() {
        let c = AtomicBool::new(false);
        for u in [
            "http://api.github.com/repos/a/b",
            "https://api.github.com@evil.example/releases",
            "file:///tmp/x",
            "https://api.github.com/repos/../other",
            "https://api.github.com.evil.example/repos/a/b",
        ] {
            assert!(matches!(fetch(u,&c), Err(e) if e=="unsupported HTTPS provider"));
        }
    }
    #[test]
    fn stale_pin_is_not_newer() {
        let old = "a".repeat(40);
        let new = "b".repeat(40);
        let n = json!({"locked":{"rev":old,"lastModified":4}});
        assert!(verify_forward(
            &n,
            &json!({"rev":new,"lastModified":3}),
            &new,
            &AtomicBool::new(false)
        )
        .unwrap_err()
        .contains("older"));
        assert!(verify_forward(
            &n,
            &json!({"rev":new,"lastModified":5}),
            &old,
            &AtomicBool::new(false)
        )
        .unwrap_err()
        .contains("head"));
        assert!(verify_forward(&n, &n["locked"], &old, &AtomicBool::new(false)).is_ok());
    }
}
