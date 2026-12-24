#[path = "list_view/width.rs"]
mod width;

pub(super) use width::fit_table_columns;
#[path = "list_view/presentation.rs"]
mod presentation;
pub(crate) use presentation::ViewMode;

use super::*;

use mosaic_core::files::table_widths::bounded_table_widths;

pub(super) const TABLE_RESIZE_MARGIN: i32 = 8;
pub(super) const SIZE_WIDTH: i32 = 120;
pub(super) const TYPE_WIDTH: i32 = 140;
pub(super) const MODIFIED_WIDTH: i32 = 155;
fn connect_item_actions(
    item: &gtk::ListItem,
    widget: &impl IsA<gtk::Widget>,
    context: &ItemContext,
) {
    let drag_item = item.downgrade();
    let drag_context = context.clone();
    file_drag::source(widget, move || {
        let (Some(tab), Some(item)) = (drag_context.borrow().upgrade(), drag_item.upgrade()) else {
            return Vec::new();
        };
        if tab.loading() || tab.mutating.get() {
            return Vec::new();
        }
        let position = item.position();
        if tab.selection.is_selected(position) {
            tab.selected_files()
        } else {
            tab.entry_target(position)
                .map(|(file, _)| vec![file])
                .unwrap_or_default()
        }
    });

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
    let bind_context = context.clone();
    let unbind_context = context.clone();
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
        connect_item_actions(item, &row, &context);
        item.set_child(Some(&row));
        let weak_item = item.downgrade();
        let map_context = context.clone();
        row.connect_map(move |_| {
            if let (Some(tab), Some(item)) = (map_context.borrow().upgrade(), weak_item.upgrade()) {
                tab.note_visible_folder(&item, true);
            }
        });
        let weak_item = item.downgrade();
        let unmap_context = context.clone();
        row.connect_unmap(move |_| {
            if let (Some(tab), Some(item)) = (unmap_context.borrow().upgrade(), weak_item.upgrade())
            {
                tab.note_visible_folder(&item, false);
            }
        });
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
        if row.is_mapped()
            && let Some(tab) = bind_context.borrow().upgrade()
        {
            tab.note_visible_folder(item, true);
        }
    });
    factory.connect_unbind(move |_, item| {
        if let (Some(tab), Some(item)) = (
            unbind_context.borrow().upgrade(),
            item.downcast_ref::<gtk::ListItem>(),
        ) {
            tab.note_visible_folder(item, false);
        }
    });
    factory
}

pub(super) fn file_list(
    filtered: &gtk::FilterListModel,
    context: &ItemContext,
    name_width: i32,
) -> (gtk::ColumnView, gtk::MultiSelection, gtk::CustomSorter) {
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
    name.set_sorter(Some(&file_sorter(|a, b| a.name_key.cmp(&b.name_key))));
    name.set_resizable(true);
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
    modified.set_sorter(Some(&file_sorter(|a, b| a.modified.cmp(&b.modified))));
    view.append_column(&modified);
    let kind = details_column(tr("Тип"), TYPE_WIDTH, context, |entry| {
        entry.type_label.clone()
    });
    kind.set_sorter(Some(&file_sorter(|a, b| a.type_label.cmp(&b.type_label))));
    view.append_column(&kind);
    let size = size_column(context);
    let size_sorter = file_sorter(|a, b| {
        let bytes = |entry: &FileEntry| {
            entry
                .size
                .or_else(|| entry.folder_size.as_ref()?.sort_bytes())
        };
        bytes(a).cmp(&bytes(b))
    });
    size.set_sorter(Some(&size_sorter));
    view.append_column(&size);
    // GTK allocates spare width only to expanding columns and reserves the
    // final column's outer edge, so keep a flexible column after the data.
    let spare_factory = gtk::SignalListItemFactory::new();
    let spare_context = context.clone();
    spare_factory.connect_setup(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            let empty = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            connect_item_actions(item, &empty, &spare_context);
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
    if let Some(active) = view.sorter() {
        sorters.append(active);
    }
    // Stable name/URI tie-break independent of active direction. Equal sizes
    // do not reshuffle merely because the service reports them in another order.
    sorters.append(file_sorter(|a, b| {
        a.name_key
            .cmp(&b.name_key)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.file.uri().cmp(&b.file.uri()))
    }));
    let model = gtk::SortListModel::new(Some(filtered.clone()), Some(sorters));
    let selection = gtk::MultiSelection::new(Some(model));
    view.set_model(Some(&selection));
    (view, selection, size_sorter)
}

