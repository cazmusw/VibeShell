#[path = "list_view/width.rs"]
mod width;

pub(super) use width::{ApplyWidths, fit_table_columns};
#[path = "list_view/presentation.rs"]
mod presentation;
pub(crate) use presentation::ViewMode;

use super::*;
use crate::view_preferences::{Column, Sort, ViewPreferences};

pub(in crate::tab) type ApplySort = Rc<dyn Fn(Sort)>;

use mosaic_core::files::table_widths::bounded_table_widths;

pub(super) const TABLE_RESIZE_MARGIN: i32 = 8;
pub(super) const SIZE_WIDTH: i32 = 120;
pub(super) const TYPE_WIDTH: i32 = 140;
pub(super) const MODIFIED_WIDTH: i32 = 155;
fn connect_item_actions(
    item: &gtk::ListItem,
    widget: &impl IsA<gtk::Widget>,
    anchor: file_drag::HintAnchor<'_>,
    context: &ItemContext,
) {
    let drag_item = item.downgrade();
    let drag_context = context.clone();
    file_drag::move_source(widget, move || {
        let (Some(tab), Some(item)) = (drag_context.borrow().upgrade(), drag_item.upgrade()) else {
            return Vec::new();
        };
        if tab.loading() || tab.mutating.get() || tab.clipboard.busy.get() {
            return Vec::new();
        }
        let position = item.position();
        if position >= tab.selection.n_items()
            || item.item().is_none()
            || item.item() != tab.selection.item(position)
        {
            return Vec::new();
        }
        if tab.selection.is_selected(position) {
            tab.selected_files()
        } else {
            tab.entry_target(position)
                .map(|(file, _)| vec![file])
                .unwrap_or_default()
        }
    });

    let bound = item.downgrade();
    let owner = context.clone();
    let clear = Tab::connect_folder_drop(widget, anchor, move || {
        let tab = owner.borrow().upgrade()?;
        let item = bound.upgrade()?;
        let data = item.item()?.downcast::<glib::BoxedAnyObject>().ok()?;
        if tab.selection.item(item.position()).as_ref() != Some(data.upcast_ref()) {
            return None;
        }
        let entry = data.borrow::<FileEntry>();
        entry.is_directory.then(|| (tab, entry.file.clone()))
    });
    item.connect_item_notify(move |_| clear());

    let actions = gio::SimpleActionGroup::new();
    let select = gio::SimpleAction::new("select", None);
    let select_item = item.downgrade();
    let select_context = context.clone();
    select.connect_activate(move |_, _| {
        if let (Some(tab), Some(item)) = (select_context.borrow().upgrade(), select_item.upgrade())
        {
            let position = item.position();
            if position < tab.selection.n_items() && !tab.selection.is_selected(position) {
                tab.selection.select_item(position, true);
            }
        }
    });
    actions.add_action(&select);
    let activate =
        gio::SimpleAction::new("menu", Some(<(f64, f64)>::static_variant_type().as_ref()));
    let item = item.downgrade();
    let context = context.clone();
    activate.connect_activate(move |_, value| {
        if let (Some(tab), Some(item), Some((x, y))) = (
            context.borrow().upgrade(),
            item.upgrade(),
            value.and_then(glib::Variant::get::<(f64, f64)>),
        ) {
            tab.show_context_menu(Some(item.position()), tab.content.upcast_ref(), x, y);
        }
    });
    actions.add_action(&activate);
    widget.insert_action_group("files-row", Some(&actions));
}

