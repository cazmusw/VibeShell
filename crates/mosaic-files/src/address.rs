use crate::filesystem::{display_location, location_components};
use crate::locale::tr;
use gtk::{gdk, gio, glib, pango, prelude::*};

#[path = "address_folders.rs"]
mod folders;

pub struct AddressBar {
    pub widget: gtk::Box,
    pub entry: gtk::Entry,
    pub edit: gtk::Button,
    stack: gtk::Stack,
    location_icon: gtk::Image,
    show_hidden: std::rc::Rc<std::cell::Cell<bool>>,
    scroller: gtk::ScrolledWindow,
    trail: gtk::Box,
    ancestors: gtk::Box,
    current: gtk::Box,
}

impl AddressBar {
    pub fn new() -> Self {
        let widget = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        widget.add_css_class("files-address");
        widget.set_hexpand(true);
        let location_icon = gtk::Image::from_icon_name("folder-symbolic");
        location_icon.set_pixel_size(16);
        location_icon.add_css_class("files-location-icon");
        let edit =
            crate::tab::icon_button("document-edit-symbolic", tr("Редактировать путь (Ctrl+L)"));
        edit.add_css_class("flat");
        edit.set_child(Some(&location_icon));
        widget.append(&edit);
        let stack = gtk::Stack::new();
        stack.set_hexpand(true);
        stack.set_hhomogeneous(false);
        stack.set_vhomogeneous(false);
        let trail = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let ancestors = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let viewport = gtk::Viewport::builder()
            .hscroll_policy(gtk::ScrollablePolicy::Natural)
            .child(&ancestors)
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_width(true)
            .child(&viewport)
            .build();
        let current = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        trail.append(&scroller);
        trail.append(&current);
        stack.add_named(&trail, Some("segments"));

        let entry = gtk::Entry::builder()
            .placeholder_text(tr("Путь к папке"))
            .width_chars(2)
            .hexpand(true)
            .build();
        entry.update_property(&[gtk::accessible::Property::Label(tr("Путь к папке"))]);
        stack.add_named(&entry, Some("text"));
        let field = widget.downgrade();
        stack.connect_visible_child_name_notify(move |stack| {
            if let Some(field) = field.upgrade() {
                if stack.visible_child_name().as_deref() == Some("text") {
                    field.add_css_class("files-address-editing");
                } else {
                    field.remove_css_class("files-address-editing");
                }
            }
        });
        widget.append(&stack);

        let keys = gtk::EventControllerKey::new();
        let weak_stack = stack.downgrade();
        let edit_focus = edit.downgrade();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape
                && let Some(stack) = weak_stack.upgrade()
            {
                stack.set_visible_child_name("segments");
                if let Some(edit) = edit_focus.upgrade() {
                    edit.grab_focus();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        entry.add_controller(keys);
        let focus = gtk::EventControllerFocus::new();
        let weak_stack = stack.downgrade();
        focus.connect_leave(move |_| {
            if let Some(stack) = weak_stack.upgrade() {
                stack.set_visible_child_name("segments");
            }
        });
        entry.add_controller(focus);
        Self {
            widget,
            entry,
            edit,
            stack,
            location_icon,
            show_hidden: Default::default(),
            scroller,
            trail,
            ancestors,
            current,
        }
    }

    pub fn begin(&self, file: &gio::File) {
        if crate::virtual_pages::Page::from_uri(file.uri().as_str()).is_some() {
            self.entry.set_text("");
        } else {
            self.entry.set_text(&file.parse_name());
        }
        self.stack.set_visible_child_name("text");
        self.entry.grab_focus();
        self.entry.select_region(0, -1);
    }

    pub fn set_show_hidden(&self, hidden: bool) {
        self.show_hidden.set(hidden);
    }

    pub fn finish(&self) {
        self.stack.set_visible_child_name("segments");
    }

    pub fn connect_edit_blank(&self, edit: impl Fn() + 'static) {
        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        click.connect_released(move |gesture, _, x, y| {
            let Some(widget) = gesture.widget() else {
                return;
            };
            if widget
                .pick(x, y, gtk::PickFlags::DEFAULT)
                .is_some_and(|target| {
                    target.is::<gtk::Button>()
                        || target.ancestor(gtk::Button::static_type()).is_some()
                        || target.is::<gtk::MenuButton>()
                        || target.ancestor(gtk::MenuButton::static_type()).is_some()
                })
            {
                return;
            }
            edit();
        });
        self.trail.add_controller(click);
    }

    pub fn update(
        &self,
        file: &gio::File,
        navigate: impl Fn(&gio::File) + Clone + 'static,
        bind_drop: impl Fn(&gtk::Button, &gio::File) + Clone + 'static,
    ) {
        for row in [&self.ancestors, &self.current] {
            while let Some(child) = row.first_child() {
                row.remove(&child);
            }
        }
        let page = crate::virtual_pages::Page::from_uri(file.uri().as_str());
        let icon = match &page {
            Some(crate::virtual_pages::Page::Home) => "go-home-symbolic",
            Some(crate::virtual_pages::Page::Computer) => "computer-symbolic",
            None if file.has_uri_scheme("trash") => "user-trash-symbolic",
            None if file.has_uri_scheme("admin") => "changes-prevent-symbolic",
            None if file.path().as_deref() == Some(glib::home_dir().as_path()) => {
                "user-home-symbolic"
            }
            None if !file.is_native() => "folder-remote-symbolic",
            None if file.parent().is_none() => "drive-harddisk-symbolic",
            None => "folder-symbolic",
        };
        self.location_icon.set_icon_name(Some(icon));
        if let Some(page) = page {
            let label = gtk::Label::new(Some(page.title()));
            label.add_css_class("current-segment");
            label.set_ellipsize(pango::EllipsizeMode::Middle);
            self.scroller.set_visible(false);
            let arrow = gtk::Image::from_icon_name("go-next-symbolic");
            arrow.set_pixel_size(10);
            arrow.set_margin_end(6);
            self.current.append(&arrow);
            self.current.append(&label);
            self.widget.set_tooltip_text(Some(page.title()));
            return;
        }
        self.widget.set_tooltip_text(Some(&file.parse_name()));
        let components = location_components(file);
        self.scroller.set_visible(components.len() > 1);
        let tail = components.len().saturating_sub(2);
        for (index, component) in components.iter().enumerate() {
            if components.len() > 4 && (1..tail).contains(&index) {
                if index == 1 {
                    self.ancestors.append(&folders::ancestors(
                        &components[1..tail],
                        navigate.clone(),
                        bind_drop.clone(),
                    ));
                }
                continue;
            }
            let is_current = component.equal(file);
            let row = if is_current {
                &self.current
            } else {
                &self.ancestors
            };
            let name = display_location(component);
            let label = gtk::Label::new(Some(&name));
            label.set_max_width_chars(if is_current { 19 } else { 20 });
            if is_current {
                label.set_width_chars(6);
            }
            label.set_ellipsize(pango::EllipsizeMode::Middle);
            let button = gtk::Button::builder().child(&label).build();
            button.add_css_class("flat");
            button.set_tooltip_text(Some(&component.parse_name()));
            if component.equal(file) {
                button.add_css_class("current-segment");
            }
            bind_drop(&button, component);
            let target = component.clone();
            let open = navigate.clone();
            button.connect_clicked(move |_| open(&target));
            row.append(&button);
            row.append(&folders::button(
                component,
                self.show_hidden.clone(),
                navigate.clone(),
                bind_drop.clone(),
            ));
        }
        let first_frame = std::cell::Cell::new(true);
        self.scroller.add_tick_callback(move |scroller, _| {
            if first_frame.replace(false) {
                return glib::ControlFlow::Continue;
            }
            let horizontal = scroller.hadjustment();
            horizontal.set_value(horizontal.upper() - horizontal.page_size());
            glib::ControlFlow::Break
        });
    }
}
