#[path = "mosaic_files/address.rs"]
mod address;
#[path = "mosaic_files/admin.rs"]
mod admin;
#[path = "mosaic_files/archive_io.rs"]
mod archive_io;
#[path = "mosaic_files/archives.rs"]
mod archives;
#[path = "mosaic_files/bookmarks.rs"]
mod bookmarks;
#[path = "mosaic_files/commands.rs"]
mod commands;
#[path = "mosaic_files/file_manager_bus.rs"]
mod file_manager_bus;
#[path = "mosaic_files/filesystem.rs"]
mod filesystem;
#[path = "mosaic_files/folder_sizes.rs"]
mod folder_sizes;
#[path = "mosaic_files/inspector.rs"]
mod inspector;
#[path = "mosaic_files/navigation.rs"]
mod navigation;
#[path = "mosaic_files/photos.rs"]
mod photos;
#[path = "mosaic_files/system_search.rs"]
mod system_search;
#[path = "mosaic_files/tab.rs"]
mod tab;

use bookmarks::Bookmarks;
use gtk::{gdk, gio, glib, graphene, prelude::*};
use locale::{Language, tr};
use mosaic_shell_tools::{
    diagnostics, file_properties as properties, file_templates as templates,
    file_transfer as transfer, files_locale as locale,
    trash::{self, Trash, TrashState},
};
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::{Rc, Weak},
};
use tab::{Clipboard, Command, Tab, icon_button, unparent_popup};

const APPLICATION_ID: &str = "org.mosaic.Files";
const PLACES_WIDTH: i32 = 166;

