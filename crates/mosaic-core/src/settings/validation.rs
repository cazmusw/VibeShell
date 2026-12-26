use super::{PanelItem, Settings};
use std::io;

pub fn validate(s: &Settings) -> io::Result<()> {
    if s.schema_version != 2
        || s.pins.len() > 256
        || s.pins.iter().any(|p| {
            p.len() > 256
                || !p.ends_with(".desktop")
                || p.contains('/')
                || p.chars().any(char::is_control)
        })
    {
        return Err(io::Error::other("unsupported schema or invalid pins"));
    }
    if s.dock_icons.len() > 128
        || s.dock_icons.iter().any(|(key, asset)| {
            !crate::dock_icons::valid_key(key) || !crate::dock_icons::valid_asset(asset)
        })
    {
        return Err(io::Error::other("invalid Dock icon overrides"));
    }
    if s.dock.preferred_output.len() > 256 || s.dock.preferred_output.chars().any(char::is_control)
    {
        return Err(io::Error::other("invalid preferred output"));
    }
    let borderless_apps = &s.general.borderless_fullscreen_apps;
    if borderless_apps.len() > 128
        || borderless_apps.iter().enumerate().any(|(index, id)| {
            id.is_empty()
                || id.chars().count() > 256
                || id.trim() != id
                || id.chars().any(char::is_control)
                || borderless_apps[..index].contains(id)
        })
    {
        return Err(io::Error::other(
            "invalid borderless fullscreen application IDs",
        ));
    }
    if s.panel.transparency_percent > 100 || s.dock.transparency_percent > 100 {
        return Err(io::Error::other(
            "background transparency must be between 0 and 100",
        ));
    }
    let accent = s.theme.accent.as_bytes();
    if !(accent.is_empty()
        || (accent.len() == 7
            && accent[0] == b'#'
            && accent[1..].iter().all(u8::is_ascii_hexdigit)))
    {
        return Err(io::Error::other("theme accent must be empty or #RRGGBB"));
    }
    for color in [&s.dock.background_color, &s.panel.background_color] {
        let color = color.as_bytes();
        let valid_color = color.is_empty()
            || (color.len() == 7
                && color[0] == b'#'
                && color[1..].iter().all(u8::is_ascii_hexdigit));
        if !valid_color {
            return Err(io::Error::other("surface color must be empty or #RRGGBB"));
        }
    }
    if s.dock.bottom_margin > 24
        || s.dock.window_gap > 48
        || s.dock.spacing > 24
        || s.dock.padding > 24
        || s.dock.corner_radius > 32
        || !(24..=72).contains(&s.panel.height)
        || !(12..=36).contains(&s.panel.icon_size)
        || !(88..=100).contains(&s.theme.surface_opacity)
        || s.theme.radius > 24
        || !(50..=200).contains(&s.theme.animation_percent)
    {
        return Err(io::Error::other("layout geometry or motion range"));
    }
    if !(32..=80).contains(&s.dock.icon_size)
        || !(50..=100).contains(&s.dock.icon_visual_percent)
        || s.dock.show_delay_ms > 2000
        || !(100..=5000).contains(&s.dock.hide_delay_ms)
    {
        return Err(io::Error::other("dock value out of range"));
    }
    let hover = &s.dock.hover;
    if hover.zoom_percent > 100
        || !(25..=200).contains(&hover.radius_percent)
        || hover.background_percent > 25
        || hover.grow_ms > 1_000
        || hover.shrink_ms > 1_000
        || hover.cards_show_delay_ms > 2_000
        || hover.cards_hide_delay_ms > 2_000
    {
        return Err(io::Error::other("dock hover value out of range"));
    }
    if PanelItem::BUILT_IN
        .iter()
        .any(|item| !s.panel.order.contains(item))
        || s.panel
            .order
            .iter()
            .enumerate()
            .any(|(i, item)| s.panel.order[..i].contains(item))
        || s.panel
            .hidden
            .iter()
            .enumerate()
            .any(|(i, item)| !item.can_hide() || s.panel.hidden[..i].contains(item))
    {
        return Err(io::Error::other("invalid panel layout"));
    }
    Ok(())
}
