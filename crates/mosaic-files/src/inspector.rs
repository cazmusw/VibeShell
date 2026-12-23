use crate::{
    filesystem::{FileEntry, display_location, permission_label},
    locale::tr,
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
    layout: Rc<Cell<bool>>,
    file_context: Rc<Cell<bool>>,
}
impl Visibility {
    pub(super) fn set_layout(&self, visible: bool) {
        self.layout.set(visible);
        self.apply();
    }
    fn apply(&self) {
        if let Some(panel) = self.panel.upgrade() {
            panel.set_visible(self.layout.get() && self.file_context.get());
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

pub struct Inspector {
    pub panel: gtk::ScrolledWindow,
    icon: gtk::Image,
    title: gtk::Label,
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
    pub(super) visibility: Visibility,
}

impl Inspector {
    pub fn new() -> Self {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let icon = gtk::Image::new();
        icon.set_pixel_size(80);
        let selected = Selected::default();
        let selection = selected.clone();
        icon.connect_map(move |icon| preview_selected(icon, &selection));
        icon.add_css_class("files-preview");
        body.append(&icon);
        let title = gtk::Label::new(None);
        title.set_ellipsize(pango::EllipsizeMode::Middle);
        title.add_css_class("files-heading");
        body.append(&title);
        let hint = gtk::Label::new(Some(tr(
            "Выберите один объект, чтобы увидеть его свойства.",
        )));
        hint.set_wrap(true);
        hint.set_justify(gtk::Justification::Center);
        hint.add_css_class("files-hint");
        body.append(&hint);
        let properties = gtk::Grid::builder()
            .row_spacing(8)
            .column_spacing(12)
            .build();
        properties.add_css_class("files-properties");
        let heading = gtk::Label::new(Some(tr("Сведения")));
        heading.set_xalign(0.);
        heading.add_css_class("files-inspector-header");
        properties.attach(&heading, 0, 0, 2, 1);
        let dates = gtk::Label::new(Some(tr("Даты")));
        dates.set_xalign(0.0);
        dates.add_css_class("files-inspector-header");
        properties.attach(&dates, 0, 5, 2, 1);
        let open_properties = gtk::Button::with_label(tr("Свойства"));
        open_properties.set_halign(gtk::Align::Start);
        open_properties.set_tooltip_text(Some("Alt+Enter"));
        open_properties.set_action_name(Some("win.properties"));
        properties.attach(&open_properties, 0, 8, 2, 1);
        body.append(&properties);
        let field = |row, key| {
            let label = gtk::Label::new(Some(tr(key)));
            label.set_xalign(0.0);
            label.add_css_class("dim-label");
            properties.attach(&label, 0, row, 1, 1);
            let value = gtk::Label::new(None);
            value.set_xalign(1.0);
            value.set_hexpand(true);
            value.set_selectable(true);
            value.set_ellipsize(pango::EllipsizeMode::Middle);
            properties.attach(&value, 1, row, 1, 1);
            value
        };
        let panel = gtk::ScrolledWindow::builder()
            .hexpand(false)
            .hscrollbar_policy(gtk::PolicyType::External)
            .child(&body)
            .build();
        panel.add_css_class("files-inspector");
        panel.set_width_request(240);
        panel.set_min_content_width(216);
        let visibility = Visibility {
            panel: panel.downgrade(),
            layout: Rc::new(Cell::new(false)),
            file_context: Rc::new(Cell::new(true)),
        };
        Self {
            panel,
            selected,
            visibility,
            icon,
            title,
            hint,
            kind: field(1, "Тип"),
            location: field(3, "Расположение"),
            size: field(2, "Размер"),
            permissions: field(4, "Права доступа"),
            created: field(6, "Создан"),
            modified: field(7, "Изменён"),
            properties,
            size_binding: RefCell::default(),
        }
    }

    pub fn set_file_context(&self, available: bool) {
        self.visibility.file_context.set(available);
        self.visibility.apply();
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
            .position((width - if width >= 816 { crate::PLACES_WIDTH } else { 0 } - 264).max(100))
            .wide_handle(true)
            .vexpand(true)
            .build();
        paned.add_css_class("files-inspector-split");
        paned
    }

    pub fn update(
        &self,
        directory: &gio::File,
        count: u32,
        selected: u64,
        active_row: Option<&glib::BoxedAnyObject>,
        selected_size: Option<&str>,
    ) {
        if let Some(binding) = self.size_binding.take()
            && binding.source().is_some()
        {
            binding.unbind();
        }
        let changed = self.selected.borrow().as_ref() != active_row;
        if changed {
            self.selected.replace(active_row.cloned());
        }
        let entry = active_row.map(|r| r.borrow::<FileEntry>());
        self.title
            .set_xalign(if entry.is_some() { 0.0 } else { 0.5 });
        self.icon.set_visible(entry.is_some());
        self.properties.set_visible(entry.is_some());
        self.hint.set_visible(entry.is_none());
        let Some(entry) = entry else {
            self.hint.set_text(if selected > 0 {
                selected_size.unwrap_or(tr("Нет данных о размере"))
            } else {
                tr("Выберите один объект, чтобы увидеть его свойства.")
            });
            if selected > 0 {
                self.icon.set_icon_name(Some("edit-select-all-symbolic"));
            } else {
                set_folder(&self.icon);
            }
            let title = if selected > 0 {
                format!("{}: {selected}", tr("Выбрано объектов"))
            } else {
                format!(
                    "{} ({}: {count})",
                    display_location(directory),
                    tr("Объектов")
                )
            };
            self.title.set_text(&title);
            self.title.set_tooltip_text(Some(&title));
            return;
        };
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

// Use the system's scalable folder glyph, including its high-contrast variants.
pub fn set_folder(image: &gtk::Image) {
    thread_local! {
        static FOLDER: gio::ThemedIcon = gio::ThemedIcon::from_names(&["folder", "folder-symbolic"]);
    }
    FOLDER.with(|folder| image.set_from_gicon(folder));
}
