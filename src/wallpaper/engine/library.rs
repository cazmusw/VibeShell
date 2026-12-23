//! Local catalogue. Steam directories are read-only; user imports are references.
use super::{
    MANIFEST_LIMIT, MAX_ENTRIES, MAX_PROJECTS, Project, ProjectKind, inspect_project, is_preview,
    is_video, libraries, read_regular, resolve_source,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const MAX_INDEX: u64 = 512 * 1024;
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Index {
    pub imports: BTreeSet<PathBuf>,
    pub managed: BTreeSet<PathBuf>,
    pub collections: BTreeMap<String, BTreeSet<PathBuf>>,
    pub favorites: BTreeSet<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub watched: BTreeMap<u64, String>,
    pub observed: BTreeMap<u64, u64>, // first local manifest observation (Unix seconds), not a Steam receipt
}
impl Index {
    pub fn load(path: &Path) -> io::Result<Self> {
        let bytes = match read_regular(path, MAX_INDEX) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        let idx: Self = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        idx.validate()?;
        Ok(idx)
    }
    fn validate(&self) -> io::Result<()> {
        if self.imports.len() > 512
            || self.managed.len() > 512
            || !self.managed.is_subset(&self.imports)
            || self.collections.len() > 64
            || self.collections.iter().any(|(name, items)| {
                name.trim().is_empty()
                    || name.len() > 96
                    || name.chars().any(|c| c.is_control())
                    || items.len() > 512
                    || items.iter().any(|p| !p.is_absolute())
            })
            || self.favorites.len() > 2048
            || self.recent.len() > 64
            || self.observed.len() > 100
            || self.watched.len() > 100
            || self
                .imports
                .iter()
                .chain(&self.favorites)
                .chain(&self.recent)
                .any(|p| !p.is_absolute())
            || self
                .watched
                .iter()
                .any(|(id, title)| *id == 0 || title.chars().count() > 256)
        {
            return Err(io::Error::other("Library index exceeds its limits"));
        }
        Ok(())
    }
    /// Serialize read-modify-write across windows. Never overwrite an unreadable index.
    pub fn update(path: &Path, op: impl FnOnce(&mut Index) -> io::Result<()>) -> io::Result<Self> {
        update_json(path, MAX_INDEX, || {
            let mut idx = Self::load(path)?;
            op(&mut idx)?;
            idx.validate()?;
            Ok(idx)
        })
    }
    pub fn record_selection(&mut self, path: PathBuf) {
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path);
        self.recent.truncate(64);
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub workshop: Option<u64>,
    pub title: String,
    pub description: String,
    pub creator: String,
    pub diagnostic: Option<String>,
    pub kind: String,
    pub preview: Option<PathBuf>,
    pub project: Result<Project, String>,
    pub bytes: Option<u64>, // selected playable file only, not total installation size
    pub tags: Vec<String>,
    pub properties: usize,
}
#[derive(Default, Debug)]
pub struct ScanInfo {
    pub libraries: usize,
    pub(crate) roots: Vec<PathBuf>,
    pub installation: bool,
    pub capped: bool,
    pub installed: BTreeSet<u64>,
    pub records: BTreeMap<u64, super::inventory::Item>,
}
fn text(v: Option<&str>, limit: usize) -> String {
    v.unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(limit)
        .collect()
}
pub fn inspect(path: &Path, workshop: Option<u64>) -> io::Result<Entry> {
    if !path.is_absolute() || path.symlink_metadata()?.is_symlink() {
        return Err(io::Error::other(
            "Choose a regular local file, not a symbolic link",
        ));
    }
    let path = path.canonicalize()?;
    if !path.is_file() {
        return Err(io::Error::other("Not a regular local file"));
    }
    let base = path.file_stem().unwrap_or_default().to_string_lossy();
    if path.file_name().and_then(|n| n.to_str()) != Some("project.json") {
        let kind = if is_video(&path) {
            ProjectKind::Video
        } else if is_preview(&path) {
            ProjectKind::Image
        } else {
            return Err(io::Error::other("Unsupported local file type"));
        };
        let title = text(Some(&base), 128);
        return Ok(Entry {
            title: title.clone(),
            description: String::new(),
            creator: String::new(),
            diagnostic: None,
            kind: if kind == ProjectKind::Video {
                "video"
            } else {
                "image"
            }
            .into(),
            workshop,
            bytes: fs::metadata(&path).ok().map(|m| m.len()),
            preview: (kind == ProjectKind::Image).then(|| path.clone()),
            tags: vec![],
            properties: 0,
            project: Ok(Project {
                title,
                kind,
                source: path.clone(),
            }),
            path,
        });
    }
    let bytes = read_regular(&path, MANIFEST_LIMIT)?;
    let v: serde_json::Value =
        serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
            .map_err(io::Error::other)?;
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing directory"))?;
    let title = text(v["title"].as_str(), 128);
    let kind = text(v["type"].as_str().or_else(|| v["fileType"].as_str()), 32).to_ascii_lowercase();
    let tags = v["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str())
        .take(32)
        .map(|s| text(Some(s), 64))
        .collect();
    let properties = v
        .pointer("/general/properties")
        .and_then(|v| v.as_object())
        .map_or(0, |p| p.len());
    let preview = resolve_source(dir, v["preview"].as_str(), is_preview).ok();
    let (project, diagnostic) = match inspect_project(&path) {
        Ok((project, msg)) => (Ok(project), msg),
        Err(e) => (Err(e.to_string()), None),
    };
    let bytes = project
        .as_ref()
        .ok()
        .filter(|p| !matches!(p.kind, ProjectKind::Scene | ProjectKind::Web))
        .and_then(|p| fs::metadata(&p.source).ok())
        .map(|m| m.len());
    let title = if title.trim().is_empty() {
        text(dir.file_name().and_then(|n| n.to_str()), 128)
    } else {
        title
    };
    Ok(Entry {
        path,
        title,
        description: text(v["description"].as_str(), 700),
        creator: text(v["author"].as_str().or_else(|| v["creator"].as_str()), 128),
        diagnostic,
        kind,
        workshop,
        project,
        preview,
        bytes,
        tags,
        properties,
    })
}
pub fn scan(roots: &[PathBuf], idx: &Index) -> (Vec<Entry>, ScanInfo) {
    let roots = libraries(roots);
    let mut info = ScanInfo {
        libraries: roots.len(),
        roots: roots.clone(),
        ..Default::default()
    };
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    for lib in roots {
        for (id, record) in super::inventory::read(&lib) {
            info.records.entry(id).or_insert(record);
        }
        info.installation |= lib.join("appmanifest_431960.acf").is_file();
        for (dir, ugc) in [
            ("workshop/content/431960", true),
            ("common/wallpaper_engine/projects/myprojects", false),
            ("common/wallpaper_engine/projects/backup", false),
        ] {
            let Ok(list) = fs::read_dir(lib.join(dir)) else {
                continue;
            };
            for (i, d) in list.enumerate() {
                if i >= MAX_ENTRIES {
                    info.capped = true;
                    break;
                }
                let Ok(d) = d else { continue };
                if !d.file_type().is_ok_and(|t| t.is_dir()) {
                    continue;
                }
                let path = d.path().join("project.json");
                // A directory can be created while Steam is still downloading. A parseable
                // manifest is evidence of a local project, not proof of subscription/ownership.
                if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
                    continue;
                }
                let id = ugc
                    .then(|| d.file_name().to_string_lossy().parse::<u64>().ok())
                    .flatten()
                    .filter(|&id| id != 0);
                if let Some(id) = id {
                    info.installed.insert(id);
                }
                if entries.len() >= MAX_PROJECTS {
                    info.capped = true;
                    continue;
                }
                if let Ok(e) = inspect(&path, id)
                    && seen.insert(e.path.clone())
                {
                    entries.push(e);
                }
            }
        }
    }
    for path in &idx.imports {
        if !seen.contains(path) {
            match inspect(path, None) {
                Ok(e) => {
                    entries.push(e);
                }
                Err(e) => entries.push(Entry {
                    path: path.clone(),
                    title: text(path.file_name().and_then(|v| v.to_str()), 128),
                    kind: "unavailable".into(),
                    description: String::new(),
                    creator: String::new(),
                    diagnostic: None,
                    workshop: None,
                    project: Err(e.to_string()),
                    bytes: None,
                    preview: None,
                    tags: vec![],
                    properties: 0,
                }),
            }
        }
    }
    entries.sort_by_cached_key(|e| (e.title.to_lowercase(), e.path.clone()));
    (entries, info)
}

pub(super) fn update_json<T: Serialize>(
    path: &Path,
    limit: u64,
    change: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing library directory"))?;
    fs::create_dir_all(parent)?;
    let lock_path = path.with_extension("lock");
    let fd = rustix::fs::open(
        &lock_path,
        rustix::fs::OFlags::RDWR
            | rustix::fs::OFlags::CREATE
            | rustix::fs::OFlags::NOFOLLOW
            | rustix::fs::OFlags::NONBLOCK
            | rustix::fs::OFlags::CLOEXEC,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
    )?;
    let lock = fs::File::from(fd);
    if !lock.metadata()?.is_file() || path.is_symlink() {
        return Err(io::Error::other("Library settings are externally managed"));
    }
    lock.lock()?;
    let idx = change()?;
    let data = serde_json::to_vec_pretty(&idx).map_err(io::Error::other)?;
    if data.len() as u64 > limit {
        return Err(io::Error::other("Library index is too large"));
    }
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(&data)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(idx)
}
