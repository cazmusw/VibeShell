#[path = "compose/action_bar.rs"]
mod action_bar;
#[path = "compose/adaptive_sidebar.rs"]
mod adaptive_sidebar;
#[path = "compose/bindings.rs"]
mod bindings;
#[path = "compose/file_view.rs"]
mod file_view;
#[path = "compose/navigation_bar.rs"]
mod navigation_bar;

use super::*;

use action_bar::ActionBar;
use file_view::FileView;
use navigation_bar::NavigationBar;

impl Tab {
    pub fn new(
        directory: &gio::File,
        clipboard: Rc<Clipboard>,
        browser: Weak<Browser>,
    ) -> Rc<Self> {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let title_text = crate::virtual_pages::Page::from_uri(directory.uri().as_str())
            .map_or_else(|| display_location(directory), |page| page.title().into());
        let title = gtk::Label::new(Some(&title_text));
        title.set_width_chars((title.text().chars().count() as i32).clamp(7, 22));
        title.connect_label_notify(|title| {
            title.set_width_chars((title.text().chars().count() as i32).clamp(7, 22));
        });
        title.set_max_width_chars(24);
        title.set_ellipsize(pango::EllipsizeMode::Middle);

        let navigation = NavigationBar::append_to(&page);
        let ActionBar {
            actions_viewport,
            create,
            create_title,
            rename,
            trash,
            search,
            cut,
            copy,
            paste,
            sort,
            sort_title,
            view,
            view_title,
            filter_menu,
            filter_title,
            table_mode,
            icon_mode,
            info,
            info_title,
        } = ActionBar::append_to(&page, &navigation);

        let notice = gtk::Label::new(None);
        notice.add_css_class("files-notice");
        notice.set_wrap(true);
        notice.set_wrap_mode(pango::WrapMode::WordChar);
        notice.set_xalign(0.0);
        notice.set_selectable(true);
        notice.set_max_width_chars(60);
        notice.set_visible(false);
        page.append(&notice);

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
        let FileView {
            rows,
            filter,
            filtered,
            item_context,
            list,
            selection,
            size_sorter,
            grid,
            empty,
            content,
        } = FileView::new(window_width, &sort);
        let pinned = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let places = browser
            .upgrade()
            .expect("browser owns the new tab")
            .places(&pinned);
        let inspector = crate::inspector::Inspector::new();
        info.set_active(window_width >= 980);
        content.set_hexpand(true);
        let body = inspector.split(&content, window_width);
        let split = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&places)
            .end_child(&body)
            .wide_handle(true)
            .position(crate::PLACES_WIDTH)
            .resize_start_child(false)
            .shrink_start_child(false)
            .shrink_end_child(false)
            .build();
        let (workspace, sidebar_layout) =
            adaptive_sidebar::install(&split, &places, &navigation.places_toggle, &title);
        page.append(&workspace);
        // Preserve the menu buttons when a narrow window cannot fit their captions.
        let captions = [
            create_title,
            sort_title,
            view_title,
            filter_title,
            info_title,
        ]
        .map(|label| label.downgrade());
        let visibility = inspector.visibility.clone();
        let toggle = info.downgrade();
        let layout = move |width: i32| {
            sidebar_layout(width);
            if let Some(toggle) = toggle.upgrade() {
                for label in captions.iter().filter_map(glib::WeakRef::upgrade) {
                    label.set_visible(width >= 820);
                }
                toggle.set_visible(width >= 650);
                toggle.set_sensitive(width >= 650);
                visibility.set_layout(width >= 650 && toggle.is_active());
            }
        };
        layout(window_width);
        let resize = layout.clone();
        let viewport = actions_viewport.downgrade();
        super::widgets::on_viewport_width(&actions_viewport, move |width| {
            let outer = viewport.upgrade().and_then(|view| view.parent());
            resize(outer.map_or(width, |row| row.width().max(width)));
        });
        let viewport = actions_viewport.downgrade();
        let redraw = layout.clone();
        info.connect_toggled(move |_| {
            if let Some(row) = viewport.upgrade().and_then(|view| view.parent()) {
                redraw(row.width());
            }
        });

        let status = gtk::Label::new(None);
        status.set_xalign(0.0);
        status.set_hexpand(true);
        status.set_ellipsize(pango::EllipsizeMode::End);
        let footer = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        footer.add_css_class("files-status");
        footer.append(&status);
        let group = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        group.add_css_class("files-view-switches");
        let row_mode = crate::commands::view_button("view-list-symbolic", tr("Список"));
        row_mode.set_group(Some(&table_mode));
        table_mode.set_icon_name("x-office-spreadsheet-symbolic");
        group.append(&table_mode);
        group.append(&row_mode);
        group.append(&icon_mode);
        footer.append(&group);
        page.append(&footer);
        let NavigationBar {
            address,
            back,
            forward,
            up,
            refresh,
            empty_trash,
            ..
        } = navigation;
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
            item_context: item_context.clone(),
            view_mode: Cell::new(ViewMode::Details),
            view_switches: group,
            row_mode,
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
            folder_roster: RefCell::default(),
            open_size_paths: RefCell::default(),
            pending_size_keys: RefCell::default(),
            size_epoch: Cell::new(0),
            size_status_dirty: Cell::new(false),
            visible_folders: RefCell::default(),
            priority_pending: Cell::new(false),
        });
        *item_context.borrow_mut() = Rc::downgrade(&tab);
        crate::commands::install_filter(&filter_menu, Rc::downgrade(&tab));
        crate::commands::install_view(&view, Rc::downgrade(&tab));
        tab.connect(&list, &grid);
        let weak = Rc::downgrade(&tab);
        crate::folder_sizes::attach_profile(&tab.page, move || {
            weak.upgrade()
                .is_some_and(|tab| tab.active_browser().is_some())
        });
        tab.sync_address();
        tab.clipboard.tabs.borrow_mut().push(Rc::downgrade(&tab));
        tab.update_filter();
        tab.update_controls();
        tab
    }
}
