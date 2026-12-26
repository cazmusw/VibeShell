use super::{Center, Snapshot};
use gtk::{gio, glib, prelude::*};
use std::time::{Duration, Instant};
fn spin() {
    let end = Instant::now() + Duration::from_millis(100);
    while Instant::now() < end {
        let main = glib::MainContext::default();
        while main.pending() {
            main.iteration(false);
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}
fn control(s: &Center, key: &str) -> gtk::Widget {
    fn locate(w: &gtk::Widget, key: &str) -> Option<gtk::Widget> {
        if w.widget_name() == key {
            return Some(w.clone());
        }
        let mut next = w.first_child();
        while let Some(c) = next {
            if let Some(hit) = locate(&c, key) {
                return Some(hit);
            }
            next = c.next_sibling();
        }
        None
    }
    locate(s.items.active().upcast_ref(), key).unwrap_or_else(|| panic!("missing control {key}"))
}
#[test]
#[ignore = "uses a private GTK and memory-settings fixture; never run in a personal session"]
fn cached_routes_follow_external_settings_without_overwriting_drafts() {
    let run = std::env::var("XDG_RUNTIME_DIR").unwrap();
    assert!(run.starts_with("/tmp/mosaic-live-settings-") && run.ends_with("/run"));
    assert_eq!(std::env::var("GSETTINGS_BACKEND").as_deref(), Ok("memory"));
    assert_eq!(std::env::var("WLR_BACKENDS").as_deref(), Ok("headless"));
    assert_eq!(
        std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap(),
        format!("unix:path={run}/bus")
    );
    assert_eq!(
        std::env::var("DBUS_SYSTEM_BUS_ADDRESS").unwrap(),
        format!("unix:path={run}/bus")
    );
    gtk::init().unwrap();
    let app = gtk::Application::builder()
        .application_id("org.mosaic.SettingsFixture")
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    let s = Center::create(&app);
    s.window.present();
    let settings = |schema, key| {
        gio::Settings::new_full(
            &super::catalog::available_schema(schema, key).expect("fixture schema"),
            None::<&gio::SettingsBackend>,
            None,
        )
    };
    let desk = settings("org.gnome.desktop.interface", "font-name");
    let a11y = settings("org.gnome.desktop.a11y.interface", "high-contrast");
    let proxy = settings("org.gnome.system.proxy", "mode");
    desk.set_string("font-name", "Fixture Sans 11").unwrap();
    desk.set_int("cursor-size", 24).unwrap();
    a11y.set_boolean("high-contrast", false).unwrap();
    proxy.set_string("mode", "none").unwrap();
    s.go("fonts", false, None);
    spin();
    let font = control(&s, "system:org.gnome.desktop.interface:font-name")
        .downcast::<gtk::Entry>()
        .unwrap();
    assert_eq!(font.text(), "Fixture Sans 11");
    s.go("reading", true, None);
    spin();
    let size = control(&s, "system:org.gnome.desktop.interface:cursor-size")
        .downcast::<gtk::SpinButton>()
        .unwrap();
    s.go("motion", true, None);
    spin();
    let contrast = control(&s, "system:org.gnome.desktop.a11y.interface:high-contrast")
        .downcast::<gtk::Switch>()
        .unwrap();
    s.go("proxy", true, None);
    spin();
    let mode = control(&s, "system:org.gnome.system.proxy:mode")
        .downcast::<gtk::DropDown>()
        .unwrap();
    s.go("system", true, None);
    spin();
    let count = std::rc::Rc::new(std::cell::Cell::new(0));
    let event = count.clone();
    proxy.connect_changed(Some("mode"), move |_, _| event.set(event.get() + 1));
    desk.set_string("font-name", "Fixture Sans 13").unwrap();
    desk.set_int("cursor-size", 48).unwrap();
    a11y.set_boolean("high-contrast", true).unwrap();
    proxy.set_string("mode", "auto").unwrap();
    spin();
    s.go("fonts", true, None);
    spin();
    assert_eq!(
        font.upcast_ref::<gtk::Widget>(),
        &control(&s, "system:org.gnome.desktop.interface:font-name")
    );
    assert_eq!(font.text(), "Fixture Sans 13");
    // A reverted UI interaction is not an uncommitted draft.
    font.set_text("temporary");
    font.set_text("Fixture Sans 13");
    desk.set_string("font-name", "Fixture Sans 14").unwrap();
    spin();
    assert_eq!(font.text(), "Fixture Sans 14");
    font.set_text("Unapplied fixture");
    s.go("reading", true, None);
    spin();
    assert_eq!(size.value_as_int(), 48);
    size.set_value(64.);
    s.go("motion", true, None);
    spin();
    assert!(contrast.is_active());
    s.go("proxy", true, None);
    spin();
    assert_eq!(mode.selected(), 2);
    assert_eq!(
        count.get(),
        1,
        "a passive reflection must not produce another backend change"
    );
    assert_eq!(proxy.string("mode"), "auto");
    desk.set_string("font-name", "Fixture Sans 15").unwrap();
    desk.set_int("cursor-size", 32).unwrap();
    spin();
    s.go("fonts", true, None);
    spin();
    assert_eq!(font.text(), "Unapplied fixture");
    s.go("reading", true, None);
    spin();
    assert_eq!(size.value_as_int(), 64);
    assert_eq!(desk.string("font-name"), "Fixture Sans 15");
    assert_eq!(desk.int("cursor-size"), 32);
    // Disabled slider cannot edit the same Adjustment behind a locked SpinButton.
    s.go("theme", true, None);
    spin();
    let spinbox = control(&s, "theme.surface_opacity")
        .downcast::<gtk::SpinButton>()
        .unwrap();
    let range = control(&s, "slider:theme.surface_opacity")
        .downcast::<gtk::Scale>()
        .unwrap();
    let snapshot = |raw: &str| Snapshot {
        rev: 2,
        cfg: toml::from_str(raw).unwrap(),
    };
    s.cfg.replace(None);
    s.sync();
    assert!(!range.is_visible() && !spinbox.is_sensitive());
    s.cfg.replace(Some(snapshot("[theme]\nmode='dark'")));
    s.sync();
    assert!(!range.is_visible() && !spinbox.is_sensitive());
    s.cfg.replace(Some(snapshot("[theme]\nsurface_opacity=95")));
    s.sync();
    assert!(range.is_visible() && range.is_sensitive() && spinbox.is_sensitive());
    s.in_flight.replace(Some("theme.surface_opacity".into()));
    s.sync();
    assert!(!range.is_sensitive() && !spinbox.is_sensitive());
    s.in_flight.take();
    s.sync();
    assert!(range.is_sensitive() && spinbox.is_sensitive());
    s.window.close();
}
