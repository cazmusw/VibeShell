//! Queue rules for one compound release edit. No manifest values, paths or authority
//! to write are transferred. The caller retains exact JSON values and its transaction.
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    section: String,
    kind: String,
    record_present: bool,
    record_fields: BTreeSet<String>,
    submitted: BTreeSet<String>,
    changed: BTreeSet<String>,
    expected_matches: Option<bool>,
    valid_src: bool,
}
fn error(code: &str) -> Value {
    json!({"error":code})
}
pub fn evaluate(q: Request) -> Result<Value, String> {
    if q.submitted.is_empty() || !q.changed.is_subset(&q.submitted) {
        return Err("invalid release operation".into());
    }
    let package = q.section == "packages";
    let at_top = matches!(q.kind.as_str(), "fetchzip" | "tarball");
    let accepted: &[&str] = match q.section.as_str() {
        "packages" if at_top => &["expectedVersion", "archiveHash"],
        "packages"
            if matches!(
                q.kind.as_str(),
                "appimage" | "archive" | "github" | "sourceOverride" | "binaryRecipe"
            ) =>
        {
            &["version", "hash", "url", "buildNumber", "src"]
        }
        "packages" => return Ok(error("not-release-type")),
        "runtime" => &["version", "sha256"],
        "appImages" => &["version", "sha256", "category", "title", "urlTemplate"],
        "editor" => &[
            "version",
            "sha256",
            "category",
            "title",
            "buildNumber",
            "mimeTypes",
            "urlTemplate",
        ],
        "shell" => &["repo", "ref", "rev", "narHash", "package"],
        _ => return Ok(error("read-only-section")),
    };
    if !q.record_present || q.submitted.iter().any(|k| !accepted.contains(&k.as_str())) {
        return Ok(error("unknown-field"));
    }
    let changed = |keys: &[&str]| keys.iter().any(|k| q.changed.contains(*k));
    if q.section == "shell"
        && changed(&["rev", "narHash", "repo", "ref"])
        && !(q.submitted.contains("rev") && q.submitted.contains("narHash"))
    {
        return Ok(error("shell-pin"));
    }
    let mut needed = BTreeSet::<&str>::new();
    if changed(&[
        "version",
        "expectedVersion",
        "url",
        "archiveHash",
        "hash",
        "sha256",
        "buildNumber",
        "src",
    ]) {
        if matches!(q.section.as_str(), "editor" | "appImages" | "runtime")
            && q.record_fields.contains("sha256")
        {
            needed.extend(["version", "sha256"]);
            if q.record_fields.contains("buildNumber") {
                needed.insert("buildNumber");
            }
        } else if package {
            needed.extend(if at_top {
                ["expectedVersion", "archiveHash"]
            } else if q.record_fields.contains("src") {
                ["version", "src"]
            } else {
                ["version", "hash"]
            });
            for key in ["url", "buildNumber"] {
                if q.record_fields.contains(key) {
                    needed.insert(key);
                }
            }
        }
    }
    if needed.iter().any(|k| !q.submitted.contains(*k)) {
        // The user-facing diagnostic lists the entire inseparable group.
        return Ok(json!({"error":"missing-fields","fields":needed}));
    }
    let sync = package && q.changed.contains("version") && q.expected_matches.is_some();
    if sync && q.expected_matches == Some(false) {
        return Ok(error("expected-version"));
    }
    if q.submitted.contains("src") && !q.valid_src {
        return Ok(error("source-shape"));
    }
    Ok(json!({"sync_expected":sync}))
}
