mod pixels;

use gtk::{gdk, gio, glib, prelude::*};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

const API: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const VISIBLE: usize = 3;
const MAX_PENDING: usize = 48;
const MAX_HISTORY: usize = 100;
const MAX_FILE_IMAGE_QUEUE: usize = 8;
const XML: &str = r#"<node><interface name="org.freedesktop.Notifications">
  <method name="GetCapabilities"><arg name="capabilities" type="as" direction="out"/></method>
  <method name="GetServerInformation">
    <arg name="name" type="s" direction="out"/><arg name="vendor" type="s" direction="out"/>
    <arg name="version" type="s" direction="out"/><arg name="spec_version" type="s" direction="out"/>
  </method>
  <method name="Notify">
    <arg name="app_name" type="s" direction="in"/><arg name="replaces_id" type="u" direction="in"/>
    <arg name="app_icon" type="s" direction="in"/><arg name="summary" type="s" direction="in"/>
    <arg name="body" type="s" direction="in"/><arg name="actions" type="as" direction="in"/>
    <arg name="hints" type="a{sv}" direction="in"/><arg name="expire_timeout" type="i" direction="in"/>
    <arg name="id" type="u" direction="out"/>
  </method>
  <method name="CloseNotification"><arg name="id" type="u" direction="in"/></method>
  <signal name="NotificationClosed"><arg name="id" type="u"/><arg name="reason" type="u"/></signal>
  <signal name="ActionInvoked"><arg name="id" type="u"/><arg name="action_key" type="s"/></signal>
</interface></node>"#;

#[derive(Default)]
struct Notice {
    id: u32,
    sender: String,
    app: String,
    icon: Option<String>,
    image: NotificationImage,
    summary: String,
    body: String,
    actions: Vec<(String, String)>,
    critical: bool,
    transient: bool,
    timeout: Option<Duration>,
    deadline: Option<Instant>,
}

struct HistoryItem {
    id: u32,
    app: String,
    summary: String,
    body: String,
    time: glib::GString,
    image: NotificationImage,
}

#[derive(Clone, Default)]
struct NotificationImage {
    texture: Option<gdk::Texture>,
    request: Option<Rc<PathBuf>>,
}

impl NotificationImage {
    fn waits_for(&self, request: &Rc<PathBuf>) -> bool {
        self.request
            .as_ref()
            .is_some_and(|pending| Rc::ptr_eq(pending, request))
    }

    fn receive(&mut self, request: &Rc<PathBuf>, texture: Option<&gdk::Texture>) -> bool {
        if !self.waits_for(request) {
            return false;
        }
        self.request = None;
        if let Some(texture) = texture {
            self.texture = Some(texture.clone());
            return true;
        }
        false
    }
}

#[derive(Default)]
struct State {
    next_id: u32,
    entries: VecDeque<Notice>,
    history: VecDeque<HistoryItem>,
    quiet: bool,
}

impl State {
    fn submit(&mut self, mut notice: Notice, replaces: u32) -> (u32, Option<Notice>) {
        let replacement = self
            .entries
            .iter()
            .position(|entry| entry.id == replaces && entry.sender == notice.sender);
        let id = if replacement.is_some() {
            replaces
        } else {
            loop {
                self.next_id = self.next_id.wrapping_add(1).max(1);
                if self.entries.iter().all(|entry| entry.id != self.next_id) {
                    break self.next_id;
                }
            }
        };
        notice.id = id;
        self.remember(&notice);
        if self.quiet && !notice.critical {
            if let Some(index) = replacement {
                self.entries.remove(index);
            }
            return (id, Some(notice));
        }
        if let Some(index) = replacement {
            self.entries[index] = notice;
            return (id, None);
        }
        let removed = (self.entries.len() >= MAX_PENDING)
            .then(|| self.entries.remove(VISIBLE).expect("pending notification"));
        self.entries.push_back(notice);
        (id, removed)
    }

