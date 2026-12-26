//! Only user choices go here, never a folder URI, selection, search or fitted viewport size.
use crate::tab::ViewMode;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Column {
    #[default]
    Name,
    Modified,
    Kind,
    Size,
}

impl Column {
    pub(crate) const ALL: [Self; 4] = [Self::Name, Self::Modified, Self::Kind, Self::Size];

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Modified => "modified",
            Self::Kind => "kind",
            Self::Size => "size",
        }
    }

    pub(crate) fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
pub(crate) struct SortKey {
    pub(crate) column: Column,
    pub(crate) descending: bool,
}
pub(crate) type Sort = [Option<SortKey>; 4];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ViewPreferences {
    pub(crate) mode: ViewMode,
    pub(crate) hidden: bool,
    pub(crate) sort: Sort,
    pub(crate) order: [Column; 4],
    /// In canonical column order. None keeps the original responsive default.
    pub(crate) widths: [Option<i32>; 4],
    /// Keep a manually widened column ahead of flexible defaults when space is constrained.
    pub(crate) width_priority: Option<Column>,
    /// None means automatic; a narrow window always hides the inspector.
    pub(crate) inspector: Option<bool>,
}

impl Default for ViewPreferences {
    fn default() -> Self {
        Self {
            mode: ViewMode::Details,
            hidden: false,
            sort: [
                Some(SortKey {
                    column: Column::Name,
                    descending: false,
                }),
                None,
                None,
                None,
            ],
            order: Column::ALL,
            widths: [None; 4],
            width_priority: None,
            inspector: None,
        }
    }
}

pub(crate) fn path() -> PathBuf {
    gtk::glib::user_config_dir().join("mosaic-files/view.json")
}

impl ViewPreferences {
    pub(crate) fn promote_sort(&mut self, key: SortKey) {
        let old = self.sort;
        let mut keys = std::iter::once(key)
            .chain(old.into_iter().flatten().filter(|k| k.column != key.column));
        self.sort = std::array::from_fn(|_| keys.next());
    }

    pub(crate) fn load(path: &Path) -> io::Result<Self> {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
            Ok(m) if !m.is_file() || m.len() > 8192 => {
                return Err(io::Error::other("invalid view preference file"));
            }
            _ => {}
        }
        let mut bytes = vec![];
        File::open(path)?.take(8193).read_to_end(&mut bytes)?;
        let value: Self = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        if bytes.len() > 8192
            || value.sort.iter().enumerate().any(|(i, v)| {
                v.is_some_and(|k| {
                    value.sort[..i]
                        .iter()
                        .any(|p| p.is_none_or(|t| t.column == k.column))
                })
            })
            || !Column::ALL.iter().all(|c| value.order.contains(c))
            || value
                .widths
                .iter()
                .flatten()
                .any(|w| !(1..=32768).contains(w))
        {
            return Err(io::Error::other("invalid table layout"));
        }
        Ok(value)
    }

    pub(crate) fn save(self, path: &Path) -> io::Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("missing parent"))?;
        fs::create_dir_all(parent)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut temp, &self).map_err(io::Error::other)?;
        temp.write_all(b"\n")?;
        temp.persist(path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_modes_and_column_choices_roundtrip_without_touching_sibling_preferences() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("mosaic-files/view.json");
        assert_eq!(
            ViewPreferences::load(&file).unwrap(),
            ViewPreferences::default()
        );
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let sibling = file.with_file_name("bookmarks.toml");
        fs::write(&sibling, b"sentinel").unwrap();
        for mode in ViewMode::ALL {
            let prefs = ViewPreferences {
                mode,
                hidden: true,
                sort: [
                    Some(SortKey {
                        column: Column::Size,
                        descending: true,
                    }),
                    Some(SortKey {
                        column: Column::Name,
                        descending: true,
                    }),
                    None,
                    None,
                ],
                order: [Column::Size, Column::Name, Column::Modified, Column::Kind],
                widths: [Some(406), None, Some(99), None],
                width_priority: Some(Column::Name),
                inspector: Some(false),
            };
            prefs.save(&file).unwrap();
            assert_eq!(ViewPreferences::load(&file).unwrap(), prefs);
        }
        assert_eq!(fs::read(sibling).unwrap(), b"sentinel");
    }

    #[test]
    fn broken_or_unknown_preferences_are_not_treated_as_an_empty_file() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("view.json");
        for bad in [
            "{",
            r#"{"order":["name","name","size","kind"]}"#,
            r#"{"widths":[null,-1,null,null]}"#,
            r#"{"future":true}"#,
        ] {
            fs::write(&file, bad).unwrap();
            assert!(ViewPreferences::load(&file).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), bad);
        }
    }
}
