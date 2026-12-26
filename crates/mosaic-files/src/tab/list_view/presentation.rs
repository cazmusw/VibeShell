use crate::{
    locale::tr,
    tab::{Tab, list_view::file_factory},
};
use gtk::{glib, prelude::*};

/// All seven presentations share a sort model and one GTK multi-selection.
/// Only the recyclable item factory and grid geometry change.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ViewMode {
    Details,
    Compact,
    List,
    Small,
    Medium,
    Large,
    ExtraLarge,
}

impl ViewMode {
    pub(crate) const ALL: [Self; 7] = [
        Self::Details,
        Self::Compact,
        Self::List,
        Self::Small,
        Self::Medium,
        Self::Large,
        Self::ExtraLarge,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Details => tr("Таблица"),
            Self::Compact => tr("Компактный список"),
            Self::List => tr("Список"),
            Self::Small => tr("Мелкие значки"),
            Self::Medium => tr("Средние значки"),
            Self::Large => tr("Крупные значки"),
            Self::ExtraLarge => tr("Очень крупные значки"),
        }
    }

    pub(crate) const fn is_tile(self) -> bool {
        matches!(
            self,
            Self::Small | Self::Medium | Self::Large | Self::ExtraLarge
        )
    }
    /// One centered, exact native hicolor rendition per presentation. A file
    /// and a folder share the same canvas even when their silhouettes differ;
    /// the name column and the tile's label never move on item rebinding.
    pub(super) const fn icon_size(self) -> i32 {
        match self {
            Self::Details | Self::Compact => 22,
            Self::List | Self::Small => 32,
            Self::Medium => 64,
            Self::Large => 96,
            Self::ExtraLarge => 128,
        }
    }

    pub(super) const fn label_width(self) -> i32 {
        match self {
            Self::Small => 8,
            Self::Medium => 12,
            Self::Large => 15,
            Self::ExtraLarge => 19,
            _ => 0,
        }
    }
}

impl Tab {
    pub(crate) fn view_menu_state(&self) -> (ViewMode, bool) {
        (self.view_mode.get(), self.hidden.get())
    }

    pub(crate) fn set_view_mode(&self, mode: ViewMode) {
        if let Some(browser) = self.browser.upgrade() {
            browser.change_view(|p| p.mode = mode);
        }
    }

    pub(in crate::tab) fn display_mode(&self, mode: ViewMode) {
        if self.view_mode.replace(mode) == mode {
            return;
        }
        self.close_context_menu();
        if mode != ViewMode::Details {
            self.grid.remove_css_class("files-rows");
            self.grid.remove_css_class("files-compact");
            match mode {
                ViewMode::List => self.grid.add_css_class("files-rows"),
                ViewMode::Compact => self.grid.add_css_class("files-compact"),
                _ => {}
            }
            // The ordinary list is one full-width row per file. Compact
            // flows dense text cells into columns as room permits.
            self.grid
                .set_max_columns(if mode == ViewMode::List { 1 } else { 14 });
            self.grid
                .set_factory(Some(&file_factory(mode, &self.item_context)));
        }
        let toggle = match mode {
            ViewMode::Details => &self.table_mode,
            ViewMode::Compact | ViewMode::List => &self.row_mode,
            _ => &self.icon_mode,
        };
        toggle.set_active(true);
        self.update_status();
        // Keep a selected file on screen without moving focus out of the menu/footer.
        if let Some((_, pos)) = gtk::BitsetIter::init_first(&self.selection.selection()) {
            let list = self.list.downgrade();
            let grid = self.grid.downgrade();
            glib::idle_add_local_once(move || {
                if mode == ViewMode::Details {
                    if let Some(view) = list.upgrade().filter(|v| v.is_mapped()) {
                        view.scroll_to(pos, None, gtk::ListScrollFlags::empty(), None);
                    }
                } else if let Some(view) = grid.upgrade().filter(|v| v.is_mapped()) {
                    view.scroll_to(pos, gtk::ListScrollFlags::empty(), None);
                }
            });
        }
    }
}
