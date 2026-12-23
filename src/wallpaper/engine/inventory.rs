//! Read only the non-secret Workshop manifest for app 431960, not account/session files.
//! Values are Steam's last on-disk records, not live API callbacks or proof of ownership.
use super::{quoted, read_regular};
use std::{collections::BTreeMap, path::Path};
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Item {
    pub installed_revision: Option<u64>,
    pub available_revision: Option<u64>,
    pub installed_bytes: Option<u64>,
}
impl Item {
    pub fn update_known(&self) -> bool {
        matches!((self.installed_revision,self.available_revision),(Some(a),Some(b)) if a!=b)
    }
}
pub fn read(steamapps: &Path) -> BTreeMap<u64, Item> {
    read_regular(
        &steamapps.join("workshop/appworkshop_431960.acf"),
        4 * 1024 * 1024,
    )
    .ok()
    .and_then(|b| parse(std::str::from_utf8(&b).ok()?))
    .unwrap_or_default()
}
pub fn parse(s: &str) -> Option<BTreeMap<u64, Item>> {
    if s.len() > 4 * 1024 * 1024 {
        return None;
    }
    let mut stack = vec![];
    let mut pending = None;
    let mut rows = BTreeMap::new();
    let mut app = false;
    for line in s.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        match line {
            "{" => {
                if stack.len() >= 8 {
                    return None;
                }
                stack.push(pending.take()?);
                continue;
            }
            "}" => {
                if pending.is_some() || stack.pop().is_none() {
                    return None;
                }
                continue;
            }
            _ => {}
        }
        let (key, tail) = quoted(line)?;
        if pending.is_some() || key.len() > 128 {
            return None;
        }
        if tail.trim().is_empty() {
            pending = Some(key);
            continue;
        }
        let (value, tail) = quoted(tail)?;
        if !tail.trim().is_empty() || value.len() > 1024 {
            return None;
        }
        if stack.len() == 1 && stack[0] == "AppWorkshop" && key == "appid" {
            app = value == "431960";
            continue;
        }
        if stack.len() != 3
            || stack[0] != "AppWorkshop"
            || !matches!(
                stack[1].as_str(),
                "WorkshopItemsInstalled" | "WorkshopItemDetails"
            )
        {
            continue;
        }
        let Some(id) = stack[2].parse::<u64>().ok().filter(|id| *id != 0) else {
            continue;
        };
        if !rows.contains_key(&id) && rows.len() >= 8192 {
            continue;
        }
        let it = rows.entry(id).or_insert_with(Item::default);
        match (stack[1].as_str(), key.as_str()) {
            ("WorkshopItemsInstalled", "manifest") => {
                it.installed_revision = value.parse().ok().filter(|n| *n > 0)
            }
            ("WorkshopItemDetails", "manifest") => {
                it.available_revision = value.parse().ok().filter(|n| *n > 0)
            }
            ("WorkshopItemsInstalled", "size") => it.installed_bytes = value.parse().ok(),
            _ => (),
        }
    }
    (app && stack.is_empty() && pending.is_none()).then_some(rows)
}
