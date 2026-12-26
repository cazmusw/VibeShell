mod cards;
mod previews;
mod sources;

use cards::{Card, Cards, make_cards, page};
use previews::Previews;
use sources::{LiveSources, standalone_sources};

use crate::{
    dock_preview,
    share_sources::{Capture, Source},
    toplevel::Tracker,
};
use gtk::{gdk, glib, pango, prelude::*};
use gtk4_layer_shell::{KeyboardMode, Layer, LayerShell};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const INPUT_MONITORS: &str = "screens";
const INPUT_WINDOWS: &str = "windows";
const FIRST_PREVIEWS: usize = 8;

type SourcesTracker = Rc<RefCell<Tracker>>;

fn translate(message: &str) -> &str {
    let russian = mosaic_design::language_override()
        .map(|en| !en)
        .unwrap_or_else(|| {
            glib::language_names().iter().any(|name| {
                name.as_str() == "ru" || name.starts_with("ru_") || name.starts_with("ru-")
            })
        });
    if !russian {
        return message;
    }
    include_str!("../assets/i18n/mosaic-share-picker-ru.tsv")
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .find_map(|(source, text)| (source == message).then_some(text))
        .unwrap_or(message)
}

pub fn pick(offered: Option<Vec<Source>>) -> Result<Option<String>, Box<dyn std::error::Error>> {
    gtk::init()?;
    let (tracker, _changes) = Tracker::new(false)?;
    let display = gdk::Display::default().ok_or("Wayland display is unavailable")?;
    if let Some(icons) = option_env!("MOSAIC_GTK_ICON_DIR") {
        gtk::IconTheme::for_display(&display).add_search_path(icons);
    }
    let _theme = mosaic_design::attach_display(&display);
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("../assets/share-picker.css"));
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    let mut sources = offered.unwrap_or_else(|| standalone_sources(&tracker.borrow()));
    sources.sort_by(|a, b| a.title.cmp(&b.title));
    let live = LiveSources::new(&tracker.borrow());
    let screens = make_cards(&sources, &live, false);
    let windows = make_cards(&sources, &live, true);
    let stack = gtk::Stack::new();
    stack.add_titled(
        &page(&screens, "No screens are available for this request."),
        Some(INPUT_MONITORS),
        translate("Screens"),
    );
    stack.add_titled(
        &page(&windows, "No windows are available for this request."),
        Some(INPUT_WINDOWS),
        translate("Windows"),
    );
    if screens.cards.is_empty() && !windows.cards.is_empty() {
        stack.set_visible_child_name(INPUT_WINDOWS);
    }

    // Layer-shell chooses the output. Fit even the smallest connected output;
    // a source preview is never a reason to clip the confirmation controls.
    let monitors = display.monitors();
    let (width, height) = (0..monitors.n_items())
        .filter_map(|i| monitors.item(i).and_downcast::<gdk::Monitor>())
        .map(|m| m.geometry())
        .fold((672, 476), |(w, h), r| {
            (
                w.min((r.width() - 24).max(1)),
                h.min((r.height() - 24).max(1)),
            )
        });
    let dialog = gtk::Window::builder()
        .title(translate("Choose what to share"))
        .decorated(false)
        .default_width(width)
        .default_height(height)
        .css_classes(["share-picker", "mosaic-surface"])
        .build();
    if gtk4_layer_shell::is_supported() {
        dialog.init_layer_shell();
        dialog.set_namespace(Some("mosaic-share-picker"));
        dialog.set_layer(Layer::Overlay);
        dialog.set_keyboard_mode(KeyboardMode::Exclusive);
    }
    let share = gtk::Button::with_label(translate("Share"));
    share.add_css_class("suggested-action");
    share.set_sensitive(false);
    let cancel = gtk::Button::with_label(translate("Cancel"));

    dialog.set_child(Some(&layout(&stack, &cancel, &share)));
    dialog.set_default_widget(Some(&share));

    let event_loop = glib::MainLoop::new(None, false);
    dialog.connect_close_request({
        let event_loop = event_loop.clone();
        move |_| {
            event_loop.quit();
            glib::Propagation::Stop
        }
    });
    cancel.connect_clicked({
        let event_loop = event_loop.clone();
        move |_| event_loop.quit()
    });
    let keyboard = gtk::EventControllerKey::new();
    keyboard.connect_key_pressed({
        let event_loop = event_loop.clone();
        move |_, key, _, _| {
            if key == gdk::Key::Escape {
                event_loop.quit();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        }
    });
    dialog.add_controller(keyboard);

    let state = Rc::new(Picker {
        screens,
        windows,
        stack,
        share,
        tracker,
    });
    let refresh = {
        let state = Rc::downgrade(&state);
        move || {
            if let Some(state) = state.upgrade() {
                state.refresh();
            }
        }
    };
    state.screens.flow.connect_selected_children_changed({
        let refresh = refresh.clone();
        move |_| refresh()
    });
    state.windows.flow.connect_selected_children_changed({
        let refresh = refresh.clone();
        move |_| refresh()
    });
    state.stack.connect_visible_child_name_notify({
        let refresh = refresh.clone();
        move |_| refresh()
    });
    let update = glib::timeout_add_local(Duration::from_millis(330), move || {
        refresh();
        glib::ControlFlow::Continue
    });
    state.refresh();

    let response = Rc::new(RefCell::new(None));
    state.share.connect_clicked({
        let response = response.clone();
        let event_loop = event_loop.clone();
        let state = Rc::downgrade(&state);
        move |_| {
            let Some(state) = state.upgrade() else { return };
            let Some(source) = state.chosen() else { return };
            if LiveSources::new(&state.tracker.borrow()).contains(&source.capture) {
                *response.borrow_mut() = Some(source.response.clone());
                event_loop.quit();
            } else {
                state.refresh();
            }
        }
    });

    let previews = Previews::start(&state, &dialog);
    event_loop.run();
    update.remove();
    dialog.destroy();
    previews.stop();
    Ok(response.take())
}

