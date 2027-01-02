mod events;
pub mod location;
mod model;
pub mod project_preflight;
pub mod project_workflow;
pub mod window;
use serde_json::Value;
use std::path::Path;
pub type JsonResult = Result<Value, String>;
pub type PageQuery = fn(&Path, &str, Option<&str>, usize, usize) -> JsonResult;
pub trait BuildPlan: Send {
    fn receipt(&self) -> Option<&project_preflight::CandidateReceipt> {
        None
    }
    fn derivation(&self) -> &str;
    fn result_path(&self) -> &str;
    fn catalog_count(&self) -> usize;
    fn build(&mut self, cancel: &std::sync::atomic::AtomicBool) -> Result<String, String>;
}
pub type CheckProject =
    fn(&Path, &[u8], &std::sync::atomic::AtomicBool) -> Result<Box<dyn BuildPlan>, String>;
pub type CheckPrepared = fn(
    project_preflight::Prepared,
    &std::sync::atomic::AtomicBool,
) -> Result<Box<dyn BuildPlan>, String>;
pub type VerifiedDesktop =
    fn(&Path, &Value, &Value, &str, &str, &str) -> Result<std::path::PathBuf, String>;
pub type RemoteUpdate = fn(&Path, &str, &str, &std::sync::atomic::AtomicBool) -> JsonResult;
pub type StageRelease =
    fn(&mut mosaic_updater_core::project::Project, &Value) -> Result<bool, String>;
/// Blocking OS adapter boundary. The GUI runs each call on a worker.
#[derive(Clone, Copy)]
pub struct Catalogue {
    pub check_prepared: CheckPrepared,
    pub update: RemoteUpdate,
    pub stage_release: StageRelease,
    pub verify_desktop: VerifiedDesktop,
    pub recheck_desktop: fn(&Path) -> bool,
    pub check: CheckProject,
    pub page: PageQuery,
    pub card: fn(&Path, &str, &str) -> JsonResult,
    pub inventory: fn(&Path, &Value, &Value) -> JsonResult,
}

mod system_bus;
pub mod system_model;
mod system_pending;

mod system_launch;
