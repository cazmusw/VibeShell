use crate::{
    browser::{Browser, browser_window, home},
    properties,
};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

const API: &str = "org.freedesktop.FileManager1";
const PATH: &str = "/org/freedesktop/FileManager1";
const XML: &str = r#"<node><interface name="org.freedesktop.FileManager1">
  <method name="ShowFolders"><arg type="as" direction="in"/><arg type="s" direction="in"/></method>
  <method name="ShowItems"><arg type="as" direction="in"/><arg type="s" direction="in"/></method>
  <method name="ShowItemProperties"><arg type="as" direction="in"/><arg type="s" direction="in"/></method>
</interface></node>"#;

pub fn register(
    app: &gtk::Application,
    active: &Rc<RefCell<Weak<Browser>>>,
) -> Result<(), glib::Error> {
    let Some(bus) = app.dbus_connection() else {
        return Ok(());
    };
    let interface = gio::DBusNodeInfo::for_xml(XML)?
        .lookup_interface(API)
        .expect("static XML");
    let app = app.downgrade();
    let active = active.clone();
    bus.register_object(PATH, &interface)
        .method_call(move |_, _, _, _, method, params, invocation| {
            let Some(app) = app.upgrade() else {
                invocation.return_dbus_error(
                    "org.freedesktop.DBus.Error.Failed",
                    "File manager is stopping",
                );
                return;
            };
            let Some((uris, startup_id)) = params.get::<(Vec<String>, String)>() else {
                invocation.return_dbus_error(
                    "org.freedesktop.DBus.Error.InvalidArgs",
                    "Expected URIs and a startup ID",
                );
                return;
            };
            if uris.len() > 64 || uris.iter().any(|uri| glib::uri_parse_scheme(uri).is_none()) {
                invocation.return_dbus_error(
                    "org.freedesktop.DBus.Error.InvalidArgs",
                    "Expected at most 64 absolute URIs",
                );
                return;
            }
            if !uris.is_empty() {
                let (browser, window) = browser_window(&app, &active);
                if !startup_id.is_empty() {
                    window.set_startup_id(&startup_id);
                }
                window.present();
                let files = uris.iter().map(|uri| gio::File::for_uri(uri));
                match method {
                    "ShowFolders" => {
                        for file in files {
                            browser.add_tab(home()).open_directory(file);
                        }
                    }
                    "ShowItems" => show_items(&browser, files),
                    "ShowItemProperties" => {
                        for file in files {
                            let name = file
                                .basename()
                                .map(glib::filename_display_basename)
                                .unwrap_or_else(|| file.parse_name());
                            properties::show(window.upcast_ref(), &file, &name, &file.parse_name());
                        }
                    }
                    _ => unreachable!("method declared in XML"),
                }
            }
            invocation.return_value(None);
        })
        .build()?;
    // Keep an existing file manager's ownership until it releases the name.
    gio::bus_own_name_on_connection(
        &bus,
        API,
        gio::BusNameOwnerFlags::NONE,
        |_, _| {},
        |_, _| {},
    );
    Ok(())
}

fn show_items(browser: &Rc<Browser>, files: impl Iterator<Item = gio::File>) {
    let mut groups: Vec<(gio::File, Vec<gio::File>)> = Vec::new();
    for file in files {
        let Some(parent) = file.parent() else {
            browser.add_tab(home()).open_directory(file);
            continue;
        };
        if let Some((_, group)) = groups
            .iter_mut()
            .find(|(directory, _)| directory.equal(&parent))
        {
            group.push(file);
        } else {
            groups.push((parent, vec![file]));
        }
    }
    for (directory, files) in groups {
        browser.add_tab(home()).reveal(directory, files);
    }
}
