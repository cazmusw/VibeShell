mod transfer;
pub use transfer::{imported, reset};
mod codec;
mod validation;

pub use codec::{decode, patched};
pub use validation::validate;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub schema_version: u32,
    pub revision: u64,
    pub pins: Vec<String>,
    #[serde(default)]
    pub general: General,
    #[serde(default)]
    pub theme: Theme,
    #[serde(default)]
    pub dock: Dock,
    #[serde(default)]
    pub panel: Panel,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dock_icons: BTreeMap<String, String>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PanelItem {
    Menu,
    Active,
    Status,
    Spacer,
    Tray,
    Clock,
    Settings,
    Wifi,
    Bluetooth,
    Brightness,
    Audio,
    Appearance,
    Dock,
    Temperatures,
    Power,
    Media,
    Notifications,
}
impl PanelItem {
    pub const BUILT_IN: [Self; 7] = [
        Self::Menu,
        Self::Active,
        Self::Status,
        Self::Spacer,
        Self::Tray,
        Self::Clock,
        Self::Settings,
    ];

    pub const SHORTCUTS: [Self; 10] = [
        Self::Wifi,
        Self::Bluetooth,
        Self::Brightness,
        Self::Audio,
        Self::Appearance,
        Self::Dock,
        Self::Temperatures,
        Self::Power,
        Self::Media,
        Self::Notifications,
    ];

    pub fn can_hide(self) -> bool {
        matches!(self, Self::Active | Self::Status | Self::Tray) || Self::SHORTCUTS.contains(&self)
    }
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PanelEdge {
    #[default]
    Top,
    Bottom,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClockFormat {
    #[default]
    WeekdayTime,
    Time24,
    Time12,
    DateTime,
}
impl ClockFormat {
    pub fn pattern(self) -> &'static str {
        match self {
            Self::WeekdayTime => "%a %H:%M",
            Self::Time24 => "%H:%M",
            Self::Time12 => "%I:%M %p",
            Self::DateTime => "%Y-%m-%d %H:%M",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AccentSource {
    #[default]
    System,
    Wallpaper,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Material {
    #[default]
    Solid,
    WallpaperTint,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Density {
    #[default]
    Comfortable,
    Compact,
    Spacious,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct Panel {
    pub edge: PanelEdge,
    pub height: u32,
    pub icon_size: u32,
    pub all_outputs: bool,
    pub background_color: String,
    pub clock_format: ClockFormat,
    pub compact_tray: bool,
    pub transparency_percent: u32,
    pub order: Vec<PanelItem>,
    pub hidden: Vec<PanelItem>,
}

impl Panel {
    pub fn is_visible(&self, item: PanelItem) -> bool {
        self.order.contains(&item) && !self.hidden.contains(&item)
    }
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            transparency_percent: 0,
            compact_tray: true,
            edge: PanelEdge::Top,
            height: 32,
            icon_size: 16,
            all_outputs: true,
            background_color: String::new(),
            clock_format: ClockFormat::default(),
            order: PanelItem::BUILT_IN.to_vec(),
            hidden: Vec::new(),
        }
    }
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    System,
    Ru,
    En,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct General {
    pub shell_gpu: ShellGpu,
    pub language: Language,
    pub reduced_motion: bool,
    pub do_not_disturb: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub borderless_fullscreen_apps: Vec<String>,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ShellGpu {
    #[default]
    Auto,
    Amd,
    Nvidia,
    Intel,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
    System,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SymbolicIconWeight {
    #[default]
    Default,
    Medium,
    Bold,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct Theme {
    pub material: Material,
    pub surface_opacity: u32,
    pub accent_source: AccentSource,
    pub density: Density,
    pub radius: u32,
    pub animation_percent: u32,
    /// Empty selects the desktop accent; explicit colors are validated RGB hex.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub accent: String,
    pub mode: ThemeMode,
    pub symbolic_icon_weight: SymbolicIconWeight,
}
impl Default for Theme {
    fn default() -> Self {
        Self {
            material: Material::Solid,
            surface_opacity: 100,
            accent_source: AccentSource::System,
            density: Density::Comfortable,
            radius: 8,
            animation_percent: 100,
            accent: String::new(),
            mode: ThemeMode::default(),
            symbolic_icon_weight: SymbolicIconWeight::default(),
        }
    }
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DockEdge {
    #[default]
    Bottom,
    Left,
    Right,
}
impl DockEdge {
    pub fn vertical(self) -> bool {
        self != Self::Bottom
    }
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum IconFilter {
    #[default]
    Linear,
    Smooth,
    Nearest,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct Dock {
    pub enabled: bool,
    pub spacing: u32,
    pub padding: u32,
    pub corner_radius: u32,
    pub show_running_indicators: bool,
    pub show_pins: bool,
    pub transparency_percent: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub background_color: String,
    pub edge: DockEdge,
    pub bottom_margin: u32,
    pub window_gap: u32,
    pub icon_size: u32,
    pub icon_visual_percent: u32,
    pub icon_filter: IconFilter,
    pub preferred_output: String,
    pub current_output_only: bool,
    pub all_outputs: bool,
    pub show_utilities: bool,
    pub magnification: bool,
    pub hover: DockHover,
    pub auto_hide: bool,
    pub show_delay_ms: u64,
    pub hide_delay_ms: u64,
    pub minimize_on_click: bool,
}
impl Default for Dock {
    fn default() -> Self {
        Self {
            transparency_percent: 22,
            enabled: true,
            spacing: 0,
            padding: 0,
            corner_radius: 18,
            show_running_indicators: true,
            show_pins: true,
            background_color: String::new(),
            edge: DockEdge::Bottom,
            bottom_margin: 12,
            window_gap: 4,
            icon_size: 52,
            icon_visual_percent: 100,
            icon_filter: IconFilter::Linear,
            preferred_output: String::new(),
            current_output_only: false,
            all_outputs: false,
            show_utilities: false,
            magnification: true,
            hover: DockHover::default(),
            auto_hide: false,
            show_delay_ms: 150,
            hide_delay_ms: 700,
            minimize_on_click: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HoverEasing {
    Linear,
    #[default]
    EaseOut,
    EaseInOut,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct DockHover {
    pub zoom_percent: u32,
    pub radius_percent: u32,
    pub background_percent: u32,
    pub grow_ms: u32,
    pub shrink_ms: u32,
    pub easing: HoverEasing,
    pub hold_to_bottom_edge: bool,
    pub cards_enabled: bool,
    pub cards_show_delay_ms: u32,
    pub cards_hide_delay_ms: u32,
}

impl Default for DockHover {
    fn default() -> Self {
        Self {
            zoom_percent: 90,
            radius_percent: 77,
            background_percent: 0,
            grow_ms: 200,
            shrink_ms: 200,
            easing: HoverEasing::EaseOut,
            hold_to_bottom_edge: false,
            cards_enabled: true,
            cards_show_delay_ms: 0,
            cards_hide_delay_ms: 240,
        }
    }
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: 2,
            revision: 0,
            pins: vec!["firefox.desktop".into(), "org.xfce.Thunar.desktop".into()],
            general: General::default(),
            theme: Theme::default(),
            dock: Dock::default(),
            panel: Panel::default(),
            dock_icons: BTreeMap::new(),
        }
    }
}
