use super::*;
use crate::view_preferences::{Column, SortKey, ViewPreferences};

fn key(column: &gtk::ColumnViewColumn) -> Option<Column> {
    let id = column.id()?;
    Column::ALL.into_iter().find(|c| c.id() == id.as_str())
}

impl Tab {
    pub(crate) fn view_error(&self, error: &str) {
        self.show_error(
            tr("Настройки вида действуют только до закрытия проводника"),
            &error,
        );
    }

    fn view_order(&self) -> Option<[Column; 4]> {
        // GTK emits intermediate remove/insert notifications while moving a header.
        let columns = self.list.columns();
        if columns.n_items() != 5 || key(&columns.item(4)?.downcast().ok()?).is_some() {
            return None;
        }
        columns
            .iter::<gtk::ColumnViewColumn>()
            .flatten()
            .filter_map(|c| key(&c))
            .collect::<Vec<_>>()
            .try_into()
            .ok()
    }

    pub(super) fn watch_view(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.list
            .columns()
            .connect_items_changed(move |_, _, _, _| {
                if let Some(tab) = weak.upgrade()
                    && !tab.applying_view.get()
                    && let Some(order) = tab.view_order()
                    && let Some(browser) = tab.browser.upgrade()
                {
                    browser.change_view(|p| p.order = order);
                }
            });
        if let Some(sorter) = self.list.sorter().and_downcast::<gtk::ColumnViewSorter>() {
            let weak = Rc::downgrade(self);
            sorter.connect_changed(move |sorter, _| {
                if let Some(tab) = weak.upgrade()
                    && !tab.applying_view.get()
                    && let Some(browser) = tab.browser.upgrade()
                    && let Some(column) = sorter.primary_sort_column().as_ref().and_then(key)
                {
                    let descending = sorter.primary_sort_order() == gtk::SortType::Descending;
                    browser.change_view(|p| p.promote_sort(SortKey { column, descending }));
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.info.connect_toggled(move |toggle| {
            if let Some(tab) = weak.upgrade()
                && !tab.applying_view.get()
                && let Some(browser) = tab.browser.upgrade()
            {
                browser.change_view(|p| p.inspector = Some(toggle.is_active()));
            }
        });
    }

    pub(super) fn display_hidden(&self, value: bool) {
        if self.hidden.replace(value) != value {
            if !self.search.text().trim().is_empty() {
                self.search.emit_by_name::<()>("search-changed", &[]);
            }
            self.update_filter();
        }
    }

    pub(crate) fn apply_view(&self, old: Option<ViewPreferences>, next: ViewPreferences) {
        self.applying_view.set(true);
        self.display_mode(next.mode);
        if old.is_none_or(|p| p.hidden != next.hidden) {
            self.display_hidden(next.hidden);
        }
        if let Some(value) = next.inspector {
            self.info.set_active(value);
        }
        if old.is_none_or(|p| p.widths != next.widths || p.width_priority != next.width_priority) {
            (self.table_widths)(next.widths, next.width_priority);
        }
        let columns = self.list.columns();
        if old.is_none_or(|p| p.order != next.order)
            && self.view_order().is_some_and(|order| order != next.order)
        {
            for (index, wanted) in next.order.iter().enumerate() {
                let col = columns
                    .iter::<gtk::ColumnViewColumn>()
                    .flatten()
                    .find(|c| key(c) == Some(*wanted));
                if let Some(col) = col
                    && columns.item(index as u32).as_ref() != Some(col.upcast_ref())
                {
                    self.list.insert_column(index as u32, &col);
                }
            }
        }
        if old.is_none_or(|p| p.sort != next.sort) {
            (self.apply_sort)(next.sort);
            // GTK draws the primary header indicator. The model's complete sort chain
            // above remains authoritative, even with no visible headers in grid modes.
            if let Some(sorter) = self.list.sorter().and_downcast::<gtk::ColumnViewSorter>() {
                let current = sorter
                    .primary_sort_column()
                    .as_ref()
                    .and_then(key)
                    .map(|column| SortKey {
                        column,
                        descending: sorter.primary_sort_order() == gtk::SortType::Descending,
                    });
                if current != next.sort[0] {
                    let sort = next.sort[0];
                    let target = sort.and_then(|k| {
                        columns
                            .iter::<gtk::ColumnViewColumn>()
                            .flatten()
                            .find(|c| key(c) == Some(k.column))
                    });
                    let dir = if sort.is_some_and(|k| k.descending) {
                        gtk::SortType::Descending
                    } else {
                        gtk::SortType::Ascending
                    };
                    self.list.sort_by_column(target.as_ref(), dir);
                }
            }
        }
        self.applying_view.set(false);
    }
}