    fn remember(&mut self, notice: &Notice) {
        self.history.retain(|entry| entry.id != notice.id);
        if notice.transient {
            return;
        }
        let time = glib::DateTime::now_local()
            .and_then(|now| now.format("%H:%M"))
            .unwrap_or_default();
        self.history.push_front(HistoryItem {
            id: notice.id,
            app: notice.app.clone(),
            summary: notice.summary.clone(),
            body: notice.body.clone(),
            time,
            image: notice.image.clone(),
        });
        self.history.truncate(MAX_HISTORY);
    }

    fn waits_for_image(&self, request: &Rc<PathBuf>) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.image.waits_for(request))
            || self
                .history
                .iter()
                .any(|item| item.image.waits_for(request))
    }

    fn receive_image(
        &mut self,
        request: &Rc<PathBuf>,
        texture: Option<&gdk::Texture>,
    ) -> (bool, bool) {
        let visible = self
            .entries
            .iter_mut()
            .enumerate()
            .find(|(_, entry)| entry.image.waits_for(request))
            .is_some_and(|(index, entry)| entry.image.receive(request, texture) && index < VISIBLE);
        let history = self
            .history
            .iter_mut()
            .any(|item| item.image.receive(request, texture));
        (visible, history)
    }

    fn set_quiet(&mut self, quiet: bool) -> VecDeque<Notice> {
        if std::mem::replace(&mut self.quiet, quiet) == quiet || !quiet {
            return VecDeque::new();
        }
        let (remaining, closed) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|entry| entry.critical);
        self.entries = remaining;
        closed
    }

    fn show(&mut self, now: Instant) {
        for entry in self.entries.iter_mut().take(VISIBLE) {
            if let Some(timeout) = entry.timeout {
                entry.deadline.get_or_insert(now + timeout);
            }
        }
    }

    fn expire(&mut self, now: Instant) -> Vec<Notice> {
        let mut closed = Vec::new();
        let mut index = 0;
        while index < self.entries.len() {
            if self.entries[index]
                .deadline
                .is_some_and(|deadline| deadline <= now)
            {
                closed.push(self.entries.remove(index).expect("existing notification"));
            } else {
                index += 1;
            }
        }
        closed
    }
}

struct Connection {
    bus: gio::DBusConnection,
    registration: Option<gio::RegistrationId>,
    _subscription: gio::SignalSubscription,
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(id) = self.registration.take() {
            let _ = self.bus.unregister_object(id);
        }
    }
}

