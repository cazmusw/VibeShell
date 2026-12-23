//! Observe logind; never lock, inhibit, suspend, or change the user's session.
use super::*;
const LOGIN: &str = "org.freedesktop.login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const MANAGER_PATH: &str = "/org/freedesktop/login1";
const SESSION: &str = "org.freedesktop.login1.Session";
const PROPS: &str = "org.freedesktop.DBus.Properties";

impl Wallpapers {
    fn session_policy(&self) {
        for (name, out) in self.layers.borrow().iter() {
            out.playback
                .animate(self.can_animate(name, &out.preference));
        }
    }
    pub(super) fn watch_session(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(bus) = gio::bus_get_future(gio::BusType::System).await else {
                return;
            };
            let Some(state) = weak.upgrade() else { return };
            let weak = Rc::downgrade(&state);
            let sleep = bus.subscribe_to_signal(
                Some(LOGIN),
                Some(MANAGER),
                Some("PrepareForSleep"),
                Some(MANAGER_PATH),
                None,
                gio::DBusSignalFlags::NONE,
                move |sig| {
                    if let Some((on,)) = sig.parameters.get::<(bool,)>()
                        && let Some(s) = weak.upgrade()
                    {
                        s.sleeping.set(on);
                        s.session_policy();
                        if !on {
                            s.refresh_after_wake();
                        }
                    }
                },
            );
            state.session_subs.borrow_mut().push(sleep);
            let result = bus
                .call_future(
                    Some(LOGIN),
                    MANAGER_PATH,
                    MANAGER,
                    "GetSessionByPID",
                    Some(&(std::process::id(),).to_variant()),
                    None,
                    gio::DBusCallFlags::NO_AUTO_START,
                    2500,
                )
                .await;
            let Some((path,)) = result
                .ok()
                .and_then(|v| v.get::<(glib::variant::ObjectPath,)>())
            else {
                return;
            };
            let path = path.as_str();
            let rev = Rc::new(Cell::new(0u64));
            let weak = Rc::downgrade(&state);
            let generation = rev.clone();
            let locked = bus.subscribe_to_signal(
                Some(LOGIN),
                Some(PROPS),
                Some("PropertiesChanged"),
                Some(path),
                Some(SESSION),
                gio::DBusSignalFlags::NONE,
                move |sig| {
                    let p = sig.parameters;
                    let values = p.child_value(1);
                    let dict = glib::VariantDict::new(Some(&values));
                    if let Ok(Some(value)) = dict.lookup::<bool>("LockedHint")
                        && let Some(s) = weak.upgrade()
                    {
                        generation.set(generation.get().wrapping_add(1));
                        s.locked.set(value);
                        s.session_policy();
                    }
                },
            );
            state.session_subs.borrow_mut().push(locked);
            // Lock/Unlock requests also work with session managers which do not publish LockedHint promptly.
            for (method, value) in [("Lock", true), ("Unlock", false)] {
                let weak = Rc::downgrade(&state);
                let generation = rev.clone();
                let sub = bus.subscribe_to_signal(
                    Some(LOGIN),
                    Some(SESSION),
                    Some(method),
                    Some(path),
                    None,
                    gio::DBusSignalFlags::NONE,
                    move |_| {
                        if let Some(s) = weak.upgrade() {
                            generation.set(generation.get().wrapping_add(1));
                            s.locked.set(value);
                            s.session_policy();
                        }
                    },
                );
                state.session_subs.borrow_mut().push(sub);
            }
            let n = rev.get();
            let reply = bus
                .call_future(
                    Some(LOGIN),
                    path,
                    PROPS,
                    "Get",
                    Some(&(SESSION, "LockedHint").to_variant()),
                    None,
                    gio::DBusCallFlags::NO_AUTO_START,
                    2500,
                )
                .await;
            if n == rev.get()
                && let Some((v,)) = reply.ok().and_then(|v| v.get::<(glib::Variant,)>())
                && let Some(value) = v.get::<bool>()
            {
                state.locked.set(value);
                state.session_policy();
            }
        });
    }
}
