use super::{CELL_HEIGHT, CELL_WIDTH, DesktopEntries, INSET, file_for_info};
use crate::{
    desktop_layout::{Cell as LayoutCell, Grid},
    diagnostics,
};
use gtk::{gdk, gio, glib, prelude::*};
use std::rc::Rc;

pub(super) struct IconDrag {
    drag: glib::WeakRef<gdk::Drag>,
    anchor: glib::GString,
    keys: Vec<glib::GString>,
}

impl DesktopEntries {
    pub(super) fn save_layout(self: &Rc<Self>) {
        self.save_pending.set(true);
        if self.saving.replace(true) {
            return;
        }
        let entries = self.clone();
        glib::spawn_future_local(async move {
            while entries.save_pending.replace(false) {
                let snapshot = entries.layout.borrow().clone();
                let path = entries.layout_path.clone();
                if !gio::spawn_blocking(move || snapshot.save(&path))
                    .await
                    .is_ok_and(|result| result.is_ok())
                {
                    diagnostics::event("shell", "desktop_layout_save_failed", 1);
                }
            }
            entries.saving.set(false);
        });
    }

    pub(super) fn begin_rearrange(
        &self,
        drag: &gdk::Drag,
        anchor: &gio::File,
        files: &[gio::File],
    ) {
        self.drag.replace(Some(IconDrag {
            drag: drag.downgrade(),
            anchor: anchor.uri(),
            keys: files.iter().map(gio::File::uri).collect(),
        }));
    }

    fn is_rearrangement(&self, drop: &gdk::Drop) -> bool {
        let Some(drag) = drop.drag() else {
            return false;
        };
        self.drag
            .borrow()
            .as_ref()
            .is_some_and(|active| active.drag.upgrade().as_ref() == Some(&drag))
    }

    pub(super) fn bind_rearrange(
        self: &Rc<Self>,
        body: &gtk::Overlay,
        scroller: &gtk::ScrolledWindow,
    ) {
        let target = gtk::DropTargetAsync::new(
            Some(gdk::ContentFormats::new(&[crate::file_clipboard::URI_LIST])),
            gdk::DragAction::COPY,
        );
        let entries = Rc::downgrade(self);
        target.connect_accept(move |_, drop| {
            entries
                .upgrade()
                .is_some_and(|entries| entries.is_rearrangement(drop))
        });
        let entries = Rc::downgrade(self);
        let scroller = scroller.downgrade();
        target.connect_drop(move |_, drop, x, y| {
            let (Some(entries), Some(scroller)) = (entries.upgrade(), scroller.upgrade()) else {
                return false;
            };
            if !entries.is_rearrangement(drop) || x < f64::from(INSET) || y < f64::from(INSET) {
                return false;
            }
            let grid = entries.grid.get();
            let to = LayoutCell::new(
                ((x - f64::from(INSET)) / f64::from(CELL_WIDTH)) as u32,
                ((y - f64::from(INSET) + scroller.vadjustment().value()) / f64::from(CELL_HEIGHT))
                    as u32,
            );
            if !entries.relocate(to, grid) {
                return false;
            }
            drop.finish(gdk::DragAction::COPY);
            glib::idle_add_local_once(move || {
                entries.arrange();
                entries.save_layout();
            });
            true
        });
        body.add_controller(target);
    }

    pub(super) fn remember_positions(self: &Rc<Self>) {
        let grid = self.grid.get();
        let mut layout = self.layout.borrow_mut();
        for (key, cell) in self.current_cells(grid) {
            layout.remember(&key, cell, grid);
        }
        drop(layout);
        self.save_layout();
    }

    fn current_cells(&self, grid: Grid) -> impl Iterator<Item = (glib::GString, LayoutCell)> + '_ {
        self.files
            .iter::<gio::FileInfo>()
            .enumerate()
            .filter_map(move |(index, item)| {
                Some((
                    file_for_info(&item.ok()?)?.uri(),
                    LayoutCell::from_index(index as u32, grid.columns),
                ))
            })
    }

    fn relocate(&self, to: LayoutCell, grid: Grid) -> bool {
        let active = self.drag.borrow();
        let Some(active) = active.as_ref() else {
            return false;
        };
        let current: Vec<_> = self.current_cells(grid).collect();
        let projected = current
            .iter()
            .map(|(key, cell)| (key.as_str(), *cell))
            .collect();
        let keys: Vec<_> = active.keys.iter().map(glib::GString::as_str).collect();
        self.layout
            .borrow_mut()
            .relocate(&projected, &keys, &active.anchor, to, grid)
    }
}
