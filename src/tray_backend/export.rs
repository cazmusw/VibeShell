use super::*;

fn fail(inv: gio::DBusMethodInvocation, message: &str) {
    inv.return_dbus_error("org.mosaic.Error1.Failed", message);
}
pub(super) fn register_objects(state: &Shared) -> Result<Vec<gio::RegistrationId>, glib::Error> {
    let conn = state.borrow().conn.clone();
    let mut registrations = Vec::new();
    for interface in WATCHERS {
        let info = gio::DBusNodeInfo::for_xml(&watcher_xml(interface))?
            .lookup_interface(interface)
            .expect("static XML");
        let method_state = state.clone();
        let property_state = state.clone();
        registrations.push(
            conn.register_object(WATCH_PATH, &info)
                .method_call(move |_, sender, _, _, method, args, inv| {
                    let state = method_state.clone();
                    let sender = sender.unwrap_or("").to_string();
                    let method = method.to_owned();
                    spawn(async move {
                        let Some((value,)) = args.get::<(String,)>() else {
                            fail(inv, "invalid arguments");
                            return;
                        };
                        let result = if method == "RegisterStatusNotifierItem" {
                            register(&state, &sender, &value, true, "").await
                        } else {
                            let conn = state.borrow().conn.clone();
                            match owner(&conn, &value).await {
                                Ok(unique) => {
                                    state.borrow_mut().hosts.insert(unique);
                                    state.borrow().watcher_signal(
                                        "StatusNotifierHostRegistered",
                                        &().to_variant(),
                                    );
                                    Ok(())
                                }
                                Err(_) => Err("host not running".into()),
                            }
                        };
                        match result {
                            Ok(()) => inv.return_value(Some(&().to_variant())),
                            Err(e) => fail(inv, &e),
                        }
                    });
                })
                .property(move |_, _, _, _, property| {
                    let s = property_state.borrow();
                    match property {
                        "RegisteredStatusNotifierItems" => {
                            s.items.keys().cloned().collect::<Vec<_>>().to_variant()
                        }
                        "IsStatusNotifierHostRegistered" => (!s.hosts.is_empty()).to_variant(),
                        _ => 0i32.to_variant(),
                    }
                })
                .build()?,
        );
    }
    let info = gio::DBusNodeInfo::for_xml(XML)?
        .lookup_interface(API)
        .expect("static XML");
    let state = state.clone();
    registrations.push(
        conn.register_object(PATH, &info)
            .method_call(move |_, _, _, _, method, args, inv| {
                if method == "GetSnapshot" {
                    let s = state.borrow();
                    let items: Vec<Wire> = s
                        .items
                        .values()
                        .filter(|e| e.ready)
                        .map(|e| e.item.wire())
                        .collect();
                    inv.return_value(Some(&(s.revision, items).to_variant()));
                    return;
                }
                if method == "GetMenu" || method == "MenuEvent" {
                    menu::method(&state, method, &args, inv);
                    return;
                }
                let Some((key, action, delta, orientation)) =
                    args.get::<(String, String, i32, String)>()
                else {
                    fail(inv, "invalid arguments");
                    return;
                };
                let s = state.borrow();
                let Some(e) = s.items.get(&key) else {
                    fail(inv, "stale item");
                    return;
                };
                let (method, params) = match action.as_str() {
                    "activate" => ("Activate", (0i32, 0i32).to_variant()),
                    "secondary" => ("SecondaryActivate", (0i32, 0i32).to_variant()),
                    "context" => ("ContextMenu", (0i32, 0i32).to_variant()),
                    "scroll" if ["vertical", "horizontal"].contains(&orientation.as_str()) => (
                        "Scroll",
                        (delta.clamp(-32768, 32768), orientation).to_variant(),
                    ),
                    _ => {
                        fail(inv, "invalid action");
                        return;
                    }
                };
                let conn = s.conn.clone();
                let owner = e.owner.clone();
                let path = e.path.clone();
                let iface = e.iface.clone();
                drop(s);
                spawn(async move {
                    match call(&conn, &owner, &path, &iface, method, params).await {
                        Ok(_) => inv.return_value(Some(&().to_variant())),
                        Err(_) => fail(inv, "item action failed or timed out"),
                    }
                });
            })
            .build()?,
    );
    Ok(registrations)
}
