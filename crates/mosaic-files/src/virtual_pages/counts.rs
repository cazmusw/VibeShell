//! Count the current surface, not a pending query or a previous visit to the same URI.
use super::*;
use std::{cell::Cell, ops::Deref, rc::Rc};

#[derive(Clone)]
pub(super) struct Surface {
    actions: Actions,
    pub page: Page,
    root: glib::WeakRef<gtk::Box>,
    queued: Rc<Cell<bool>>,
}

impl Deref for Surface {
    type Target = Actions;
    fn deref(&self) -> &Actions {
        &self.actions
    }
}

impl Surface {
    pub fn new(actions: Actions, root: &gtk::Box, page: Page) -> Self {
        let surface = Self {
            actions,
            page,
            root: root.downgrade(),
            queued: Rc::new(Cell::new(false)),
        };
        let s = surface.clone();
        root.connect_map(move |_| s.queue());
        surface
    }

    pub fn track(&self, widget: &impl IsA<gtk::Widget>) {
        widget.add_css_class("files-dashboard-entry");
        let s = self.clone();
        widget.connect_map(move |_| s.queue());
        let s = self.clone();
        widget.connect_unmap(move |_| s.queue());
    }

    fn queue(&self) {
        if self.queued.replace(true) {
            return;
        }
        let s = self.clone();
        glib::idle_add_local_once(move || {
            s.queued.set(false);
            if let Some(root) = s.root.upgrade().filter(|w| w.is_mapped())
                && let Some(tab) = s.tab.upgrade()
            {
                tab.show_dashboard_count(s.page, count(root.upcast_ref()));
            }
        });
    }
}

fn count(w: &gtk::Widget) -> u32 {
    if !w.is_mapped() {
        return 0;
    }
    if w.has_css_class("files-dashboard-entry") {
        return 1;
    }
    let mut total = 0;
    let mut child = w.first_child();
    while let Some(w) = child {
        total += count(&w);
        child = w.next_sibling();
    }
    total
}
