//! Native GTK column headers expose sorting through both pointer and keyboard.
//! Numeric sort values are kept separate from translated display text (including —).
use super::*;
#[derive(Clone, Debug)]
pub(super) struct Field {
    pub text: String,
    number: Option<u64>,
}
impl From<&str> for Field {
    fn from(s: &str) -> Self {
        Self {
            text: if s.is_empty() { "—" } else { s }.into(),
            number: None,
        }
    }
}
impl Field {
    pub fn number(value: Option<u64>) -> Self {
        Self {
            text: value.map_or_else(|| "—".into(), |v| v.to_string()),
            number: value,
        }
    }
    pub fn duration(value: Option<u64>) -> Self {
        Self {
            text: match value {
                Some(0) => t("<1 мс", "<1 ms").into(),
                Some(v) => format!("{v} {}", t("мс", "ms")),
                None => "—".into(),
            },
            number: value,
        }
    }
    fn compare(&self, other: &Self, numeric: bool) -> std::cmp::Ordering {
        if numeric {
            self.number.cmp(&other.number)
        } else {
            self.text.to_lowercase().cmp(&other.text.to_lowercase())
        }
    }
}
pub(super) fn build(
    source: Source,
    list: &gio::ListStore,
) -> (gtk::ColumnView, gtk::SingleSelection) {
    let sorted = gtk::SortListModel::new(Some(list.clone()), None::<gtk::Sorter>);
    let selection = gtk::SingleSelection::new(Some(sorted.clone()));
    selection.set_autoselect(false);
    selection.set_can_unselect(true);
    let view = gtk::ColumnView::new(Some(selection.clone()));
    let name = t("Имя", "Name");
    let state = t("Состояние", "State");
    let scope = t("Область", "Scope");
    let cols: Vec<(&str, bool, i32)> = match source {
        Source::Services => vec![
            (name, false, 205),
            ("PID", true, 76),
            (t("Описание", "Description"), false, 210),
            (state, false, 130),
            (t("Автозапуск", "Autostart"), false, 103),
            (scope, false, 100),
        ],
        Source::Startup => vec![
            (name, false, 190),
            (t("Источник", "Source"), false, 150),
            (state, false, 105),
            (t("Время активации", "Activation time"), true, 124),
            (t("Команда или служба", "Command or unit"), false, 220),
        ],
        Source::Sessions => vec![
            (t("Пользователь", "User"), false, 168),
            ("UID", true, 85),
            (t("Сеанс", "Session"), false, 100),
            (t("Место", "Seat"), false, 120),
        ],
    };
    for (idx, (caption, numeric, width)) in cols.into_iter().enumerate() {
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(move |_, obj| {
            let item = obj.downcast_ref::<gtk::ListItem>().unwrap();
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            if idx == 0 {
                let icon = gtk::Image::new();
                icon.set_pixel_size(18);
                line.append(&icon);
            }
            let label = gtk::Label::builder()
                .xalign(if numeric { 1. } else { 0. })
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .margin_top(4)
                .margin_bottom(4)
                .margin_start(5)
                .margin_end(5)
                .build();
            if numeric {
                label.add_css_class("task-number");
            }
            line.append(&label);
            item.set_child(Some(&line));
        });
        factory.connect_bind(move |_, obj| {
            let item = obj.downcast_ref::<gtk::ListItem>().unwrap();
            let (Some(row), Some(line)) = (
                item.item().and_downcast::<glib::BoxedAnyObject>(),
                item.child().and_downcast::<gtk::Box>(),
            ) else {
                return;
            };
            let row = row.borrow::<Entry>();
            if let Some(label) = line.last_child().and_downcast::<gtk::Label>() {
                let text = &row.fields[idx].text;
                label.set_text(text);
                label.set_tooltip_text(Some(text));
            }
            if idx == 0
                && let Some(im) = line.first_child().and_downcast::<gtk::Image>()
            {
                if let Some(icon) = row
                    .icon
                    .as_deref()
                    .and_then(|s| gio::Icon::for_string(s).ok())
                {
                    im.set_from_gicon(&icon);
                } else {
                    im.set_icon_name(Some("application-x-executable-symbolic"));
                }
            }
        });
        let col = gtk::ColumnViewColumn::new(Some(caption), Some(factory));
        col.set_resizable(true);
        col.set_expand(idx == 0);
        col.set_fixed_width(width);
        col.set_sorter(Some(&gtk::CustomSorter::new(move |a, b| {
            let a = a
                .downcast_ref::<glib::BoxedAnyObject>()
                .unwrap()
                .borrow::<Entry>();
            let b = b
                .downcast_ref::<glib::BoxedAnyObject>()
                .unwrap()
                .borrow::<Entry>();
            a.fields[idx]
                .compare(&b.fields[idx], numeric)
                .then_with(|| a.key.cmp(&b.key))
                .then_with(|| a.system_scope.cmp(&b.system_scope))
                .into()
        })));
        view.append_column(&col);
        if idx == 0 {
            view.sort_by_column(Some(&col), gtk::SortType::Ascending);
        }
    }
    sorted.set_sorter(view.sorter().as_ref());
    (view, selection)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn activation_sorts_measured_duration_not_translated_text_or_zero_substitute() {
        let mut rows = [Some(1000), Some(9), None, Some(0)].map(Field::duration);
        rows.sort_by(|a, b| a.compare(b, true));
        assert_eq!(rows.map(|c| c.number), [None, Some(0), Some(9), Some(1000)]);
    }
}
