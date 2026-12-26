//! One compact request per fixed packaged helper, never a shell or argv expression.
#[path = "editor_protocol.rs"]
mod editor_protocol;
use serde_json::Value;
use std::{
    io::{BufReader, Write},
    path::Path,
    process::{Command, Stdio},
};
const FRAME_LIMIT: usize = 16 * 1024 * 1024;

enum Event {
    Stage(String),
    Finished(Result<Value, String>),
}

pub(super) async fn request_with(
    program: &Path,
    body: Value,
    mut stage: impl FnMut(&str),
) -> Result<Value, String> {
    if !program.is_absolute() {
        return Err("Missing packaged helper path".into());
    }
    let program = program.to_owned();
    let (send, receive) = async_channel::bounded(8);
    std::thread::Builder::new()
        .name("mosaic-settings-request".into())
        .spawn(move || {
            let reply = run(&program, &body, |s| {
                let _ = send.send_blocking(Event::Stage(s));
            });
            let _ = send.send_blocking(Event::Finished(reply));
        })
        .map_err(|e| e.to_string())?;
    while let Ok(event) = receive.recv().await {
        match event {
            Event::Stage(s) => stage(&s),
            Event::Finished(reply) => return reply,
        }
    }
    Err("The configuration helper stopped without a reply".into())
}

pub(super) async fn request(body: Value, stage: impl FnMut(&str)) -> Result<Value, String> {
    let path = option_env!("MOSAIC_NIXOS_EDITOR")
        .filter(|p| !p.is_empty())
        .ok_or_else(|| {
            if super::system::english() {
                "The packaged NixOS editor is not installed."
            } else {
                "Редактор NixOS не установлен в этой сборке."
            }
            .to_string()
        })?;
    request_with(Path::new(path), body, stage).await
}

fn run(program: &Path, body: &Value, stage: impl FnMut(String)) -> Result<Value, String> {
    let mut child = Command::new(program)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let result = (|| {
        let mut input = child.stdin.take().ok_or("Missing helper input")?;
        serde_json::to_writer(&mut input, body).map_err(|e| e.to_string())?;
        input.write_all(b"\n").map_err(|e| e.to_string())?;
        drop(input);
        let output = BufReader::new(child.stdout.take().ok_or("Missing helper output")?);
        editor_protocol::read(output, FRAME_LIMIT, stage)
    })();
    // Never force-terminate a switch merely because a UI observer disappeared.
    let status = child.wait().map_err(|e| e.to_string())?;
    let reply = result?;
    if !status.success() {
        return Err(format!("Configuration helper exited: {status}"));
    }
    Ok(reply)
}

pub(super) fn announce(label: &gtk::Label, message: &str) {
    use gtk::prelude::*;
    label.set_text(message);
    if label.is_mapped() {
        label.announce(message, gtk::AccessibleAnnouncementPriority::Medium);
    }
}

pub(super) fn stage(id: &str, en: bool) -> &str {
    match (id, en) {
        ("prepare", false) => "Подготовка снимка исходников…",
        ("prepare", true) => "Preparing the source snapshot…",
        ("validate", false) => "Проверка конфигурации…",
        ("validate", true) => "Validating configuration…",
        ("build", false) => "Сборка поколения NixOS…",
        ("build", true) => "Building the NixOS generation…",
        ("activate", false) => "Активация поколения. Дождитесь завершения.",
        ("activate", true) => "Activating the generation. Wait for completion.",
        _ => id,
    }
}
