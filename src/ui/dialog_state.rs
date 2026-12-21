use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DialogKind {
    Launcher,
    Settings,
    ControlCenter,
    Wifi,
    Bluetooth,
    Brightness,
    Temperatures,
    Power,
    Audio,
    Media,
    Notifications,
    EmptyTrash,
}
impl DialogKind {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Launcher => "launcher",
            Self::Settings => "settings",
            Self::ControlCenter => "control-center",
            Self::Wifi => "wifi",
            Self::Bluetooth => "bluetooth",
            Self::Brightness => "brightness",
            Self::Temperatures => "temperatures",
            Self::Power => "power",
            Self::Audio => "audio",
            Self::Media => "media",
            Self::Notifications => "notifications",
            Self::EmptyTrash => "empty-trash",
        }
    }
}
pub(super) struct ShellDialog {
    pub(super) kind: DialogKind,
    pub(super) monitor: gdk::Monitor,
    pub(super) window: gtk::ApplicationWindow,
}
