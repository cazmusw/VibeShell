use super::{Settings, validate};
use std::io;

pub fn patched(base: &Settings, patch: &str) -> io::Result<Settings> {
    if patch.len() > 8192 {
        return Err(io::Error::other("patch exceeds 8 KiB"));
    }
    let mut patch: toml::Table =
        toml::from_str(patch).map_err(|_| io::Error::other("invalid TOML patch"))?;
    if patch.keys().any(|key| {
        !matches!(
            key.as_str(),
            "pins" | "general" | "theme" | "dock" | "panel" | "dock_icons"
        )
    }) {
        return Err(io::Error::other("unknown or read-only patch field"));
    }
    fn merge(target: &mut toml::Value, value: toml::Value) {
        if let (Some(dst), Some(src)) = (target.as_table_mut(), value.as_table()) {
            for (key, value) in src {
                if let Some(old) = dst.get_mut(key) {
                    merge(old, value.clone());
                } else {
                    dst.insert(key.clone(), value.clone());
                }
            }
        } else {
            *target = value;
        }
    }
    let icons = patch.remove("dock_icons");
    let mut value = toml::Value::try_from(base).map_err(io::Error::other)?;
    if let Some(icons) = icons {
        value
            .as_table_mut()
            .ok_or_else(|| io::Error::other("invalid config table"))?
            .insert("dock_icons".into(), icons);
    }
    merge(&mut value, toml::Value::Table(patch));
    let result: Settings = value.try_into().map_err(io::Error::other)?;
    validate(&result)?;
    Ok(result)
}

pub fn decode(text: &str) -> io::Result<Settings> {
    let mut value: toml::Value =
        toml::from_str(text).map_err(|_| io::Error::other("invalid config schema"))?;
    if value
        .get("schema_version")
        .and_then(toml::Value::as_integer)
        == Some(1)
    {
        let table = value
            .as_table_mut()
            .ok_or_else(|| io::Error::other("invalid config table"))?;
        if table
            .keys()
            .any(|key| !matches!(key.as_str(), "schema_version" | "revision" | "pins"))
        {
            return Err(io::Error::other("unknown schema 1 field"));
        }
        table.insert("schema_version".into(), toml::Value::Integer(2));
    }
    let s: Settings = value
        .try_into()
        .map_err(|_| io::Error::other("invalid config schema"))?;
    validate(&s)?;
    Ok(s)
}
