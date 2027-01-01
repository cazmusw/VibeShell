use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::PathBuf,
};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    ClassicLight,
    ClassicDark,
    System,
    FilesDark,
}
impl Theme {
    pub const ALL: [Self; 4] = [
        Self::ClassicLight,
        Self::ClassicDark,
        Self::System,
        Self::FilesDark,
    ];

    pub fn from_index(index: u32) -> Self {
        Self::ALL.get(index as usize).copied().unwrap_or_default()
    }

    pub fn index(self) -> u32 {
        Self::ALL
            .iter()
            .position(|theme| *theme == self)
            .expect("all themes have an option") as u32
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme: Theme,
    pub language: Option<bool>,
    pub toolbar_icon_size: i32,
    pub icons: bool,
    pub small: bool,
    pub toolbar: Vec<String>,
    pub columns: Vec<String>,
    pub widths: BTreeMap<String, i32>,
    pub column_order: Vec<String>,
    pub mode: u32,
    pub tree: bool,
    pub tree_width: i32,
    pub details: bool,
    pub restore: bool,
    pub recent_on: bool,
    pub recent: Vec<PathBuf>,
    pub favorites: Vec<PathBuf>,
    pub session: Vec<PathBuf>,
    pub keys: BTreeMap<String, String>,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: Theme::ClassicLight,
            language: None,
            toolbar_icon_size: 36,
            icons: false,
            small: false,
            toolbar: [
                "add",
                "extract",
                "test",
                "preview",
                "remove",
                "find",
                "wizard",
                "info",
                "antivirus",
                "comment",
                "sfx",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            columns: ["name", "size", "packed", "type", "modified", "crc"]
                .into_iter()
                .map(String::from)
                .collect(),
            widths: Default::default(),
            column_order: Vec::new(),
            mode: 0,
            tree: false,
            tree_width: 180,
            details: false,
            restore: false,
            recent_on: false,
            recent: Vec::new(),
            favorites: Vec::new(),
            session: Vec::new(),
            keys: Default::default(),
        }
    }
}
impl Prefs {
    fn file() -> PathBuf {
        gtk::glib::user_config_dir().join("mosaic-archive/interface.json")
    }
    pub fn load() -> Self {
        let mut b = Vec::new();
        std::fs::File::open(Self::file())
            .and_then(|f| f.take(262145).read_to_end(&mut b))
            .ok()
            .filter(|_| b.len() <= 262144)
            .and_then(|_| serde_json::from_slice(&b).ok())
            .map(Self::normalize)
            .unwrap_or_default()
    }
    fn normalize(mut self) -> Self {
        self.toolbar_icon_size = if self.small && self.toolbar_icon_size == 36 {
            32
        } else {
            match self.toolbar_icon_size {
                n if n <= 27 => 24,
                n if n <= 34 => 32,
                n if n >= 45 => 48,
                n if n >= 38 => 40,
                _ => 36,
            }
        };
        self.tree_width = self.tree_width.clamp(130, 1200);
        if self.toolbar
            == [
                "add", "extract", "test", "preview", "remove", "find", "wizard", "info", "convert",
                "repair",
            ]
            || self.toolbar
                == [
                    "add", "extract", "test", "preview", "remove", "find", "wizard", "info",
                    "repair", "comment", "sfx",
                ]
        {
            self.toolbar = Self::default().toolbar;
        }
        if self.keys.get("find").is_some_and(|v| v == "<Control>f")
            && !self.keys.contains_key("filter")
        {
            self.keys.remove("find");
            self.keys.insert("filter".into(), "<Control>f".into());
        }
        if self.columns == ["name", "size", "packed", "type", "modified"] {
            self.columns = Self::default().columns;
        }
        self
    }
    pub fn save(&self) -> std::io::Result<()> {
        let f = Self::file();
        let d = f.parent().unwrap();
        std::fs::create_dir_all(d)?;
        let mut tmp = tempfile::NamedTempFile::new_in(d)?;
        tmp.write_all(&serde_json::to_vec_pretty(self)?)?;
        tmp.persist(f)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classic_default_toolbar_and_columns() {
        let p = Prefs::default();
        assert_eq!(
            p.toolbar,
            [
                "add",
                "extract",
                "test",
                "preview",
                "remove",
                "find",
                "wizard",
                "info",
                "antivirus",
                "comment",
                "sfx"
            ]
        );
        assert_eq!(
            p.columns,
            ["name", "size", "packed", "type", "modified", "crc"]
        );
        assert!(!p.tree && !p.details && p.mode == 0);
        assert_eq!(p.theme, Theme::ClassicLight);
        assert_eq!(p.toolbar_icon_size, 36);
        let old: Prefs = serde_json::from_str(r#"{"tree":true}"#).unwrap();
        assert!(old.tree);
        assert_eq!(old.theme, Theme::ClassicLight);
        assert_eq!(old.toolbar_icon_size, 36);
    }
    #[test]
    fn theme_choices_preserve_existing_preferences_and_round_trip() {
        for (index, key) in ["classic_light", "classic_dark", "system", "files_dark"]
            .iter()
            .enumerate()
        {
            let theme: Theme = serde_json::from_value(serde_json::json!(key)).unwrap();
            assert_eq!(Theme::from_index(index as u32), theme);
            assert_eq!(theme.index(), index as u32);
            assert_eq!(serde_json::to_value(theme).unwrap(), *key);
        }
        assert_eq!(Theme::from_index(u32::MAX), Theme::default());
    }

    #[test]
    fn normalizes_old_defaults_without_overwriting_custom_order() {
        let old: Prefs = serde_json::from_str(r#"{"small":true,"toolbar":["add","extract","test","preview","remove","find","wizard","info","convert","repair"],"columns":["name","size","packed","type","modified"]}"#).unwrap();
        let migrated = old.normalize();
        assert_eq!(migrated.toolbar, Prefs::default().toolbar);
        assert_eq!(migrated.columns, Prefs::default().columns);
        assert_eq!(migrated.toolbar_icon_size, 32);
        let custom: Prefs = serde_json::from_str(r#"{"toolbar":["test","add"],"columns":["crc","name"],"toolbar_icon_size":40,"theme":"classic_dark"}"#).unwrap();
        let migrated = custom.normalize();
        assert_eq!(migrated.toolbar, ["test", "add"]);
        assert_eq!(migrated.columns, ["crc", "name"]);
        assert_eq!(migrated.theme, Theme::ClassicDark);
        assert_eq!(migrated.toolbar_icon_size, 40);
    }
}
