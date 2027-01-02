//! In-process, unprivileged format-2 document editor. No filesystem, system
//! activation, recipe execution or mutable reference to the manifest escapes.
pub mod lock_review;
mod merge;
mod queue;
mod strict_json;
mod typed;

pub use merge::{Change, Choice, Conflict};
pub use queue::Edit;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
pub const MAX_BYTES: usize = 8 * 1024 * 1024;
type Obj = Map<String, Value>;
type P = Vec<String>;
pub(super) fn key_ok(s: &str) -> bool {
    s.len() <= 256
        && s.split('.').all(|c| {
            !c.is_empty()
                && c.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b))
        })
}
fn bytes(v: &Value) -> Result<Vec<u8>, String> {
    let mut buf = serde_json::to_vec_pretty(v).map_err(|e| e.to_string())?;
    buf.push(b'\n');
    if buf.len() > MAX_BYTES {
        return Err("Document exceeds size limit".into());
    }
    Ok(buf)
}
fn hex(raw: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(raw.len() * 2);
    for b in raw {
        write!(out, "{b:02x}").unwrap();
    }
    out
}
fn hash(raw: &[u8]) -> String {
    hex(&Sha256::digest(raw))
}
fn plan_id(base: &str, content: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(base);
    h.update([0]);
    h.update(content);
    hex(&h.finalize())
}
fn validate(doc: &Value) -> Result<(), String> {
    let obj = doc.as_object().ok_or("Expected format-2 object")?;
    if obj.get("formatVersion").and_then(Value::as_u64) != Some(2)
        || [
            "packages",
            "choices",
            "appImages",
            "editor",
            "local",
            "shell",
            "updater",
            "runtime",
        ]
        .iter()
        .any(|k| obj.contains_key(*k))
    {
        return Err("Expected format-2 applications document; legacy views forbidden".into());
    }
    let apps = doc["applications"]
        .as_object()
        .ok_or("Missing applications map")?;
    let mut editor = false;
    for (k, record) in apps {
        let r = record.as_object().ok_or("Invalid application entry")?;
        let t = r
            .get("type")
            .and_then(Value::as_str)
            .ok_or("Missing application type")?;
        if !key_ok(k)
            || r.get("settings").is_some_and(|s| !s.is_object())
            || r.contains_key("channelOverride")
                && (t != "package"
                    || !matches!(
                        record["channelOverride"].as_str(),
                        Some("stable" | "unstable")
                    ))
        {
            return Err(format!("Invalid application: {k}"));
        }
        match t {
            "package" | "appimageOverride" | "archive" | "github" | "fetchzip" | "tarball"
            | "sourceOverride" | "binaryRecipe" | "local" => {}
            "selection"
                if r.len() == 2
                    && matches!(record["source"].as_str(), Some("stable" | "unstable")) => {}
            "appimage" if !r.contains_key("name") => {}
            "editor" if !r.contains_key("name") && !editor => editor = true,
            "shell" if k == "mosaic-shell-tools" => {}
            "updater" if k == "mosaic-updater" => {}
            "runtime" if k == "proton-wineland" => {}
            _ => return Err(format!("Unrecognised application kind or shape: {k}")),
        }
    }
    Ok(())
}
pub struct Project {
    raw: Vec<u8>,
    base: Value,
    doc: Value,
    history: Vec<Vec<u8>>,
    undo_bytes: usize,
    channels: Vec<String>,
}
impl Project {
    pub fn parse(raw: &[u8]) -> Result<Self, String> {
        let doc = strict_json::decode(raw)?;
        validate(&doc)?;
        Ok(Self {
            raw: raw.to_vec(),
            base: doc.clone(),
            doc,
            history: vec![],
            undo_bytes: 0,
            channels: vec!["stable".into(), "unstable".into()],
        })
    }
    /// Only direct, pinned nixpkgs flake inputs are selectable by the editor.
    pub fn with_lock(mut self, raw: &[u8]) -> Result<Self, String> {
        let v = strict_json::decode(raw)?;
        let nodes = v["nodes"].as_object().ok_or("Invalid lock nodes")?;
        let root = v["root"].as_str().ok_or("Invalid lock root")?;
        let inputs = nodes
            .get(root)
            .and_then(|n| n["inputs"].as_object())
            .ok_or("Invalid lock inputs")?;
        for (k, id) in inputs {
            if key_ok(k)
                && id
                    .as_str()
                    .and_then(|i| nodes.get(i))
                    .is_some_and(|n| n["locked"]["repo"] == "nixpkgs")
                && !self.channels.contains(k)
            {
                self.channels.push(k.clone());
            }
        }
        Ok(self)
    }
    pub fn document(&self) -> &Value {
        &self.doc
    }
    pub fn baseline(&self) -> &[u8] {
        &self.raw
    }
    pub fn changes(&self) -> Vec<Change> {
        merge::changes(&self.base, &self.doc)
    }
    pub fn content(&self) -> Result<Vec<u8>, String> {
        if self.doc == self.base {
            Ok(self.raw.clone())
        } else {
            bytes(&self.doc)
        }
    }
    pub fn apply(&mut self, edit: Edit) -> Result<bool, String> {
        let mut next = self.doc.clone();
        queue::apply(&mut next, edit, &self.channels)?;
        self.push(next)
    }
    fn push(&mut self, next: Value) -> Result<bool, String> {
        if next == self.doc {
            return Ok(false);
        }
        validate(&next)?;
        let _ = bytes(&next)?;
        let previous = bytes(&self.doc)?;
        if self.history.len() >= 256 || self.undo_bytes + previous.len() > 32 * 1024 * 1024 {
            return Err("Undo queue full; save or reset first".into());
        }
        self.undo_bytes += previous.len();
        self.history.push(previous);
        self.doc = next;
        Ok(true)
    }
    pub fn undo(&mut self) -> bool {
        if let Some(prev) = self.history.pop() {
            self.undo_bytes -= prev.len();
            self.doc = strict_json::decode(&prev).expect("previously validated document");
            true
        } else {
            false
        }
    }
    pub fn reset(&mut self) {
        self.doc = self.base.clone();
        self.history.clear();
        self.undo_bytes = 0
    }
    pub fn draft(&self, project: &str) -> Result<Vec<u8>, String> {
        let base = hash(&self.raw);
        let content = self.content()?;
        bytes(
            &json!({"v":1,"project":project,"base":base,"plan":plan_id(&base,&content),"content":std::str::from_utf8(&content).unwrap()}),
        )
    }
    /// Caller supplies a *freshly read* matching project; hash is a stale-state
    /// check, not authorization. Reconstruct only allowed typed edits.
    pub fn restore_draft(&mut self, project: &str, raw: &[u8]) -> Result<bool, String> {
        let d = strict_json::decode(raw)?;
        let base = hash(&self.raw);
        let c = d["content"].as_str().ok_or("Missing draft content")?;
        if self.doc != self.base
            || d["v"].as_u64() != Some(1)
            || d["project"] != project
            || d["base"] != base
            || d["plan"] != plan_id(&base, c.as_bytes())
        {
            return Err("Draft no longer matches project".into());
        }
        let next = strict_json::decode(c.as_bytes())?;
        validate(&next)?;
        queue::allowed_delta(&self.base, &next, &self.channels)?;
        self.push(next)
    }
    pub fn rebase(
        &mut self,
        raw: &[u8],
        resolutions: &BTreeMap<P, Choice>,
    ) -> Result<(), Conflict> {
        merge::rebase(self, raw, resolutions)
    }
}

