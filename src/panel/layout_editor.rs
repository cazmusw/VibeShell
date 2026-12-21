use super::*;

pub enum LayoutEdit {
    CompactTray(bool),
    Move(PanelItem, isize),
    Visible(PanelItem, bool),
    Reset,
}

pub struct LayoutEditor {
    widget: gtk::Box,
    list: gtk::Box,
    rows: Vec<LayoutRow>,
    compact: gtk::CheckButton,
}

struct LayoutRow {
    item: PanelItem,
    widget: gtk::Box,
    visible: Option<gtk::CheckButton>,
    earlier: gtk::Button,
    later: gtk::Button,
}

impl LayoutEditor {
    pub fn new(edit: impl Fn(LayoutEdit) + 'static) -> Self {
        let edit = Rc::new(edit);
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let title = gtk::Label::new(Some("Верхняя панель"));
        title.set_xalign(0.);
        title.add_css_class("heading");
        widget.append(&title);
        let compact = gtk::CheckButton::with_label("Показывать в трее только два значка");
        let change = edit.clone();
        compact.connect_toggled(move |toggle| change(LayoutEdit::CompactTray(toggle.is_active())));
        widget.append(&compact);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 4);
        widget.append(&list);
        let rows = PanelItem::BUILT_IN
            .into_iter()
            .chain(PanelItem::SHORTCUTS)
            .map(|item| {
                let shortcut = shortcut(item);
                let name = match item {
                    PanelItem::Menu => "Меню Mosaic",
                    PanelItem::Active => "Активное окно",
                    PanelItem::Status => "Строка состояния",
                    PanelItem::Spacer => "Свободное место",
                    PanelItem::Tray => "Системный трей",
                    PanelItem::Clock => "Центр управления и часы",
                    PanelItem::Settings => "Настройки",
                    _ => shortcut.unwrap().0,
                };
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                let title = gtk::Label::new(Some(name));
                title.set_xalign(0.);
                title.set_hexpand(true);
                row.append(&title);
                let visible = item.can_hide().then(|| {
                    let action = if shortcut.is_some() {
                        "Закрепить"
                    } else {
                        "Показывать"
                    };
                    let toggle = gtk::CheckButton::with_label(action);
                    let accessible_name = format!("{action}: {name}");
                    toggle.update_property(&[gtk::accessible::Property::Label(&accessible_name)]);
                    let edit = edit.clone();
                    toggle.connect_toggled(move |toggle| {
                        edit(LayoutEdit::Visible(item, toggle.is_active()));
                    });
                    row.append(&toggle);
                    toggle
                });
                let [earlier, later] =
                    [("↑", "Переместить выше", -1), ("↓", "Переместить ниже", 1)].map(
                        |(label, action, direction)| {
                            let button = gtk::Button::with_label(label);
                            let accessible_name = format!("{action}: {name}");
                            button.set_tooltip_text(Some(&accessible_name));
                            button.update_property(&[gtk::accessible::Property::Label(
                                &accessible_name,
                            )]);
                            let edit = edit.clone();
                            button
                                .connect_clicked(move |_| edit(LayoutEdit::Move(item, direction)));
                            row.append(&button);
                            button
                        },
                    );
                list.append(&row);
                LayoutRow {
                    item,
                    widget: row,
                    visible,
                    earlier,
                    later,
                }
            })
            .collect();
        let reset = gtk::Button::with_label("Восстановить раскладку панели");
        reset.set_halign(gtk::Align::Start);
        reset.connect_clicked(move |_| edit(LayoutEdit::Reset));
        widget.append(&reset);
        Self {
            widget,
            list,
            rows,
            compact,
        }
    }

    pub fn widget(&self) -> &gtk::Box {
        &self.widget
    }

    pub fn sync(&self, layout: &settings::Panel) {
        self.compact.set_active(layout.compact_tray);
        let mut previous = None;
        let unpinned = PanelItem::SHORTCUTS
            .iter()
            .filter(|item| !layout.order.contains(item));
        for (index, item) in layout.order.iter().chain(unpinned).enumerate() {
            let row = self.rows.iter().find(|row| row.item == *item).unwrap();
            if let Some(visible) = &row.visible {
                visible.set_active(layout.is_visible(*item));
            }
            row.earlier
                .set_sensitive(index > 0 && index < layout.order.len());
            row.later.set_sensitive(index + 1 < layout.order.len());
            self.list.reorder_child_after(&row.widget, previous);
            previous = Some(&row.widget);
        }
    }
}
