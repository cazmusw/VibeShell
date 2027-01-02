use super::transport::{fetch, ok};
use super::*;
fn revision(s: &str) -> bool {
    s.len() == 40
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
fn repo_ref(n: &V) -> Result<(String, &str)> {
    let r = &n["original"];
    let owner = r["owner"]
        .as_str()
        .filter(|s| scalar(s))
        .ok_or("invalid input owner")?;
    let repo = r["repo"]
        .as_str()
        .filter(|s| scalar(s))
        .ok_or("invalid input repository")?;
    let branch = r["ref"]
        .as_str()
        .filter(|s| {
            s.len() <= 255
                && s.split('/').all(|c| {
                    scalar(c) && !c.contains("..") && !c.ends_with(".lock") && !c.ends_with('.')
                })
        })
        .ok_or_else(|| unavailable("no verifiable GitHub branch"))?;
    if r["type"] != "github" || r.get("rev").is_some() {
        return Err(unavailable("source is not a mutable GitHub branch"));
    }
    Ok((format!("{owner}/{repo}"), branch))
}
pub(in crate::runtime_io) fn verified_head(n: &V, c: &AtomicBool) -> Result<String> {
    let (repo, branch) = repo_ref(n)?;
    let url = format!("https://api.github.com/repos/{repo}/git/ref/heads/{branch}");
    let v: V =
        serde_json::from_str(&ok(fetch(&url, c)?)?).map_err(|_| "invalid branch response")?;
    if v["ref"] != format!("refs/heads/{branch}") || v["object"]["type"] != "commit" {
        return Err(unavailable("upstream did not confirm the requested branch"));
    }
    v["object"]["sha"]
        .as_str()
        .filter(|s| revision(s))
        .map(str::to_owned)
        .ok_or_else(|| unavailable("missing upstream revision"))
}
pub(in crate::runtime_io) fn verify_forward(
    n: &V,
    after: &V,
    tip: &str,
    c: &AtomicBool,
) -> Result<()> {
    let old = n["locked"]["rev"]
        .as_str()
        .filter(|s| revision(s))
        .ok_or("invalid original revision")?;
    if after["rev"] != tip {
        return Err(unavailable(
            "Nix candidate disagrees with the verified branch head",
        ));
    }
    if old == tip {
        return if n["locked"] == *after {
            Ok(())
        } else {
            Err(unavailable("unchanged revision has conflicting metadata"))
        };
    }
    if !matches!((n["locked"]["lastModified"].as_u64(),after["lastModified"].as_u64()),(Some(a),Some(b)) if b>=a)
    {
        return Err(unavailable("refusing older or undated candidate"));
    }
    let (repo, _) = repo_ref(n)?;
    // The second page omits file patches, even for large repository comparisons.
    let url =
        format!("https://api.github.com/repos/{repo}/compare/{old}...{tip}?per_page=1&page=2");
    let v: V =
        serde_json::from_str(&ok(fetch(&url, c)?)?).map_err(|_| "invalid comparison response")?;
    if v["status"] != "ahead"
        || v["base_commit"]["sha"] != old
        || v["merge_base_commit"]["sha"] != old
        || v["ahead_by"].as_u64().unwrap_or(0) == 0
    {
        return Err(unavailable(
            "forward ancestry not confirmed; no downgrade or divergent update",
        ));
    }
    Ok(())
}
