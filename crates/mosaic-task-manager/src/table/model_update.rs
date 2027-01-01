//! Reconcile the worker result with GTK without replacing objects for unchanged identities.
use super::*;
impl Table {
    pub(super) fn apply(&self, result: projection::Output) {
        let projection::Output {
            mut scale,
            patches,
            own_total,
            rows,
            order,
            expanded,
        } = result;
        let mut info = String::new();
        if !self.query.borrow().is_empty() {
            info = format!("{}: {}", t("Совпадений", "Matches"), order.len());
        }
        if self.search_index.get() {
            let n = self.extra.borrow().len().min(own_total);
            let cap = crate::metrics::SEARCH_INDEX_LIMIT;
            if !info.is_empty() {
                info.push('\n');
            }
            info.push_str(&format!(
                "{}: {n} / {own_total}. {}",
                t(
                    "Свои процессы с доступными путями и аргументами",
                    "Own processes with available paths and arguments"
                ),
                t(
                    "Индекс заполняется постепенно; часть данных может быть недоступна.",
                    "The index fills progressively; some data may be unavailable."
                )
            ));
            if own_total > cap {
                info.push_str(&format!(" {}: {cap}.", t("Лимит", "Limit")));
            }
        }
        self.summary.set_visible(!info.is_empty());
        if self.summary.text().as_str() != info {
            self.summary.set_text(&info);
        }
        // An uninitialized sampler (or desktop index) must not erase the saved
        // groups before the first real process snapshot after launch.
        if !self.raw.borrow().is_empty() && *self.expanded.borrow() != expanded {
            *self.expanded.borrow_mut() = expanded;
            self.layout.changed();
        }
        let structure = !patches.is_empty();
        let grouped = self.grouped.get() && self.query.borrow().is_empty();
        let mode_changed = self.sections.section_sorter().is_some() != grouped;
        let selected = if structure || mode_changed {
            selected_ids(&self.selection)
        } else {
            Vec::new()
        };
        let scroll_anchor = (self.pending_select.get().is_none() && (structure || mode_changed))
            .then(|| self.cells.anchor(&self.view, &self.scroll))
            .flatten();
        let focus_anchor = (self.pending_select.get().is_none() && (structure || mode_changed))
            .then(|| self.cells.focus_key(&self.view))
            .flatten();
        let mut items = self.items.borrow_mut();
        let mut dirty = HashMap::new();
        let mut changed_category = false;
        for row in rows {
            let id = row.process.identity;
            if let Some(item) = items.get(&id) {
                if *item.borrow::<Row>() != row {
                    changed_category |= item.borrow::<Row>().category != row.category;
                    let mask = columns::changed(&item.borrow::<Row>(), &row);
                    item.replace(row);
                    if mask != 0 {
                        dirty.insert(id, mask);
                    }
                }
            } else {
                items.insert(id, glib::BoxedAnyObject::new(row));
            }
        }
        if structure {
            for (from, to, insert) in patches.into_iter().rev() {
                let add: Vec<_> = order[insert].iter().map(|id| items[id].clone()).collect();
                self.store.splice(from as u32, (to - from) as u32, &add);
            }
            if items.len() != order.len() {
                let present: HashSet<_> = order.iter().copied().collect();
                items.retain(|id, _| present.contains(id));
            }
        }
        drop(items);
        if mode_changed {
            self.sections
                .set_section_sorter(grouped.then_some(&self.section_sort));
            self.view
                .set_header_factory(grouped.then_some(&self.section_header));
        } else if grouped && changed_category {
            self.section_sort.changed(gtk::SorterChange::Different);
        }
        scale.ram_kib = self.ram_kib.get();
        self.cells.refresh(&dirty, scale);
        if let Some(id) = self.pending_select.take() {
            restore(&self.selection, &[id]);
            if self.selection.selection().size() == 1 {
                self.view.scroll_to(
                    self.selection.selection().minimum(),
                    None::<&gtk::ColumnViewColumn>,
                    gtk::ListScrollFlags::FOCUS,
                    None,
                );
            }
        } else if structure || mode_changed {
            restore(&self.selection, &selected);
        }
        if let Some(id) = focus_anchor
            && self.cells.focus_key(&self.view) != Some(id)
            && self.view.root().and_then(|r| r.focus()).is_none_or(|f| {
                f == self.view.clone().upcast::<gtk::Widget>() || f.is_ancestor(&self.view)
            })
            && let Some(i) = order.iter().position(|k| *k == id)
        {
            let info = gtk::ScrollInfo::new();
            info.set_enable_horizontal(false);
            info.set_enable_vertical(false);
            self.view.scroll_to(
                i as u32,
                None::<&gtk::ColumnViewColumn>,
                gtk::ListScrollFlags::FOCUS,
                Some(info),
            );
        }
        if structure || mode_changed {
            self.cells.cancel_anchor();
        }
        if let Some(anchor) = scroll_anchor {
            self.cells
                .restore_anchor(&self.view, &self.scroll, anchor, &order);
        }
        *self.order.borrow_mut() = order;
    }
}
