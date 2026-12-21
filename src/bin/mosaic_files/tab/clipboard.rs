use super::*;

#[derive(Default)]
pub struct Clipboard {
    watch: RefCell<Option<(gdk::Clipboard, glib::SignalHandlerId)>>,
    pub(super) busy: Cell<bool>,
    pub(super) tabs: RefCell<Vec<Weak<Tab>>>,
}

impl Clipboard {
    pub fn watch(self: &Rc<Self>, clipboard: gdk::Clipboard) {
        let weak = Rc::downgrade(self);
        let handler = clipboard.connect_changed(move |_| {
            if let Some(clipboard) = weak.upgrade() {
                clipboard.sync();
            }
        });
        self.watch.replace(Some((clipboard, handler)));
    }

    pub(super) fn tabs(&self) -> Vec<Rc<Tab>> {
        let mut tabs = self.tabs.borrow_mut();
        tabs.retain(|tab| tab.strong_count() > 0);
        tabs.iter().filter_map(Weak::upgrade).collect()
    }

    pub(super) fn sync(&self) {
        for tab in self.tabs() {
            tab.update_controls();
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        if let Some((clipboard, handler)) = self.watch.get_mut().take() {
            clipboard.disconnect(handler);
        }
    }
}
