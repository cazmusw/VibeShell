use super::*;

pub(super) struct Preferences {
    pub(super) window: gtk::ApplicationWindow,
    pub(super) pages: gtk::Stack,
    pub(super) appearance: Appearance,
    pub(super) dock_edge: gtk::DropDown,
    pub(super) preferred: gtk::Entry,
    pub(super) current_output_only: gtk::Switch,
    pub(super) all_outputs: gtk::Switch,
    pub(super) show_utilities: gtk::Switch,
    pub(super) auto_hide: gtk::Switch,
    pub(super) magnification: gtk::Switch,
    pub(super) hover_values: [gtk::SpinButton; HOVER_VALUES.len()],
    pub(super) hover_easing: gtk::DropDown,
    pub(super) hover_cards: gtk::Switch,
    pub(super) minimize: gtk::Switch,
    pub(super) size: gtk::SpinButton,
    pub(super) visual_size: gtk::SpinButton,
    pub(super) icon_filter: gtk::DropDown,
    pub(super) show_delay: gtk::SpinButton,
    pub(super) hide_delay: gtk::SpinButton,
    pub(super) panel_transparency: gtk::SpinButton,
    pub(super) dock_transparency: gtk::SpinButton,
    pub(super) dock_color: gtk::ColorDialogButton,
    pub(super) reset_dock_color: gtk::Button,
    pub(super) panel: LayoutEditor,
    pub(super) error: gtk::Label,
}

pub(super) const HOVER_VALUES: [(&str, &str, f64, f64, f64); 7] = [
    (
        "Увеличение значков, %",
        "dock.hover.zoom_percent",
        0.,
        100.,
        5.,
    ),
    (
        "Радиус влияния, % размера значка",
        "dock.hover.radius_percent",
        25.,
        200.,
        5.,
    ),
    (
        "Расширение фона, %",
        "dock.hover.background_percent",
        0.,
        25.,
        1.,
    ),
    (
        "Длительность увеличения, мс",
        "dock.hover.grow_ms",
        0.,
        1_000.,
        25.,
    ),
    (
        "Длительность возврата, мс",
        "dock.hover.shrink_ms",
        0.,
        1_000.,
        25.,
    ),
    (
        "Задержка открытия карточек, мс",
        "dock.hover.cards_show_delay_ms",
        0.,
        2_000.,
        50.,
    ),
    (
        "Задержка закрытия карточек, мс",
        "dock.hover.cards_hide_delay_ms",
        0.,
        2_000.,
        50.,
    ),
];

pub(super) const SYMBOLIC_WEIGHTS: [(SymbolicIconWeight, &str, &str); 3] = [
    (SymbolicIconWeight::Default, "default", "Из темы"),
    (SymbolicIconWeight::Medium, "medium", "Толще"),
    (SymbolicIconWeight::Bold, "bold", "Максимальная"),
];

pub(super) const ICON_FILTERS: [(IconFilter, &str, &str); 3] = [
    (IconFilter::Linear, "linear", "Обычная"),
    (IconFilter::Smooth, "smooth", "Сглаженная"),
    (IconFilter::Nearest, "nearest", "Пиксельная"),
];

pub(super) const HOVER_EASINGS: [(settings::HoverEasing, &str, &str); 3] = [
    (settings::HoverEasing::Linear, "linear", "Линейная"),
    (
        settings::HoverEasing::EaseOut,
        "ease_out",
        "Замедление к концу",
    ),
    (
        settings::HoverEasing::EaseInOut,
        "ease_in_out",
        "Плавное начало и конец",
    ),
];
#[derive(Clone, Copy)]
pub(super) enum PreferencesSection {
    General,
    Appearance,
    Dock,
}
impl PreferencesSection {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Dock => "dock",
        }
    }
}
pub(super) struct Appearance {
    pub(super) theme: gtk::DropDown,
    pub(super) symbolic_weight: gtk::DropDown,
    pub(super) reduced: gtk::Switch,
}
impl Appearance {
    pub(super) fn sync(&self, settings: &Settings) {
        self.theme.set_selected(match settings.theme.mode {
            ThemeMode::Dark => 0,
            ThemeMode::Light => 1,
            ThemeMode::System => 2,
        });
        self.symbolic_weight.set_selected(
            SYMBOLIC_WEIGHTS
                .iter()
                .position(|(weight, _, _)| *weight == settings.theme.symbolic_icon_weight)
                .unwrap_or(0) as u32,
        );
        self.reduced.set_active(settings.general.reduced_motion);
    }
}
pub(super) struct QuickAppearance {
    pub(super) popup: gtk::Popover,
    pub(super) monitor: gdk::Monitor,
    pub(super) appearance: Appearance,
    pub(super) controls: gtk::Box,
    pub(super) quiet: gtk::ToggleButton,
    pub(super) managed_note: gtk::Label,
    pub(super) error: gtk::Label,
    pub(super) _audio: Rc<crate::audio_ui::AudioPane>,
    pub(super) _brightness: Rc<crate::brightness_ui::BrightnessPane>,
    pub(super) _media: Rc<crate::media_ui::MediaPane>,
}
pub(super) struct NotificationPreferences {
    pub(super) quiet: gtk::CheckButton,
    pub(super) managed_note: gtk::Label,
    pub(super) error: gtk::Label,
}
