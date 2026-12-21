use super::*;

use super::{
    list_view::{
        MODIFIED_WIDTH, SIZE_WIDTH, TABLE_RESIZE_MARGIN, TYPE_WIDTH, file_factory, file_list,
        fit_table_columns,
    },
    widgets::{compact_toolbar, file_scroller},
};

impl Tab {
    pub fn new(
        directory: &gio::File,
        clipboard: Rc<Clipboard>,
        browser: Weak<Browser>,
    ) -> Rc<Self> {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let title = gtk::Label::new(Some(&display_location(directory)));
        title.set_width_chars((title.text().chars().count() as i32).clamp(8, 28));
        title.connect_label_notify(|title| {
            title.set_width_chars((title.text().chars().count() as i32).clamp(8, 28));
        });
        title.set_max_width_chars(29);
        title.set_ellipsize(pango::EllipsizeMode::Middle);

        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        toolbar.add_css_class("files-toolbar");
        let back = icon_button("go-previous-symbolic", tr("Назад (Alt+←)"));
        let forward = icon_button("go-next-symbolic", tr("Вперёд (Alt+→)"));
        let up = icon_button("go-up-symbolic", tr("На уровень выше (Alt+↑)"));
        let refresh = icon_button("view-refresh-symbolic", tr("Обновить (F5)"));
        let empty_trash = gtk::Button::with_label(tr("Очистить корзину"));
        empty_trash.set_visible(false);
        let address = AddressBar::new();
        toolbar.append(&back);
        toolbar.append(&forward);
        toolbar.append(&up);
        toolbar.append(&refresh);
        toolbar.append(&address.widget);
        let toolbar_viewport = compact_toolbar(&toolbar, &[&forward, &refresh], 340);
        page.append(&toolbar_viewport);

        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        actions.add_css_class("files-actions");
        let (create, create_title) = crate::commands::create_menu();
        let rename = icon_button("document-edit-symbolic", tr("Переименовать (F2)"));
        let trash = icon_button("user-trash-symbolic", tr("Переместить в корзину"));
        let search = gtk::SearchEntry::builder()
            .placeholder_text(tr("Поиск по системе"))
            .tooltip_text(tr("Введите имя файла или папки и нажмите Enter."))
            .build();
        actions.append(&create);
        actions.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        let cut = icon_button("edit-cut-symbolic", tr("Вырезать (Ctrl+X)"));
        let copy = icon_button("edit-copy-symbolic", tr("Копировать (Ctrl+C)"));
        let paste = icon_button("edit-paste-symbolic", tr("Вставить (Ctrl+V)"));
        actions.append(&cut);
        actions.append(&copy);
        actions.append(&paste);
        actions.append(&rename);
        actions.append(&trash);
        actions.append(&gtk::Separator::new(gtk::Orientation::Vertical));

        search.set_width_chars(21);
        toolbar.append(&search);
        toolbar.append(&empty_trash);
        let narrow_search = search.downgrade();
        toolbar_viewport
            .hadjustment()
            .connect_page_size_notify(move |width| {
                if let Some(search) = narrow_search.upgrade() {
                    search.set_width_chars(if width.page_size() >= 900.0 { 26 } else { 6 });
                }
            });
        let (sort, sort_title) =
            crate::commands::menu("view-sort-ascending-symbolic", tr("Сортировать"));
        let (view, view_title) = crate::commands::menu("view-list-symbolic", tr("Просмотреть"));
        let table_mode = crate::commands::view_button("view-list-symbolic", tr("Таблица"));
        let icon_mode = crate::commands::view_button("view-grid-symbolic", tr("Значки"));
        icon_mode.set_group(Some(&table_mode));
        table_mode.set_active(true);
        actions.append(&sort);
        actions.append(&view);
        actions.append(&crate::settings_button());
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        actions.append(&spacer);
        let info = gtk::ToggleButton::new();
        let caption = gtk::Box::new(gtk::Orientation::Horizontal, 7);
        caption.append(&gtk::Image::from_icon_name("sidebar-show-right-symbolic"));
        let info_title = gtk::Label::new(Some(tr("Сведения")));
        caption.append(&info_title);
        info.set_child(Some(&caption));
        info.set_tooltip_text(Some(tr("Сведения")));
        actions.append(&info);
        let actions_viewport =
            compact_toolbar(&actions, &[&rename, &trash, &cut, &copy, &paste], 860);
        page.append(&actions_viewport);

        let notice = gtk::Label::new(None);
        notice.add_css_class("files-notice");
        notice.set_wrap(true);
        notice.set_wrap_mode(pango::WrapMode::WordChar);
        notice.set_xalign(0.0);
        notice.set_selectable(true);
        notice.set_max_width_chars(60);
        notice.set_visible(false);
        page.append(&notice);

        let rows = gio::ListStore::new::<glib::BoxedAnyObject>();
        let filter = gtk::CustomFilter::new(|_| true);
        let filtered = gtk::FilterListModel::new(Some(rows.clone()), Some(filter.clone()));
        let item_context: ItemContext = Rc::default();
        let window_width = browser
            .upgrade()
            .and_then(|browser| browser.window.upgrade())
            .map_or(1000, |window| {
                if window.width() > 0 {
                    window.width()
                } else {
                    window.default_width()
                }
            });
        let name_width = (window_width
            - crate::PLACES_WIDTH
            - 3
            - MODIFIED_WIDTH
            - TYPE_WIDTH
            - SIZE_WIDTH
            - TABLE_RESIZE_MARGIN)
            .max(150);
        let (list, selection, size_sorter) = file_list(&filtered, &item_context, name_width);
        crate::commands::install_sort(&sort, &list);
        let grid = gtk::GridView::new(
            Some(selection.clone()),
            Some(file_factory(true, &item_context)),
        );
        grid.add_css_class("files-grid");
        grid.set_min_columns(1);
        grid.set_max_columns(14);
        grid.set_enable_rubberband(true);
        let empty = gtk::Label::new(None);
        empty.add_css_class("files-empty");
        empty.set_wrap(true);
        empty.set_justify(gtk::Justification::Center);
        let content = gtk::Stack::builder().vexpand(true).focusable(true).build();
        let details = file_scroller(&list, gtk::PolicyType::External);
        fit_table_columns(&list, &details.hadjustment());
        content.add_named(&details, Some("details"));
        content.add_named(&file_scroller(&grid, gtk::PolicyType::Never), Some("icons"));
        content.add_named(&empty, Some("empty"));
        let pinned = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let places = browser
            .upgrade()
            .expect("browser owns the new tab")
            .places(&pinned);
        let inspector = crate::inspector::Inspector::new();
        info.set_active(window_width >= 1100);
        let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        content.set_hexpand(true);
        body.append(&content);
        body.append(&inspector.panel);
        let split = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&places)
            .end_child(&body)
            .wide_handle(true)
            .position(crate::PLACES_WIDTH)
            .resize_start_child(false)
            .shrink_start_child(false)
            .shrink_end_child(true)
            .build();
        page.append(&split);
        // Preserve the menu buttons when a narrow window cannot fit their captions.
        let captions =
            [create_title, sort_title, view_title, info_title].map(|label| label.downgrade());
        let panel = inspector.panel.downgrade();
        let toggle = info.downgrade();
        let layout = move |width: i32| {
            if let (Some(panel), Some(toggle)) = (panel.upgrade(), toggle.upgrade()) {
                for label in captions.iter().filter_map(glib::WeakRef::upgrade) {
                    label.set_visible(width >= 615);
                }
                toggle.set_sensitive(width >= 760);
                panel.set_visible(width >= 760 && toggle.is_active());
                panel.set_width_request((width / 4).clamp(236, 340));
            }
        };
        layout(window_width);
        let resize = layout.clone();
        actions_viewport
            .hadjustment()
            .connect_page_size_notify(move |a| resize(a.page_size() as i32));
        let viewport = actions_viewport.downgrade();
        info.connect_toggled(move |_| {
            if let Some(viewport) = viewport.upgrade() {
                layout(viewport.hadjustment().page_size() as i32);
            }
        });

