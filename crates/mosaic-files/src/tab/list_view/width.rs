use super::*;
use crate::view_preferences::Column;

pub(in crate::tab) type ApplyWidths = Rc<dyn Fn([Option<i32>; 4], Option<Column>)>;
pub(in crate::tab) fn fit_table_columns(
    view: &gtk::ColumnView,
    viewport: &gtk::Adjustment,
    context: ItemContext,
) -> ApplyWidths {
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
    let defaults = requested.borrow().clone();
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
    let fitted = Rc::new(RefCell::new(defaults.clone()));
    let priority = Rc::new(Cell::new(None));
    let weak_viewport = viewport.downgrade();
    let layout = {
        let requested = requested.clone();
        let applying = applying.clone();
        let fitted = fitted.clone();
        let priority = priority.clone();
        Rc::new(move |preferred: Option<usize>| {
            if let Some(p) = preferred {
                priority.set(Some(p));
            }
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
                priority.get(),
            );
            fitted.borrow_mut().clone_from(&widths);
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
        let fitted = fitted.clone();
        let context = context.clone();
        column.connect_fixed_width_notify(move |column| {
            let width = column.fixed_width();
            if !applying.get() && fitted.borrow()[index] != width && width > 0 {
                requested.borrow_mut()[index] = width;
                layout(Some(index));
                if let Some(tab) = context.borrow().upgrade()
                    && !tab.applying_view.get()
                    && let Some(browser) = tab.browser.upgrade()
                {
                    browser.change_view(|p| {
                        p.widths[index] = Some(width.clamp(1, 32768));
                        p.width_priority = Some(Column::ALL[index]);
                    });
                }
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
    Rc::new(move |widths, focus| {
        let mut current = requested.borrow_mut();
        let desired = focus.map(Column::index);
        let mut changed = priority.replace(desired) != desired;
        for (index, width) in widths.into_iter().enumerate() {
            let want = width.unwrap_or(defaults[index]);
            if current[index] != want {
                current[index] = want;
                changed = true;
            }
        }
        drop(current);
        if changed {
            layout(None);
        }
    })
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
