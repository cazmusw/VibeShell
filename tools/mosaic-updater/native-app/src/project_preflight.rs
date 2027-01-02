//! A checked candidate is independent of the writable project. This prepared
//! object is intentionally not an Apply transaction: no source change, root
//! service, system profile, arbitrary command or output argument is accepted.
use mosaic_updater_core::project::{
    digest_bytes,
    lock_review::{review, PinChange},
    verify_lock, Project,
};
use mosaic_updater_storage::snapshot::{Inputs, Snapshot};
use serde_json::Value;
use std::path::Path;
const SCHEMA: &[u8] = include_bytes!("../../resources/package-sources.schema.json");
const ALLOWLIST: &[u8] = include_bytes!("../../resources/transaction-inputs.json");
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CandidateReceipt {
    pub plan_id: String,
    pub manifest_before: String,
    pub manifest_after: String,
    pub lock_before: String,
    pub lock_after: String,
    pub source_before: String,
    pub source_revision: String,
    pub source_candidate: String,
    pub pin: Option<PinChange>,
}
pub struct Prepared {
    stage: Snapshot,
    receipt: CandidateReceipt,
}
impl Prepared {
    pub fn receipt(&self) -> &CandidateReceipt {
        &self.receipt
    }
    pub fn verify(&self) -> Result<(), String> {
        self.stage
            .verify()
            .map_err(|_| "project or staged candidate changed".into())
    }
    pub fn into_parts(self) -> (Snapshot, CandidateReceipt) {
        (self.stage, self.receipt)
    }
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in bytes {
        write!(out, "{b:02x}").expect("String formatting cannot fail")
    }
    out
}
/// Caller has explicitly approved the queue and, if present, *one* reviewed
/// provider lock proposal. The proposal is revalidated against the exact lock
/// bytes originally displayed, not the current provider state or a fresh head.
/// Source identity, both file revisions, all content and the closed allowlist
/// remain live checks until the returned Prepared/Checked object is dropped.
pub fn prepare(
    root: &Path,
    project: &Project,
    expected_lock: &[u8],
    proposal: Option<&Value>,
) -> Result<Prepared, String> {
    verify_lock(expected_lock)?;
    let reviewed = proposal
        .map(|v| review(expected_lock, v, project.document()))
        .transpose()?;
    let candidate_lock = reviewed.as_ref().map_or(expected_lock, |v| v.candidate());
    let candidate = project.content()?;
    let original = Inputs {
        manifest: project.baseline(),
        lock: expected_lock,
    };
    let proposed = Inputs {
        manifest: &candidate,
        lock: candidate_lock,
    };
    let allow: Vec<String> =
        serde_json::from_slice(ALLOWLIST).map_err(|_| "invalid installed input list")?;
    let stage = Snapshot::capture_candidate(root, &allow, original, proposed)
        .map_err(|e| format!("candidate source snapshot refused ({:?})", e.kind()))?;
    // Check the original project's allowed queue and the full installed schema
    // using the candidate's actual private source tree and exact proposed lock.
    let verified =
        project.checked_candidate(SCHEMA, stage.path(), expected_lock, candidate_lock)?;
    if verified != candidate {
        return Err("validation changed candidate content".into());
    }
    stage
        .verify()
        .map_err(|_| "project or staged candidate changed")?;
    let (a, b) = stage.fingerprints();
    let mut receipt = CandidateReceipt {
        plan_id: String::new(),
        manifest_before: digest_bytes(original.manifest),
        manifest_after: digest_bytes(proposed.manifest),
        lock_before: digest_bytes(original.lock),
        lock_after: digest_bytes(proposed.lock),
        source_before: hex(&a),
        source_revision: hex(&stage.source_revision()),
        source_candidate: hex(&b),
        pin: reviewed.map(|p| p.change().clone()),
    };
    use std::os::unix::ffi::OsStrExt;
    let mut id = b"mosaic-native-private-check-v1\0".to_vec();
    id.extend_from_slice(root.as_os_str().as_bytes());
    id.push(0);
    for s in [
        &receipt.manifest_before,
        &receipt.manifest_after,
        &receipt.lock_before,
        &receipt.lock_after,
        &receipt.source_before,
        &receipt.source_revision,
        &receipt.source_candidate,
    ] {
        id.extend_from_slice(s.as_bytes());
    }
    receipt.plan_id = digest_bytes(&id);
    Ok(Prepared { stage, receipt })
}
