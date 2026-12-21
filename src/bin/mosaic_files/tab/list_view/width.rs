use super::*;

pub(in crate::tab) fn fit_table_columns(view: &gtk::ColumnView, viewport: &gtk::Adjustment) {
    let mut child = view.first_child();
    while let Some(widget) = child {
        if widget.css_name() == "header" {
            ellipsize_table_headers(&widget);
            break;
        }
        child = widget.next_sibling();
    }

    let columns: Vec<_> = (0..view.columns().n_items() - 1)
        .filter_map(|index| {
            view.columns()
                .item(index)
                .and_downcast::<gtk::ColumnViewColumn>()
        })
        .collect();
    let requested = Rc::new(RefCell::new(
        columns
            .iter()
            .map(gtk::ColumnViewColumn::fixed_width)
            .collect::<Vec<_>>(),
    ));
    let minimum: Vec<_> = columns
        .iter()
        .map(|column| {
            let layout = view.create_pango_layout(column.title().as_deref());
            // Header padding and the sort indicator need room in addition to the label.
            // Leave room for actual values, especially when the inspector opens.
            (layout.pixel_size().0 + 34).max(column.fixed_width().min(132))
        })
        .collect();
    let weak_columns: Vec<_> = columns
        .iter()
        .map(gtk::ColumnViewColumn::downgrade)
        .collect();
    let applying = Rc::new(Cell::new(false));
    let weak_viewport = viewport.downgrade();
    let layout = {
        let requested = requested.clone();
        let applying = applying.clone();
        Rc::new(move |preferred: Option<usize>| {
            let Some(viewport) = weak_viewport.upgrade() else {
                return;
            };
            let width = viewport.page_size() as i32;
            if width <= TABLE_RESIZE_MARGIN {
                return;
            }
            let widths = bounded_table_widths(
                &requested.borrow(),
                &minimum,
                width - TABLE_RESIZE_MARGIN,
                preferred,
            );
            applying.set(true);
            for (column, width) in weak_columns.iter().zip(widths) {
                if let Some(column) = column.upgrade()
                    && column.fixed_width() != width
                {
                    column.set_fixed_width(width);
                }
            }
            applying.set(false);
        })
    };
    for (index, column) in columns.iter().enumerate() {
        let requested = requested.clone();
        let applying = applying.clone();
        let layout = layout.clone();
        column.connect_fixed_width_notify(move |column| {
            if !applying.get() {
                requested.borrow_mut()[index] = column.fixed_width();
                layout(Some(index));
            }
        });
    }
    let resize = layout.clone();
    viewport.connect_page_size_notify(move |_| {
        // The adjustment is updated during GTK allocation. Change widths
        // afterwards so GTK schedules another layout with the new sizes.
        let resize = resize.clone();
        glib::idle_add_local_once(move || resize(None));
    });
    viewport.connect_value_changed(|viewport| {
        if viewport.value() != 0. {
            viewport.set_value(0.);
        }
    });
    layout(None);
}

fn ellipsize_table_headers(widget: &gtk::Widget) {
    if let Some(label) = widget.downcast_ref::<gtk::Label>() {
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_tooltip_text(Some(&label.label()));
    }
    let mut child = widget.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        ellipsize_table_headers(&widget);
    }
}