pub(super) fn file_factory(mode: ViewMode, context: &ItemContext) -> gtk::SignalListItemFactory {
    let tile = mode.is_tile();
    let preview = mode != ViewMode::Details && mode != ViewMode::Compact;
    let factory = gtk::SignalListItemFactory::new();
    let context = context.clone();
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let icon = gtk::Image::builder()
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        let side = mode.icon_size();
        icon.set_pixel_size(side);
        icon.set_size_request(side, side);
        icon.set_valign(gtk::Align::Center);
        if tile {
            icon.set_halign(gtk::Align::Center);
        }
        let name = gtk::Label::new(None);
        let row = if tile {
            name.set_width_chars(mode.label_width());
            name.set_max_width_chars(mode.label_width());
            name.set_wrap(true);
            name.set_wrap_mode(pango::WrapMode::WordChar);
            name.set_lines(2);
            name.set_justify(gtk::Justification::Center);
            let row = gtk::Box::new(gtk::Orientation::Vertical, 7);
            row.add_css_class("files-tile");
            row
        } else {
            name.set_xalign(0.0);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            if mode == ViewMode::Compact {
                // A predictable, text-scaled column width keeps compact mode
                // readable with short names and bounded with long names.
                name.set_width_chars(17);
                name.set_max_width_chars(22);
                row.add_css_class("files-compact-row");
            } else if mode == ViewMode::List {
                row.add_css_class("files-ordinary-row");
            }
            row.add_css_class("files-name");
            row
        };
        name.set_hexpand(true);
        name.set_ellipsize(pango::EllipsizeMode::End);
        row.append(&icon);
        row.append(&name);
        connect_item_actions(item, &row, file_drag::HintAnchor::Caption(&name), &context);
        item.set_child(Some(&row));
        if preview {
            let weak_item = item.downgrade();
            icon.connect_map(move |icon| {
                if let Some(item) = weak_item.upgrade() {
                    photos::thumbnail(&item, icon);
                }
            });
        }
    });
    factory.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(data) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
            return;
        };
        let Some(row) = item.child().and_downcast::<gtk::Box>() else {
            return;
        };
        let entry = data.borrow::<FileEntry>();
        if let Some(icon) = row.first_child().and_downcast::<gtk::Image>() {
            // The factory owns one native-size icon slot for all recycled
            // entries. Only the image content changes between bindings.
            if let Some(source) = &entry.icon {
                icon.set_from_gicon(source);
            } else if entry.is_directory {
                crate::inspector::set_folder(&icon);
            } else {
                icon.set_icon_name(Some("text-x-generic-symbolic"));
            }
            if preview && icon.is_mapped() {
                photos::thumbnail(item, &icon);
            }
        }
        if let Some(label) = row.last_child().and_downcast::<gtk::Label>() {
            label.set_text(&entry.name);
            label.set_tooltip_text(Some(&entry.name));
        }
    });
    factory
}

pub(super) fn file_list(
    filtered: &gtk::FilterListModel,
    context: &ItemContext,
    name_width: i32,
) -> (gtk::ColumnView, gtk::MultiSelection, ApplySort) {
    let view = gtk::ColumnView::new(None::<gtk::SelectionModel>);
    view.add_css_class("files-list");
    view.set_show_column_separators(false);
    view.set_show_row_separators(false);
    view.set_enable_rubberband(true);
    let name = gtk::ColumnViewColumn::new(
        Some(tr("Имя")),
        Some(file_factory(ViewMode::Details, context)),
    );
    name.set_fixed_width(name_width);
    name.set_sorter(Some(&file_sorter(|a, b| Column::Name.compare(a, b))));
    name.set_resizable(true);
    name.set_id(Some(crate::view_preferences::Column::Name.id()));
    view.append_column(&name);

    let modified = details_column(
        tr("Дата изменения"),
        MODIFIED_WIDTH,
        context,
        |entry| {
            entry
                .modified
                .as_ref()
                .and_then(|date| date.format("%d.%m.%Y %H:%M").ok())
                .unwrap_or_default()
        },
    );
    modified.set_sorter(Some(&file_sorter(|a, b| Column::Modified.compare(a, b))));
    modified.set_id(Some(crate::view_preferences::Column::Modified.id()));
    view.append_column(&modified);
    let kind = details_column(tr("Тип"), TYPE_WIDTH, context, |entry| {
        entry.type_label.clone()
    });
    kind.set_sorter(Some(&file_sorter(|a, b| Column::Kind.compare(a, b))));
    kind.set_id(Some(crate::view_preferences::Column::Kind.id()));
    view.append_column(&kind);
    let size = details_column(tr("Размер"), SIZE_WIDTH, context, |entry| {
        entry.size.map(glib::format_size).unwrap_or_default()
    });
    size.set_sorter(Some(&file_sorter(|a, b| Column::Size.compare(a, b))));
    size.set_id(Some(crate::view_preferences::Column::Size.id()));
    view.append_column(&size);
    // GTK allocates spare width only to expanding columns and reserves the
    // final column's outer edge, so keep a flexible column after the data.
    let spare_factory = gtk::SignalListItemFactory::new();
    let spare_context = context.clone();
    spare_factory.connect_setup(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            let empty = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            connect_item_actions(
                item,
                &empty,
                file_drag::HintAnchor::SpareCell,
                &spare_context,
            );
            item.set_child(Some(&empty));
        }
    });
    let spare = gtk::ColumnViewColumn::new(None, Some(spare_factory));
    spare.set_fixed_width(TABLE_RESIZE_MARGIN);
    spare.set_expand(true);
    view.append_column(&spare);
    let column_count = view.columns().n_items();
    let column_view = view.downgrade();
    let spare_column = spare.downgrade();
    view.columns()
        .connect_items_changed(move |columns, _, _, _| {
            let last = column_count - 1;
            if columns.n_items() != column_count {
                return;
            }
            let (Some(view), Some(spare)) = (column_view.upgrade(), spare_column.upgrade()) else {
                return;
            };
            if columns
                .item(last)
                .and_downcast::<gtk::ColumnViewColumn>()
                .as_ref()
                != Some(&spare)
            {
                glib::idle_add_local_once(move || view.insert_column(last, &spare));
            }
        });
    view.sort_by_column(Some(&name), gtk::SortType::Ascending);
    let sorters = gtk::MultiSorter::new();
    sorters.append(file_sorter(|a, b| b.is_directory.cmp(&a.is_directory)));
    // Header clicks retain secondary columns, while GTK's programmatic sort setter
    // can discard them. Use the same ordered keys for the real model in every tab.
    let keys = Rc::new(Cell::new(ViewPreferences::default().sort));
    let current = keys.clone();
    let by_view = file_sorter(move |a, b| {
        current
            .get()
            .into_iter()
            .flatten()
            .map(|k| {
                let order = k.column.compare(a, b);
                if k.descending { order.reverse() } else { order }
            })
            .find(|v| !v.is_eq())
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    sorters.append(by_view.clone());
    let apply = Rc::new(move |sort| {
        if keys.replace(sort) != sort {
            by_view.changed(gtk::SorterChange::Different);
        }
    });
    // Stable name/URI ordering for ties, including directories with no size.
    sorters.append(file_sorter(|a, b| {
        a.name_key
            .cmp(&b.name_key)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.file.uri().cmp(&b.file.uri()))
    }));
    let model = gtk::SortListModel::new(Some(filtered.clone()), Some(sorters));
    let selection = gtk::MultiSelection::new(Some(model));
    view.set_model(Some(&selection));
    (view, selection, apply)
}

