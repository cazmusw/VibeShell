use super::*;

fn text(map: &HashMap<String, glib::Variant>, name: &str) -> String {
    map.get(name)
        .and_then(|v| v.get::<String>())
        .unwrap_or_default()
        .chars()
        .take(512)
        .collect()
}
fn decode(key: &str, map: &HashMap<String, glib::Variant>) -> TrayItem {
    let mut item = TrayItem {
        key: key.into(),
        title: text(map, "Title"),
        status: text(map, "Status"),
        ..TrayItem::default()
    };
    if item.status.is_empty() {
        item.status = "Active".into();
    }
    let attention = item.status == "NeedsAttention";
    item.icon_name = text(
        map,
        if attention {
            "AttentionIconName"
        } else {
            "IconName"
        },
    );
    if item.icon_name.is_empty() {
        item.icon_name = text(map, "IconName");
    }
    item.item_is_menu = map.get("ItemIsMenu").and_then(|v| v.get()).unwrap_or(false);
    if let Some(t) = map.get("ToolTip")
        && t.type_().as_str() == "(sa(iiay)ss)"
    {
        let title = t.child_value(2).get::<String>().unwrap_or_default();
        let body = t.child_value(3).get::<String>().unwrap_or_default();
        item.tooltip = format!("{title}\n{body}")
            .trim()
            .chars()
            .take(512)
            .collect();
    }
    if item.tooltip.is_empty() {
        item.tooltip = item.title.clone();
    }
    let pixmap = if attention {
        map.get("AttentionIconPixmap")
            .filter(|v| v.type_().as_str() == "a(iiay)" && v.n_children() > 0)
            .or_else(|| map.get("IconPixmap"))
    } else {
        map.get("IconPixmap")
    };
    if let Some(pixmap) = pixmap
        && pixmap.type_().as_str() == "a(iiay)"
    {
        let mut candidates = Vec::new();
        for p in pixmap.iter().take(16) {
            let w = p.child_value(0).get::<i32>().unwrap_or(0);
            let h = p.child_value(1).get::<i32>().unwrap_or(0);
            let bytes = p.child_value(2);
            if let Ok(bytes) = bytes.fixed_array::<u8>()
                && let Some(rgba) = tray_model::rgba(w, h, bytes)
            {
                candidates.push((w, h, rgba));
            }
        }
        candidates.sort_by_key(|(w, _, _)| (w - 24).abs());
        if let Some((w, h, p)) = candidates.into_iter().next() {
            item.width = w;
            item.height = h;
            item.pixels = p;
        }
    }
    item
}
pub(super) fn refresh(state: &Shared, key: &str) {
    let (conn, owner, path, serial) = {
        let mut s = state.borrow_mut();
        let conn = s.conn.clone();
        let Some(e) = s.items.get_mut(key) else {
            return;
        };
        if e.pending {
            e.again = true;
            return;
        }
        e.pending = true;
        (conn, e.owner.clone(), e.path.clone(), e.serial)
    };
    let state = state.clone();
    let key = key.to_owned();
    spawn(async move {
        let mut result = None;
        for iface in [
            "org.kde.StatusNotifierItem",
            "org.freedesktop.StatusNotifierItem",
        ] {
            if let Ok(v) = call(
                &conn,
                &owner,
                &path,
                "org.freedesktop.DBus.Properties",
                "GetAll",
                (iface,).to_variant(),
            )
            .await
                && v.type_().as_str() == "(a{sv})"
                && v.size() <= 1_048_576
                && let Some(map) = v.child_value(0).get::<HashMap<String, glib::Variant>>()
                && !map.is_empty()
            {
                result = Some((iface.to_string(), decode(&key, &map), menu::path(&map)));
                break;
            }
        }
        let again = {
            let mut s = state.borrow_mut();
            let Some(e) = s.items.get_mut(&key) else {
                return;
            };
            if e.serial != serial {
                return;
            }
            e.pending = false;
            let again = e.again;
            e.again = false;
            if let Some((iface, item, path)) = result {
                let menu_changed = e.menu.path != path;
                if menu_changed {
                    e.menu.submenus.clear();
                }
                e.menu.path = path;
                let changed = !e.ready || e.item != item;
                e.item = item;
                e.iface = iface;
                e.ready = true;
                if changed {
                    s.changed();
                }
                if menu_changed {
                    menu::invalidate(&mut s, &key);
                }
            }
            again
        };
        if again {
            refresh(&state, &key);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_optional_values_do_not_panic() {
        let map = HashMap::from([
            ("Title".into(), "Fallback".to_variant()),
            ("ToolTip".into(), 42i32.to_variant()),
            ("AttentionIconPixmap".into(), false.to_variant()),
            ("Status".into(), "NeedsAttention".to_variant()),
        ]);
        let item = decode(":1.2/Item", &map);
        assert_eq!(item.tooltip, "Fallback");
        assert!(item.pixels.is_empty());
    }
}
