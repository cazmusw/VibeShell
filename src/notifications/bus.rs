use super::activation::DesktopSource;
use super::*;

const API: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const BUS: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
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
  <signal name="ActivationToken"><arg name="id" type="u"/><arg name="activation_token" type="s"/></signal>
  <signal name="ActionInvoked"><arg name="id" type="u"/><arg name="action_key" type="s"/></signal>
</interface></node>"#;

pub(super) struct Connection {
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

impl Notifications {
    pub(super) fn register(self: &Rc<Self>, bus: gio::DBusConnection) -> Result<(), glib::Error> {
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
                        let (banners, history) =
                            server.state.borrow_mut().sender_disconnected(&name);
                        if banners {
                            server.repaint();
                        }
                        if history {
                            server.schedule_history_refresh();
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

    pub(super) fn bus(&self) -> Option<gio::DBusConnection> {
        self.connection
            .borrow()
            .as_ref()
            .map(|connection| connection.bus.clone())
    }

    pub(super) fn claim(self: &Rc<Self>) {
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
                let desktop_hint = hints
                    .get("desktop-entry")
                    .map(|v| v.get::<String>().unwrap_or_default());
                // Only fresh delivery is attention-worthy. Banner repaint, history, image
                // completion, and same-sender updates to a prior notification never replay it.
                let fresh = {
                    let state = self.state.borrow();
                    (!state.quiet || critical)
                        && !state
                            .entries
                            .iter()
                            .any(|e| e.id == replaces && e.sender == sender)
                };
                let notice = Notice {
                    sender: sender.to_owned(),
                    source: desktop_hint.as_deref().and_then(DesktopSource::installed),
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
                if fresh {
                    (self.on_delivery)(desktop_hint.as_deref(), &app);
                }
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

    pub(super) fn signal(&self, notice: &Notice, signal: &str, params: &glib::Variant) {
        if let Some(bus) = self.bus() {
            let _ = bus.emit_signal(Some(&notice.sender), PATH, API, signal, Some(params));
        }
    }

    pub(super) fn closed(self: &Rc<Self>, notice: &Notice, reason: u32) {
        self.signal(
            notice,
            "NotificationClosed",
            &(notice.id, reason).to_variant(),
        );
        self.schedule_history_refresh();
    }
}
