use super::*;

impl Browser {
    pub(super) fn install_actions(self: &Rc<Self>, window: &gtk::ApplicationWindow) {
        self.add_action(window, "bookmark", |browser| {
            if let Some(tab) = browser.current_tab() {
                tab.toggle_bookmark(tab.directory());
            }
        });
        self.add_action(window, "new-tab", |browser| {
            let start = browser.current_tab().map_or_else(
                || crate::virtual_pages::Page::Home.location(),
                |tab| tab.directory(),
            );
            browser.add_tab(start).command(Command::Refresh);
        });
        self.add_action(window, "close-tab", |browser| {
            if let Some(tab) = browser.current_tab() {
                browser.close_tab(&tab);
            }
        });
        for (name, command) in [
            ("back", Command::Back),
            ("forward", Command::Forward),
            ("up", Command::Up),
            ("refresh", Command::Refresh),
            ("location", Command::Location),
            ("search", Command::Search),
            ("hidden", Command::Hidden),
            ("new-folder", Command::NewFolder),
            ("new-file", Command::NewFile),
            ("rename", Command::Rename),
            ("properties", Command::Properties),
            ("copy-path", Command::CopyPath),
            ("view-details", Command::Details),
            ("view-icons", Command::Icons),
        ] {
            self.add_action(window, name, move |browser| {
                if let Some(tab) = browser.current_tab() {
                    tab.command(command);
                }
            });
        }
    }

    pub(super) fn add_action(
        self: &Rc<Self>,
        window: &gtk::ApplicationWindow,
        name: &str,
        run: impl Fn(&Rc<Self>) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        let action = gio::SimpleAction::new(name, None);
        action.connect_activate(move |_, _| {
            if let Some(browser) = weak.upgrade() {
                run(&browser);
            }
        });
        window.add_action(&action);
    }

    pub(super) fn install_file_keys(self: &Rc<Self>, window: &gtk::ApplicationWindow) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let browser = Rc::downgrade(self);
        let weak_window = window.downgrade();
        keys.connect_key_pressed(move |controller, _, _, modifiers| {
            let relevant = gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::SHIFT_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::SUPER_MASK;
            if modifiers & relevant != gdk::ModifierType::CONTROL_MASK
                || weak_window
                    .upgrade()
                    .and_then(|window| GtkWindowExt::focus(&window))
                    .is_some_and(|focus| {
                        std::iter::successors(Some(focus), WidgetExt::parent).any(|widget| {
                            widget.is::<gtk::Editable>()
                                || widget.is::<gtk::TextView>()
                                || widget
                                    .downcast_ref::<gtk::Label>()
                                    .is_some_and(gtk::Label::is_selectable)
                        })
                    })
            {
                return glib::Propagation::Proceed;
            }
            let Some(event) = controller
                .current_event()
                .and_then(|event| event.downcast::<gdk::KeyEvent>().ok())
            else {
                return glib::Propagation::Proceed;
            };
            let shortcuts = [gdk::Key::a, gdk::Key::x, gdk::Key::c, gdk::Key::v];
            // A partial match uses the accelerator's keyboard group.
            let Some(key) = [gdk::KeyMatch::Exact, gdk::KeyMatch::Partial]
                .into_iter()
                .find_map(|quality| {
                    shortcuts
                        .into_iter()
                        .find(|key| event.matches(*key, gdk::ModifierType::CONTROL_MASK) == quality)
                })
            else {
                return glib::Propagation::Proceed;
            };
            browser
                .upgrade()
                .and_then(|browser| browser.current_tab())
                .map_or(glib::Propagation::Proceed, |tab| tab.handle_file_key(key))
        });
        window.add_controller(keys);
    }
}