fn main() -> glib::ExitCode {
    diagnostics::install_panic_hook("files");
    locale::initialize(&locale::preference_path());
    diagnostics::event("files", "start", 0);
    let app = gtk::Application::builder()
        .application_id(APPLICATION_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    let active: Rc<RefCell<Weak<Browser>>> = Rc::default();
    let bus_active = active.clone();
    app.connect_startup(move |app| {
        if file_manager_bus::register(app, &bus_active).is_err() {
            diagnostics::event("files", "file_manager_bus_failed", 1);
        }
        if let Some(display) = gdk::Display::default() {
            if let Some(icons) = option_env!("MOSAIC_GTK_ICON_DIR") {
                gtk::IconTheme::for_display(&display).add_search_path(icons);
            }
            gtk::Settings::for_display(&display).set_gtk_theme_name(Some("Adwaita-dark"));
            let provider = gtk::CssProvider::new();
            provider.load_from_string(include_str!("mosaic_files/style.css"));
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
            gtk::Window::set_default_icon_name("folder");
        }
        for (action, keys) in [
            ("new-tab", "<Control>t"),
            ("close-tab", "<Control>w"),
            ("back", "<Alt>Left"),
            ("forward", "<Alt>Right"),
            ("up", "<Alt>Up"),
            ("refresh", "F5"),
            ("location", "<Control>l"),
            ("search", "<Control>f"),
            ("hidden", "<Control>h"),
            ("bookmark", "<Control>d"),
            ("new-folder", "<Control><Shift>n"),
            ("rename", "F2"),
            ("properties", "<Alt>Return"),
            ("copy-path", "<Control><Shift>c"),
            ("view-details", "<Control>1"),
            ("view-icons", "<Control>2"),
        ] {
            app.set_accels_for_action(&format!("win.{action}"), &[keys]);
        }
    });
    let current = active.clone();
    app.connect_activate(move |app| {
        let (browser, window) = browser_window(app, &current);
        if browser.notebook.n_pages() == 0 {
            browser.add_tab(home()).command(Command::Refresh);
        }
        window.present();
    });
    app.connect_open(move |app, files, _| {
        let (browser, window) = browser_window(app, &active);
        for file in files {
            browser.add_tab(home()).open_request(file.clone());
        }
        window.present();
    });
    let code = app.run();
    diagnostics::event("files", "exit", i32::from(code.get()));
    code
}

fn browser_window(
    app: &gtk::Application,
    current: &RefCell<Weak<Browser>>,
) -> (Rc<Browser>, gtk::ApplicationWindow) {
    let active = current.borrow().upgrade();
    if let Some(browser) = active
        && let Some(window) = browser.window.upgrade()
    {
        return (browser, window);
    }
    let (browser, window) = Browser::new(app);
    *current.borrow_mut() = Rc::downgrade(&browser);
    (browser, window)
}

struct Browser {
    window: glib::WeakRef<gtk::ApplicationWindow>,
    notebook: gtk::Notebook,
    tabs: RefCell<Vec<Rc<Tab>>>,
    clipboard: Rc<Clipboard>,
    bookmarks: RefCell<Result<Bookmarks, std::io::Error>>,
    archive_copies: archives::OpenCopies,
    tab_menu: RefCell<Option<gtk::Popover>>,
    folder_sizes: Rc<folder_sizes::Queue>,
    trash: Rc<Trash>,
    confirming_trash: Cell<bool>,
}

#[derive(Clone, Copy)]
enum TabAction {
    MoveLeft,
    MoveRight,
    Close,
    CloseOthers,
    CloseLeft,
    CloseRight,
    Refresh,
}

impl Browser {
    fn new(app: &gtk::Application) -> (Rc<Self>, gtk::ApplicationWindow) {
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

    fn places(self: &Rc<Self>, pinned: &gtk::Box) -> gtk::ScrolledWindow {
        let places = gtk::Box::new(gtk::Orientation::Vertical, 4);
        places.add_css_class("files-places");
        let title = gtk::Label::new(Some(tr("Места")));
        title.set_xalign(0.0);
        title.add_css_class("files-places-heading");
        let heading = gtk::WindowHandle::new();
        heading.set_child(Some(&title));
        heading.set_cursor_from_name(Some("grab"));
        places.append(&heading);
        let home = home();
        self.add_place(&places, tr("Главная"), "user-home-symbolic", &home);
        places.append(pinned);
        self.populate_bookmarks(pinned);
        for (location, name, icon) in [
            (
                glib::UserDirectory::Downloads,
                tr("Загрузки"),
                "folder-download-symbolic",
            ),
            (
                glib::UserDirectory::Documents,
                tr("Документы"),
                "folder-documents-symbolic",
            ),
            (
                glib::UserDirectory::Pictures,
                tr("Изображения"),
                "folder-pictures-symbolic",
            ),
            (
                glib::UserDirectory::Music,
                tr("Музыка"),
                "folder-music-symbolic",
            ),
            (
                glib::UserDirectory::Videos,
                tr("Видео"),
                "folder-videos-symbolic",
            ),
        ] {
            if let Some(path) = glib::user_special_dir(location) {
                let file = gio::File::for_path(path);
                if !file.equal(&home) {
                    self.add_place(&places, name, icon, &file);
                }
            }
        }
        places.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        self.add_place(
            &places,
            tr("Диск"),
            "drive-harddisk-symbolic",
            &gio::File::for_path("/"),
        );
        self.add_place(
            &places,
            tr("Корзина"),
            "user-trash-symbolic",
            &gio::File::for_uri(trash::URI),
        );
        gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_width(72)
            .child(&places)
            .build()
    }

    fn add_place(self: &Rc<Self>, places: &gtk::Box, name: &str, icon: &str, file: &gio::File) {
        places.append(&self.place_button(name, icon, file));
    }

    fn place_button(self: &Rc<Self>, name: &str, icon: &str, file: &gio::File) -> gtk::Button {
        let place = gtk::Button::new();
        place.add_css_class("flat");
        place.set_has_frame(false);
        place.set_hexpand(true);
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 9);
        let image = gtk::Image::from_icon_name(icon);
        image.add_css_class(icon);
        content.append(&image);
        let label = gtk::Label::new(Some(name));
        label.set_xalign(0.0);
        label.set_max_width_chars(22);
        label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
        place.set_tooltip_text(Some(&file.parse_name()));
        content.append(&label);
        place.set_child(Some(&content));
        let browser = Rc::downgrade(self);
        let file = file.clone();
        place.connect_clicked(move |_| {
            if let Some(browser) = browser.upgrade()
                && let Some(tab) = browser.current_tab()
            {
                tab.open_directory(file.clone());
            }
        });
        place
    }

    fn is_bookmarked(&self, path: &Path) -> bool {
        self.bookmarks
            .borrow()
            .as_ref()
            .is_ok_and(|bookmarks| bookmarks.contains(path))
    }

    fn change_bookmark(self: &Rc<Self>, path: &Path, remove: bool) -> Result<(), String> {
        let mut stored = self.bookmarks.borrow_mut();
        if stored.is_err() {
            *stored = Bookmarks::load();
        }
        let bookmarks = stored.as_mut().map_err(|error| error.to_string())?;
        if remove {
            bookmarks.remove(path)
        } else {
            bookmarks.toggle(path)
        }
        .map_err(|error| error.to_string())?;
        drop(stored);
        self.refresh_bookmarks();
        Ok(())
    }

    fn refresh_bookmarks(self: &Rc<Self>) {
        for tab in self.tabs.borrow().iter() {
            self.populate_bookmarks(&tab.pinned);
        }
    }

    fn populate_bookmarks(self: &Rc<Self>, pinned: &gtk::Box) {
        while let Some(child) = pinned.first_child() {
            pinned.remove(&child);
        }
        let stored = self.bookmarks.borrow();
        let paths = stored.as_ref().map_or(&[][..], Bookmarks::paths);
        pinned.set_visible(!paths.is_empty());
        if paths.is_empty() {
            return;
        }
        let title = gtk::Label::new(Some(tr("Закреплённые")));
        title.set_xalign(0.0);
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.add_css_class("files-places-heading");
        pinned.append(&title);
        for path in paths {
            let file = gio::File::for_path(path);
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 2);
            row.append(&self.place_button(
                &filesystem::display_location(&file),
                "folder-symbolic",
                &file,
            ));
            let remove = icon_button("window-close-symbolic", tr("Открепить папку"));
            remove.add_css_class("flat");
            let browser = Rc::downgrade(self);
            let path = path.clone();
            remove.connect_clicked(move |_| {
                if let Some(browser) = browser.upgrade()
                    && let Err(error) = browser.change_bookmark(&path, true)
                    && let Some(tab) = browser.current_tab()
                {
                    tab.bookmark_error(&error);
                }
            });
            row.append(&remove);
            pinned.append(&row);
        }
    }

    fn install_actions(self: &Rc<Self>, window: &gtk::ApplicationWindow) {
        self.add_action(window, "bookmark", |browser| {
            if let Some(tab) = browser.current_tab() {
                tab.toggle_bookmark(tab.directory());
            }
        });
        self.add_action(window, "new-tab", |browser| {
            let start = browser
                .current_tab()
                .map_or_else(home, |tab| tab.directory());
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

    fn add_action(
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

    fn install_file_keys(self: &Rc<Self>, window: &gtk::ApplicationWindow) {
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

    fn install_tab_menu(self: &Rc<Self>) {
        let menu = gtk::GestureClick::new();
        menu.set_button(gdk::BUTTON_SECONDARY);
        menu.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        menu.connect_pressed(move |gesture, _, x, y| {
            let Some(browser) = weak.upgrade() else {
                return;
            };
            let point = graphene::Point::new(x as f32, y as f32);
            let tab = browser
                .tabs
                .borrow()
                .iter()
                .find(|tab| {
                    browser.notebook.tab_label(&tab.page).is_some_and(|label| {
                        let header = label
                            .parent()
                            .filter(|parent| parent.css_name() == "tab")
                            .unwrap_or(label);
                        header.is_mapped()
                            && header
                                .compute_bounds(&browser.notebook)
                                .is_some_and(|bounds| bounds.contains_point(&point))
                    })
                })
                .cloned();
            if let Some(tab) = tab {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                browser.show_tab_menu(&tab, point);
            }
        });
        self.notebook.add_controller(menu);
    }

    fn add_tab(self: &Rc<Self>, directory: gio::File) -> Rc<Tab> {
        let tab = Tab::new(&directory, self.clipboard.clone(), Rc::downgrade(self));
        let label = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let folder = gtk::Image::new();
        inspector::set_folder(&folder);
        label.append(&folder);
        label.append(&tab.title);
        let close = icon_button("window-close-symbolic", tr("Закрыть вкладку (Ctrl+W)"));
        close.add_css_class("flat");
        close.add_css_class("files-tab-close");
        label.append(&close);
        let browser = Rc::downgrade(self);
        let weak_tab = Rc::downgrade(&tab);
        close.connect_clicked(move |_| {
            if let (Some(browser), Some(tab)) = (browser.upgrade(), weak_tab.upgrade()) {
                browser.close_tab(&tab);
            }
        });
        self.tabs.borrow_mut().push(tab.clone());
        let slot = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        label.add_css_class("files-tab");
        slot.append(&label);
        let page = self.notebook.append_page(&tab.page, Some(&slot));
        self.notebook.set_tab_reorderable(&tab.page, true);
        self.notebook.set_current_page(Some(page));
        tab
    }

    fn current_tab(&self) -> Option<Rc<Tab>> {
        let page = self.notebook.nth_page(self.notebook.current_page())?;
        self.tabs
            .borrow()
            .iter()
            .find(|tab| tab.page.upcast_ref::<gtk::Widget>() == &page)
            .cloned()
    }

    fn sync_trash_controls(&self) {
        for tab in self.tabs.borrow().iter() {
            tab.update_controls();
        }
    }

    fn confirm_empty_trash(self: &Rc<Self>) {
        let Some(parent) = self.window.upgrade() else {
            return;
        };
        if self.trash.state() != TrashState::Full || self.confirming_trash.replace(true) {
            return;
        }
        self.sync_trash_controls();
        let confirmation = gtk::AlertDialog::builder()
            .message(tr("Очистить корзину?"))
            .detail(tr("Файлы будут удалены без возможности восстановления."))
            .buttons([tr("Отмена"), tr("Удалить файлы")])
            .cancel_button(0)
            .default_button(0)
            .modal(true)
            .build();
        let browser = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let accepted = confirmation.choose_future(Some(&parent)).await == Ok(1);
            let Some(browser) = browser.upgrade() else {
                return;
            };
            browser.confirming_trash.set(false);
            if accepted {
                let hold = parent.application().map(|app| app.hold());
                let weak = Rc::downgrade(&browser);
                browser.trash.clear_confirmed(move |result| {
                    let _hold = hold;
                    if let Some(browser) = weak.upgrade() {
                        browser.trash_cleared(result);
                    }
                });
            }
            browser.sync_trash_controls();
        });
    }

    fn trash_cleared(&self, result: Result<(), glib::Error>) {
        let root = gio::File::for_uri(trash::URI);
        for tab in self.tabs.borrow().clone() {
            let current = tab.directory();
            if current.equal(&root) {
                tab.command(Command::Refresh);
            } else if current.has_uri_scheme("trash") {
                tab.open_directory(root.clone());
            }
        }
        if let Err(error) = result
            && let Some(window) = self.window.upgrade()
        {
            diagnostics::event("files", "empty_trash_failed", 1);
            gtk::AlertDialog::builder()
                .message(tr("Не удалось полностью очистить корзину"))
                .detail(error.message())
                .modal(true)
                .build()
                .show(Some(&window));
        }
    }

    fn install_folder_sizes(self: &Rc<Self>) {
        let browser = Rc::downgrade(self);
        self.notebook.connect_page_notify(move |_| {
            if let Some(browser) = browser.upgrade() {
                browser.refresh_folder_sizes();
            }
        });
        let browser = Rc::downgrade(self);
        glib::timeout_add_local(folder_sizes::REFRESH_INTERVAL, move || {
            let Some(browser) = browser.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if !browser.folder_sizes.busy() {
                browser.refresh_folder_sizes();
            }
            glib::ControlFlow::Continue
        });
    }

    fn refresh_folder_sizes(&self) {
        if let Some(tab) = self.current_tab() {
            tab.schedule_folder_sizes();
        } else {
            self.folder_sizes.cancel();
        }
    }

    fn close_tab(&self, tab: &Rc<Tab>) {
        let Some(page) = self.notebook.page_num(&tab.page) else {
            return;
        };
        if self.notebook.n_pages() == 1 {
            if let Some(window) = self.window.upgrade() {
                window.close();
            }
        } else {
            self.remove_page(page);
        }
    }

    fn remove_page(&self, page: u32) {
        if let Some(widget) = self.notebook.nth_page(Some(page)) {
            self.notebook.remove_page(Some(page));
            self.tabs
                .borrow_mut()
                .retain(|tab| tab.page.upcast_ref::<gtk::Widget>() != &widget);
        }
    }

    fn show_tab_menu(self: &Rc<Self>, tab: &Rc<Tab>, point: graphene::Point) {
        let Some(index) = self.notebook.page_num(&tab.page) else {
            return;
        };
        let count = self.notebook.n_pages();
        let old = self.tab_menu.borrow_mut().take();
        if let Some(old) = old {
            old.popdown();
            unparent_popup(&old);
        }
        let menu = gtk::Box::new(gtk::Orientation::Vertical, 1);
        menu.add_css_class("files-context-actions");
        let popup = gtk::Popover::new();
        popup.add_css_class("files-context-menu");
        popup.set_has_arrow(false);
        popup.set_position(gtk::PositionType::Bottom);
        popup.set_pointing_to(Some(&gdk::Rectangle::new(
            point.x() as i32,
            point.y() as i32,
            1,
            1,
        )));
        popup.set_child(Some(&menu));
        popup.set_parent(&self.notebook);

        for (section_number, items) in [
            &[
                (tr("Переместить влево"), TabAction::MoveLeft, index > 0),
                (
                    tr("Переместить вправо"),
                    TabAction::MoveRight,
                    index + 1 < count,
                ),
            ][..],
            &[
                (tr("Закрыть вкладку"), TabAction::Close, true),
                (
                    tr("Закрыть другие вкладки"),
                    TabAction::CloseOthers,
                    count > 1,
                ),
                (tr("Закрыть вкладки слева"), TabAction::CloseLeft, index > 0),
                (
                    tr("Закрыть вкладки справа"),
                    TabAction::CloseRight,
                    index + 1 < count,
                ),
                (tr("Обновить"), TabAction::Refresh, true),
            ],
        ]
        .into_iter()
        .enumerate()
        {
            if section_number != 0 {
                menu.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            }
            for &(name, action, enabled) in items {
                let button = gtk::Button::with_label(name);
                button.add_css_class("flat");
                button.set_sensitive(enabled);
                if let Some(label) = button.child().and_downcast::<gtk::Label>() {
                    label.set_xalign(0.0);
                }
                let browser = Rc::downgrade(self);
                let target = Rc::downgrade(tab);
                let weak_popup = popup.downgrade();
                button.connect_clicked(move |_| {
                    if let Some(popup) = weak_popup.upgrade() {
                        popup.popdown();
                    }
                    let browser = browser.clone();
                    let target = target.clone();
                    glib::idle_add_local_once(move || {
                        if let (Some(browser), Some(target)) = (browser.upgrade(), target.upgrade())
                        {
                            browser.run_tab_action(&target, action);
                        }
                    });
                });
                menu.append(&button);
            }
        }
        let browser = Rc::downgrade(self);
        popup.connect_closed(move |popup| {
            if let Some(browser) = browser.upgrade() {
                let mut current = browser.tab_menu.borrow_mut();
                if current.as_ref() == Some(popup) {
                    current.take();
                }
            }
            unparent_popup(popup);
        });
        self.tab_menu.replace(Some(popup.clone()));
        popup.popup();
    }

    fn run_tab_action(&self, tab: &Rc<Tab>, action: TabAction) {
        let Some(index) = self.notebook.page_num(&tab.page) else {
            return;
        };
        let count = self.notebook.n_pages();
        let pages = match action {
            TabAction::MoveLeft => {
                if index > 0 {
                    self.notebook.reorder_child(&tab.page, Some(index - 1));
                }
                return;
            }
            TabAction::MoveRight => {
                if index + 1 < count {
                    self.notebook.reorder_child(&tab.page, Some(index + 1));
                }
                return;
            }
            TabAction::Close => return self.close_tab(tab),
            TabAction::Refresh => return tab.command(Command::Refresh),
            TabAction::CloseOthers => 0..count,
            TabAction::CloseLeft => 0..index,
            TabAction::CloseRight => index + 1..count,
        };
        self.notebook.set_current_page(Some(index));
        for page in pages.rev().filter(|page| *page != index) {
            self.remove_page(page);
        }
    }
}

fn home() -> gio::File {
    gio::File::for_path(glib::home_dir())
}

fn install_language_action(window: &gtk::ApplicationWindow) {
    let action = gio::SimpleAction::new_stateful(
        "language",
        Some(glib::VariantTy::STRING),
        &locale::current().code().to_variant(),
    );
    let parent = window.downgrade();
    action.connect_change_state(move |action, value| {
        let Some(value) = value else {
            return;
        };
        let Some(language) = value.str().and_then(Language::from_code) else {
            return;
        };
        if action.state().as_ref() == Some(value) {
            return;
        }
        let Some(window) = parent.upgrade() else {
            return;
        };
        let dialog = gtk::AlertDialog::builder().buttons([tr("ОК")]).modal(true);
        match language.save(&locale::preference_path()) {
            Ok(()) => {
                action.set_state(value);
                if language != locale::current() {
                    dialog
                        .message(tr("Язык интерфейса сохранён"))
                        .detail(tr("Перезапустите Mosaic Files, чтобы применить язык."))
                        .build()
                        .show(Some(&window));
                }
            }
            Err(error) => dialog
                .message(tr("Не удалось сохранить язык интерфейса"))
                .detail(error.to_string())
                .build()
                .show(Some(&window)),
        }
    });
    window.add_action(&action);
}

fn settings_button() -> gtk::MenuButton {
    let languages = gio::Menu::new();
    for language in Language::ALL {
        let item = gio::MenuItem::new(Some(language.name()), None);
        item.set_action_and_target_value(Some("win.language"), Some(&language.code().to_variant()));
        languages.append_item(&item);
    }
    let menu = gio::Menu::new();
    menu.append_submenu(Some(tr("Язык интерфейса")), &languages);
    let button = gtk::MenuButton::builder()
        .icon_name("view-more-horizontal-symbolic")
        .menu_model(&menu)
        .tooltip_text(tr("Настройки проводника"))
        .build();
    button.update_property(&[gtk::accessible::Property::Label(tr("Настройки проводника"))]);
    button.add_css_class("flat");
    button
}

fn display_bounds() -> Option<(i32, i32)> {
    let monitors = gdk::Display::default()?.monitors();
    // The compositor chooses the output when a new window is presented.
    (0..monitors.n_items())
        .filter_map(|index| monitors.item(index)?.downcast::<gdk::Monitor>().ok())
        .map(|monitor| monitor.geometry())
        .filter(|geometry| geometry.width() > 0 && geometry.height() > 0)
        .map(|geometry| (geometry.width(), geometry.height()))
        .reduce(|(width, height), (other_width, other_height)| {
            (width.min(other_width), height.min(other_height))
        })
}

fn initial_window_size(bounds: Option<(i32, i32)>) -> (i32, i32) {
    let Some((width, height)) = bounds else {
        return (1500, 990);
    };
    let (preferred_width, preferred_height) = if width <= 1280 || height <= 720 {
        (1000, 660)
    } else {
        (1500, 990)
    };
    (preferred_width.min(width), preferred_height.min(height))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_window_fits_the_available_display() {
        assert_eq!(initial_window_size(None), (1500, 990));
        assert_eq!(initial_window_size(Some((1920, 1080))), (1500, 990));
        assert_eq!(initial_window_size(Some((1280, 720))), (1000, 660));
        assert_eq!(initial_window_size(Some((1600, 900))), (1500, 900));
        assert_eq!(initial_window_size(Some((800, 600))), (800, 600));
    }
}
