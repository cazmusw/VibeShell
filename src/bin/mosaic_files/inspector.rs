use crate::{
    filesystem::{FileEntry, display_location, permission_label},
    locale::tr,
};
use gtk::{gio, glib, pango, prelude::*};
use std::cell::RefCell;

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
}

impl Inspector {
    pub fn new() -> Self {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let icon = gtk::Image::new();
        icon.set_pixel_size(88);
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
            .row_spacing(14)
            .column_spacing(10)
            .build();
        properties.add_css_class("files-properties");
        let heading = gtk::Label::new(Some(tr("Сведения")));
        heading.set_xalign(0.);
        heading.add_css_class("heading");
        properties.attach(&heading, 0, 0, 2, 1);
        let open_properties = gtk::Button::with_label(tr("Свойства"));
        open_properties.set_halign(gtk::Align::Start);
        open_properties.set_tooltip_text(Some("Alt+Enter"));
        open_properties.set_action_name(Some("win.properties"));
        properties.attach(&open_properties, 0, 6, 2, 1);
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
        Self {
            panel,
            icon,
            title,
            hint,
            kind: field(1, "Тип"),
            location: field(3, "Расположение"),
            size: field(2, "Размер"),
            modified: field(4, "Изменён"),
            permissions: field(5, "Права доступа"),
            properties,
            size_binding: RefCell::default(),
        }
    }

    pub fn update(
        &self,
        directory: &gio::File,
        count: u32,
        selected: u64,
        entry: Option<&FileEntry>,
    ) {
        if let Some(binding) = self.size_binding.take()
            && binding.source().is_some()
        {
            binding.unbind();
        }
        self.title
            .set_xalign(if entry.is_some() { 0.0 } else { 0.5 });
        self.properties.set_visible(entry.is_some());
        self.hint.set_visible(entry.is_none());
        let Some(entry) = entry else {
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
        if entry.is_directory {
            set_folder(&self.icon);
        } else if let Some(source) = &entry.icon {
            self.icon.set_from_gicon(source);
        } else {
            self.icon.set_icon_name(Some("text-x-generic-symbolic"));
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
        self.permissions.set_text(
            &entry
                .mode
                .map(permission_label)
                .unwrap_or_else(|| "—".into()),
        );
    }
}

// One immutable paintable shared by tabs, recycled list cells and the inspector.
pub fn set_folder(image: &gtk::Image) {
    thread_local! {
        static FOLDER: gtk::gdk::Paintable = {
            let snapshot = gtk::Snapshot::new();
            let cr = snapshot.append_cairo(&gtk::graphene::Rect::new(0.,0.,96.,96.));
            cr.set_line_join(gtk::cairo::LineJoin::Round);
            cr.set_line_width(7.);
            cr.set_source_rgb(1.,0.72,0.09);
            cr.move_to(6.,81.);
            cr.line_to(6.,15.);
            cr.line_to(34.,15.);
            cr.line_to(45.,26.);
            cr.line_to(90.,26.);
            cr.line_to(90.,81.);
            cr.close_path();
            let _ = cr.stroke_preserve();
            let _ = cr.fill();
            cr.set_source_rgb(1.,0.94,0.75);
            cr.rectangle(10.,31.,76.,39.);
            let _ = cr.fill();
            cr.set_source_rgb(1.,1.,1.);
            cr.rectangle(14.,35.,68.,34.);
            let _ = cr.fill();
            let front = gtk::cairo::LinearGradient::new(0.,44.,0.,85.);
            front.add_color_stop_rgb(0.,1.,0.92,0.61);
            front.add_color_stop_rgb(1.,1.,0.79,0.23);
            let _ = cr.set_source(&front);
            cr.rectangle(6.,48.,84.,32.);
            let _ = cr.stroke_preserve();
            let _ = cr.fill();
            drop(cr);
            snapshot.to_paintable(Some(&gtk::graphene::Size::new(96.,96.))).unwrap()
        };
    }
    FOLDER.with(|folder| image.set_paintable(Some(folder)));
}
