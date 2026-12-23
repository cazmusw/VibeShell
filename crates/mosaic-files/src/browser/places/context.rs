use super::*;

impl Sidebar {
    pub(super) fn bind_row(
        self: &Rc<Self>,
        button: &gtk::Button,
        file: &gio::File,
        kind: Kind,
        branch: Option<&gtk::ToggleButton>,
    ) {
        let secondary = gtk::GestureClick::new();
        secondary.set_button(gdk::BUTTON_SECONDARY);
        let show = {
            let sidebar = self.clone();
            let file = file.clone();
            let anchor = button.downgrade();
            move |x: i32, y: i32| {
                if let Some(anchor) = anchor.upgrade() {
                    sidebar.menu(&anchor, &file, kind, x, y);
                }
            }
        };
        let open = show.clone();
        secondary.connect_pressed(move |gesture, _, x, y| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            open(x as i32, y as i32);
        });
        button.add_controller(secondary);
        let keys = gtk::EventControllerKey::new();
        let weak = button.downgrade();
        let disclosure = branch.map(|b| b.downgrade());
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(button) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let mods = mods & gtk::accelerator_get_default_mod_mask();
            if (key == gdk::Key::Menu && mods.is_empty())
                || (key == gdk::Key::F10 && mods == gdk::ModifierType::SHIFT_MASK)
            {
                show(12, button.height() / 2);
                return glib::Propagation::Stop;
            }
            if !mods.is_empty() {
                return glib::Propagation::Proceed;
            }
            if matches!(key, gdk::Key::Left | gdk::Key::Right)
                && let Some(expand) = disclosure.as_ref().and_then(|b| b.upgrade())
            {
                let forward =
                    (key == gdk::Key::Right) != (button.direction() == gtk::TextDirection::Rtl);
                if expand.is_active() != forward {
                    expand.set_active(forward);
                    return glib::Propagation::Stop;
                }
            }
            if matches!(
                key,
                gdk::Key::Down | gdk::Key::Up | gdk::Key::Home | gdk::Key::End
            ) && let Some(root) = button.ancestor(gtk::ScrolledWindow::static_type())
            {
                let mut visible = Vec::new();
                visible_rows(&root, &mut visible);
                if let Some(i) = visible.iter().position(|b| b == &button) {
                    let j = match key {
                        gdk::Key::Home => 0,
                        gdk::Key::End => visible.len() - 1,
                        gdk::Key::Up => i.saturating_sub(1),
                        _ => (i + 1).min(visible.len() - 1),
                    };
                    visible[j].grab_focus();
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        button.add_controller(keys);
    }

    fn menu(self: &Rc<Self>, anchor: &gtk::Button, file: &gio::File, kind: Kind, x: i32, y: i32) {
        let Some(browser) = self.browser.upgrade() else {
            return;
        };
        if let Some(old) = self.popup.borrow().upgrade() {
            old.popdown();
        }
        let menu = gio::Menu::new();
        let actions = gio::SimpleActionGroup::new();
        let add = |name: &str, text: &str, callback: Box<dyn Fn()>| {
            let action = gio::SimpleAction::new(name, None);
            let callback: Rc<dyn Fn()> = callback.into();
            action.connect_activate(move |_, _| {
                // A pin action can remove the row anchoring this popover.
                let callback = callback.clone();
                glib::idle_add_local_once(move || callback());
            });
            actions.add_action(&action);
            menu.append(Some(text), Some(&format!("place.{name}")));
        };
        let weak = anchor.downgrade();
        add(
            "open",
            tr("Открыть"),
            Box::new(move || {
                if let Some(button) = weak.upgrade() {
                    button.emit_clicked();
                }
            }),
        );
        let weak = self.browser.clone();
        let target = file.clone();
        add(
            "tab",
            tr("Открыть в новой вкладке"),
            Box::new(move || {
                if let Some(browser) = weak.upgrade() {
                    let tab = browser.add_tab(target.clone());
                    if kind == Kind::Gallery {
                        tab.command(Command::Icons);
                    }
                    tab.command(Command::Refresh);
                }
            }),
        );
        if matches!(kind, Kind::Folder | Kind::Pinned)
            && let Some(path) = file.path()
        {
            let pinned = browser.is_bookmarked(&path);
            let weak = self.browser.clone();
            add(
                "pin",
                tr(if pinned {
                    "Открепить папку"
                } else {
                    "Закрепить папку слева"
                }),
                Box::new(move || {
                    if let Some(browser) = weak.upgrade() {
                        let result = if pinned {
                            browser.change_bookmark(&path, true)
                        } else {
                            browser
                                .edit_bookmarks(|store| store.pin_all(std::slice::from_ref(&path)))
                        };
                        if let Err(message) = result
                            && let Some(tab) = browser.current_tab()
                        {
                            tab.bookmark_error(&message);
                        }
                    }
                }),
            );
        }
        let popup = gtk::PopoverMenu::from_model(Some(&menu));
        popup.add_css_class("files-context-menu");
        popup.insert_action_group("place", Some(&actions));
        popup.set_has_arrow(false);
        popup.set_position(gtk::PositionType::Bottom);
        popup.set_pointing_to(Some(&gdk::Rectangle::new(x, y, 1, 1)));
        popup.set_parent(anchor);
        popup.connect_closed(|menu| unparent_popup(menu.upcast_ref()));
        self.popup.replace(popup.downgrade());
        popup.popup();
    }
}

fn visible_rows(root: &gtk::Widget, rows: &mut Vec<gtk::Button>) {
    if !root.is_mapped() {
        return;
    }
    if root.has_css_class("files-place-button")
        && let Some(button) = root.downcast_ref::<gtk::Button>()
    {
        rows.push(button.clone());
        return;
    }
    let mut child = root.first_child();
    while let Some(widget) = child {
        child = widget.next_sibling();
        visible_rows(&widget, rows);
    }
}