pub(crate) struct Notifications {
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
    pub fn start(app: &gtk::Application) -> Rc<Self> {
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .decorated(false)
            .default_width(355)
            .build();
        window.init_layer_shell();
        window.set_namespace(Some("mosaic-notifications"));
        window.set_layer(Layer::Top);
        window.set_keyboard_mode(KeyboardMode::None);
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

    pub(crate) fn history_widget(self: &Rc<Self>) -> gtk::Box {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 10);
        page.set_vexpand(true);
        let clear = gtk::Button::with_label("Очистить историю");
        clear.set_halign(gtk::Align::End);
        page.append(&clear);
        let rows = gtk::ListBox::new();
        rows.set_selection_mode(gtk::SelectionMode::None);
        rows.add_css_class("notification-history");
        let empty = gtk::Label::new(Some("История уведомлений пуста"));
        empty.set_margin_top(24);
        empty.add_css_class("dim-label");
        rows.set_placeholder(Some(&empty));
        self.history_rows.set(Some(&rows));
        self.render_history();
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&rows)
            .build();
        page.append(&scroll);
        let weak = Rc::downgrade(self);
        clear.connect_clicked(move |_| {
            if let Some(server) = weak.upgrade() {
                server.state.borrow_mut().history.clear();
                server.render_history();
            }
        });
        page
    }

    fn schedule_history_refresh(self: &Rc<Self>) {
        if self.history_rows.upgrade().is_none() || self.history_refresh_pending.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_millis(250), move || {
            if let Some(server) = weak.upgrade() {
                server.history_refresh_pending.set(false);
                server.render_history();
            }
        });
    }

    fn render_history(self: &Rc<Self>) {
        let Some(rows) = self.history_rows.upgrade() else {
            return;
        };
        while let Some(row) = rows.row_at_index(0) {
            rows.remove(&row);
        }
        let state = self.state.borrow();
        let mut group_indices = HashMap::new();
        let mut groups: Vec<(&str, Vec<&HistoryItem>)> = Vec::new();
        for item in &state.history {
            let app = item.app.as_str();
            let index = *group_indices.entry(app).or_insert_with(|| {
                groups.push((app, Vec::new()));
                groups.len() - 1
            });
            groups[index].1.push(item);
        }
        for (app, items) in groups {
            let group = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let title = label(
                if app.is_empty() {
                    "Уведомления"
                } else {
                    app
                },
                1,
            );
            title.set_hexpand(true);
            title.add_css_class("heading");
            let group_app = app.to_owned();
            group.append(&title);
            group.append(&self.history_remove_button(
                "edit-delete-symbolic",
                "Удалить группу",
                move |item| item.app == group_app,
            ));
            rows.append(&group);
            for item in items {
                rows.append(&self.history_card(item));
            }
        }
    }

    fn history_card(self: &Rc<Self>, item: &HistoryItem) -> gtk::Box {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = label(&item.summary, 2);
        title.set_hexpand(true);
        title.add_css_class("heading");
        let time = gtk::Label::new(Some(&item.time));
        time.add_css_class("dim-label");
        header.append(&title);
        header.append(&time);
        let id = item.id;
        header.append(&self.history_remove_button(
            "window-close-symbolic",
            "Удалить запись",
            move |item| item.id == id,
        ));
        card.append(&header);
        if !item.body.is_empty() {
            card.append(&label(&item.body, 6));
        }
        if let Some(texture) = &item.image.texture {
            card.append(&image_preview(texture));
        }
        card
    }

    fn history_remove_button(
        self: &Rc<Self>,
        icon: &str,
        label: &str,
        matches: impl Fn(&HistoryItem) -> bool + 'static,
    ) -> gtk::Button {
        let button = gtk::Button::from_icon_name(icon);
        button.add_css_class("flat");
        button.set_tooltip_text(Some(label));
        button.update_property(&[gtk::accessible::Property::Label(label)]);
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(server) = weak.upgrade() {
                server
                    .state
                    .borrow_mut()
                    .history
                    .retain(|item| !matches(item));
                server.render_history();
            }
        });
        button
    }

    fn register(self: &Rc<Self>, bus: gio::DBusConnection) -> Result<(), glib::Error> {
        let interface = gio::DBusNodeInfo::for_xml(XML)?
            .lookup_interface(API)
            .expect("static XML");
        let weak = Rc::downgrade(self);
        let id = bus
            .register_object(PATH, &interface)
            .method_call(move |_, sender, _, _, method, params, invocation| {
                if let Some(server) = weak.upgrade() {
                    server.call(sender.unwrap_or_default(), method, &params, invocation);
                } else {
                    invocation.return_dbus_error(
                        "org.freedesktop.DBus.Error.Failed",
                        "Notification server is stopping",
                    );
                }
            })
            .build()?;
        let weak = Rc::downgrade(self);
        let subscription = bus.subscribe_to_signal(
            Some(BUS),
            Some(BUS),
            Some("NameOwnerChanged"),
            Some(BUS_PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                let Some((name, _, new_owner)) =
                    signal.parameters.get::<(String, String, String)>()
                else {
                    return;
                };
                if !new_owner.is_empty() {
                    return;
                }
                if let Some(server) = weak.upgrade() {
                    if name == API {
                        server.claim();
                    } else if name.starts_with(':') {
                        let mut changed = false;
                        for notice in &mut server.state.borrow_mut().entries {
                            if notice.sender == name && !notice.actions.is_empty() {
                                notice.actions.clear();
                                changed |= server.banner_ids.borrow().contains(&notice.id);
                            }
                        }
                        if changed {
                            server.repaint();
                        }
                    }
                }
            },
        );
        *self.connection.borrow_mut() = Some(Connection {
            bus,
            registration: Some(id),
            _subscription: subscription,
        });
        Ok(())
    }

    fn bus(&self) -> Option<gio::DBusConnection> {
        self.connection
            .borrow()
            .as_ref()
            .map(|connection| connection.bus.clone())
    }

    fn claim(self: &Rc<Self>) {
        let Some(bus) = self.bus() else { return };
        if self.claiming.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            // DBUS_NAME_FLAG_DO_NOT_QUEUE. Never replace an external daemon.
            let reply = bus
                .call_future(
                    Some(BUS),
                    BUS_PATH,
                    BUS,
                    "RequestName",
                    Some(&(API, 4u32).to_variant()),
                    None,
                    gio::DBusCallFlags::NO_AUTO_START,
                    3000,
                )
                .await;
            let Some(server) = weak.upgrade() else { return };
            server.claiming.set(false);
            match reply.ok().and_then(|value| value.get::<(u32,)>()) {
                Some((1 | 4,)) => (),
                Some((3,)) => {
                    crate::diagnostics::event("shell", "notification_name_in_use", 1);
                    eprintln!("VibeShell left notifications with the current D-Bus owner");
                }
                _ => crate::diagnostics::event("shell", "notifications_claim_failed", 1),
            }
        });
    }

    fn notification_image(&self, hints: &HashMap<String, glib::Variant>) -> NotificationImage {
        if let Some(texture) = pixels::inline_texture(hints) {
            return NotificationImage {
                texture: Some(texture),
                request: None,
            };
        }
        let request = pixels::file_path(hints)
            .map(Rc::new)
            .filter(|request| self.image_requests.try_send(request.clone()).is_ok());
        NotificationImage {
            texture: pixels::legacy_texture(hints),
            request,
        }
    }

    fn load_images(self: &Rc<Self>, receiver: async_channel::Receiver<Rc<PathBuf>>) {
        let server = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(request) = receiver.recv().await {
                if !server
                    .upgrade()
                    .is_some_and(|server| server.state.borrow().waits_for_image(&request))
                {
                    continue;
                }
                let path = (*request).clone();
                let result = gio::spawn_blocking(move || pixels::file_preview(&path))
                    .await
                    .ok()
                    .flatten();
                let Some(server) = server.upgrade() else {
                    return;
                };
                let texture = result.map(pixels::file_texture);
                let (visible, history) = server
                    .state
                    .borrow_mut()
                    .receive_image(&request, texture.as_ref());
                if visible {
                    server.repaint();
                }
                if history {
                    server.schedule_history_refresh();
                }
            }
        });
    }

    fn call(
        self: &Rc<Self>,
        sender: &str,
        method: &str,
        params: &glib::Variant,
        inv: gio::DBusMethodInvocation,
    ) {
        const INVALID: &str = "org.freedesktop.DBus.Error.InvalidArgs";
        match method {
            "GetCapabilities" => inv.return_value(Some(
                &(vec!["actions", "body", "icon-static"],).to_variant(),
            )),
            "GetServerInformation" => inv.return_value(Some(
                &("VibeShell", "Mosaic", env!("CARGO_PKG_VERSION"), "1.2").to_variant(),
            )),
            "Notify" => {
                let Some((app, replaces, icon, summary, body, actions, hints, timeout)) = params
                    .get::<(
                        String,
                        u32,
                        String,
                        String,
                        String,
                        Vec<String>,
                        HashMap<String, glib::Variant>,
                        i32,
                    )>()
                else {
                    inv.return_dbus_error(INVALID, "Invalid notification");
                    return;
                };
                let critical = hints.get("urgency").and_then(glib::Variant::get::<u8>) == Some(2);
                let notice = Notice {
                    sender: sender.to_owned(),
                    app: text(&app, 96),
                    icon: icon_name(&icon),
                    image: self.notification_image(&hints),
                    summary: text(&summary, 200),
                    body: text(&body, 2048),
                    critical,
                    transient: hints.get("transient").and_then(glib::Variant::get::<bool>)
                        == Some(true),
                    timeout: match timeout {
                        0 => None,
                        1.. => Some(Duration::from_millis(timeout as u64)),
                        _ if critical => None,
                        _ => Some(Duration::from_secs(5)),
                    },
                    actions: actions
                        .chunks_exact(2)
                        .take(6)
                        .filter(|pair| !pair[0].is_empty() && pair[0].len() <= 128)
                        .map(|pair| (pair[0].clone(), text(&pair[1], 72)))
                        .collect(),
                    ..Notice::default()
                };
                let transient = notice.transient;
                let (id, dropped, history_changed) = {
                    let mut state = self.state.borrow_mut();
                    let previous_len = state.history.len();
                    let (id, dropped) = state.submit(notice, replaces);
                    (
                        id,
                        dropped,
                        !transient || state.history.len() != previous_len,
                    )
                };
                inv.return_value(Some(&(id,).to_variant()));
                if history_changed {
                    self.schedule_history_refresh();
                }
                if let Some(dropped) = dropped {
                    self.closed(&dropped, 4);
                }
                if self
                    .state
                    .borrow()
                    .entries
                    .iter()
                    .take(VISIBLE)
                    .any(|entry| entry.id == id)
                {
                    self.repaint();
                } else {
                    self.render();
                }
            }
            "CloseNotification" => {
                let target = params.get::<(u32,)>().and_then(|(id,)| {
                    self.state
                        .borrow()
                        .entries
                        .iter()
                        .find(|entry| entry.id == id)
                        .map(|entry| (id, entry.sender == sender))
                });
                match target {
                    Some((id, true)) => {
                        inv.return_value(Some(&().to_variant()));
                        self.dismiss(id, 3, None);
                    }
                    Some((_, false)) => inv.return_dbus_error(
                        "org.freedesktop.DBus.Error.AccessDenied",
                        "Another application owns this notification",
                    ),
                    None => inv.return_dbus_error(INVALID, "Unknown notification"),
                }
            }
            _ => {
                inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", "Unknown method")
            }
        }
    }

    fn signal(&self, notice: &Notice, signal: &str, params: &glib::Variant) {
        if let Some(bus) = self.bus() {
            let _ = bus.emit_signal(Some(&notice.sender), PATH, API, signal, Some(params));
        }
    }

    fn closed(&self, notice: &Notice, reason: u32) {
        self.signal(
            notice,
            "NotificationClosed",
            &(notice.id, reason).to_variant(),
        );
    }

    fn dismiss(self: &Rc<Self>, id: u32, reason: u32, action: Option<&str>) {
        let entry = {
            let mut state = self.state.borrow_mut();
            let index = state.entries.iter().position(|entry| entry.id == id);
            index.and_then(|index| state.entries.remove(index))
        };
        if let Some(entry) = entry {
            if let Some(action) = action.filter(|key| entry.actions.iter().any(|(id, _)| id == key))
            {
                self.signal(&entry, "ActionInvoked", &(id, action).to_variant());
            }
            self.closed(&entry, reason);
            self.render();
        }
    }

    fn repaint(self: &Rc<Self>) {
        self.banner_ids.borrow_mut().clear();
        self.render();
    }

    fn render(self: &Rc<Self>) {
        if let Some(timer) = self.timer.borrow_mut().take() {
            timer.remove();
        }
        let now = Instant::now();
        let mut state = self.state.borrow_mut();
        for expired in state.expire(now) {
            self.closed(&expired, 1);
        }
        let monitors = gtk::prelude::WidgetExt::display(&self.window).monitors();
        let monitor = monitors.item(0).and_downcast::<gdk::Monitor>();
        if *self.monitor.borrow() != monitor {
            self.window.set_monitor(monitor.as_ref());
            *self.monitor.borrow_mut() = monitor.clone();
        }
        if monitor.is_some() {
            state.show(now);
        }
        let entries = state.entries.iter().take(VISIBLE);
        let ids: Vec<_> = entries.clone().map(|entry| entry.id).collect();
        if *self.banner_ids.borrow() != ids {
            while let Some(child) = self.cards.first_child() {
                self.cards.remove(&child);
            }
            for entry in entries.clone() {
                self.cards.append(&self.card(entry));
            }
            *self.banner_ids.borrow_mut() = ids;
        }
        self.window
            .set_visible(monitor.is_some() && !state.entries.is_empty());

        if let Some(deadline) = entries.filter_map(|entry| entry.deadline).min() {
            let weak = Rc::downgrade(self);
            let delay = deadline
                .saturating_duration_since(now)
                .max(Duration::from_millis(1));
            let timer = glib::timeout_add_local_once(delay, move || {
                if let Some(server) = weak.upgrade() {
                    server.timer.borrow_mut().take();
                    server.render();
                }
            });
            *self.timer.borrow_mut() = Some(timer);
        }
    }

    fn card(self: &Rc<Self>, entry: &Notice) -> gtk::Box {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 8);
        card.add_css_class("mosaic-notification");
        if entry.critical {
            card.add_css_class("critical");
        }
        let id = entry.id;
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        if let Some(icon) = &entry.icon {
            let image = gtk::Image::from_icon_name(icon);
            image.set_pixel_size(18);
            header.append(&image);
        }
        let app = label(
            if entry.app.is_empty() {
                "Уведомление"
            } else {
                &entry.app
            },
            1,
        );
        app.add_css_class("dim-label");
        app.set_hexpand(true);
        header.append(&app);
        let close = gtk::Button::from_icon_name("window-close-symbolic");
        close.add_css_class("flat");
        close.set_tooltip_text(Some("Закрыть уведомление"));
        let weak = Rc::downgrade(self);
        close.connect_clicked(move |_| {
            if let Some(server) = weak.upgrade() {
                server.dismiss(id, 2, None);
            }
        });
        header.append(&close);
        card.append(&header);
        let summary = label(&entry.summary, 2);
        summary.add_css_class("heading");
        if entry.actions.iter().any(|(action, _)| action == "default") {
            let open = gtk::Button::new();
            open.add_css_class("flat");
            open.set_child(Some(&summary));
            self.action(&open, id, "default");
            card.append(&open);
        } else {
            card.append(&summary);
        }
        if !entry.body.is_empty() {
            card.append(&label(&entry.body, 4));
        }
        if let Some(texture) = &entry.image.texture {
            card.append(&image_preview(texture));
        }
        for (action, name) in entry
            .actions
            .iter()
            .filter(|(action, _)| action != "default")
        {
            let button = gtk::Button::new();
            button.set_child(Some(&label(
                if name.is_empty() {
                    "Выполнить"
                } else {
                    name
                },
                1,
            )));
            self.action(&button, id, action);
            card.append(&button);
        }
        card
    }

    fn action(self: &Rc<Self>, button: &gtk::Button, id: u32, key: &str) {
        let key = key.to_owned();
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(server) = weak.upgrade() {
                server.dismiss(id, 2, Some(&key));
            }
        });
    }
}

fn image_preview(texture: &gdk::Texture) -> gtk::Picture {
    let picture = gtk::Picture::for_paintable(texture);
    picture.set_halign(gtk::Align::Start);
    picture.set_can_shrink(false);
    picture.set_alternative_text(Some("Изображение уведомления"));
    picture
}

fn label(text: &str, lines: i32) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_lines(lines);
    label.set_max_width_chars(40);
    label
}

fn text(input: &str, chars: usize) -> String {
    input.chars().filter(|c| {
        (*c == '\n' || !c.is_control()) &&
        !matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    }).take(chars).collect()
}

fn icon_name(icon: &str) -> Option<String> {
    (!icon.is_empty()
        && icon.len() <= 96
        && icon
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_')))
    .then(|| icon.to_owned())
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