/// Reject file/path/url/impure inputs before invoking Nix on a private copy.
/// This check does not grant system-activation rights.
pub fn verify_lock(raw: &[u8]) -> Result<(), String> {
    let d = strict_json::decode(raw)?;
    let nodes = d["nodes"].as_object().ok_or("Missing lock nodes")?;
    let root = d["root"].as_str().ok_or("Missing lock root")?;
    if d["version"].as_u64() != Some(7) || !nodes.contains_key(root) {
        return Err("Unsupported flake.lock".into());
    }
    for (k, n) in nodes {
        if !n.is_object() {
            return Err("Invalid lock node".into());
        }
        if k == root && n.get("locked").is_none() {
            continue;
        }
        for f in ["locked", "original"] {
            let x = n[f].as_object().ok_or("Unpinned input")?;
            if x.get("type").and_then(Value::as_str) != Some("github")
                || x.keys().any(|k| {
                    !matches!(
                        k.as_str(),
                        "type"
                            | "owner"
                            | "repo"
                            | "ref"
                            | "rev"
                            | "lastModified"
                            | "narHash"
                            | "revCount"
                    )
                })
                || ["owner", "repo"].iter().any(|k| {
                    !x.get(*k).and_then(Value::as_str).is_some_and(|s| {
                        !matches!(s, "" | "." | "..")
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                    })
                })
            {
                return Err("Only pinned GitHub sources are supported".into());
            }
            if f == "locked" {
                let rev = n[f]["rev"].as_str().unwrap_or("");
                let h = n[f]["narHash"].as_str().unwrap_or("");
                if rev.len() != 40
                    || !rev
                        .bytes()
                        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
                    || !h
                        .strip_prefix("sha256-")
                        .and_then(|v| v.strip_suffix('='))
                        .is_some_and(|s| {
                            s.len() == 43
                                && s.bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b"+/".contains(&b))
                        })
                {
                    return Err("Missing exact revision and narHash".into());
                }
            }
        }
    }
    Ok(())
}