struct Picker {
    screens: Cards,
    windows: Cards,
    stack: gtk::Stack,
    share: gtk::Button,
    tracker: SourcesTracker,
}

impl Picker {
    fn current(&self) -> &Cards {
        if self.stack.visible_child_name().as_deref() == Some(INPUT_WINDOWS) {
            &self.windows
        } else {
            &self.screens
        }
    }

    fn chosen(&self) -> Option<&Source> {
        let cards = self.current();
        let index = cards.flow.selected_children().first()?.index();
        Some(&cards.cards.get(index as usize)?.source)
    }

    fn refresh(&self) {
        let live = LiveSources::new(&self.tracker.borrow());
        self.screens.update(&live);
        self.windows.update(&live);
        self.share.set_sensitive(
            self.chosen()
                .is_some_and(|source| live.contains(&source.capture)),
        );
    }

    fn card(&self, target: &Capture) -> Option<&Card> {
        self.screens
            .cards
            .iter()
            .chain(&self.windows.cards)
            .find(|card| &card.source.capture == target)
    }
}

fn layout(stack: &gtk::Stack, cancel: &gtk::Button, share: &gtk::Button) -> gtk::Box {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 12);
    root.set_margin_top(20);
    root.set_margin_bottom(16);
    root.set_margin_start(20);
    root.set_margin_end(20);
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let icon = gtk::Image::from_icon_name("video-display-symbolic");
    icon.set_pixel_size(20);
    heading.append(&icon);
    let labels = gtk::Box::new(gtk::Orientation::Vertical, 3);
    let title = gtk::Label::new(Some(translate("Choose what to share")));
    title.set_xalign(0.0);
    title.add_css_class("share-heading");
    let subtitle = gtk::Label::new(Some(translate(
        "Select a screen or window to start sharing.",
    )));
    subtitle.set_xalign(0.0);
    subtitle.set_wrap(true);
    subtitle.add_css_class("share-muted");
    labels.append(&title);
    labels.append(&subtitle);
    heading.append(&labels);
    root.append(&heading);

    let tabs = gtk::StackSwitcher::builder()
        .stack(stack)
        .halign(gtk::Align::Start)
        .build();
    root.append(&tabs);
    stack.set_vexpand(true);
    root.append(stack);
    root.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    buttons.append(cancel);
    buttons.append(share);
    root.append(&buttons);
    root
}
