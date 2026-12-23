use crate::{
    explorer_icons,
    filesystem::{FileEntry, display_location, permission_label},
    locale::tr,
    virtual_pages::Page,
};
use gtk::{gio, glib, pango, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

type Selected = Rc<RefCell<Option<glib::BoxedAnyObject>>>;

#[derive(Clone)]
pub(super) struct Visibility {
    panel: glib::WeakRef<gtk::ScrolledWindow>,
}
impl Visibility {
    pub(super) fn set_layout(&self, visible: bool) {
        if let Some(panel) = self.panel.upgrade() {
            panel.set_visible(visible);
        }
    }
}

fn preview_selected(icon: &gtk::Image, selected: &Selected) {
    if let Some(row) = selected.borrow().as_ref() {
        let weak = Rc::downgrade(selected);
        crate::photos::preview(row, icon, move |row| {
            weak.upgrade()
                .is_some_and(|s| s.borrow().as_ref() == Some(row))
        });
    }
}

// One-character minimum lets unbroken filenames, mount paths and translated
// property names reflow inside the chosen pane width rather than widening it.
fn wrapping(role: gtk::AccessibleRole) -> gtk::Label {
    gtk::Label::builder()
        .accessible_role(role)
        .wrap(true)
        .wrap_mode(pango::WrapMode::WordChar)
        .width_chars(1)
        .xalign(0.0)
        .hexpand(true)
        .build()
}

fn counted(name: &str, count: Option<u32>) -> String {
    count.map_or_else(
        || name.to_owned(),
        |n| format!("{name} ({}: {n})", tr("элементов")),
    )
}

pub struct Inspector {
    pub panel: gtk::ScrolledWindow,
    icon: gtk::Image,
    title: gtk::Label,
    callout: gtk::Box,
    hint: gtk::Label,
    properties: gtk::Grid,
    kind: gtk::Label,
    location: gtk::Label,
    size: gtk::Label,
    modified: gtk::Label,
    permissions: gtk::Label,
    size_binding: RefCell<Option<glib::Binding>>,
    created: gtk::Label,
    selected: Selected,
    section: Cell<Option<(Page, Option<u32>)>>,
    pub(super) visibility: Visibility,
}

impl Inspector {
    pub fn new() -> Self {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let hero = gtk::CenterBox::new();
        hero.add_css_class("files-inspector-hero");
        let icon = gtk::Image::builder()
            .accessible_role(gtk::AccessibleRole::Presentation)
            .pixel_size(96)
            .valign(gtk::Align::Center)
            .build();
        let selected = Selected::default();
        let selection = selected.clone();
        icon.connect_map(move |icon| preview_selected(icon, &selection));
        hero.set_center_widget(Some(&icon));
        body.append(&hero);
        let title = wrapping(gtk::AccessibleRole::Heading);
        title.add_css_class("files-heading");
        body.append(&title);

        let callout = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        callout.add_css_class("files-inspector-callout");
        let info = gtk::Image::builder()
            .icon_name("dialog-information-symbolic")
            .accessible_role(gtk::AccessibleRole::Presentation)
            .pixel_size(16)
            .valign(gtk::Align::Start)
            .build();
        callout.append(&info);
        let hint = wrapping(gtk::AccessibleRole::Label);
        callout.append(&hint);
        body.append(&callout);

        let properties = gtk::Grid::builder()
            .row_spacing(8)
            .column_spacing(10)
            .build();
        properties.add_css_class("files-properties");
        let section = |row, key| {
            let label = wrapping(gtk::AccessibleRole::Heading);
            label.set_label(tr(key));
            label.add_css_class("files-inspector-header");
            properties.attach(&label, 0, row, 2, 1);
        };
        section(0, "Сведения");
        section(5, "Даты");
        let open_properties = gtk::Button::with_label(tr("Свойства"));
        open_properties.set_halign(gtk::Align::Start);
        open_properties.set_tooltip_text(Some("Alt+Enter"));
        open_properties.set_action_name(Some("win.properties"));
        properties.attach(&open_properties, 0, 8, 2, 1);
        body.append(&properties);
        let field = |row, key| {
            let label = wrapping(gtk::AccessibleRole::Label);
            label.set_label(tr(key));
            label.set_hexpand(false);
            label.set_max_width_chars(12);
            label.set_valign(gtk::Align::Start);
            label.add_css_class("dim-label");
            properties.attach(&label, 0, row, 1, 1);
            let value = wrapping(gtk::AccessibleRole::Label);
            value.set_selectable(true);
            value.set_valign(gtk::Align::Start);
            properties.attach(&value, 1, row, 1, 1);
            value
        };
        let panel = gtk::ScrolledWindow::builder()
            .hexpand(false)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&body)
            .build();
        panel.add_css_class("files-inspector");
        panel.set_min_content_width(208);
        panel.set_width_request(208);
        let visibility = Visibility {
            panel: panel.downgrade(),
        };
        Self {
            panel,
            selected,
            visibility,
            icon,
            title,
            hint,
            callout,
            kind: field(1, "Тип"),
            location: field(3, "Расположение"),
            size: field(2, "Размер"),
            permissions: field(4, "Права доступа"),
            created: field(6, "Создан"),
            modified: field(7, "Изменён"),
            properties,
            size_binding: RefCell::default(),
            section: Cell::new(None),
        }
    }

    pub fn split(&self, content: &gtk::Stack, width: i32) -> gtk::Paned {
        let paned = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(content)
            .end_child(&self.panel)
            .resize_start_child(true)
            .resize_end_child(false)
            .shrink_start_child(false)
            .shrink_end_child(false)
            .position((width - if width >= 816 { crate::PLACES_WIDTH } else { 0 } - 310).max(100))
            .wide_handle(true)
            .vexpand(true)
            .build();
        paned.add_css_class("files-inspector-split");
        paned
    }

    fn unbind_size(&self) {
        if let Some(binding) = self.size_binding.take()
            && binding.source().is_some()
        {
            binding.unbind();
        }
    }

    fn context(&self, title: &str, glyph: &str, hint: &str) {
        self.properties.set_visible(false);
        self.callout.set_visible(true);
        self.title.set_text(title);
        self.title.set_tooltip_text(Some(title));
        self.icon.set_from_gicon(&explorer_icons::gicon(glyph));
        self.hint.set_text(hint);
    }

    pub(crate) fn section_count(&self, page: Page) -> Option<u32> {
        self.section
            .get()
            .filter(|(p, _)| *p == page)
            .and_then(|(_, count)| count)
    }

    pub(crate) fn show_section(&self, page: Page, count: Option<u32>) {
        let previous = self.section.get();
        let count = count.or_else(|| self.section_count(page));
        if previous == Some((page, count)) {
            return;
        }
        self.section.set(Some((page, count)));
        self.unbind_size();
        // An async preview of the old selection must not paint the new page.
        self.selected.borrow_mut().take();
        self.context(
            &counted(page.title(), count),
            match page {
                Page::Home => "go-home-symbolic",
                Page::Computer => "computer-symbolic",
            },
            tr("Откройте папку и выберите объект, чтобы увидеть его свойства."),
        );
    }

    pub fn update(
        &self,
        directory: &gio::File,
        count: u32,
        selected: u64,
        active_row: Option<&glib::BoxedAnyObject>,
        selected_size: Option<&str>,
    ) {
        self.section.set(None);
        self.unbind_size();
        let changed = self.selected.borrow().as_ref() != active_row;
        if changed {
            self.selected.replace(active_row.cloned());
        }
        let entry = active_row.map(|r| r.borrow::<FileEntry>());
        let Some(entry) = entry else {
            if selected > 0 {
                self.context(
                    &format!("{}: {selected}", tr("Выбрано объектов")),
                    "edit-select-all-symbolic",
                    selected_size.unwrap_or(tr("Нет данных о размере")),
                );
            } else {
                let glyph = if directory.has_uri_scheme("trash") {
                    "user-trash-symbolic"
                } else {
                    "folder-symbolic"
                };
                self.context(
                    &counted(&display_location(directory), Some(count)),
                    glyph,
                    tr("Выберите один объект, чтобы увидеть его свойства."),
                );
            }
            return;
        };
        self.properties.set_visible(true);
        self.callout.set_visible(false);
        if changed {
            if let Some(source) = &entry.icon {
                self.icon.set_from_gicon(source);
            } else if entry.is_directory {
                set_folder(&self.icon);
            } else {
                self.icon.set_icon_name(Some("text-x-generic-symbolic"));
            }
            preview_selected(&self.icon, &self.selected);
        }
        self.title.set_text(&entry.name);
        self.title.set_tooltip_text(Some(&entry.name));
        self.kind.set_text(&entry.type_label);
        self.kind.set_tooltip_text(Some(&entry.type_label));
        let path = entry
            .file
            .parent()
            .unwrap_or_else(|| directory.clone())
            .parse_name();
        self.location.set_text(&path);
        self.location.set_tooltip_text(Some(&path));
        if let Some(size) = &entry.folder_size {
            self.size_binding.replace(Some(
                size.bind_property("text", &self.size, "label")
                    .sync_create()
                    .build(),
            ));
        } else {
            self.size
                .set_text(entry.size.map(glib::format_size).as_deref().unwrap_or("—"));
        }
        self.modified.set_text(
            entry
                .modified
                .as_ref()
                .and_then(|d| d.format("%d.%m.%Y %H:%M").ok())
                .as_deref()
                .unwrap_or("—"),
        );
        self.created.set_text(
            entry
                .created
                .as_ref()
                .and_then(|d| d.format("%d.%m.%Y %H:%M").ok())
                .as_deref()
                .unwrap_or("—"),
        );
        self.permissions.set_text(
            &entry
                .mode
                .map(permission_label)
                .unwrap_or_else(|| "—".into()),
        );
    }
}

pub fn set_folder(image: &gtk::Image) {
    image.set_from_gicon(&explorer_icons::gicon("folder-symbolic"));
}