        let status = gtk::Label::new(None);
        status.set_xalign(0.0);
        status.set_hexpand(true);
        status.set_ellipsize(pango::EllipsizeMode::End);
        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        footer.add_css_class("files-status");
        footer.append(&status);
        footer.append(&table_mode);
        footer.append(&icon_mode);
        page.append(&footer);
        let tab = Rc::new(Self {
            page,
            title,
            history: RefCell::new(History::new(directory.uri().into())),
            request: RefCell::new(None),
            loaded: Cell::new(false),
            mutating: Cell::new(false),
            address,
            context_menu: RefCell::default(),
            search,
            hidden: Cell::new(false),
            back,
            forward,
            up,
            refresh,
            empty_trash,
            create,
            rename,
            trash,
            cut,
            copy,
            paste,
            clipboard,
            browser,
            pinned,
            inspector,
            status,
            notice,
            empty,
            content,
            list: list.clone(),
            grid: grid.clone(),
            table_mode,
            icon_mode,
            rows,
            filtered,
            filter,
            selection,
            size_sorter,
            resort_pending: Cell::new(false),
        });
        *item_context.borrow_mut() = Rc::downgrade(&tab);
        let weak = Rc::downgrade(&tab);
        crate::commands::install_view(&view, move || {
            weak.upgrade()
                .map(|tab| (tab.icon_mode.is_active(), tab.hidden.get()))
        });
        tab.connect(&list, &grid);
        tab.sync_address();
        tab.clipboard.tabs.borrow_mut().push(Rc::downgrade(&tab));
        tab.update_filter();
        tab.update_controls();
        tab
    }

    fn connect(self: &Rc<Self>, list: &gtk::ColumnView, grid: &gtk::GridView) {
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
        let tab = Rc::downgrade(self);
        self.icon_mode.connect_toggled(move |_| {
            if let Some(tab) = tab.upgrade() {
                tab.close_context_menu();
                tab.update_status();
            }
        });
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

        // Only file views own Delete. Editors, search and rename dialogs keep theirs.
        let delete = gtk::EventControllerKey::new();
        delete.set_propagation_phase(gtk::PropagationPhase::Capture);
        let tab = Rc::downgrade(self);
        delete.connect_key_pressed(move |_, key, _, modifiers| {
            if matches!(key, gdk::Key::Delete | gdk::Key::KP_Delete)
                && !modifiers.intersects(
                    gdk::ModifierType::CONTROL_MASK
                        | gdk::ModifierType::SHIFT_MASK
                        | gdk::ModifierType::ALT_MASK
                        | gdk::ModifierType::SUPER_MASK,
                )
                && let Some(tab) = tab.upgrade()
                && tab.trash.is_sensitive()
            {
                tab.command(Command::Trash);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.content.add_controller(delete);
        let tab = Rc::downgrade(self);
        let context_click = gtk::GestureClick::new();
        context_click.set_button(gdk::BUTTON_SECONDARY);
        context_click.set_propagation_phase(gtk::PropagationPhase::Capture);
        context_click.connect_released(move |gesture, _, x, y| {
            let (Some(tab), Some(anchor)) = (tab.upgrade(), gesture.widget()) else {
                return;
            };
            let mut target = anchor.pick(x, y, gtk::PickFlags::DEFAULT);
            while let Some(widget) = target {
                if widget == anchor {
                    break;
                }
                if ["files-name", "files-detail", "files-tile"]
                    .iter()
                    .any(|class| widget.has_css_class(class))
                {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    let _ = widget.activate_action("files-row.menu", Some(&(x, y).to_variant()));
                    return;
                }
                target = widget.parent();
            }
            if let Some((_, first)) = gtk::BitsetIter::init_first(&tab.selection.selection())
                && tab.selection.selection().size() > 1
            {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                tab.show_context_menu(Some(first), &anchor, x, y);
            } else if tab.create.is_sensitive() {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                tab.show_context_menu(None, &anchor, x, y);
            }
        });
        self.content.add_controller(context_click);
    }
}
