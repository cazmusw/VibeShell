#[path = "browser/actions.rs"]
mod actions;
#[path = "browser/places.rs"]
mod places;
pub(crate) use places::sync_place_selection;
#[path = "browser/sizes.rs"]
mod sizes;
#[path = "browser/tabs.rs"]
mod tabs;
#[path = "browser/trash.rs"]
mod trash_controls;
#[path = "browser/window.rs"]
mod window;

use crate::{archives, bookmarks::Bookmarks, folder_sizes, locale, tab};
use gtk::{gdk, gio, glib, prelude::*};
use locale::{Language, tr};
use mosaic_files::trash::{self, Trash, TrashState};
use mosaic_platform::diagnostics;
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::{Rc, Weak},
};
use tab::{Clipboard, Command, Tab, icon_button, unparent_popup};

pub(crate) const PLACES_WIDTH: i32 = 232;

pub(crate) fn browser_window(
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

pub(crate) struct Browser {
    pub(crate) window: glib::WeakRef<gtk::ApplicationWindow>,
    notebook: gtk::Notebook,
    tab_strip: window::chrome::TabStrip,
    tab_chips: RefCell<Vec<tabs::TabChip>>,
    tabs: RefCell<Vec<Rc<Tab>>>,
    pub(crate) clipboard: Rc<Clipboard>,
    bookmarks: RefCell<Result<Bookmarks, std::io::Error>>,
    pub(crate) archive_copies: archives::OpenCopies,
    tab_menu: RefCell<Option<gtk::Popover>>,
    pub(crate) folder_sizes: Rc<folder_sizes::Queue>,
    pub(crate) trash: Rc<Trash>,
    pub(crate) confirming_trash: Cell<bool>,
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

pub(crate) fn home() -> gio::File {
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

pub(crate) fn settings_button() -> gtk::MenuButton {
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