fn file_sorter(compare: fn(&FileEntry, &FileEntry) -> std::cmp::Ordering) -> gtk::CustomSorter {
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
    factory.connect_setup(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            let label = detail_label();
            connect_item_actions(item, &label, &context);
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

impl Tab {
    pub(super) fn size_sort_active(&self) -> bool {
        self.list
            .sorter()
            .and_downcast::<gtk::ColumnViewSorter>()
            .is_some_and(|sorter| {
                (0..sorter.n_sort_columns()).any(|i| {
                    sorter
                        .nth_sort_column(i)
                        .0
                        .and_then(|column| column.sorter())
                        .as_ref()
                        == Some(self.size_sorter.upcast_ref())
                })
            })
    }
}

fn size_column(context: &ItemContext) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    let context = context.clone();
    factory.connect_setup(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else {
            return;
        };
        let cell = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        cell.add_css_class("files-size-cell");
        let label = detail_label();
        label.set_xalign(1.0);
        label.set_hexpand(true);
        label.add_css_class("files-size");
        let indicator = gtk::Label::builder()
            .accessible_role(gtk::AccessibleRole::Presentation)
            .build();
        indicator.add_css_class("files-size-state");
        indicator.set_width_chars(1);
        indicator.set_max_width_chars(1);
        indicator.set_ellipsize(pango::EllipsizeMode::End);
        cell.append(&label);
        cell.append(&indicator);
        connect_item_actions(item, &cell, &context);
        item.set_child(Some(&cell));
        // Screen readers receive the independent localized status description;
        // the numeric label itself never turns into a progress/status message.
        label.connect_tooltip_text_notify(|label| {
            if let Some(text) = label.tooltip_text() {
                label.update_property(&[gtk::accessible::Property::Description(&text)]);
            } else {
                label.reset_property(gtk::AccessibleProperty::Description);
            }
        });
        let label = label.downgrade();
        let indicator = indicator.downgrade();
        let bindings: RefCell<Vec<glib::Binding>> = RefCell::default();
        item.connect_item_notify(move |item| {
            for binding in bindings.take() {
                if binding.source().is_some() && binding.target().is_some() {
                    binding.unbind();
                }
            }
            let (Some(label), Some(indicator)) = (label.upgrade(), indicator.upgrade()) else {
                return;
            };
            let row = item.item().and_downcast::<glib::BoxedAnyObject>();
            let entry = row.as_ref().map(|row| row.borrow::<FileEntry>());
            if let Some(size) = entry.as_ref().and_then(|entry| entry.folder_size.as_ref()) {
                for (property, target) in [("text", "label"), ("description", "tooltip-text")] {
                    bindings.borrow_mut().push(
                        size.bind_property(property, &label, target)
                            .sync_create()
                            .build(),
                    );
                }
                for (property, target) in [("status", "label"), ("description", "tooltip-text")] {
                    bindings.borrow_mut().push(
                        size.bind_property(property, &indicator, target)
                            .sync_create()
                            .build(),
                    );
                }
            } else {
                let text = entry.and_then(|entry| entry.size).map(glib::format_size);
                label.set_text(text.as_deref().unwrap_or_default());
                label.set_tooltip_text(text.as_deref());
                indicator.set_text("");
                indicator.set_tooltip_text(None);
            }
        });
    });
    let column = gtk::ColumnViewColumn::new(Some(tr("Размер")), Some(factory));
    column.set_fixed_width(SIZE_WIDTH);
    column.set_resizable(true);
    column
}
