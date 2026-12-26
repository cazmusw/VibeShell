mod activation;
mod banners;
mod bus;
mod history;
mod images;
mod pixels;
mod state;

use bus::Connection;
use state::{HistoryItem, Notice, NotificationImage, State};

use gtk::{gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

const VISIBLE: usize = 3;
const MAX_PENDING: usize = 48;
const MAX_HISTORY: usize = 100;
const MAX_FILE_IMAGE_QUEUE: usize = 8;

type OnDelivery = Box<dyn Fn(Option<&str>, &str)>;

pub(crate) struct Notifications {
    on_delivery: OnDelivery,
    window: gtk::ApplicationWindow,
    cards: gtk::Box,
    state: RefCell<State>,
    connection: RefCell<Option<Connection>>,
    timer: RefCell<Option<glib::SourceId>>,
    claiming: Cell<bool>,
    monitor: RefCell<Option<gdk::Monitor>>,
    banner_ids: RefCell<Vec<u32>>,
    history_rows: glib::WeakRef<gtk::ListBox>,
    history_refresh_pending: Cell<bool>,
    image_requests: async_channel::Sender<Rc<PathBuf>>,
}

impl Notifications {
    pub fn start(
        app: &gtk::Application,
        on_delivery: impl Fn(Option<&str>, &str) + 'static,
    ) -> Rc<Self> {
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .decorated(false)
            .default_width(355)
            .build();
        window.init_layer_shell();
        window.set_namespace(Some("mosaic-notifications"));
        window.set_layer(Layer::Top);
        // A passive banner is never a keyboard surface, including on first map.
        // Clicks still work; keyboard interaction belongs to notification history.
        window.set_keyboard_mode(KeyboardMode::None);
        window.set_focusable(false);
        window.set_exclusive_zone(-1);
        window.set_anchor(Edge::Top, true);
        window.set_anchor(Edge::Right, true);
        window.set_margin(Edge::Top, 48);
        window.set_margin(Edge::Right, 16);
        window.add_css_class("mosaic-notifications");
        let cards = gtk::Box::new(gtk::Orientation::Vertical, 8);
        window.set_child(Some(&cards));
        let (image_requests, image_receiver) = async_channel::bounded(MAX_FILE_IMAGE_QUEUE);
        let server = Rc::new(Self {
            on_delivery: Box::new(on_delivery),
            window,
            cards,
            state: RefCell::default(),
            connection: RefCell::default(),
            timer: RefCell::default(),
            claiming: Cell::default(),
            monitor: RefCell::default(),
            banner_ids: RefCell::default(),
            history_rows: glib::WeakRef::new(),
            history_refresh_pending: Cell::default(),
            image_requests,
        });
        server.load_images(image_receiver);
        let weak = Rc::downgrade(&server);
        gtk::prelude::WidgetExt::display(&server.window)
            .monitors()
            .connect_items_changed(move |_, _, _, _| {
                if let Some(server) = weak.upgrade() {
                    server.render();
                }
            });
        let weak = Rc::downgrade(&server);
        glib::spawn_future_local(async move {
            let bus = gio::bus_get_future(gio::BusType::Session).await;
            let Some(server) = weak.upgrade() else { return };
            let result = bus.and_then(|bus| server.register(bus));
            match result {
                Ok(()) => server.claim(),
                Err(error) => {
                    crate::diagnostics::event("shell", "notifications_bus_failed", 1);
                    eprintln!("VibeShell could not start notifications: {error}");
                }
            }
        });
        server
    }

    pub(crate) fn set_quiet(self: &Rc<Self>, quiet: bool) {
        let closed = self.state.borrow_mut().set_quiet(quiet);
        if !closed.is_empty() {
            for entry in closed {
                self.closed(&entry, 4);
            }
            self.render();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_discards_the_old_image_request_even_for_the_same_path() {
        let path = PathBuf::from("/tmp/image.png");
        let first = Rc::new(path.clone());
        let next = Rc::new(path);
        let mut state = State::default();
        let mut original = notice(":1.2", None);
        original.image.request = Some(first.clone());
        let (id, _) = state.submit(original, 0);
        assert!(state.waits_for_image(&first));
        let mut replacement = notice(":1.2", None);
        replacement.image.request = Some(next.clone());
        assert_eq!(state.submit(replacement, id).0, id);
        assert!(!state.waits_for_image(&first));
        assert_eq!(state.receive_image(&first, None), (false, false));
        assert!(state.waits_for_image(&next));
        state.receive_image(&next, None);
        assert!(!state.waits_for_image(&next));
    }

    #[test]
    fn history_updates_replacements_and_is_bounded_newest_first() {
        let mut state = State::default();
        let (id, _) = state.submit(notice(":1.2", None), 0);
        let mut replacement = notice(":1.2", None);
        replacement.summary = "updated".into();
        assert_eq!(state.submit(replacement, id).0, id);
        assert_eq!(state.history.len(), 1);
        assert_eq!(state.history[0].summary, "updated");
        for i in 0..MAX_HISTORY + 2 {
            let mut entry = notice(":1.2", None);
            entry.summary = i.to_string();
            state.submit(entry, 0);
        }
        assert_eq!(state.history.len(), MAX_HISTORY);
        assert_eq!(state.history[0].summary, (MAX_HISTORY + 1).to_string());
        assert_eq!(state.history[MAX_HISTORY - 1].summary, "2");
    }

    #[test]
    fn transient_delivery_is_not_kept_in_history_even_on_replacement() {
        let mut state = State::default();
        let (id, _) = state.submit(notice(":1.2", None), 0);
        let mut transient = notice(":1.2", None);
        transient.transient = true;
        assert_eq!(state.submit(transient, id).0, id);
        assert!(state.history.is_empty());
        assert_eq!(state.entries.len(), 1);
    }

    #[test]
    fn quiet_mode_keeps_ordinary_notifications_in_history_without_replaying() {
        let mut state = State::default();
        let (shown, _) = state.submit(notice(":1.2", None), 0);
        let mut critical = notice(":1.2", None);
        critical.critical = true;
        let (urgent, _) = state.submit(critical, 0);
        let mut closed = state.set_quiet(true);
        assert_eq!(closed.len(), 1);
        assert_eq!(closed.pop_back().unwrap().id, shown);
        let (quiet, dropped) = state.submit(notice(":1.2", None), 0);
        assert_eq!(dropped.unwrap().id, quiet);
        assert_eq!(state.history.len(), 3);
        assert!(state.set_quiet(false).is_empty());
        assert_eq!(state.entries.len(), 1);
        assert_eq!(state.entries[0].id, urgent);
    }

    fn notice(sender: &str, timeout: Option<Duration>) -> Notice {
        Notice {
            sender: sender.into(),
            timeout,
            ..Notice::default()
        }
    }

    #[test]
    fn replaces_only_the_owners_notice_and_restarts_its_timer() {
        let start = Instant::now();
        let mut state = State::default();
        let duration = Some(Duration::from_secs(5));
        let (original, _) = state.submit(notice(":1.2", duration), 0);
        state.show(start);
        let (other, _) = state.submit(notice(":1.3", duration), original);
        assert_ne!(other, original);
        let (updated, _) = state.submit(notice(":1.2", duration), original);
        assert_eq!(updated, original);
        state.show(start + Duration::from_secs(2));
        assert!(state.expire(start + Duration::from_secs(5)).is_empty());
        assert_eq!(state.expire(start + Duration::from_secs(7)).len(), 2);
    }

    #[test]
    fn queued_notifications_start_their_timeout_when_promoted() {
        let mut state = State::default();
        let now = Instant::now();
        let interval = Duration::from_secs(5);
        for _ in 0..VISIBLE + 1 {
            state.submit(notice(":1.2", Some(interval)), 0);
        }
        state.show(now);
        assert_eq!(state.expire(now + interval).len(), VISIBLE);
        state.show(now + interval);
        assert_eq!(state.entries.len(), 1);
        assert!(state.expire(now + interval).is_empty());
        assert_eq!(state.expire(now + interval * 2).len(), 1);
    }
}

#[cfg(test)]
mod activation_tests {
    use super::*;
    use activation::{DesktopSource, OpenTarget};

    fn actionable_fixture() -> Notice {
        Notice {
            sender: ":1.19".into(),
            source: DesktopSource::parse("org.mosaic.App.desktop"),
            app: "Untrusted display name".into(),
            summary: "Fixture message".into(),
            actions: vec![("default".into(), "Open".into())],
            ..Notice::default()
        }
    }

    #[test]
    fn live_default_takes_priority_but_closed_ids_are_not_replayed() {
        let mut state = State::default();
        state.submit(actionable_fixture(), 0);
        let key = state.entries[0].key();
        assert!(matches!(state.open_target(&key), Some(OpenTarget::Default)));
        let mut foreign = key.clone();
        foreign.sender = ":1.20".into();
        assert!(state.open_target(&foreign).is_none());
        state.entries.clear();
        assert!(matches!(
            state.open_target(&key),
            Some(OpenTarget::Source(_))
        ));
        state.sender_disconnected(":1.19");
        assert!(state.open_target(&key).is_none());
        assert_eq!(state.history.len(), 1);
    }

    #[test]
    fn old_click_cannot_dismiss_replacement_at_the_same_notification_id() {
        let mut state = State::default();
        let (id, _) = state.submit(actionable_fixture(), 0);
        let old = state.entries[0].key();
        let (replacement, _) = state.submit(actionable_fixture(), id);
        assert_eq!(replacement, id);
        assert!(!state.has_live_key(&old));
        assert!(state.open_target(&old).is_none());
        assert!(state.has_live_key(&state.entries[0].key()));
    }

    #[test]
    fn display_name_and_nondefault_actions_are_not_source_ids() {
        let mut state = State::default();
        let mut notice = actionable_fixture();
        notice.source = None;
        notice.app = "org.mosaic.App.desktop".into();
        notice.actions = vec![("reply".into(), "Reply".into())];
        state.submit(notice, 0);
        assert!(state.open_target(&state.entries[0].key()).is_none());
    }
}
