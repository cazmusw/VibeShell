use super::*;

impl Browser {
    pub(crate) fn new(app: &gtk::Application) -> (Rc<Self>, gtk::ApplicationWindow) {
        let (width, height) = initial_window_size(display_bounds());
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title(tr("Файлы · Mosaic"))
            .default_width(width)
            .default_height(height)
            .build();
        window.add_css_class("mosaic-files");

        let titlebar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        titlebar.set_visible(false);
        window.set_titlebar(Some(&titlebar));
        install_language_action(&window);

        let notebook = gtk::Notebook::builder()
            .show_border(false)
            .scrollable(true)
            .hexpand(true)
            .vexpand(true)
            .build();
        notebook.add_css_class("files-tabs");
        // Keep a native move target before the first tab, even when tabs overflow.
        let left = gtk::WindowHandle::new();
        left.set_cursor_from_name(Some("grab"));
        let grip = gtk::DrawingArea::builder().content_width(26).build();
        grip.set_draw_func(|_, ctx, w, h| {
            ctx.set_source_rgba(0.78, 0.84, 0.94, 0.7);
            for x in [-2.5, 2.5] {
                for y in [-5., 0., 5.] {
                    ctx.arc(
                        f64::from(w) / 2. + x,
                        f64::from(h) / 2. + y,
                        1.15,
                        0.,
                        std::f64::consts::TAU,
                    );
                    let _ = ctx.fill();
                }
            }
        });
        left.set_child(Some(&grip));
        notebook.set_action_widget(&left, gtk::PackType::Start);
        let handle = gtk::WindowHandle::new();
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_size_request(62, -1);
        spacer.set_hexpand(true);
        controls.append(&spacer);
        controls.append(&gtk::WindowControls::new(gtk::PackType::End));
        handle.set_child(Some(&controls));
        notebook.set_action_widget(&handle, gtk::PackType::End);

        let browser = Rc::new_cyclic(|browser: &Weak<Self>| Self {
            window: window.downgrade(),
            notebook,
            tabs: RefCell::new(Vec::new()),
            clipboard: Rc::default(),
            bookmarks: RefCell::new(Bookmarks::load()),
            archive_copies: Default::default(),
            tab_menu: RefCell::default(),
            folder_sizes: folder_sizes::Queue::new(),
            trash: Trash::new({
                let browser = browser.clone();
                move |_| {
                    if let Some(browser) = browser.upgrade() {
                        browser.sync_trash_controls();
                    }
                }
            }),
            confirming_trash: Cell::new(false),
        });
        // The last label owns the add button, including after a drag or tab close.
        let plus = icon_button("list-add-symbolic", tr("Новая вкладка (Ctrl+T)"));
        plus.add_css_class("flat");
        plus.add_css_class("files-add-tab");
        plus.set_action_name(Some("win.new-tab"));
        let add_button = plus.downgrade();
        let move_plus = move |book: &gtk::Notebook, _: &gtk::Widget, _: u32| {
            let last = book
                .nth_page(None)
                .and_then(|page| book.tab_label(&page))
                .and_downcast::<gtk::Box>();
            let old = plus.parent().and_downcast::<gtk::Box>();
            if old == last {
                return;
            }
            if let Some(old) = old {
                old.remove(&plus);
            }
            if let Some(last) = last {
                last.append(&plus);
            }
        };
        browser.notebook.connect_page_added(move_plus.clone());
        browser.notebook.connect_page_removed(move_plus.clone());
        browser.notebook.connect_page_reordered(move_plus);
        let owner = Rc::downgrade(&browser);
        window.connect_is_active_notify(move |window| {
            if !window.is_active()
                && let Some(tab) = owner.upgrade().and_then(|b| b.current_tab())
            {
                tab.finish_address();
            }
        });
        browser.clipboard.watch(window.clipboard());
        // Only use the inside padding. GTK owns the outer resize border.
        let frame = gtk::Overlay::new();
        frame.set_child(Some(&browser.notebook));
        // GtkNotebook gives unused width to its tab strip, not the end action.
        // Recompute the native drag target whenever the tab layout changes.
        let title_drag = gtk::WindowHandle::new();
        frame.add_overlay(&title_drag);
        frame.connect_get_child_position(move |frame, child| {
            if child != &title_drag {
                return None;
            }
            let empty = gdk::Rectangle::new(0, 0, 0, 0);
            let Some(add) = add_button.upgrade().filter(|button| button.is_mapped()) else {
                return Some(empty);
            };
            let (Some(button), Some(end)) =
                (add.compute_bounds(frame), handle.compute_bounds(frame))
            else {
                return Some(empty);
            };
            let x = (button.x() + button.width()).ceil() as i32;
            Some(gdk::Rectangle::new(
                x,
                0,
                (end.x() as i32 - x).max(0),
                (end.y() + end.height()) as i32,
            ))
        });
        let edge = gtk::WindowHandle::new();
        edge.set_halign(gtk::Align::Start);
        edge.set_size_request(6, -1);
        edge.set_cursor_from_name(Some("grab"));
        frame.add_overlay(&edge);
        window.set_child(Some(&frame));
        let keep_alive = browser.clone();
        window.connect_close_request(move |_| {
            // The window owns the controller, and the controller holds the window weakly.
            keep_alive.folder_sizes.cancel();
            let menu = keep_alive.tab_menu.take();
            if let Some(menu) = menu {
                menu.popdown();
                if menu.parent().is_some() {
                    menu.unparent();
                }
            }
            glib::Propagation::Proceed
        });
        browser.install_actions(&window);
        browser.install_file_keys(&window);
        browser.install_tab_menu();
        browser.install_folder_sizes();
        (browser, window)
    }
}
