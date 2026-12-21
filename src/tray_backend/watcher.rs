use super::*;

pub(super) async fn owner(conn: &gio::DBusConnection, name: &str) -> Result<String, glib::Error> {
    let v = call(
        conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "GetNameOwner",
        (name,).to_variant(),
    )
    .await?;
    Ok(v.child_value(0).get().unwrap_or_default())
}
#[derive(Clone)]
pub(super) struct WatchToken {
    pub(super) name: String,
    pub(super) owner: String,
    pub(super) version: u64,
}
impl WatchToken {
    fn valid(&self, s: &State) -> bool {
        s.external.get(&self.name) == Some(&self.owner)
            && s.watcher_versions.get(&self.name) == Some(&self.version)
    }
}
pub(super) async fn register(
    state: &Shared,
    sender: &str,
    value: &str,
    _local: bool,
    _source: &str,
) -> Result<(), String> {
    let (service, path) = tray_model::registration(sender, value).map_err(str::to_owned)?;
    register_target(state, service, path, None).await
}
async fn register_target(
    state: &Shared,
    service: String,
    path: String,
    token: Option<WatchToken>,
) -> Result<(), String> {
    tray_model::registration(&service, &path).map_err(str::to_owned)?;
    let conn = state.borrow().conn.clone();
    let version = state.borrow_mut().lease(&service);
    let result = async {
        let unique = owner(&conn, &service)
            .await
            .map_err(|_| "service not running")?;
        let unique_version = state.borrow_mut().lease(&unique);
        let alive = owner(&conn, &unique).await.is_ok();
        let fresh = {
            let mut s = state.borrow_mut();
            let fresh = s.owner_leases.get(&service).is_some_and(|v| v.0 == version)
                && s.owner_leases
                    .get(&unique)
                    .is_some_and(|v| v.0 == unique_version);
            s.unlease(&unique);
            fresh
        };
        if !alive || !fresh {
            return Err("registration owner changed".into());
        }
        let key = format!("{unique}{path}");
        {
            let mut s = state.borrow_mut();
            if token.as_ref().is_some_and(|t| !t.valid(&s)) {
                return Err("watcher changed".into());
            }
            let origin = (
                token.as_ref().map(|t| t.name.clone()).unwrap_or_default(),
                service.clone(),
            );
            if let Some(e) = s.items.get_mut(&key) {
                e.origins.insert(origin);
                return Ok(());
            }
            if s.items.len() >= 128 {
                return Err("tray item limit".into());
            }
            s.next_entry += 1;
            let serial = s.next_entry;
            s.items.insert(
                key.clone(),
                Entry {
                    owner: unique,
                    path,
                    iface: "org.kde.StatusNotifierItem".into(),
                    item: TrayItem {
                        key: key.clone(),
                        ..TrayItem::default()
                    },
                    ready: false,
                    pending: false,
                    again: false,
                    origins: HashSet::from([origin]),
                    serial,
                    menu: menu::EntryMenu::default(),
                },
            );
            s.watcher_signal("StatusNotifierItemRegistered", &(&key,).to_variant());
        }
        refresh(state, &key);
        Ok(())
    }
    .await;
    state.borrow_mut().unlease(&service);
    result
}
pub(super) fn setup_watcher(state: &Shared, name: &str) {
    let state = state.clone();
    let name = name.to_string();
    let version = {
        let mut s = state.borrow_mut();
        let v = s.watcher_versions.entry(name.clone()).or_default();
        *v += 1;
        *v
    };
    spawn(async move {
        let conn = state.borrow().conn.clone();
        let result = call(
            &conn,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "RequestName",
            (&name, 4u32).to_variant(),
        )
        .await;
        let ours = result
            .ok()
            .and_then(|v| v.child_value(0).get::<u32>())
            .is_some_and(|v| v == 1 || v == 4);
        if ours {
            state.borrow_mut().owned.insert(name);
            return;
        }
        let Ok(unique) = owner(&conn, &name).await else {
            return;
        };
        if state.borrow().watcher_versions.get(&name) != Some(&version) {
            return;
        }
        state
            .borrow_mut()
            .external
            .insert(name.clone(), unique.clone());
        let token = WatchToken {
            name: name.clone(),
            owner: unique.clone(),
            version,
        };
        let host = format!("org.kde.StatusNotifierHost-{}", std::process::id());
        let _ = call(
            &conn,
            &unique,
            WATCH_PATH,
            &name,
            "RegisterStatusNotifierHost",
            (&host,).to_variant(),
        )
        .await;
        if !token.valid(&state.borrow()) {
            return;
        }
        if let Ok(list) = call(
            &conn,
            &unique,
            WATCH_PATH,
            "org.freedesktop.DBus.Properties",
            "Get",
            (&name, "RegisteredStatusNotifierItems").to_variant(),
        )
        .await
            && token.valid(&state.borrow())
            && list.type_().as_str() == "(v)"
            && let Some(items) = list
                .child_value(0)
                .as_variant()
                .and_then(|v| v.get::<Vec<String>>())
        {
            for item in items.into_iter().take(128) {
                import(&state, &token, &item).await;
            }
        }
    });
}
pub(super) async fn import(state: &Shared, token: &WatchToken, value: &str) {
    let (name, path) = value
        .find('/')
        .map(|i| (&value[..i], &value[i..]))
        .unwrap_or((value, "/StatusNotifierItem"));
    if !name.is_empty() && token.valid(&state.borrow()) {
        let _ = register_target(state, name.into(), path.into(), Some(token.clone())).await;
    }
}
pub(super) fn unregister(state: &Shared, source: &str, value: &str) {
    let (name, path) = value
        .find('/')
        .map(|i| (&value[..i], &value[i..]))
        .unwrap_or((value, "/StatusNotifierItem"));
    let mut s = state.borrow_mut();
    let mut removed = Vec::new();
    for (key, e) in s.items.iter_mut() {
        if e.path == path {
            let unique = e.owner == name;
            e.origins
                .retain(|(origin, alias)| origin != source || (!unique && alias != name));
            if e.origins.is_empty() {
                removed.push(key.clone());
            }
        }
    }
    for key in removed {
        s.remove(&key);
    }
}
