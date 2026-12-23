use super::tr;
use mosaic_archive::backend::Catalog;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Default)]
pub struct Item {
    pub id: Option<u64>,
    pub name: String,
    pub path: String,
    pub folder: bool,
    pub kind: String,
    pub size: Option<u64>,
    pub packed: Option<u64>,
    pub modified: Option<i64>,
    pub created: Option<i64>,
    pub method: Option<String>,
    pub crc: Option<u32>,
    pub mode: Option<u32>,
    pub owner: Option<String>,
    pub encrypted: Option<bool>,
    pub comment: Option<String>,
    pub inferred: bool,
}
impl Item {
    pub fn ratio(&self) -> Option<f64> {
        self.size
            .filter(|v| *v != 0)
            .zip(self.packed)
            .map(|(s, p)| 100.0 * p as f64 / s as f64)
    }
    pub fn icon(&self) -> gtk::gio::Icon {
        use gtk::prelude::*;
        if self.folder {
            return gtk::gio::ThemedIcon::new("folder-symbolic").upcast();
        }
        let (t, _) = gtk::gio::content_type_guess(Some(&self.name), None);
        gtk::gio::content_type_get_symbolic_icon(&t)
    }
    pub fn kind_label(&self) -> String {
        match self.kind.as_str() {
            "directory" => tr("Папка", "Folder").into(),
            "file" => {
                let (t, _) = gtk::gio::content_type_guess(Some(&self.name), None);
                if tr("ru", "en") == "ru" {
                    match t.as_str() {
                        "text/plain" => "Текстовый документ".into(),
                        "application/zip" => "Архив ZIP".into(),
                        "application/pdf" => "Документ PDF".into(),
                        "text/x-rust" => "Исходный код Rust".into(),
                        _ if self.name.ends_with(".rs") => "Исходный код Rust".into(),
                        _ => t.to_string(),
                    }
                } else {
                    gtk::gio::content_type_get_description(&t).into()
                }
            }
            "symlink" => tr("Символическая ссылка", "Symbolic link").into(),
            "hardlink" => tr("Жёсткая ссылка", "Hard link").into(),
            _ => tr("Специальный объект", "Special entry").into(),
        }
    }
}
#[derive(Default)]
pub struct Index {
    present: u16,
    pub fingerprint: Option<(u64, u64, u64, i64, i64, i64, i64)>,
    pub items: Vec<Arc<Item>>,
    pub children: HashMap<String, Vec<usize>>,
    pub format: String,
    pub bytes: Option<u64>,
    pub unpacked: Option<u64>,
    pub dirs: usize,
    pub files: usize,
    pub update: bool,
    pub methods: Vec<String>,
    pub crypt: Option<bool>,
    pub directory: bool,
}
pub fn clean(path: &str) -> String {
    path.trim_end_matches('/')
        .trim_start_matches("./")
        .to_owned()
}
pub fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |x| x.0)
}
fn name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
impl Index {
    pub fn fingerprint(p: &Path) -> Option<(u64, u64, u64, i64, i64, i64, i64)> {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(p).ok()?;
        Some((
            m.dev(),
            m.ino(),
            m.len(),
            m.mtime(),
            m.mtime_nsec(),
            m.ctime(),
            m.ctime_nsec(),
        ))
    }
    pub fn matches(&self, p: &Path) -> bool {
        self.fingerprint.is_some() && self.fingerprint == Self::fingerprint(p)
    }
    pub fn archive(src: Catalog) -> Self {
        let mut out = Self {
            format: src.format,
            bytes: Some(src.archive_size),
            unpacked: src.total_size,
            update: src.capabilities.update,
            ..Self::default()
        };
        if !src.filters.is_empty() {
            out.format = format!("{} · {}", out.format, src.filters.join(" + "));
        }
        let mut dirs = BTreeMap::new();
        let mut methods = std::collections::BTreeSet::new();
        let mut enc = None;
        let mut all_known = true;
        for e in src.entries {
            // Use exact member names for backend operations. Only harmless leading "./" and terminal "/" affect display navigation.
            let path = clean(&e.path);
            if path.is_empty() {
                continue;
            }
            if let Some(method) = &e.method {
                methods.insert(method.clone());
            }
            let folder = e.kind == "directory";
            if !folder {
                match e.encrypted {
                    Some(true) => enc = Some(true),
                    Some(false) => {}
                    None => all_known = false,
                };
            }
            let row = Item {
                id: Some(e.id),
                name: name(&path).into(),
                path: e.path,
                folder,
                kind: e.kind,
                size: e.size,
                packed: e.compressed,
                modified: e.modified,
                created: e.created,
                method: e.method,
                crc: e.crc32,
                mode: e.mode,
                owner: e.owner,
                encrypted: e.encrypted,
                comment: e.comment,
                inferred: false,
            };
            if folder {
                dirs.insert(path.clone(), Some(row));
            } else {
                out.push(&path, row);
                out.files += 1
            }
            let mut p = parent(&path);
            while !p.is_empty() {
                if dirs.contains_key(p) {
                    break;
                }
                dirs.insert(p.into(), None);
                p = parent(p);
            }
        }
        for (p, e) in dirs {
            out.dirs += 1;
            out.push(
                &p,
                e.unwrap_or_else(|| Item {
                    path: p.clone(),
                    name: name(&p).into(),
                    folder: true,
                    kind: "directory".into(),
                    inferred: true,
                    ..Default::default()
                }),
            );
        }
        out.methods = methods.into_iter().collect();
        out.crypt = enc.or((all_known && out.files > 0).then_some(false));
        out.finish();
        out
    }
    pub fn has_column(&self, k: &str) -> bool {
        let bit = match k {
            "size" => 0,
            "packed" => 1,
            "ratio" => 2,
            "modified" => 3,
            "created" => 4,
            "method" => 5,
            "crc" => 6,
            "mode" => 7,
            "owner" => 8,
            "encrypted" => 9,
            "comment" => 10,
            _ => return true,
        };
        self.present & (1 << bit) != 0
    }
    fn push(&mut self, path: &str, e: Item) {
        for (i, present) in [
            e.size.is_some(),
            e.packed.is_some(),
            e.ratio().is_some(),
            e.modified.is_some(),
            e.created.is_some(),
            e.method.is_some(),
            e.crc.is_some(),
            e.mode.is_some(),
            e.owner.is_some(),
            e.encrypted.is_some(),
            e.comment.is_some(),
        ]
        .into_iter()
        .enumerate()
        {
            if present {
                self.present |= 1 << i
            }
        }

        let i = self.items.len();
        self.children
            .entry(parent(path).into())
            .or_default()
            .push(i);
        self.items.push(Arc::new(e));
    }
    fn finish(&mut self) {
        let items = &self.items;
        for ids in self.children.values_mut() {
            ids.sort_unstable_by(|a, b| {
                items[*b]
                    .folder
                    .cmp(&items[*a].folder)
                    .then_with(|| items[*a].name.cmp(&items[*b].name))
            });
        }
    }
    pub fn folder(path: &Path) -> std::io::Result<Self> {
        use std::os::unix::fs::MetadataExt;
        let mut out = Self {
            directory: true,
            format: tr("Каталог", "Directory").into(),
            ..Default::default()
        };
        for ent in std::fs::read_dir(path)? {
            let e = ent?;
            let Some(n) = e.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let m = e.path().symlink_metadata()?;
            let dir = m.is_dir();
            if dir {
                out.dirs += 1
            } else {
                out.files += 1
            }
            out.push(
                &n,
                Item {
                    name: n.clone(),
                    path: n.clone(),
                    folder: dir,
                    kind: if dir {
                        "directory"
                    } else if m.is_symlink() {
                        "symlink"
                    } else {
                        "file"
                    }
                    .into(),
                    size: m.is_file().then_some(m.len()),
                    modified: Some(m.mtime()),
                    mode: Some(m.mode()),
                    ..Default::default()
                },
            );
        }
        out.finish();
        Ok(out)
    }
    pub fn rows(&self, dir: &str, query: &str) -> Vec<Arc<Item>> {
        if query.trim().is_empty() {
            return self
                .children
                .get(dir)
                .into_iter()
                .flatten()
                .map(|&i| self.items[i].clone())
                .collect();
        }
        let needle = query.to_lowercase();
        let prefix = format!("{dir}/");
        self.items
            .iter()
            .filter(|x| {
                let p = clean(&x.path);
                (dir.is_empty() || p.starts_with(&prefix)) && p.to_lowercase().contains(&needle)
            })
            .cloned()
            .collect()
    }
    pub fn is_dir(&self, p: &str) -> bool {
        p.is_empty()
            || self.children.contains_key(p)
            || self.items.iter().any(|e| e.folder && clean(&e.path) == p)
    }
}
#[derive(Default)]
pub struct Nav {
    pub at: String,
    back: Vec<String>,
    next: Vec<String>,
}
impl Nav {
    pub fn go(&mut self, p: String) {
        if p != self.at {
            self.back.push(std::mem::replace(&mut self.at, p));
            self.next.clear();
        }
    }
    pub fn prev(&mut self) {
        if let Some(p) = self.back.pop() {
            self.next.push(std::mem::replace(&mut self.at, p))
        }
    }
    pub fn forward(&mut self) {
        if let Some(p) = self.next.pop() {
            self.back.push(std::mem::replace(&mut self.at, p))
        }
    }
    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }
    pub fn can_next(&self) -> bool {
        !self.next.is_empty()
    }
}
pub struct Source {
    pub file: PathBuf,
    pub label: String,
    pub depth: usize,
    pub temp: Option<tempfile::TempDir>,
}
impl Source {
    pub fn plain(file: PathBuf) -> Self {
        Self {
            label: file
                .file_name()
                .unwrap_or(file.as_os_str())
                .to_string_lossy()
                .into(),
            file,
            depth: 0,
            temp: None,
        }
    }
}
pub fn bytes(n: u64) -> String {
    if tr("ru", "en") == "en" {
        return gtk::glib::format_size(n).to_string();
    }
    let units = ["Б", "кБ", "МБ", "ГБ", "ТБ", "ПБ", "ЭБ"];
    let (mut v, mut i) = (n as f64, 0);
    while v >= 1000. && i + 1 < units.len() {
        v /= 1000.;
        i += 1;
    }
    if i == 0 {
        format!("{n} Б")
    } else {
        format!("{v:.1} {}", units[i]).replace('.', ",")
    }
}
pub fn stamp(t: i64) -> Option<String> {
    gtk::glib::DateTime::from_unix_local(t)
        .ok()?
        .format("%Y-%m-%d %H:%M")
        .ok()
        .map(String::from)
}
#[cfg(test)]
mod tests {
    use super::*;
    use mosaic_archive::backend::{Catalog, Entry};
    #[test]
    fn nonempty_directories_have_no_invented_attributes_and_keep_member_identity() {
        let entries = vec![
            Entry {
                id: 14,
                path: "src/тест.txt".into(),
                kind: "file".into(),
                size: Some(1024),
                ..Default::default()
            },
            Entry {
                id: 49,
                path: "src/data/raw.dat".into(),
                kind: "file".into(),
                size: Some(0),
                ..Default::default()
            },
        ];
        let ix = Index::archive(Catalog {
            entries,
            ..Default::default()
        });
        assert_eq!((ix.dirs, ix.files), (2, 2));
        let root = ix.rows("", "");
        assert_eq!(root.len(), 1);
        assert!(root[0].inferred);
        assert!(root[0].id.is_none());
        assert_eq!(ix.rows("src", "ТЕСТ")[0].id, Some(14));
        assert!(!ix.has_column("packed"));
        assert!(ix.has_column("size"));
        assert!(!ix.has_column("crc"));
    }
    #[test]
    fn generation_is_not_needed_to_rebuild_a_hundred_thousand_virtual_rows() {
        let entries = (0..100_000)
            .map(|id| Entry {
                id,
                path: format!("d{}/f{id}.txt", id % 97),
                kind: "file".into(),
                size: Some(id),
                ..Default::default()
            })
            .collect();
        let now = std::time::Instant::now();
        let ix = Index::archive(Catalog {
            entries,
            ..Default::default()
        });
        assert_eq!(ix.files, 100_000);
        assert_eq!(ix.rows("", "").len(), 97);
        assert_eq!(ix.rows("", "f9219.txt").len(), 1);
        eprintln!(
            "100000 in-memory member records / 97 folders, index + search: {:?}",
            now.elapsed()
        );
    }
}
