#[path = "window/chrome.rs"]
pub(super) mod chrome;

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
        crate::live_labels::title(&window, "Файлы · Mosaic");

        let tab_strip = chrome::TabStrip::new();
        window.set_titlebar(Some(&tab_strip.widget));
        install_language_action(&window);

        let notebook = chrome::notebook();
        window.set_child(Some(&notebook));

        let browser = Rc::new_cyclic(|browser: &Weak<Self>| Self {
            window: window.downgrade(),
            notebook,
            tab_strip,
            tab_chips: RefCell::default(),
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
        let owner = Rc::downgrade(&browser);
        window.connect_is_active_notify(move |window| {
            if !window.is_active()
                && let Some(tab) = owner.upgrade().and_then(|b| b.current_tab())
            {
                tab.finish_address();
            }
        });
        browser.clipboard.watch(window.clipboard());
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
        browser.install_tab_switching(&window);
        browser.install_folder_sizes();
        (browser, window)
    }
}