mod validation;
impl Project {
    pub fn checked_content(
        &self,
        trusted_schema: &[u8],
        root: &std::path::Path,
    ) -> Result<Vec<u8>, String> {
        validation::verified(self, trusted_schema, root)?;
        self.content()
    }
}
/// For private receipt and draft comparison. Never treat a matching digest as
/// authorization: user confirmation and the typed reverse-delta check remain.
pub fn digest_bytes(bytes: &[u8]) -> String {
    hash(bytes)
}
pub fn receipt_object(raw: &[u8]) -> Result<Value, String> {
    let v = strict_json::decode(raw)?;
    if !v.is_object() {
        return Err("Expected receipt object".into());
    }
    Ok(v)
}
impl Project {
    pub fn review_reverse(&mut self, original: &[u8]) -> Result<bool, String> {
        if self.doc != self.base {
            return Err("Unsaved queue prevents recovery".into());
        }
        let v = strict_json::decode(original)?;
        validate(&v)?;
        queue::allowed_reverse(&self.base, &v, &self.channels)?;
        self.push(v)
    }
}
impl Project {
    /// Reconstruct the approved queue from its original pinned data context;
    /// then validate the exact candidate under the proposed (or unchanged)
    /// lock. Never confer file-writing rights on a valid check.
    pub fn checked_candidate(
        &self,
        trusted_schema: &[u8],
        private_root: &std::path::Path,
        current_lock: &[u8],
        candidate_lock: &[u8],
    ) -> Result<Vec<u8>, String> {
        verify_lock(current_lock)?;
        verify_lock(candidate_lock)?;
        let original = Project::parse(self.baseline())?.with_lock(current_lock)?;
        queue::allowed_delta(original.document(), self.document(), &original.channels)?;
        let candidate = self.content()?;
        let mut proposed = Project::parse(&candidate)?.with_lock(candidate_lock)?;
        proposed.base = original.doc;
        validation::verified(&proposed, trusted_schema, private_root)?;
        Ok(candidate)
    }
}

/// Bounded, duplicate-rejecting parser for daemon-owned manifest and lock bytes.
pub(crate) fn strict_value(bytes: &[u8]) -> Result<Value, String> {
    strict_json::decode(bytes)
}
