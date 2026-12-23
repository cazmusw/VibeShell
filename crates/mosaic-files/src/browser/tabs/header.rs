use super::*;

pub(in crate::browser) struct TabChip {
    pub(super) page: gtk::Widget,
    pub(super) widget: gtk::Box,
    open: gtk::Button,
}

struct TabDrag(Weak<Tab>);

impl TabChip {
    pub(super) fn new(browser: &Rc<Browser>, tab: &Rc<Tab>) -> Self {
        let widget = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        widget.add_css_class("files-tab");
        widget.set_width_request(238);
        widget.set_valign(gtk::Align::End);
        let open = gtk::Button::builder()
            .accessible_role(gtk::AccessibleRole::Tab)
            .build();
        open.set_hexpand(true);
        open.add_css_class("flat");
        open.add_css_class("files-tab-open");
        let caption = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let icon = gtk::Image::new();
        icon.set_pixel_size(16);
        caption.append(&icon);
        tab.title.set_hexpand(true);
        tab.title.set_xalign(0.0);
        caption.append(&tab.title);
        open.set_child(Some(&caption));
        widget.append(&open);
        apply_identity(tab, &icon, &open, &widget);
        {
            let owner = Rc::downgrade(tab);
            let icon = icon.downgrade();
            let open = open.downgrade();
            let widget = widget.downgrade();
            tab.title.connect_label_notify(move |_| {
                if let (Some(tab), Some(icon), Some(open), Some(widget)) = (
                    owner.upgrade(),
                    icon.upgrade(),
                    open.upgrade(),
                    widget.upgrade(),
                ) {
                    apply_identity(&tab, &icon, &open, &widget);
                }
            });
        }
        let close =
            crate::live_labels::icon_button("window-close-symbolic", "Закрыть вкладку (Ctrl+W)");
        close.set_child(Some(&crate::chrome_icons::mark("window-close-symbolic")));
        close.set_valign(gtk::Align::Center);
        close.add_css_class("flat");
        close.add_css_class("files-tab-close");
        widget.append(&close);

        {
            let owner = Rc::downgrade(browser);
            let page = tab.page.downgrade();
            open.connect_clicked(move |_| {
                if let (Some(browser), Some(page)) = (owner.upgrade(), page.upgrade())
                    && let Some(index) = browser.notebook.page_num(&page)
                {
                    browser.notebook.set_current_page(Some(index));
                }
            });
        }
        {
            let owner = Rc::downgrade(browser);
            let tab = Rc::downgrade(tab);
            close.connect_clicked(move |_| {
                if let (Some(browser), Some(tab)) = (owner.upgrade(), tab.upgrade()) {
                    browser.close_tab(&tab);
                }
            });
        }
        bind_context(browser, tab, &widget);
        bind_drag(browser, tab, &open, &widget);
        Self {
            page: tab.page.clone().upcast(),
            widget,
            open,
        }
    }

    pub(super) fn set_active(&self, active: bool) {
        if active {
            self.widget.add_css_class("files-tab-active");
        } else {
            self.widget.remove_css_class("files-tab-active");
        }
        self.open
            .update_state(&[gtk::accessible::State::Selected(Some(active))]);
    }
}

fn apply_identity(tab: &Tab, icon: &gtk::Image, open: &gtk::Button, widget: &gtk::Box) {
    let directory = tab.directory();
    let uri = directory.uri();
    let name = match uri.as_str() {
        "mosaic-files:///home" => "go-home",
        "mosaic-files:///computer" => "computer-symbolic",
        _ if directory.has_uri_scheme("trash") => "user-trash-symbolic",
        _ if directory.path().is_none() => "folder-remote-symbolic",
        _ if directory.parent().is_none() => "drive-harddisk-symbolic",
        _ if directory.equal(&home()) => "user-home-symbolic",
        _ => "folder-symbolic",
    };
    icon.set_from_gicon(&crate::explorer_icons::gicon(name));
    open.update_property(&[gtk::accessible::Property::Label(tab.title.text().as_str())]);
    widget.set_tooltip_text(Some(directory.parse_name().as_str()));
}

fn bind_context(browser: &Rc<Browser>, tab: &Rc<Tab>, widget: &gtk::Box) {
    let owner = Rc::downgrade(browser);
    let tab = Rc::downgrade(tab);
    let anchor = widget.downgrade();
    let show = move |x, y| {
        if let (Some(browser), Some(tab), Some(anchor)) =
            (owner.upgrade(), tab.upgrade(), anchor.upgrade())
        {
            browser.show_tab_menu(&tab, &anchor, gdk::Rectangle::new(x, y, 1, 1));
        }
    };
    let click = gtk::GestureClick::new();
    click.set_button(gdk::BUTTON_SECONDARY);
    click.set_propagation_phase(gtk::PropagationPhase::Capture);
    let pointer = show.clone();
    click.connect_pressed(move |gesture, _, x, y| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        pointer(x as i32, y as i32);
    });
    widget.add_controller(click);
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, key, _, state| {
        if key == gdk::Key::Menu
            || (key == gdk::Key::F10 && state.contains(gdk::ModifierType::SHIFT_MASK))
        {
            show(8, 24);
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    widget.add_controller(keys);
}

fn bind_drag(browser: &Rc<Browser>, tab: &Rc<Tab>, open: &gtk::Button, widget: &gtk::Box) {
    let drag = gtk::DragSource::new();
    drag.set_actions(gdk::DragAction::MOVE);
    let source = Rc::downgrade(tab);
    drag.connect_prepare(move |_, _, _| {
        source.upgrade()?;
        let data = glib::BoxedAnyObject::new(TabDrag(source.clone()));
        Some(gdk::ContentProvider::for_value(&data.to_value()))
    });
    open.add_controller(drag);
    let drop = gtk::DropTarget::new(glib::BoxedAnyObject::static_type(), gdk::DragAction::MOVE);
    let owner = Rc::downgrade(browser);
    let target = Rc::downgrade(tab);
    drop.connect_drop(move |_, value, _, _| {
        let (Some(browser), Some(target), Ok(data)) = (
            owner.upgrade(),
            target.upgrade(),
            value.get::<glib::BoxedAnyObject>(),
        ) else {
            return false;
        };
        let Ok(payload) = data.try_borrow::<TabDrag>() else {
            return false;
        };
        let Some(source) = payload.0.upgrade() else {
            return false;
        };
        let (Some(from), Some(to)) = (
            browser.notebook.page_num(&source.page),
            browser.notebook.page_num(&target.page),
        ) else {
            return false;
        };
        if from != to {
            browser.notebook.reorder_child(&source.page, Some(to));
        }
        true
    });
    widget.add_controller(drop);
}
