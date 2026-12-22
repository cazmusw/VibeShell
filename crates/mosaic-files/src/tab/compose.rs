#[path = "compose/action_bar.rs"]
mod action_bar;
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
        let title = gtk::Label::new(Some(&display_location(directory)));
        title.set_width_chars((title.text().chars().count() as i32).clamp(8, 28));
        title.connect_label_notify(|title| {
            title.set_width_chars((title.text().chars().count() as i32).clamp(8, 28));
        });
        title.set_max_width_chars(29);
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
}
