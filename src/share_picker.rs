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
    let russian = glib::language_names()
        .iter()
        .any(|name| name.as_str() == "ru" || name.starts_with("ru_") || name.starts_with("ru-"));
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
    let (tracker, _changes) = Tracker::new()?;
    let display = gdk::Display::default().ok_or("Wayland display is unavailable")?;
    if let Some(icons) = option_env!("MOSAIC_GTK_ICON_DIR") {
        gtk::IconTheme::for_display(&display).add_search_path(icons);
    }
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

    let dialog = gtk::Window::builder()
        .title(translate("Choose what to share"))
        .decorated(false)
        .default_width(696)
        .default_height(500)
        .css_classes(["share-picker"])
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

struct LiveSources {
    screens: HashMap<String, Option<(i32, i32)>>,
    windows: HashMap<String, String>,
}

impl LiveSources {
    fn new(tracker: &Tracker) -> Self {
        Self {
            screens: tracker
                .share_outputs()
                .map(|(name, mode)| (name.to_owned(), mode))
                .collect(),
            windows: tracker
                .share_windows()
                .map(|(id, _, app)| (id.to_owned(), app.to_owned()))
                .collect(),
        }
    }

    fn contains(&self, capture: &Capture) -> bool {
        match capture {
            Capture::Monitor(name) => self.screens.contains_key(name),
            Capture::Window(id) => self.windows.contains_key(id),
        }
    }
}

fn standalone_sources(tracker: &Tracker) -> Vec<Source> {
    let display = gdk::Display::default().unwrap();
    let monitors: HashMap<_, _> = display
        .monitors()
        .iter::<gdk::Monitor>()
        .filter_map(Result::ok)
        .filter_map(|monitor| Some((monitor.connector()?.to_string(), monitor.description()?)))
        .collect();
    let screens = tracker.share_outputs().map(|(name, _)| Source {
        capture: Capture::Monitor(name.into()),
        title: name.into(),
        detail: monitors
            .get(name)
            .map(ToString::to_string)
            .unwrap_or_default(),
        response: format!("Monitor: {name}"),
    });
    let windows = tracker.share_windows().map(|(id, title, app)| Source {
        capture: Capture::Window(id.into()),
        title: title.into(),
        detail: app.into(),
        response: format!("Window: {id}"),
    });
    screens.chain(windows).take(128).collect()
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

struct Cards {
    flow: gtk::FlowBox,
    cards: Vec<Card>,
}

struct Card {
    source: Source,
    tile: gtk::FlowBoxChild,
    picture: gtk::Picture,
    details: gtk::Label,
    resolution: gtk::Label,
}

impl Cards {
    fn update(&self, live: &LiveSources) {
        for card in &self.cards {
            let available = live.contains(&card.source.capture);
            card.tile.set_sensitive(available);
            if !available {
                if card.tile.is_selected() {
                    self.flow.unselect_child(&card.tile);
                }
                card.picture.set_paintable(gdk::Paintable::NONE);
            }
            let (details, resolution) = match &card.source.capture {
                Capture::Monitor(name) => (
                    card.source.detail.as_str(),
                    live.screens.get(name).copied().flatten(),
                ),
                Capture::Window(id) => (live.windows.get(id).map_or("", String::as_str), None),
            };
            if card.details.text() != details {
                card.details.set_tooltip_text(Some(details));
                card.details.set_text(details);
            }
            card.resolution.set_visible(resolution.is_some());
            if let Some((width, height)) = resolution {
                card.resolution.set_text(&format!("{width} × {height}"));
            }
        }
    }
}

fn make_cards(sources: &[Source], live: &LiveSources, windows: bool) -> Cards {
    let flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::Single)
        .activate_on_single_click(false)
        .homogeneous(true)
        .max_children_per_line(3)
        .row_spacing(10)
        .column_spacing(10)
        .valign(gtk::Align::Start)
        .build();
    let mut cards = Vec::new();
    for source in sources
        .iter()
        .filter(|source| matches!(source.capture, Capture::Window(_)) == windows)
    {
        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Contain)
            .can_shrink(true)
            .hexpand(true)
            .build();
        let preview = gtk::Overlay::builder()
            .width_request(190)
            .height_request(110)
            .css_classes(["share-preview"])
            .build();
        preview.set_child(Some(&gtk::Image::from_icon_name(if windows {
            "window-new-symbolic"
        } else {
            "video-display-symbolic"
        })));
        preview.add_overlay(&picture);

        let title = card_label(if source.title.is_empty() {
            translate("Untitled window")
        } else {
            &source.title
        });
        title.add_css_class("share-title");
        let check = gtk::Image::from_icon_name("object-select-symbolic");
        check.add_css_class("share-check");
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        heading.append(&title);
        heading.append(&check);
        let details = card_label("");
        details.add_css_class("share-muted");
        let resolution = card_label("");
        resolution.add_css_class("share-muted");

        let tile = gtk::FlowBoxChild::new();
        tile.add_css_class("share-card");
        let contents = gtk::Box::new(gtk::Orientation::Vertical, 5);
        contents.append(&preview);
        contents.append(&heading);
        contents.append(&details);
        contents.append(&resolution);
        tile.set_tooltip_text(Some(title.text().as_str()));
        tile.set_child(Some(&contents));
        flow.append(&tile);
        cards.push(Card {
            source: source.clone(),
            tile,
            picture,
            details,
            resolution,
        });
    }
    let cards = Cards { flow, cards };
    cards.update(live);
    cards
}

