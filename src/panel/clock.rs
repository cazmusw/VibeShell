use super::*;

pub(super) fn paint_clock(clock: &gtk::Label, format: settings::ClockFormat) {
    if let Ok(now) = glib::DateTime::now_local()
        && let Ok(text) = now.format(format.pattern())
    {
        clock.set_text(&text);
    }
}
fn update_clock(clock: &gtk::Label, format: Rc<std::cell::Cell<settings::ClockFormat>>) {
    let delay = if let Ok(now) = glib::DateTime::now_local() {
        if let Ok(text) = now.format(format.get().pattern()) {
            clock.set_text(&text);
        }
        (60 - now.second()) as u64
    } else {
        60
    };
    let weak = clock.downgrade();
    glib::timeout_add_local_once(std::time::Duration::from_secs(delay), move || {
        if let Some(clock) = weak.upgrade() {
            update_clock(&clock, format);
        }
    });
}

pub(super) fn calendar_button(
    window: &gtk::ApplicationWindow,
    format: Rc<std::cell::Cell<settings::ClockFormat>>,
) -> gtk::MenuButton {
    let clock = gtk::Label::new(None);
    update_clock(&clock, format);

    let button = gtk::MenuButton::new();
    button.add_css_class("panel-clock");
    button.set_tooltip_text(Some("Календарь"));
    button.set_child(Some(&clock));

    let calendar = gtk::Calendar::new();
    let today = gtk::Button::with_label("Сегодня");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.append(&calendar);
    content.append(&today);
    let popup = gtk::Popover::builder()
        .position(gtk::PositionType::Bottom)
        .autohide(true)
        .child(&content)
        .build();
    crate::shell_style::panel_popup(&popup);
    popup.add_css_class("panel-calendar");

    let grid = calendar.downgrade();
    today.connect_clicked(move |_| {
        if let Some(grid) = grid.upgrade()
            && let Ok(now) = glib::DateTime::now_local()
        {
            grid.set_date(&now);
        }
    });
    let panel = window.downgrade();
    let grid = calendar.downgrade();
    popup.connect_map(move |_| {
        if let Some(grid) = grid.upgrade()
            && let Ok(now) = glib::DateTime::now_local()
        {
            grid.set_date(&now);
        }
        if let Some(panel) = panel.upgrade() {
            panel.set_keyboard_mode(KeyboardMode::Exclusive);
        }
    });
    let panel = window.downgrade();
    popup.connect_unmap(move |_| {
        if let Some(panel) = panel.upgrade() {
            panel.set_keyboard_mode(KeyboardMode::None);
        }
    });
    button.set_popover(Some(&popup));
    button
}
