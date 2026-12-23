//! Only the pinned, sandbox-enforcing helper runs live projects. A poster is not a renderer.
mod audio;
mod player;
mod worker;
use super::engine::ProjectKind;
pub(super) use player::Player;
use std::{io, path::Path, process::Command};
pub(super) use worker::{Spec, Worker};

pub(super) fn helper() -> &'static str {
    option_env!("MOSAIC_WALLPAPER_LIVE")
        .unwrap_or("/run/current-system/sw/bin/mosaic-wallpaper-live")
}
pub(super) fn manifest(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case("project.json"))
}
fn control(action: &str, path: &Path) -> io::Result<String> {
    let out = Command::new(helper())
        .arg(action)
        .arg(path)
        .output()
        .map_err(|_| io::Error::other("Isolated Web/Scene renderer is not installed"))?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr);
        return Err(io::Error::other(
            text.trim().chars().take(240).collect::<String>(),
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
pub(crate) fn classify(manifest: &Path) -> io::Result<ProjectKind> {
    match control("classify", manifest)?.as_str() {
        "scene" => Ok(ProjectKind::Scene),
        "web" => Ok(ProjectKind::Web),
        _ => Err(io::Error::other("Unsupported live project")),
    }
}
pub(crate) fn web_trust(manifest: &Path, grant: bool) -> io::Result<()> {
    control(if grant { "trust" } else { "revoke" }, manifest).map(|_| ())
}
pub(crate) fn web_trusted(manifest: &Path) -> bool {
    control("trusted", manifest).is_ok()
}
