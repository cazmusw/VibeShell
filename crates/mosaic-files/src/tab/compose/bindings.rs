use super::*;

#[path = "share.rs"]
mod share;

impl Tab {
    pub(super) fn connect(self: &Rc<Self>, list: &gtk::ColumnView, grid: &gtk::GridView) {
        share::install(self);
        let update_hint = {
            let weak = Rc::downgrade(self);
            move || {
                if let Some(tab) = weak.upgrade() {
                    let directory = tab.directory();
                    let page = crate::virtual_pages::Page::from_uri(directory.uri().as_str());
                    let (hint, usage) = if let Some(page) = page {
                        (
                            format!("{} · {}", tr("Поиск по системе"), page.title()),
                            tr("Введите имя файла или папки и нажмите Enter."),
                        )
                    } else {
                        (
                            format!("{}: {}", tr("Поиск"), display_location(&directory)),
                            tr("Фильтр по имени в этой папке. Enter — поиск по системе."),
                        )
                    };
                    tab.search
                        .set_tooltip_text(Some(&format!("Ctrl+F · {usage}")));
                    tab.search.set_placeholder_text(Some(&hint));
                    tab.search
                        .update_property(&[gtk::accessible::Property::Label(&hint)]);
                }
            }
        };
        update_hint();
        self.title.connect_label_notify(move |_| update_hint());
        // GtkSearchEntry debounces nonempty queries. Clearing a query has to be
        // immediate so navigation/reveal can select a target in the new model.
        let weak = Rc::downgrade(self);
        self.search.connect_search_changed(move |entry| {
            if !entry.text().is_empty()
                && let Some(tab) = weak.upgrade()
                && tab.virtual_page().is_none()
            {
                tab.update_filter();
            }
        });
        let weak = Rc::downgrade(self);
        self.search.connect_changed(move |entry| {
            if entry.text().is_empty()
                && let Some(tab) = weak.upgrade()
                && tab.virtual_page().is_none()
            {
                tab.update_filter();
            }
        });
        // A click in the file area also transfers focus when the folder is empty.
        let focus_files = gtk::GestureClick::new();
        focus_files.set_button(gdk::BUTTON_PRIMARY);
        focus_files.set_propagation_phase(gtk::PropagationPhase::Capture);
        focus_files.connect_pressed(|gesture, _, _, _| {
            if let Some(view) = gesture.widget()
                && let Some(window) = view.root().and_downcast::<gtk::Window>()
                && GtkWindowExt::focus(&window)
                    .is_none_or(|focus| focus != view && !focus.is_ancestor(&view))
            {
                view.grab_focus();
            }
        });
        self.content.add_controller(focus_files);

        let tab = Rc::downgrade(self);
        file_drag::target(
            &self.content,
            true,
            move || {
                let tab = tab.upgrade()?;
                let directory = tab.directory().path()?;
                (tab.create.is_sensitive() && !tab.clipboard.busy.get()).then_some((tab, directory))
            },
            |(tab, directory), sources| {
                if tab.directory().path().as_ref() != Some(&directory)
                    || tab.clipboard.busy.get()
                    || !tab.create.is_sensitive()
                {
                    return false;
                }
                tab.transfer_batch(Some(Batch {
                    sources,
                    kind: Kind::Copy,
                }));
                true
            },
        );
        for (button, command) in [
            (&self.back, Command::Back),
            (&self.forward, Command::Forward),
            (&self.up, Command::Up),
            (&self.refresh, Command::Refresh),
            (&self.rename, Command::Rename),
            (&self.trash, Command::Trash),
            (&self.empty_trash, Command::EmptyTrash),
            (&self.cut, Command::Clip(Kind::Move)),
            (&self.copy, Command::Clip(Kind::Copy)),
            (&self.paste, Command::Paste),
            (&self.address.edit, Command::Location),
        ] {
            let tab = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(tab) = tab.upgrade() {
                    tab.command(command);
                }
            });
        }
        let tab = Rc::downgrade(self);
        self.address.entry.connect_activate(move |entry| {
            if let Some(tab) = tab.upgrade() {
                let text = entry.text();
                tab.address.finish();
                if !text.is_empty() {
                    tab.open_request(resolve_location(&text, &tab.directory()));
                }
            }
        });
        let tab = Rc::downgrade(self);
        self.address.connect_edit_blank(move || {
            if let Some(tab) = tab.upgrade() {
                tab.command(Command::Location);
            }
        });
        let tab = Rc::downgrade(self);
        self.search.connect_activate(move |search| {
            let query = search.text();
            let query = query.trim();
            if !query.is_empty()
                && let Some(tab) = tab.upgrade()
                && !tab.mutating.get()
                && let Some(parent) = tab.parent_window()
            {
                let reveal = Rc::downgrade(&tab);
                system_search::show(&parent, query, tab.hidden.get(), move |path| {
                    if let Some(tab) = reveal.upgrade()
                        && let Some(directory) = path.parent()
                    {
                        tab.reveal(
                            gio::File::for_path(directory),
                            vec![gio::File::for_path(path)],
                        );
                    }
                });
            }
        });
        self.search
            .connect_stop_search(|search| search.set_text(""));
        let tab = Rc::downgrade(self);
        self.filtered.connect_items_changed(move |_, _, _, _| {
            if let Some(tab) = tab.upgrade() {
                tab.update_status();
            }
        });
        let tab = Rc::downgrade(self);
        self.selection.connect_selection_changed(move |_, _, _| {
            if let Some(tab) = tab.upgrade() {
                tab.close_context_menu();
                tab.update_controls();
                tab.update_status();
            }
        });
        let tab = Rc::downgrade(self);
        list.connect_activate(move |_, position| {
            if let Some(tab) = tab.upgrade() {
                tab.open_at(position);
            }
        });
        let tab = Rc::downgrade(self);
        grid.connect_activate(move |_, position| {
            if let Some(tab) = tab.upgrade() {
                tab.open_at(position);
            }
        });
        for (button, mode) in [
            (&self.table_mode, ViewMode::Details),
            (&self.row_mode, ViewMode::List),
            (&self.icon_mode, ViewMode::Medium),
        ] {
            let tab = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(tab) = tab.upgrade() {
                    tab.set_view_mode(mode);
                }
            });
        }
        let tab = Rc::downgrade(self);
        self.page.connect_unmap(move |_| {
            if let Some(tab) = tab.upgrade() {
                tab.close_context_menu();
            }
        });
        let tab = Rc::downgrade(self);
        let clear = gtk::GestureClick::new();
        clear.set_button(gdk::BUTTON_PRIMARY);
        clear.set_propagation_phase(gtk::PropagationPhase::Capture);
        clear.connect_pressed(move |gesture, _, x, y| {
            let Some(tab) = tab.upgrade() else { return };
            if gesture
                .current_event_state()
                .intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK)
            {
                return;
            }
            let mut pick = tab.content.pick(x, y, gtk::PickFlags::DEFAULT);
            while let Some(widget) = pick {
                if widget == tab.content {
                    break;
                }
                match widget.css_name().as_str() {
                    "header" | "scrollbar" | "button" | "popover" => return,
                    "row" | "child" => {
                        // Include padding around the cell. Keep the sequence available
                        // for GTK's range selection, double-click and drag handlers.
                        let mut cell = widget.first_child();
                        while let Some(child) = cell {
                            if child.activate_action("files-row.select", None).is_ok() {
                                break;
                            }
                            cell = child.first_child();
                        }
                        return;
                    }
                    _ => {}
                }
                pick = widget.parent();
            }
            tab.selection.unselect_all();
        });
        self.content.add_controller(clear);

        // Only file views own these keys. Editors, search and dialogs keep theirs.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let tab = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(tab) = tab.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let mods = modifiers & gtk::accelerator_get_default_mod_mask();
            if ((key == gdk::Key::Menu && mods.is_empty())
                || (key == gdk::Key::F10 && mods == gdk::ModifierType::SHIFT_MASK))
                && matches!(
                    tab.content.visible_child_name().as_deref(),
                    Some("details" | "icons" | "empty")
                )
                && let Some(anchor) = tab
                    .parent_window()
                    .and_then(|window| GtkWindowExt::focus(&window))
            {
                let position =
                    gtk::BitsetIter::init_first(&tab.selection.selection()).map(|(_, first)| first);
                if position.is_some() || tab.create.is_sensitive() {
                    // Anchor at keyboard focus, never at the last pointer location.
                    // An already-selected member preserves the complete group.
                    tab.show_context_menu(position, &anchor, 8.0, f64::from(anchor.height()) / 2.0);
                    if let Some(popup) = tab.context_menu.borrow().as_ref() {
                        let origin = anchor.downgrade();
                        popup.connect_parent_notify(move |popup| {
                            // Return to the exact row, not the first toolbar control.
                            // The action may subsequently focus a dialog of its own.
                            if popup.parent().is_none()
                                && let Some(origin) = origin.upgrade()
                                && origin.is_mapped()
                            {
                                origin.grab_focus();
                            }
                        });
                    }
                    return glib::Propagation::Stop;
                }
            }
            if matches!(key, gdk::Key::Delete | gdk::Key::KP_Delete)
                && !modifiers.intersects(
                    gdk::ModifierType::CONTROL_MASK
                        | gdk::ModifierType::SHIFT_MASK
                        | gdk::ModifierType::ALT_MASK
                        | gdk::ModifierType::SUPER_MASK,
                )
                && tab.trash.is_sensitive()
            {
                tab.command(Command::Trash);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.content.add_controller(keys);
        let tab = Rc::downgrade(self);
        let context_click = gtk::GestureClick::new();
        context_click.set_button(gdk::BUTTON_SECONDARY);
        context_click.set_propagation_phase(gtk::PropagationPhase::Capture);
        context_click.connect_pressed(move |gesture, _, x, y| {
            let (Some(tab), Some(anchor)) = (tab.upgrade(), gesture.widget()) else {
                return;
            };
            let mut target = anchor.pick(x, y, gtk::PickFlags::DEFAULT);
            while let Some(widget) = target {
                if widget == anchor {
                    break;
                }
                // A realized GtkColumnView row covers cell padding, column gutters
                // and the spare space after Size. Resolve its bound item instead of
                // rounding Y by a presumed height (unsafe after scroll/sort/zoom).
                if widget.css_name() == "row" && widget.is_ancestor(&tab.list) {
                    let mut cell = widget.first_child();
                    while let Some(column) = cell {
                        if let Some(item) = column.first_child()
                            && item
                                .activate_action("files-row.menu", Some(&(x, y).to_variant()))
                                .is_ok()
                        {
                            gesture.set_state(gtk::EventSequenceState::Claimed);
                            break;
                        }
                        cell = column.next_sibling();
                    }
                    return;
                }
                // Tile and compact views keep the native picking of their content.
                if (widget.has_css_class("files-name") || widget.has_css_class("files-tile"))
                    && widget.is_ancestor(&tab.grid)
                    && widget
                        .activate_action("files-row.menu", Some(&(x, y).to_variant()))
                        .is_ok()
                {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    return;
                }
                if matches!(widget.css_name().as_str(), "header" | "scrollbar") {
                    return;
                }
                target = widget.parent();
            }
            // No realized row/tile was hit. A previous group selection does
            // not turn empty folder space into a file target.
            if tab.create.is_sensitive() {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                tab.show_context_menu(None, &anchor, x, y);
            }
        });
        self.content.add_controller(context_click);
    }
}
