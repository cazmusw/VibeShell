use super::video::is_video;
use rustix::fs::{Mode, OFlags, open};
use serde::Deserialize;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path, PathBuf},
};

const MANIFEST_LIMIT: u64 = 256 * 1024;
const LIBRARY_LIST_LIMIT: u64 = 1024 * 1024;
const MAX_LIBRARIES: usize = 32;
const MAX_PROJECTS: usize = 400;
const MAX_ENTRIES: usize = 2048;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub title: String,
    pub source: PathBuf,
    pub kind: ProjectKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectKind {
    Video,
    ScenePreview,
    WebPreview,
}

impl ProjectKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Video => "Видео",
            Self::ScenePreview => "Эскиз сцены",
            Self::WebPreview => "Эскиз веб-проекта",
        }
    }
}

#[derive(Deserialize)]
struct Manifest {
    title: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(rename = "fileType")]
    legacy_kind: Option<String>,
    file: Option<String>,
    preview: Option<String>,
}

pub fn load_project(manifest: &Path) -> io::Result<Project> {
    let manifest = manifest.canonicalize()?;
    let directory = manifest.parent().ok_or_else(invalid_path)?;
    let bytes = read_regular(&manifest, MANIFEST_LIMIT)?;
    let json = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    let parsed: Manifest = serde_json::from_slice(json)
        .map_err(|_| io::Error::other("Некорректный файл project.json"))?;
    let kind = match parsed.kind.or(parsed.legacy_kind).as_deref() {
        Some(kind) if kind.eq_ignore_ascii_case("video") => ProjectKind::Video,
        Some(kind) if kind.eq_ignore_ascii_case("scene") => ProjectKind::ScenePreview,
        Some(kind) if kind.eq_ignore_ascii_case("web") => ProjectKind::WebPreview,
        _ => {
            return Err(io::Error::other(
                "Поддерживаются видео и эскизы сцен и веб-проектов",
            ));
        }
    };
    let source = if kind == ProjectKind::Video {
        resolve_source(directory, parsed.file.as_deref(), is_video).map_err(|_| {
            io::Error::other("В проекте нет доступного видео поддерживаемого формата")
        })?
    } else {
        resolve_source(directory, parsed.preview.as_deref(), is_preview).map_err(|_| {
            io::Error::other("В проекте нет доступного эскиза GIF, PNG, JPEG или WebP")
        })?
    };
    let title: String = parsed
        .title
        .as_deref()
        .unwrap_or_default()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(128)
        .collect();
    let title = title.trim();
    let title = if title.is_empty() {
        source
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .filter(|ch| !ch.is_control())
            .take(128)
            .collect()
    } else {
        title.to_owned()
    };
    Ok(Project {
        title,
        source,
        kind,
    })
}

fn resolve_source(
    directory: &Path,
    filename: Option<&str>,
    supported: impl Fn(&Path) -> bool,
) -> io::Result<PathBuf> {
    let portable = filename.ok_or_else(invalid_path)?.replace('\\', "/");
    let relative = Path::new(&portable);
    if portable.contains(':')
        || !supported(relative)
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return Err(invalid_path());
    }
    let source = directory.join(relative).canonicalize()?;
    if !source.starts_with(directory) || !source.is_file() || !supported(&source) {
        return Err(invalid_path());
    }
    Ok(source)
}

fn is_preview(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "gif" | "jpg" | "jpeg" | "png" | "apng" | "webp"
            )
        })
}

fn invalid_path() -> io::Error {
    io::Error::other("Файл обоев должен находиться внутри папки проекта")
}

fn read_regular(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let descriptor = open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let file = File::from(descriptor);
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > limit {
        return Err(io::Error::other(
            "Файл настроек проекта недоступен или слишком велик",
        ));
    }
    let mut buffer = Vec::new();
    file.take(limit + 1).read_to_end(&mut buffer)?;
    if buffer.len() as u64 > limit {
        return Err(io::Error::other("Файл настроек проекта слишком велик"));
    }
    Ok(buffer)
}

pub(crate) fn steam_roots() -> Vec<PathBuf> {
    let home = gtk::glib::home_dir();
    let xdg = gtk::glib::user_data_dir();
    [
        xdg.join("Steam"),
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".steam/root"),
        home.join(".var/app/com.valvesoftware.Steam/data/Steam"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ]
    .into_iter()
    .map(|directory| directory.join("steamapps"))
    .collect()
}

pub fn discover(steamapps: &[PathBuf]) -> Vec<Project> {
    let mut seen_libraries = HashSet::new();
    let mut libraries = Vec::new();
    for root in steamapps
        .iter()
        .filter(|path| path.is_absolute())
        .take(MAX_LIBRARIES)
    {
        let Ok(primary) = root.canonicalize() else {
            continue;
        };
        if seen_libraries.insert(primary.clone()) {
            libraries.push(primary.clone());
            libraries.extend(secondary_libraries(&primary));
        }
    }

    let mut visited = HashSet::new();
    let mut sources = HashSet::new();
    let mut projects = Vec::new();
    for library in libraries
        .into_iter()
        .filter_map(|path| path.canonicalize().ok())
        .filter(|path| visited.insert(path.clone()))
        .take(MAX_LIBRARIES)
    {
        for root in [
            "workshop/content/431960",
            "common/wallpaper_engine/projects/myprojects",
            "common/wallpaper_engine/projects/backup",
        ] {
            let Ok(entries) = fs::read_dir(library.join(root)) else {
                continue;
            };
            for entry in entries.take(MAX_ENTRIES).flatten() {
                let manifest = entry.path().join("project.json");
                if entry.file_type().is_ok_and(|kind| kind.is_dir())
                    && manifest.symlink_metadata().is_ok_and(|meta| meta.is_file())
                    && let Ok(project) = load_project(&manifest)
                    && sources.insert(project.source.clone())
                {
                    projects.push(project);
                    if projects.len() == MAX_PROJECTS {
                        return sorted(projects);
                    }
                }
            }
        }
    }
    sorted(projects)
}

fn sorted(mut projects: Vec<Project>) -> Vec<Project> {
    projects.sort_by_cached_key(|project| (project.title.to_lowercase(), project.source.clone()));
    projects
}

fn secondary_libraries(steamapps: &Path) -> Vec<PathBuf> {
    let Ok(data) = read_regular(&steamapps.join("libraryfolders.vdf"), LIBRARY_LIST_LIMIT) else {
        return Vec::new();
    };
    let Ok(text) = std::str::from_utf8(&data) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|line| {
            let (key, tail) = quoted(line)?;
            if !key.eq_ignore_ascii_case("path") && !key.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let (value, _) = quoted(tail)?;
            let root = Path::new(&value);
            root.is_absolute().then(|| root.join("steamapps"))
        })
        .take(MAX_LIBRARIES)
        .collect()
}

fn quoted(line: &str) -> Option<(String, &str)> {
    let input = line.trim_start().strip_prefix('"')?;
    let mut field = String::new();
    let mut chars = input.char_indices();
    while let Some((index, character)) = chars.next() {
        match character {
            '"' => return Some((field, &input[index + 1..])),
            '\\' => {
                let (_, escaped) = chars.next()?;
                if !matches!(escaped, '\\' | '"') {
                    field.push('\\');
                }
                field.push(escaped);
            }
            ch => field.push(ch),
        }
    }
    None
}
