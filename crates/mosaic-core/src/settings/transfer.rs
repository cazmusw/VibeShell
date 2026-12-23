use super::{Settings, decode, validate};
use std::io;
/// Replace editable values only; revision belongs to the running settings authority.
pub fn imported(current: &Settings, text: &str) -> io::Result<Settings> {
    if text.len() > 65_536 {
        return Err(io::Error::other("configuration exceeds 64 KiB"));
    }
    let mut next = decode(text)?;
    next.revision = current.revision;
    validate(&next)?;
    Ok(next)
}
/// Reset one named category without affecting other categories or the revision.
pub fn reset(current: &Settings, scope: &str) -> io::Result<Settings> {
    let d = Settings::default();
    let mut next = current.clone();
    match scope {
        "all" => next = d,
        "general" => next.general = d.general,
        "theme" => next.theme = d.theme,
        "dock" => next.dock = d.dock,
        "panel" => next.panel = d.panel,
        "pins" => next.pins = d.pins,
        "dock_icons" => next.dock_icons = d.dock_icons,
        _ => return Err(io::Error::other("unknown settings category")),
    }
    next.revision = current.revision;
    Ok(next)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transfer_keeps_revision_and_resets_only_requested_values() {
        let mut current = Settings {
            revision: 42,
            ..Settings::default()
        };
        current.dock.auto_hide = true;
        current.theme.accent = "#11AB99".into();
        let scoped = reset(&current, "theme").unwrap();
        assert!(scoped.theme.accent.is_empty());
        assert!(scoped.dock.auto_hide);
        assert!(reset(&current, "typo").is_err());
        assert!(super::super::patched(&current, "theme.accent='not-css'").is_err());
        let next = imported(
            &current,
            "schema_version=1\nrevision=7\npins=['one.desktop']",
        )
        .unwrap();
        assert_eq!(next.revision, 42);
        assert_eq!(next.pins, ["one.desktop"]);
    }
}
