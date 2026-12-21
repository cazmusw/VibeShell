use super::*;

pub(super) fn bind_keys(window: &gtk::ApplicationWindow, menu: &Rc<menu::DesktopMenu>) {
    use crate::file_transfer::Kind;
    let keyboard = gtk::EventControllerKey::new();
    keyboard.set_propagation_phase(gtk::PropagationPhase::Capture);
    let menu = menu.clone();
    keyboard.connect_key_pressed(move |_, key, _, modifiers| {
        if menu.popup_open()
            || modifiers.intersects(
                gdk::ModifierType::SHIFT_MASK
                    | gdk::ModifierType::ALT_MASK
                    | gdk::ModifierType::SUPER_MASK,
            )
        {
            return glib::Propagation::Proceed;
        }
        if modifiers.contains(gdk::ModifierType::CONTROL_MASK) {
            match key.to_lower() {
                gdk::Key::a => menu.select_all(),
                gdk::Key::c => menu.clip(Kind::Copy),
                gdk::Key::x => menu.clip(Kind::Move),
                gdk::Key::v => menu.paste_selection(),
                _ => return glib::Propagation::Proceed,
            }
        } else {
            match key {
                gdk::Key::Escape => menu.clear_selection(),
                gdk::Key::Delete => menu.trash_selection(),
                gdk::Key::F2 => menu.rename_selection(),
                _ => return glib::Propagation::Proceed,
            }
        }
        glib::Propagation::Stop
    });
    window.add_controller(keyboard);
}
