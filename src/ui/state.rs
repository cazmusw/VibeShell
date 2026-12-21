use super::*;

pub(super) struct OutputViews {
    pub(super) panels: RefCell<Vec<crate::panel::Panel>>,
    pub(super) primary: RefCell<Rc<DockView>>,
    pub(super) additional: RefCell<Vec<Rc<DockView>>>,
}

#[derive(Default)]
pub(super) struct DevicePanes {
    pub(super) wifi: RefCell<Option<Rc<crate::network_ui::WifiPane>>>,
    pub(super) bluetooth: RefCell<Option<Rc<crate::bluetooth_ui::BluetoothPane>>>,
    pub(super) brightness: RefCell<Option<Rc<crate::brightness_ui::BrightnessPane>>>,
    pub(super) power: RefCell<Option<Rc<crate::power_ui::PowerPane>>>,
    pub(super) audio: RefCell<Option<Rc<crate::audio_ui::AudioPane>>>,
    pub(super) media: RefCell<Option<Rc<crate::media_ui::MediaPane>>>,
}

#[derive(Default)]
pub(super) struct ThermalView {
    pub(super) pane: RefCell<Option<gtk::Box>>,
    pub(super) timer: RefCell<Option<glib::SourceId>>,
    pub(super) pending: Cell<bool>,
    pub(super) snapshot: RefCell<Option<Temperatures>>,
    pub(super) history: RefCell<std::collections::VecDeque<Option<i32>>>,
}
