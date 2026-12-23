use super::*;

pub(super) struct OutputViews {
    pub(super) panels: RefCell<Vec<crate::panel::Panel>>,
    pub(super) primary: RefCell<Rc<DockView>>,
    pub(super) additional: RefCell<Vec<Rc<DockView>>>,
}

#[derive(Default)]
pub(super) struct ThermalView {
    pub(super) timer: RefCell<Option<glib::SourceId>>,
    pub(super) pending: Cell<bool>,
    pub(super) snapshot: RefCell<Option<Temperatures>>,
}
