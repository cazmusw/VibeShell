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

fn tr<'a>(ru: &'a str, en: &'a str) -> &'a str {
    crate::device_settings::t(ru, en)
}
fn item_name(item: PanelItem) -> &'static str {
    let (a, b) = match item {
        PanelItem::Menu => ("Меню Mosaic", "Mosaic menu"),
        PanelItem::Active => ("Активное окно", "Active window"),
        PanelItem::Status => ("Строка состояния", "Status"),
        PanelItem::Spacer => ("Свободное место", "Spacer"),
        PanelItem::Tray => ("Системный трей", "System tray"),
        PanelItem::Clock => ("Центр управления и часы", "Control center and clock"),
        PanelItem::Settings => ("Настройки", "Settings"),
        PanelItem::Wifi => ("Wi-Fi", "Wi-Fi"),
        PanelItem::Bluetooth => ("Bluetooth", "Bluetooth"),
        PanelItem::Brightness => ("Яркость", "Brightness"),
        PanelItem::Audio => ("Звук", "Audio"),
        PanelItem::Appearance => ("Оформление", "Appearance"),
        PanelItem::Dock => ("Настройки Dock", "Dock settings"),
        PanelItem::Temperatures => ("Температуры", "Temperatures"),
        PanelItem::Power => ("Питание", "Power"),
        PanelItem::Media => ("Медиа", "Media"),
        PanelItem::Notifications => ("Уведомления", "Notifications"),
    };
    tr(a, b)
}
impl LayoutEditor {
    pub fn new(edit: impl Fn(LayoutEdit) + 'static) -> Self {
        let edit = Rc::new(edit);
        let widget = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let title = gtk::Label::new(Some(tr("Верхняя панель", "Panel layout")));
        title.set_xalign(0.);
        title.add_css_class("heading");
        widget.append(&title);
        let compact = gtk::CheckButton::with_label(tr(
            "Показывать в трее только два значка",
            "Show only two tray icons",
        ));
        let change = edit.clone();
        compact.connect_toggled(move |toggle| change(LayoutEdit::CompactTray(toggle.is_active())));
        widget.append(&compact);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 4);
        widget.append(&list);
        let rows = PanelItem::BUILT_IN
            .into_iter()
            .chain(PanelItem::SHORTCUTS)
            .map(|item| {
                let shortcut = PanelItem::SHORTCUTS.contains(&item);
                let name = item_name(item);
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                row.add_css_class("settings-order-row");
                let title = gtk::Label::new(Some(name));
                title.set_wrap(true);
                title.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                title.set_xalign(0.);
                title.set_hexpand(true);
                row.append(&title);
                let visible = item.can_hide().then(|| {
                    let action = if shortcut {
                        tr("Закрепить", "Pin")
                    } else {
                        tr("Показывать", "Show")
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
                let [earlier, later] = [
                    ("go-up-symbolic", tr("Переместить выше", "Move up"), -1),
                    ("go-down-symbolic", tr("Переместить ниже", "Move down"), 1),
                ]
                .map(|(label, action, direction)| {
                    let button = gtk::Button::from_icon_name(label);
                    let accessible_name = format!("{action}: {name}");
                    button.set_tooltip_text(Some(&accessible_name));
                    button.update_property(&[gtk::accessible::Property::Label(&accessible_name)]);
                    let edit = edit.clone();
                    button.connect_clicked(move |_| edit(LayoutEdit::Move(item, direction)));
                    row.append(&button);
                    button
                });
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
        let reset = gtk::Button::with_label(tr(
            "Восстановить раскладку панели",
            "Restore default panel layout",
        ));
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
