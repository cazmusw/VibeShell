use crate::{filesystem::FileEntry, locale::tr};
use gtk::{glib, prelude::*};

#[derive(Default)]
pub(super) struct SelectionSize {
    known: u64,
    unknown: u64,
    bytes: u64,
    approximate: bool,
    overflow: bool,
}
impl SelectionSize {
    // All values come from the list model / async folder-size service. No stat
    // calls, traversal or thumbnail decoding in selection-change handlers.
    pub(super) fn from_selection(model: &gtk::MultiSelection, selected: &gtk::Bitset) -> Self {
        let mut out = Self::default();
        if let Some((rest, first)) = gtk::BitsetIter::init_first(selected) {
            for pos in std::iter::once(first).chain(rest) {
                let Some(row) = model.item(pos).and_downcast::<glib::BoxedAnyObject>() else {
                    out.unknown += 1;
                    continue;
                };
                let entry = row.borrow::<FileEntry>();
                let size = entry.size.or_else(|| {
                    let folder = entry.folder_size.as_ref()?;
                    let bytes = folder.bytes();
                    out.approximate |= bytes.is_some() && folder.approximate();
                    bytes
                });
                match size {
                    Some(bytes) => {
                        out.known += 1;
                        if let Some(total) = out.bytes.checked_add(bytes) {
                            out.bytes = total;
                        } else {
                            out.overflow = true;
                        }
                    }
                    None => out.unknown += 1,
                }
            }
        }
        out
    }
    pub(super) fn label(&self) -> Option<String> {
        if self.overflow {
            return Some(tr("Размер превышает предел").to_owned());
        }
        if self.known == 0 {
            return (self.unknown > 0).then(|| tr("Нет данных о размере").to_owned());
        }
        let label = if self.unknown == 0 {
            tr("Размер")
        } else {
            tr("Известный размер")
        };
        let about = if self.approximate { "≈ " } else { "" };
        Some(format!("{label}: {about}{}", glib::format_size(self.bytes)))
    }
}
