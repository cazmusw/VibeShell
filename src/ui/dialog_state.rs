use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DialogKind {
    Launcher,
    Notifications,
    EmptyTrash,
}
impl DialogKind {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Launcher => "launcher",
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
