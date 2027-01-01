use crate::tab::{
    ItemContext, ViewMode,
    list_view::{
        MODIFIED_WIDTH, SIZE_WIDTH, TABLE_RESIZE_MARGIN, TYPE_WIDTH, file_factory, file_list,
        fit_table_columns,
    },
    widgets::file_scroller,
};
use gtk::{gio, glib, prelude::*};
use std::rc::Rc;

pub(super) struct FileView {
    pub(super) rows: gio::ListStore,
    pub(super) filter: gtk::CustomFilter,
    pub(super) filtered: gtk::FilterListModel,
    pub(super) item_context: ItemContext,
    pub(super) list: gtk::ColumnView,
    pub(super) selection: gtk::MultiSelection,
    pub(super) apply_sort: crate::tab::list_view::ApplySort,
    pub(super) table_widths: crate::tab::list_view::ApplyWidths,
    pub(super) grid: gtk::GridView,
    pub(super) empty: gtk::Label,
    pub(super) content: gtk::Stack,
}

impl FileView {
    pub(super) fn new(window_width: i32, sort: &gtk::MenuButton) -> Self {
        let rows = gio::ListStore::new::<glib::BoxedAnyObject>();
        let filter = gtk::CustomFilter::new(|_| true);
        let filtered = gtk::FilterListModel::new(Some(rows.clone()), Some(filter.clone()));
        let item_context: ItemContext = Rc::default();
        let name_width = (window_width
            - crate::PLACES_WIDTH
            - 3
            - MODIFIED_WIDTH
            - TYPE_WIDTH
            - SIZE_WIDTH
            - TABLE_RESIZE_MARGIN)
            .max(150);
        let (list, selection, apply_sort) = file_list(&filtered, &item_context, name_width);
        crate::commands::install_sort(sort, &list);
        let grid = gtk::GridView::new(
            Some(selection.clone()),
            Some(file_factory(ViewMode::Medium, &item_context)),
        );
        grid.add_css_class("files-grid");
        grid.set_min_columns(1);
        grid.set_max_columns(14);
        grid.set_enable_rubberband(true);
        let empty = gtk::Label::new(None);
        empty.add_css_class("files-empty");
        empty.set_wrap(true);
        empty.set_justify(gtk::Justification::Center);
        let content = gtk::Stack::builder()
            .vexpand(true)
            .focusable(true)
            .hhomogeneous(false)
            .vhomogeneous(false)
            .build();
        // GTK respects the desktop reduced-motion preference for stack transitions.
        content.set_transition_type(gtk::StackTransitionType::Crossfade);
        content.set_transition_duration(140);
        let details = file_scroller(&list, gtk::PolicyType::External);
        mosaic_files::file_drag::external_edge_scroll(&details);
        let table_widths = fit_table_columns(&list, &details.hadjustment(), item_context.clone());
        content.add_named(&details, Some("details"));
        let icons = file_scroller(&grid, gtk::PolicyType::Never);
        mosaic_files::file_drag::external_edge_scroll(&icons);
        content.add_named(&icons, Some("icons"));
        content.add_named(&empty, Some("empty"));
        Self {
            rows,
            filter,
            filtered,
            item_context,
            list,
            selection,
            grid,
            table_widths,
            apply_sort,
            empty,
            content,
        }
    }
}

impl crate::tab::Tab {
    /// Count only entries actually shown by the current dashboard.
    pub(crate) fn show_dashboard_count(&self, page: crate::virtual_pages::Page, count: u32) {
        if self.virtual_page() == Some(page) {
            self.inspector.show_section(page, Some(count));
            self.dashboard_status(page);
        }
    }
}
