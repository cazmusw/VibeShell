use super::Design;
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
const BUS: &str = "org.mosaic.Shell1";
const PATH: &str = "/org/mosaic/Shell1";
const DBUS: &str = "org.freedesktop.DBus";
const PORTAL: &str = "org.freedesktop.portal.Desktop";
const SETTINGS: &str = "org.freedesktop.portal.Settings";
const APPEARANCE: &str = "org.freedesktop.appearance";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";

fn refresh(bus: &gio::DBusConnection, state: &Rc<Design>, generation: &Rc<Cell<u64>>) {
    let version = generation.get();
    let generation = generation.clone();
    let state = Rc::downgrade(state);
    let bus = bus.clone();
    glib::spawn_future_local(async move {
        if let Ok(reply) = bus
            .call_future(
                Some(BUS),
                PATH,
                BUS,
                "GetConfig",
                None,
                None,
                gio::DBusCallFlags::NO_AUTO_START,
                2500,
            )
            .await
            && version == generation.get()
            && let Some(s) = state.upgrade()
        {
            s.receive(&reply);
        }
    });
}
fn accent(payload: &glib::Variant) -> Option<String> {
    let inner = payload.as_variant().unwrap_or_else(|| payload.clone());
    let (r, g, b) = inner.get::<(f64, f64, f64)>()?;
    let rgb = [r, g, b];
    if !rgb.iter().all(|n| (0.0..=1.0).contains(n)) {
        return None;
    }
    let [r, g, b] = rgb.map(|n| (255.0 * n).round() as u8);
    Some(format!("#{r:02X}{g:02X}{b:02X}"))
}
pub(super) fn connect(app: &gtk::Application, state: &Rc<Design>) {
    let subs = Rc::new(RefCell::new(Vec::new()));
    let guards = subs.clone();
    let state = state.clone();
    app.connect_shutdown(move |_| guards.borrow_mut().clear());
    glib::spawn_future_local(async move {
        let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
            return;
        };
        let generation = Rc::new(Cell::new(0u64));
        let s = state.clone();
        let g = generation.clone();
        let changed = bus.subscribe_to_signal(
            Some(BUS),
            Some(BUS),
            Some("ConfigChanged"),
            Some(PATH),
            None,
            gio::DBusSignalFlags::NONE,
            move |signal| {
                g.set(g.get().wrapping_add(1));
                s.receive(signal.parameters);
            },
        );
        let s = state.clone();
        let g = generation.clone();
        let owner = bus.subscribe_to_signal(
            Some(DBUS),
            Some(DBUS),
            Some("NameOwnerChanged"),
            Some("/org/freedesktop/DBus"),
            Some(BUS),
            gio::DBusSignalFlags::NONE,
            move |signal| {
                g.set(g.get().wrapping_add(1));
                if signal
                    .parameters
                    .get::<(String, String, String)>()
                    .is_some_and(|(_, _, owner)| !owner.is_empty())
                {
                    refresh(signal.connection, &s, &g);
                }
            },
        );
        refresh(&bus, &state, &generation);
        let s = state.clone();
        let changed_portal = bus.subscribe_to_signal(
            Some(PORTAL),
            Some(SETTINGS),
            Some("SettingChanged"),
            Some(PORTAL_PATH),
            Some(APPEARANCE),
            gio::DBusSignalFlags::NONE,
            move |signal| {
                if let Some((_, key, value)) =
                    signal.parameters.get::<(String, String, glib::Variant)>()
                    && key == "accent-color"
                {
                    s.portal_accent.replace(accent(&value).unwrap_or_default());
                    s.apply();
                }
            },
        );
        subs.borrow_mut().extend([changed, owner, changed_portal]);
        if let Ok(reply) = bus
            .call_future(
                Some(PORTAL),
                PORTAL_PATH,
                SETTINGS,
                "Read",
                Some(&(APPEARANCE, "accent-color").to_variant()),
                None,
                gio::DBusCallFlags::NO_AUTO_START,
                1500,
            )
            .await
            && let Some((value,)) = reply.get::<(glib::Variant,)>()
            && let Some(color) = accent(&value)
        {
            state.portal_accent.replace(color);
            state.apply();
        }
    });
}
