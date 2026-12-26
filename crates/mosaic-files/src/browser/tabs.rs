#[path = "tabs/header.rs"]
mod header;

pub(super) use header::TabChip;

use super::*;

impl Browser {
    pub(super) fn install_tab_switching(self: &Rc<Self>, window: &gtk::ApplicationWindow) {
        let browser = Rc::downgrade(self);
        self.notebook.connect_page_notify(move |_| {
            if let Some(browser) = browser.upgrade() {
                browser.sync_tab_strip();
            }
        });
        let browser = Rc::downgrade(self);
        self.notebook.connect_page_reordered(move |_, _, _| {
            if let Some(browser) = browser.upgrade() {
                browser.sync_tab_strip();
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let browser = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let mods = state
                & (gdk::ModifierType::CONTROL_MASK
                    | gdk::ModifierType::SHIFT_MASK
                    | gdk::ModifierType::ALT_MASK
                    | gdk::ModifierType::SUPER_MASK);
            let ctrl = gdk::ModifierType::CONTROL_MASK;
            let ctrl_shift = ctrl | gdk::ModifierType::SHIFT_MASK;
            let backwards = match key {
                gdk::Key::Tab | gdk::Key::KP_Tab if mods == ctrl => false,
                gdk::Key::Tab | gdk::Key::ISO_Left_Tab if mods == ctrl_shift => true,
                gdk::Key::Page_Up if mods == ctrl => true,
                gdk::Key::Page_Down if mods == ctrl => false,
                _ => return glib::Propagation::Proceed,
            };
            let Some(browser) = browser.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let len = browser.notebook.n_pages();
            let Some(current) = browser.notebook.current_page().filter(|_| len > 1) else {
                return glib::Propagation::Proceed;
            };
            let next = if backwards {
                (current + len - 1) % len
            } else {
                (current + 1) % len
            };
            browser.notebook.set_current_page(Some(next));
            glib::Propagation::Stop
        });
        window.add_controller(keys);
    }

    pub(crate) fn add_tab(self: &Rc<Self>, directory: gio::File) -> Rc<Tab> {
        let tab = Tab::new(&directory, self.clipboard.clone(), Rc::downgrade(self));
        tab.apply_view(None, self.view.get());
        let chip = TabChip::new(self, &tab);
        self.tabs.borrow_mut().push(tab.clone());
        self.tab_strip.append(&chip.widget);
        self.tab_chips.borrow_mut().push(chip);
        let page = self.notebook.append_page(&tab.page, None::<&gtk::Widget>);
        self.notebook.set_current_page(Some(page));
        self.sync_tab_strip();
        tab
    }

    fn sync_tab_strip(&self) {
        let tabs = self.tab_chips.borrow();
        let active = self.notebook.current_page();
        let mut previous = None;
        for index in 0..self.notebook.n_pages() {
            let Some(page) = self.notebook.nth_page(Some(index)) else {
                continue;
            };
            let Some(chip) = tabs.iter().find(|chip| chip.page == page) else {
                continue;
            };
            self.tab_strip.order_after(&chip.widget, previous);
            let selected = active == Some(index);
            chip.set_active(selected);
            if selected {
                self.tab_strip.reveal(&chip.widget);
            }
            previous = Some(&chip.widget);
        }
    }

    pub(crate) fn current_tab(&self) -> Option<Rc<Tab>> {
        let page = self.notebook.nth_page(self.notebook.current_page())?;
        self.tabs
            .borrow()
            .iter()
            .find(|tab| tab.page.upcast_ref::<gtk::Widget>() == &page)
            .cloned()
    }

    pub(super) fn close_tab(&self, tab: &Rc<Tab>) {
        let Some(page) = self.notebook.page_num(&tab.page) else {
            return;
        };
        if self.notebook.n_pages() == 1 {
            if let Some(window) = self.window.upgrade() {
                window.close();
            }
        } else {
            self.remove_page(page);
        }
    }

    fn remove_page(&self, page: u32) {
        if let Some(widget) = self.notebook.nth_page(Some(page)) {
            self.tab_chips.borrow_mut().retain(|chip| {
                if chip.page == widget {
                    self.tab_strip.remove(&chip.widget);
                    false
                } else {
                    true
                }
            });
            self.notebook.remove_page(Some(page));
            self.tabs
                .borrow_mut()
                .retain(|tab| tab.page.upcast_ref::<gtk::Widget>() != &widget);
        }
    }

    fn show_tab_menu(self: &Rc<Self>, tab: &Rc<Tab>, anchor: &gtk::Box, point: gdk::Rectangle) {
        let Some(index) = self.notebook.page_num(&tab.page) else {
            return;
        };
        let count = self.notebook.n_pages();
        let old = self.tab_menu.borrow_mut().take();
        if let Some(old) = old {
            old.popdown();
            unparent_popup(&old);
        }
        let menu = gtk::Box::new(gtk::Orientation::Vertical, 1);
        menu.add_css_class("files-context-actions");
        let popup = gtk::Popover::new();
        popup.add_css_class("files-context-menu");
        popup.set_has_arrow(false);
        popup.set_position(gtk::PositionType::Bottom);
        popup.set_pointing_to(Some(&point));
        popup.set_child(Some(&menu));
        popup.set_parent(anchor);

        for (section_number, items) in [
            &[
                (tr("Переместить влево"), TabAction::MoveLeft, index > 0),
                (
                    tr("Переместить вправо"),
                    TabAction::MoveRight,
                    index + 1 < count,
                ),
            ][..],
            &[
                (tr("Закрыть вкладку"), TabAction::Close, true),
                (
                    tr("Закрыть другие вкладки"),
                    TabAction::CloseOthers,
                    count > 1,
                ),
                (tr("Закрыть вкладки слева"), TabAction::CloseLeft, index > 0),
                (
                    tr("Закрыть вкладки справа"),
                    TabAction::CloseRight,
                    index + 1 < count,
                ),
                (tr("Обновить"), TabAction::Refresh, true),
            ],
        ]
        .into_iter()
        .enumerate()
        {
            if section_number != 0 {
                menu.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            }
            for &(name, action, enabled) in items {
                let button = gtk::Button::with_label(name);
                button.add_css_class("flat");
                button.set_sensitive(enabled);
                if let Some(label) = button.child().and_downcast::<gtk::Label>() {
                    label.set_xalign(0.0);
                }
                let browser = Rc::downgrade(self);
                let target = Rc::downgrade(tab);
                let weak_popup = popup.downgrade();
                button.connect_clicked(move |_| {
                    if let Some(popup) = weak_popup.upgrade() {
                        popup.popdown();
                    }
                    let browser = browser.clone();
                    let target = target.clone();
                    glib::idle_add_local_once(move || {
                        if let (Some(browser), Some(target)) = (browser.upgrade(), target.upgrade())
                        {
                            browser.run_tab_action(&target, action);
                        }
                    });
                });
                menu.append(&button);
            }
        }
        let browser = Rc::downgrade(self);
        popup.connect_closed(move |popup| {
            if let Some(browser) = browser.upgrade() {
                let mut current = browser.tab_menu.borrow_mut();
                if current.as_ref() == Some(popup) {
                    current.take();
                }
            }
            unparent_popup(popup);
        });
        self.tab_menu.replace(Some(popup.clone()));
        popup.popup();
    }

    fn run_tab_action(&self, tab: &Rc<Tab>, action: TabAction) {
        let Some(index) = self.notebook.page_num(&tab.page) else {
            return;
        };
        let count = self.notebook.n_pages();
        let pages = match action {
            TabAction::MoveLeft => {
                if index > 0 {
                    self.notebook.reorder_child(&tab.page, Some(index - 1));
                }
                return;
            }
            TabAction::MoveRight => {
                if index + 1 < count {
                    self.notebook.reorder_child(&tab.page, Some(index + 1));
                }
                return;
            }
            TabAction::Close => return self.close_tab(tab),
            TabAction::Refresh => return tab.command(Command::Refresh),
            TabAction::CloseOthers => 0..count,
            TabAction::CloseLeft => 0..index,
            TabAction::CloseRight => index + 1..count,
        };
        self.notebook.set_current_page(Some(index));
        for page in pages.rev().filter(|page| *page != index) {
            self.remove_page(page);
        }
    }
}
