use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::PathBuf,
};
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub icons: bool,
    pub small: bool,
    pub toolbar: Vec<String>,
    pub columns: Vec<String>,
    pub widths: BTreeMap<String, i32>,
    pub column_order: Vec<String>,
    pub mode: u32,
    pub tree: bool,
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
            icons: false,
            small: false,
            toolbar: [
                "add", "extract", "test", "preview", "remove", "find", "wizard", "info", "convert",
                "repair",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            columns: ["name", "size", "packed", "type", "modified"]
                .into_iter()
                .map(String::from)
                .collect(),
            widths: Default::default(),
            column_order: Vec::new(),
            mode: 0,
            tree: false,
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
            .unwrap_or_default()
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