impl Column {
    fn compare(self, a: &FileEntry, b: &FileEntry) -> std::cmp::Ordering {
        match self {
            Self::Name => a.name_key.cmp(&b.name_key),
            Self::Modified => a.modified.cmp(&b.modified),
            Self::Kind => a.type_label.cmp(&b.type_label),
            Self::Size => a.size.cmp(&b.size),
        }
    }
}

fn file_sorter(
    compare: impl Fn(&FileEntry, &FileEntry) -> std::cmp::Ordering + 'static,
) -> gtk::CustomSorter {
    gtk::CustomSorter::new(move |a, b| {
        let a = a.downcast_ref::<glib::BoxedAnyObject>().expect("file row");
        let b = b.downcast_ref::<glib::BoxedAnyObject>().expect("file row");
        compare(&a.borrow(), &b.borrow()).into()
    })
}

fn details_column(
    title: &str,
    width: i32,
    context: &ItemContext,
    text: impl Fn(&FileEntry) -> glib::GString + 'static,
) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    let context = context.clone();
    let numeric = title == tr("Размер");
    factory.connect_setup(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            let label = detail_label();
            if numeric {
                label.set_xalign(1.0);
                label.add_css_class("files-size");
            }
            connect_item_actions(
                item,
                &label,
                file_drag::HintAnchor::Caption(&label),
                &context,
            );
            item.set_child(Some(&label));
        }
    });
    factory.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let Some(data) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
            return;
        };
        if let Some(label) = item.child().and_downcast::<gtk::Label>() {
            let value = text(&data.borrow::<FileEntry>());
            label.set_text(&value);
            label.set_tooltip_text(Some(&value));
        }
    });
    let column = gtk::ColumnViewColumn::new(Some(title), Some(factory));
    column.set_fixed_width(width);
    column.set_resizable(true);
    column
}

fn detail_label() -> gtk::Label {
    let label = gtk::Label::new(None);
    label.add_css_class("files-detail");
    label.set_xalign(0.0);
    label.set_ellipsize(pango::EllipsizeMode::End);
    label
}