fn card_label(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(pango::EllipsizeMode::End)
        .max_width_chars(24)
        .build()
}

fn page(cards: &Cards, empty: &str) -> gtk::Widget {
    if cards.cards.is_empty() {
        let message = gtk::Label::new(Some(translate(empty)));
        message.add_css_class("share-muted");
        message.set_wrap(true);
        return message.upcast();
    }
    gtk::ScrolledWindow::builder()
        .child(&cards.flow)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .build()
        .upcast()
}

fn layout(stack: &gtk::Stack, cancel: &gtk::Button, share: &gtk::Button) -> gtk::Box {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 14);
    root.set_margin_top(20);
    root.set_margin_bottom(16);
    root.set_margin_start(20);
    root.set_margin_end(20);
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let icon = gtk::Image::from_icon_name("video-display-symbolic");
    icon.set_pixel_size(28);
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

struct Previews {
    jobs: async_channel::Sender<Capture>,
    results: async_channel::Receiver<(Capture, Option<Vec<u8>>)>,
    worker: std::thread::JoinHandle<()>,
    timer: glib::SourceId,
}

impl Previews {
    fn start(state: &Rc<Picker>, dialog: &gtk::Window) -> Self {
        let (jobs, queue) = async_channel::bounded(FIRST_PREVIEWS);
        let (send, results) = async_channel::bounded(FIRST_PREVIEWS);
        let mapped = Arc::new(AtomicBool::new(false));
        let worker = std::thread::spawn({
            let mapped = mapped.clone();
            move || {
                while let Ok(capture) = queue.recv_blocking() {
                    if send.is_closed() {
                        break;
                    }
                    let data = match &capture {
                        Capture::Monitor(name) if !mapped.load(Ordering::Relaxed) => {
                            dock_preview::capture_source("-o", name)
                        }
                        Capture::Window(id) => dock_preview::capture(id),
                        Capture::Monitor(_) => None,
                    };
                    if send.send_blocking((capture, data)).is_err() {
                        break;
                    }
                }
            }
        });

        let monitors: Vec<_> = state
            .screens
            .cards
            .iter()
            .filter(|card| card.tile.is_sensitive())
            .take(FIRST_PREVIEWS)
            .collect();
        for card in &monitors {
            let _ = jobs.try_send(card.source.capture.clone());
        }

        let timer = glib::timeout_add_local(Duration::from_millis(75), {
            let state = Rc::downgrade(state);
            let dialog = dialog.clone();
            let results = results.clone();
            let jobs = jobs.clone();
            let mut pending = monitors.len();
            let mut attempted = HashSet::new();
            let mut in_flight = false;
            let started = std::time::Instant::now();
            let mut last_refresh = started;
            move || {
                let Some(state) = state.upgrade() else {
                    return glib::ControlFlow::Continue;
                };
                while let Ok((capture, bytes)) = results.try_recv() {
                    match capture {
                        Capture::Monitor(_) => pending = pending.saturating_sub(1),
                        Capture::Window(_) => in_flight = false,
                    }
                    if let Some(card) = state.card(&capture).filter(|card| card.tile.is_sensitive())
                        && let Some(texture) = bytes.and_then(dock_preview::texture)
                    {
                        card.picture.set_paintable(Some(&texture));
                    }
                }
                if !mapped.load(Ordering::Relaxed)
                    && (pending == 0 || started.elapsed() > Duration::from_millis(650))
                {
                    mapped.store(true, Ordering::Relaxed);
                    dialog.present();
                }

                if !in_flight && state.stack.visible_child_name().as_deref() == Some(INPUT_WINDOWS)
                {
                    let fresh = state.windows.cards.iter().find(|card| {
                        card.tile.is_sensitive() && !attempted.contains(&card.source.capture)
                    });
                    let chosen = state
                        .chosen()
                        .filter(|_| last_refresh.elapsed() >= Duration::from_secs(2));
                    let target = fresh.map(|card| &card.source).or(chosen);
                    if let Some(target) = target
                        && jobs.try_send(target.capture.clone()).is_ok()
                    {
                        attempted.insert(target.capture.clone());
                        in_flight = true;
                        last_refresh = std::time::Instant::now();
                    }
                }
                glib::ControlFlow::Continue
            }
        });
        Self {
            jobs,
            results,
            worker,
            timer,
        }
    }

    fn stop(self) {
        self.timer.remove();
        self.jobs.close();
        self.results.close();
        let _ = self.worker.join();
    }
}
