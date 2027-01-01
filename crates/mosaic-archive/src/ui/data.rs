use super::tr;
use mosaic_archive::backend::Catalog;
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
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
    type_labels: [OnceLock<String>; 2],
}
// A minimal GTK/Nix environment may not include the shared MIME database.
// This hint selects *artwork only*: it does not identify a format, change the
// member type, or authorize any archive operation by its filename.
fn archive_artwork_hint(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        ".zip", ".zipx", ".7z", ".rar", ".tar", ".tgz", ".tbz", ".tbz2", ".txz", ".gz", ".bz2",
        ".xz", ".zst", ".lz4", ".cpio", ".cab", ".iso", ".deb", ".ar", ".lha", ".lzh", ".xar",
        ".wim", ".arj", ".jar", ".apk",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix))
        || name.rsplit_once('.').is_some_and(|(stem, suffix)| {
            stem.ends_with(".7z") && suffix.len() == 3 && suffix.bytes().all(|c| c.is_ascii_digit())
        })
}
impl Item {
    // The parent row is never an indexed archive member or a real filesystem entry.
    pub fn parent_row() -> Arc<Self> {
        Arc::new(Self {
            name: "..".into(),
            folder: true,
            kind: "parent".into(),
            ..Default::default()
        })
    }
    pub fn is_parent(&self) -> bool {
        self.kind == "parent" && self.id.is_none()
    }
    pub fn ratio(&self) -> Option<f64> {
        self.size
            .filter(|v| *v != 0)
            .zip(self.packed)
            .map(|(s, p)| 100.0 * p as f64 / s as f64)
    }
    pub fn icon(&self) -> gtk::gio::Icon {
        use gtk::prelude::*;
        if self.folder {
            return gtk::gio::ThemedIcon::from_names(&["mosaic-files-folder", "folder"]).upcast();
        }
        let (t, _) = gtk::gio::content_type_guess(Some(&self.name), None);
        if self.kind == "file" && self.mode.is_some_and(|m| m & 0o111 != 0) {
            return gtk::gio::ThemedIcon::from_names(&[
                "application-x-executable",
                "mosaic-files-code",
                "mosaic-files-file",
            ])
            .upcast();
        }
        if self.kind == "file"
            && gtk::gio::content_type_is_unknown(&t)
            && archive_artwork_hint(&self.name)
        {
            return gtk::gio::ThemedIcon::from_names(&[
                "mosaic-files-archive",
                "package-x-generic",
                "application-x-generic",
            ])
            .upcast();
        }
        let icon = gtk::gio::content_type_get_icon(&t);
        if let Some(themed) = icon.downcast_ref::<gtk::gio::ThemedIcon>() {
            // Preserve a native regular MIME icon wherever the theme provides
            // one. Resource names are the colored fallback, not another app's
            // branding; don't mutate a potentially shared GIO icon object.
            let mime = t.as_str();
            let fallback = if mime.starts_with("image/") {
                "mosaic-files-pictures"
            } else if mime.starts_with("audio/") {
                "mosaic-files-music"
            } else if mime.starts_with("video/") {
                "mosaic-files-videos"
            } else if mime == "application/pdf" {
                "mosaic-files-pdf"
            } else if matches!(
                mime,
                "application/zip"
                    | "application/x-7z-compressed"
                    | "application/vnd.rar"
                    | "application/x-rar"
                    | "application/x-tar"
                    | "application/gzip"
                    | "application/x-gzip"
                    | "application/x-bzip2"
                    | "application/x-xz"
                    | "application/zstd"
            ) {
                "mosaic-files-archive"
            } else if mime.starts_with("text/") {
                "mosaic-files-document"
            } else {
                "mosaic-files-file"
            };
            let names = themed.names();
            let mut regular = names
                .iter()
                .map(|n| n.as_str())
                .filter(|n| !n.ends_with("-symbolic"))
                .collect::<Vec<_>>();
            regular.push(fallback);
            return gtk::gio::ThemedIcon::from_names(&regular).upcast();
        }
        icon
    }
    pub fn kind_label(&self) -> &str {
        let ru = tr("ru", "en") == "ru";
        self.type_labels[usize::from(ru)].get_or_init(|| match self.kind.as_str() {
            "parent" => tr("На уровень выше", "Parent folder").into(),
            "directory" => tr("Папка", "Folder").into(),
            "file" => {
                let (t, _) = gtk::gio::content_type_guess(Some(&self.name), None);
                if ru {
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
        })
    }
}
#[derive(Default)]
pub struct Index {
    present: u16,
    pub fingerprint: Option<(u64, u64, u64, i64, i64, i64, i64)>,
    pub items: Vec<Arc<Item>>,
    pub children: HashMap<String, Vec<usize>>,
    folder_totals: HashMap<String, Option<u64>>,
    direct_totals: HashMap<String, (usize, usize, Option<u64>)>,
    pub format: String,
    pub bytes: Option<u64>,
    pub unpacked: Option<u64>,
    pub dirs: usize,
    pub files: usize,
    pub update: bool,
    pub writable_location: bool,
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
                type_labels: Default::default(),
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
    #[cfg(test)]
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
    /// Compute from member sizes in the inspected catalog, not by walking the host filesystem.
    /// A selected directory covers its descendants once even in a recursive search result.
    pub fn selection_bytes(&self, rows: &[Arc<Item>]) -> Option<u64> {
        if rows.iter().all(|r| !r.folder) {
            return rows
                .iter()
                .try_fold(0u64, |sum, r| sum.checked_add(r.size?));
        }
        if self.directory {
            return None;
        } // host subtrees have not been scanned
        let folders: std::collections::HashSet<_> = rows
            .iter()
            .filter(|r| r.folder)
            .map(|r| clean(&r.path))
            .collect();
        rows.iter().try_fold(0u64, |sum, r| {
            let path = clean(&r.path);
            let mut up = parent(&path);
            while !up.is_empty() {
                if folders.contains(up) {
                    return Some(sum);
                }
                up = parent(up);
            }
            let size = if r.folder {
                self.folder_totals.get(&path).copied().unwrap_or(Some(0))
            } else {
                r.size
            };
            sum.checked_add(size?)
        })
    }
    pub(super) fn direct_totals(&self, at: &str) -> (usize, usize, Option<u64>) {
        self.direct_totals
            .get(at)
            .copied()
            .unwrap_or((0, 0, Some(0)))
    }
    fn finish(&mut self) {
        let items = &self.items;
        if !self.directory {
            // Child keys are necessarily longer than their parents. One bottom-up
            // pass off the GTK thread handles empty directories and missing sizes.
            let mut dirs: Vec<_> = self.children.keys().collect();
            dirs.sort_unstable_by_key(|dir| std::cmp::Reverse(dir.len()));
            for dir in dirs {
                let total = self.children[dir].iter().try_fold(0u64, |sum, &i| {
                    let r = &items[i];
                    let bytes = if r.folder {
                        self.folder_totals
                            .get(&clean(&r.path))
                            .copied()
                            .unwrap_or(Some(0))
                    } else {
                        r.size
                    };
                    sum.checked_add(bytes?)
                });
                self.folder_totals.insert(dir.clone(), total);
            }
        }
        for (dir, ids) in &mut self.children {
            let folders = ids.iter().filter(|&&id| items[id].folder).count();
            let bytes = ids
                .iter()
                .filter(|&&id| !items[id].folder)
                .try_fold(0u64, |sum, &id| sum.checked_add(items[id].size?));
            self.direct_totals
                .insert(dir.clone(), (ids.len() - folders, folders, bytes));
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
            unpacked: Some(0),
            ..Default::default()
        };
        for ent in std::fs::read_dir(path)? {
            let e = ent?;
            let Some(n) = e.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let m = e.path().symlink_metadata()?;
            let dir = m.is_dir();
            if m.is_file() {
                out.unpacked = out.unpacked.and_then(|total| total.checked_add(m.len()));
            }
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
            let mut rows = Vec::new();
            if !self.directory && !dir.is_empty() && self.is_dir(dir) {
                rows.push(Item::parent_row());
            }
            rows.extend(
                self.children
                    .get(dir)
                    .into_iter()
                    .flatten()
                    .map(|&i| self.items[i].clone()),
            );
            return rows;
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
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Route {
    pub file: PathBuf,
    pub at: String,
}
impl Route {
    pub fn root(file: PathBuf) -> Self {
        Self {
            file,
            at: String::new(),
        }
    }
    pub fn address(&self, directory: bool, nested_label: Option<&str>) -> String {
        if directory {
            self.file.display().to_string()
        } else {
            let root = nested_label
                .map(str::to_owned)
                .unwrap_or_else(|| self.file.display().to_string());
            format!("{root}!/{}", self.at)
        }
    }
}
const HISTORY_LIMIT: usize = 32;
#[derive(Default)]
pub struct Nav {
    // Member-relative location, retained for archive backend operations.
    pub at: String,
    file: Option<PathBuf>,
    back: Vec<Route>,
    next: Vec<Route>,
    visited: Vec<Route>,
}
impl Nav {
    pub fn attach(&mut self, file: PathBuf) {
        if self.file.as_ref() != Some(&file) {
            *self = Self {
                file: Some(file),
                ..Default::default()
            };
            if let Some(route) = self.route() {
                self.remember(route);
            }
        }
    }
    pub fn route(&self) -> Option<Route> {
        Some(Route {
            file: self.file.clone()?,
            at: self.at.clone(),
        })
    }
    fn set(&mut self, route: Route) {
        self.file = Some(route.file.clone());
        self.at.clone_from(&route.at);
        self.remember(route);
    }
    fn remember(&mut self, route: Route) {
        self.visited.retain(|p| p != &route);
        self.visited.insert(0, route);
        self.visited.truncate(HISTORY_LIMIT);
    }
    fn push(stack: &mut Vec<Route>, route: Route) {
        if stack.len() == HISTORY_LIMIT {
            stack.remove(0);
        }
        stack.push(route);
    }
    pub fn go_to(&mut self, route: Route) {
        if self.route().as_ref() != Some(&route) {
            if let Some(old) = self.route() {
                Self::push(&mut self.back, old);
            }
            self.set(route);
            self.next.clear();
        }
    }
    pub fn go(&mut self, p: String) {
        if let Some(file) = self.file.clone() {
            self.go_to(Route { file, at: p });
        }
    }
    pub fn prev(&mut self) {
        if let Some(p) = self.back.pop() {
            if let Some(old) = self.route() {
                Self::push(&mut self.next, old);
            }
            self.set(p);
        }
    }
    pub fn forward(&mut self) {
        if let Some(p) = self.next.pop() {
            if let Some(old) = self.route() {
                Self::push(&mut self.back, old);
            }
            self.set(p);
        }
    }
    pub fn fallback_root(&mut self) {
        let invalid = self.route();
        self.visited.retain(|r| Some(r) != invalid.as_ref());
        self.at.clear();
        if let Some(route) = self.route() {
            self.remember(route);
        }
    }
    pub fn previous(&self) -> Option<&Route> {
        self.back.last()
    }
    pub fn following(&self) -> Option<&Route> {
        self.next.last()
    }
    pub fn history(&self) -> impl Iterator<Item = &Route> {
        let current = self.route();
        self.visited
            .iter()
            .filter(move |r| Some(*r) != current.as_ref())
    }
    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }
    pub fn can_next(&self) -> bool {
        !self.next.is_empty()
    }
}
/// Normalize archive navigation without interpreting member names as host paths.
pub fn archive_location(base: &str, path: &str) -> Option<String> {
    let mut parts = if path.starts_with('/') {
        Vec::new()
    } else {
        base.split('/')
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
    };
    for p in path.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p),
        }
    }
    Some(parts.join("/"))
}
fn local_route(path: PathBuf) -> Option<Route> {
    if path.is_dir() {
        // Directory navigation resolves dot and parent components. Archive-file
        // paths preserve their final component for the backend's no-follow checks.
        Some(Route::root(std::fs::canonicalize(path).ok()?))
    } else if path.is_file() {
        let parent = std::fs::canonicalize(path.parent()?).ok()?;
        Some(Route::root(parent.join(path.file_name()?)))
    } else {
        None
    }
}
/// Exact existing local paths win over the !/ display delimiter. For a virtual
/// location only the archive's member path is normalized, never traversed on disk.
pub fn resolve_address(
    input: &str,
    current: Option<&Route>,
    directory: bool,
    nested_label: Option<&str>,
) -> Option<Route> {
    if input.is_empty() {
        return None;
    }
    // Pressing Enter on the displayed address must preserve its identity even
    // when an unrelated real directory happens to contain the same !/ spelling.
    if let Some(route) = current.filter(|r| r.address(directory, nested_label) == input) {
        return Some(route.clone());
    }
    let path = PathBuf::from(input);
    if path.is_absolute()
        && let Some(route) = local_route(path.clone())
    {
        return Some(route);
    }
    if let Some(route) = current.filter(|_| !directory) {
        let root = nested_label
            .map(str::to_owned)
            .unwrap_or_else(|| route.file.display().to_string());
        if input == root {
            return Some(Route::root(route.file.clone()));
        }
        if let Some(member) = input.strip_prefix(&format!("{root}!/")) {
            return Some(Route {
                file: route.file.clone(),
                at: archive_location("", member)?,
            });
        }
    }
    // Search from the right so !/ in a real archive filename remains unambiguous.
    for (offset, _) in input.rmatch_indices("!/") {
        let file = PathBuf::from(&input[..offset]);
        if file.is_absolute() && file.is_file() {
            let mut route = local_route(file)?;
            route.at = archive_location("", &input[offset + 2..])?;
            return Some(route);
        }
    }
    if path.is_absolute() {
        return None;
    }
    if let Some(route) = current {
        if directory {
            local_route(route.file.join(path))
        } else {
            Some(Route {
                file: route.file.clone(),
                at: archive_location(&route.at, input)?,
            })
        }
    } else {
        local_route(std::env::current_dir().ok()?.join(path))
    }
}
pub struct Source {
    pub nested_name: Option<String>,
    pub file: PathBuf,
    pub label: String,
    pub depth: usize,
    pub temp: Option<tempfile::TempDir>,
    pub parent_tab: Option<std::rc::Weak<super::shell::Tab>>,
    pub parent_route: Option<Route>,
}
impl Source {
    pub fn plain(file: PathBuf) -> Self {
        Self {
            nested_name: None,
            label: file
                .file_name()
                .unwrap_or(file.as_os_str())
                .to_string_lossy()
                .into(),
            file: std::path::absolute(&file).unwrap_or(file),
            depth: 0,
            temp: None,
            parent_tab: None,
            parent_route: None,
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
    fn selected_folder_size_is_recursive_without_counting_a_selected_child_twice() {
        use mosaic_archive::backend::{Catalog, Entry};
        let index = Index::archive(Catalog {
            entries: [("a/b/one", Some(5)), ("a/two", Some(6)), ("z", None)]
                .into_iter()
                .enumerate()
                .map(|(i, (p, size))| Entry {
                    id: i as u64,
                    path: p.into(),
                    kind: "file".into(),
                    size,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        });
        let picked = |p: &str| index.items.iter().find(|r| r.path == p).unwrap().clone();
        assert_eq!(
            index.selection_bytes(&[picked("a"), picked("a/b"), picked("a/b/one")]),
            Some(11)
        );
        assert_eq!(index.selection_bytes(&[picked("a"), picked("z")]), None);
        assert_eq!(index.selection_bytes(&[picked("a/b")]), Some(5));
        assert_eq!(index.selection_bytes(&[]), Some(0));
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir(folder.path().join("not scanned")).unwrap();
        let fs = Index::folder(folder.path()).unwrap();
        assert_eq!(fs.selection_bytes(&fs.items), None);
    }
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
    fn classic_internal_parent_is_navigation_only() {
        let ix = Index::archive(Catalog {
            entries: vec![Entry {
                id: 12,
                path: "src/main.rs".into(),
                kind: "file".into(),
                size: Some(12),
                ..Default::default()
            }],
            ..Default::default()
        });
        let rows = ix.rows("src", "");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "..");
        assert_eq!(rows[0].kind, "parent");
        assert_eq!(rows[0].id, None);
        assert_eq!(rows[0].size, None);
        assert_eq!(rows[1].id, Some(12));
        assert_eq!(ix.rows("src", "main").len(), 1);
        assert_eq!((ix.files, ix.dirs, ix.items.len()), (1, 1, 2));
    }
    #[test]
    fn classic_filesystem_data_size_is_only_real_direct_files() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("one"), b"abc").unwrap();
        std::fs::create_dir(d.path().join("nested")).unwrap();
        std::fs::write(d.path().join("nested/large"), [0; 120]).unwrap();
        std::os::unix::fs::symlink("one", d.path().join("link")).unwrap();
        let ix = Index::folder(d.path()).unwrap();
        assert_eq!((ix.files, ix.dirs), (2, 1));
        assert_eq!(ix.unpacked, Some(3));
        assert_eq!(ix.bytes, None);
    }
    #[test]
    fn classic_icons_use_colored_folder_and_regular_file_fallbacks() {
        use gtk::prelude::*;
        let folder = Item {
            folder: true,
            kind: "directory".into(),
            ..Default::default()
        };
        let icon = folder.icon().downcast::<gtk::gio::ThemedIcon>().unwrap();
        assert_eq!(icon.names()[0], "mosaic-files-folder");
        let archive = Item {
            name: "sample.zip".into(),
            kind: "file".into(),
            ..Default::default()
        };
        let icon = archive.icon().downcast::<gtk::gio::ThemedIcon>().unwrap();
        assert!(
            icon.names()
                .iter()
                .any(|n| n.as_str() == "mosaic-files-archive")
        );
        // A filename hint is only visual: compound/case-insensitive archive
        // names are recognized while ordinary or deceptive suffixes are not.
        for name in ["BACKUP.ZIP", "data.tar.gz", "part.7z.002", "archive.RAR"] {
            assert!(archive_artwork_hint(name), "{name}");
        }
        for name in ["archive.zip.txt", "zip", "data.unknown", "part.7z.txt"] {
            assert!(!archive_artwork_hint(name), "{name}");
        }
        let exec = Item {
            name: "program".into(),
            kind: "file".into(),
            mode: Some(0o755),
            ..Default::default()
        };
        assert_eq!(
            exec.icon()
                .downcast::<gtk::gio::ThemedIcon>()
                .unwrap()
                .names()[0],
            "application-x-executable"
        );
    }
    #[test]
    fn classic_navigation_history_retains_source_and_member_path() {
        let a = PathBuf::from("/fixture");
        let b = a.join("archive.zip");
        let mut nav = Nav::default();
        nav.attach(a.clone());
        nav.go_to(Route::root(b.clone()));
        nav.go("data".into());
        nav.prev();
        assert_eq!(nav.route(), Some(Route::root(b.clone())));
        nav.prev();
        assert_eq!(nav.route(), Some(Route::root(a.clone())));
        nav.forward();
        nav.forward();
        assert_eq!(
            nav.route(),
            Some(Route {
                file: b,
                at: "data".into()
            })
        );
        nav.prev();
        nav.go("another".into());
        assert!(!nav.can_next());
        for i in 0..100 {
            nav.go(format!("d{i}"));
        }
        assert!(nav.history().count() < HISTORY_LIMIT);
        assert_eq!(nav.back.len(), HISTORY_LIMIT);
    }
    #[test]
    fn classic_address_distinguishes_filesystem_and_archive_members() {
        let root = tempfile::tempdir().unwrap();
        let d = root.path().join("real!");
        std::fs::create_dir(&d).unwrap();
        let file = d.join("archive.zip");
        std::fs::write(&file, b"synthetic").unwrap();
        let active = Route::root(file.clone());
        assert_eq!(
            resolve_address(file.to_str().unwrap(), Some(&active), false, None),
            Some(Route::root(file.clone()))
        );
        let member = resolve_address(
            &format!("{}!/a/b/../c", file.display()),
            Some(&active),
            false,
            None,
        )
        .unwrap();
        assert_eq!(member.at, "a/c");
        assert_eq!(member.file, file);
        assert!(resolve_address("../../escape", Some(&member), false, None).is_some());
        assert!(resolve_address("../../../escape", Some(&member), false, None).is_none());
        assert_eq!(
            resolve_address(d.to_str().unwrap(), Some(&member), false, None),
            Some(Route::root(d))
        );
        let nested = member.address(false, Some("outer › nested.zip"));
        assert_eq!(nested, "outer › nested.zip!/a/c");
        assert_eq!(
            resolve_address(&nested, Some(&member), false, Some("outer › nested.zip")),
            Some(member)
        );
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
