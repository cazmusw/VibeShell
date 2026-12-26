//! Shared navigation contract for shell entry points and the native Settings application.
mod format;
pub(crate) mod level_preview;
use crate::settings::PanelItem;
pub(crate) use format::device_format;
use gtk::prelude::*;
use std::any::Any;

thread_local! {static ACTIVE_LANGUAGE:std::cell::Cell<Option<bool>>=const{std::cell::Cell::new(None)};}
/// The host already resolved the typed setting, legacy fallback and system language.
pub fn set_language(english: bool) {
    ACTIVE_LANGUAGE.set(Some(english));
}
pub(crate) fn t<'a>(ru: &'a str, en: &'a str) -> &'a str {
    let english = ACTIVE_LANGUAGE
        .get()
        .or_else(mosaic_design::language_override)
        .unwrap_or_else(|| {
            ["MOSAIC_SETTINGS_LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
                .into_iter()
                .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
                .is_some_and(|s| {
                    let v = s.to_ascii_lowercase();
                    !v.starts_with("ru") && v != "c" && !v.starts_with("c.") && v != "posix"
                })
        });
    if english { en } else { ru }
}
pub fn canonical(page: &str) -> &str {
    match page {
        "" | "general" => "home",
        "settings" => "home",
        "appearance" => "theme",
        "wallpaper-editor" | "wallpapers" => "wallpaper",
        "panel-editor" => "panel",
        "audio-editor" => "audio",
        "networking" => "network",
        other => other,
    }
}
pub fn panel_route(item: PanelItem) -> Option<&'static str> {
    Some(match item {
        PanelItem::Settings => "home",
        PanelItem::Clock => "control-center",
        PanelItem::Wifi => "wifi",
        PanelItem::Bluetooth => "bluetooth",
        PanelItem::Brightness => "brightness",
        PanelItem::Temperatures => "temperatures",
        PanelItem::Power => "power",
        PanelItem::Audio => "audio",
        PanelItem::Media => "media",
        PanelItem::Appearance => "theme",
        PanelItem::Dock => "dock",
        _ => return None,
    })
}
/// Strong ownership of the provider ends as soon as the user leaves this page.
pub struct DevicePage {
    pub widget: gtk::Box,
    _controller: Box<dyn Any>,
}
pub fn page(id: &str) -> Option<DevicePage> {
    let widget = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let provider: Box<dyn Any> = match id {
        "wifi" => {
            let p = crate::network_ui::WifiPane::new();
            widget.append(p.widget());
            Box::new(p)
        }
        "bluetooth" => {
            let p = crate::bluetooth_ui::BluetoothPane::new();
            widget.append(&p.widget);
            Box::new(p)
        }
        "audio" => {
            let p = crate::audio_ui::AudioPane::new();
            widget.append(p.widget());
            widget.append(&p.level_preview());
            Box::new(p)
        }
        "brightness" => {
            let p = crate::brightness_ui::BrightnessPane::new();
            widget.append(&p.widget);
            widget.append(&p.level_preview());
            Box::new(p)
        }
        "media" => {
            let p = crate::media_ui::MediaPane::new();
            widget.append(&p.widget);
            Box::new(p)
        }
        "power" => {
            let p = crate::power_ui::PowerPane::new();
            widget.append(&p.widget);
            crate::session_actions::attach(&widget, crate::doctor::socket_path().ok());
            Box::new(p)
        }
        _ => return None,
    };
    Some(DevicePage {
        widget,
        _controller: provider,
    })
}
pub async fn lock() -> Result<(), &'static str> {
    crate::session_actions::quick_lock().await
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aliases_target_native_pages() {
        for (from, to) in [
            ("wallpaper-editor", "wallpaper"),
            ("panel-editor", "panel"),
            ("audio-editor", "audio"),
            ("general", "home"),
        ] {
            assert_eq!(canonical(from), to);
        }
        assert_eq!(panel_route(PanelItem::Bluetooth), Some("bluetooth"));
        assert_eq!(panel_route(PanelItem::Menu), None);
    }
}
