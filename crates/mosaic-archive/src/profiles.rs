//! Versioned, bounded defaults. This data model deliberately has no field for a password.
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
pub const PRESETS: &[(&str, &str, &str)] = &[
    ("smart", "Автоматический", "Intelligent"),
    ("store", "Без сжатия", "Store"),
    ("fastest", "Максимальная скорость", "Fastest"),
    ("fast", "Быстрое", "Fast"),
    ("balanced", "Сбалансированное", "Balanced"),
    ("high", "Высокое", "High"),
    ("maximum", "Максимальное", "Maximum"),
    ("ultra", "Ультра", "Ultra"),
    ("source", "Исходный код", "Source code"),
    ("documents", "Документы", "Documents"),
    ("backup", "Резервная копия", "Backup"),
    ("large", "Большие файлы", "Large files"),
    ("media", "Мультимедиа", "Multimedia"),
    ("transfer", "Быстрая передача", "Fast transfer"),
    ("space", "Экономия места", "Smallest size"),
    ("custom", "Пользовательское", "Custom"),
];
pub const FORMATS: &[&str] = &[
    "zip", "7z", "tar", "tar.gz", "tar.xz", "tar.zst", "tar.bz2", "tar.lz4", "rar",
];
pub fn bounds_level(profile: &str, min: u8, max: u8) -> u8 {
    let n = match profile {
        "store" | "media" => 0,
        "fastest" | "transfer" => 1,
        "fast" | "large" => 3,
        "high" | "source" | "backup" => 7,
        "maximum" | "space" => 8,
        "ultra" => 9,
        _ => 5,
    };
    min + (u16::from(max - min) * n / 9) as u8
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct Preset {
    pub format: String,
    pub intent: String,
    pub method: Option<String>,
    pub level: Option<u8>,
    pub threads: Option<u16>,
    pub dictionary_bytes: Option<u64>,
    pub volume_bytes: Option<u64>,
    pub solid: Option<bool>,
    pub encrypt: bool,
    pub encrypt_names: bool,
}
impl Default for Preset {
    fn default() -> Self {
        Self {
            format: "zip".into(),
            intent: "balanced".into(),
            method: None,
            level: None,
            threads: None,
            dictionary_bytes: None,
            volume_bytes: None,
            solid: None,
            encrypt: false,
            encrypt_names: false,
        }
    }
}
impl Preset {
    pub fn validate(&self) -> io::Result<()> {
        if !FORMATS.contains(&self.format.as_str())
            || !PRESETS.iter().any(|p| p.0 == self.intent)
            || self
                .dictionary_bytes
                .is_some_and(|n| ![1, 4, 8, 16, 32].iter().any(|m| n == m * 1048576))
            || self.threads.is_some_and(|n| n == 0 || n > 128)
            || self.method.as_ref().is_some_and(|m| {
                m.is_empty()
                    || m.len() > 32
                    || !m
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            })
            || self
                .volume_bytes
                .is_some_and(|n| !(1024..=(1 << 50)).contains(&n))
            || self.encrypt_names && !self.encrypt
        {
            return Err(bad("Invalid archive preset"));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Preferences {
    pub version: u32,
    pub parallel: usize,
    pub extract_limit_mib: u64,
    pub entries: u64,
    pub memory_mib: u32,
    pub threads: u16,
    pub timeout_seconds: u64,
    pub reserve_mib: u64,
    pub nice: u8,
    pub io_idle: bool,
    pub default: String,
    pub presets: BTreeMap<String, Preset>,
    pub notifications: bool,
    pub viewer_wrap: bool,
    pub viewer_monospace: bool,
    pub viewer_temp: Option<PathBuf>,
    pub extraction_destination: Option<PathBuf>,
    pub open_after_extract: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: 1,
            parallel: 1,
            extract_limit_mib: 4096,
            entries: 100000,
            memory_mib: 512,
            threads: 2,
            timeout_seconds: 1800,
            reserve_mib: 64,
            nice: 5,
            io_idle: false,
            default: "standard".into(),
            presets: BTreeMap::from([("standard".into(), Preset::default())]),
            notifications: true,
            viewer_wrap: true,
            viewer_monospace: true,
            viewer_temp: None,
            extraction_destination: None,
            open_after_extract: false,
        }
    }
}
impl Preferences {
    pub fn active(&self) -> Preset {
        self.presets.get(&self.default).cloned().unwrap_or_default()
    }
    pub fn validate(&self) -> io::Result<()> {
        if self.version != 1
            || !(64..=16384).contains(&self.memory_mib)
            || !(1..=64).contains(&self.threads)
            || !(5..=86400).contains(&self.timeout_seconds)
            || self.reserve_mib > 65536
            || self.nice > 19
            || !(1..=8).contains(&self.parallel)
            || !(1..=1024 * 1024).contains(&self.extract_limit_mib)
            || !(1..=5_000_000).contains(&self.entries)
            || self.viewer_temp.as_ref().is_some_and(|p| !p.is_absolute())
            || self
                .extraction_destination
                .as_ref()
                .is_some_and(|p| !p.is_absolute())
            || self.presets.len() > 64
            || !self.presets.contains_key(&self.default)
        {
            return Err(bad("Invalid archive settings"));
        }
        for (n, p) in &self.presets {
            valid_name(n)?;
            p.validate()?;
        }
        Ok(())
    }
    pub fn load(path: &Path) -> io::Result<Self> {
        let data = match bounded(path) {
            Ok(v) => v,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        let v: Self = toml::from_str(&data).map_err(|e| bad(&e.to_string()))?;
        v.validate()?;
        Ok(v)
    }
    pub fn save(&self, path: &Path) -> io::Result<()> {
        self.validate()?;
        let data = toml::to_string(self).map_err(|e| bad(&e.to_string()))?;
        atomic(path, &data, false)
    }
}
fn bad(s: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, s)
}
pub fn valid_name(name: &str) -> io::Result<()> {
    if name.trim() != name
        || name.is_empty()
        || name.len() > 96
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
    {
        return Err(bad("Invalid profile name"));
    }
    Ok(())
}
fn bounded(path: &Path) -> io::Result<String> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > 65536 {
        return Err(bad("Expected a small regular profile file"));
    }
    let mut s = String::new();
    fs::File::open(path)?.take(65537).read_to_string(&mut s)?;
    if s.len() > 65536 {
        return Err(bad("Profile too large"));
    }
    Ok(s)
}
fn atomic(path: &Path, data: &str, new: bool) -> io::Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| bad("Missing parent"))?;
    fs::create_dir_all(dir)?;
    if fs::symlink_metadata(path).is_ok_and(|m| !m.is_file()) {
        return Err(bad("Managed or non-regular file will not be overwritten"));
    }
    let mut t = tempfile::NamedTempFile::new_in(dir)?;
    t.write_all(data.as_bytes())?;
    t.as_file().sync_all()?;
    if new {
        t.persist_noclobber(path)
    } else {
        t.persist(path)
    }
    .map_err(|e| e.error)?;
    Ok(())
}
pub fn import(path: &Path) -> io::Result<Preset> {
    let p: Preset = toml::from_str(&bounded(path)?).map_err(|e| bad(e.message()))?;
    p.validate()?;
    Ok(p)
}
pub fn export(path: &Path, p: &Preset) -> io::Result<()> {
    p.validate()?;
    atomic(
        path,
        &toml::to_string(p).map_err(|e| bad(&e.to_string()))?,
        true,
    )
}
pub fn compressed_inputs(inputs: &[PathBuf]) -> bool {
    !inputs.is_empty()
        && inputs.iter().all(|p| {
            p.is_file()
                && p.extension().and_then(|s| s.to_str()).is_some_and(|x| {
                    [
                        "7z", "gz", "xz", "zip", "zst", "rar", "bz2", "png", "webp", "jpg", "jpeg",
                        "avif", "mp3", "flac", "mp4", "mkv", "ogg", "pdf", "docx", "pptx", "xlsx",
                    ]
                    .contains(&x.to_ascii_lowercase().as_str())
                })
        })
}
/// Bounded, read-only sample: do not walk an entire selected tree on the GTK thread.
#[derive(Default, Debug)]
pub struct Sample {
    pub files: u64,
    pub compressed: u64,
    pub bytes: u64,
    pub truncated: bool,
    pub cores: usize,
    pub available_mib: Option<u64>,
}
pub fn sample(paths: &[PathBuf]) -> Sample {
    use std::collections::VecDeque;
    const BUDGET: usize = 256;
    let available_mib = fs::read_to_string("/proc/meminfo").ok().and_then(|v| {
        v.lines()
            .find(|line| line.starts_with("MemAvailable:"))?
            .split_whitespace()
            .nth(1)?
            .parse::<u64>()
            .ok()
            .map(|n| n / 1024)
    });
    let mut result = Sample {
        cores: std::thread::available_parallelism().map_or(1, usize::from),
        available_mib,
        truncated: paths.len() > BUDGET,
        ..Default::default()
    };
    let mut list = paths
        .iter()
        .take(BUDGET)
        .map(|p| (p.clone(), 0u8))
        .collect::<VecDeque<_>>();
    let mut count = 0usize;
    while let Some((path, depth)) = list.pop_front() {
        count += 1;
        let Ok(meta) = path.symlink_metadata() else {
            result.truncated = true;
            continue;
        };
        if meta.is_file() {
            result.files += 1;
            result.bytes = result.bytes.saturating_add(meta.len());
            if compressed_inputs(std::slice::from_ref(&path)) {
                result.compressed += 1;
            }
        } else if meta.is_dir() {
            if depth >= 4 {
                result.truncated = true;
                continue;
            }
            let Ok(entries) = fs::read_dir(path) else {
                result.truncated = true;
                continue;
            };
            let remaining = BUDGET.saturating_sub(count + list.len());
            for (i, entry) in entries.take(remaining + 1).enumerate() {
                if i >= remaining {
                    result.truncated = true;
                    break;
                }
                if let Ok(value) = entry {
                    list.push_back((value.path(), depth + 1));
                } else {
                    result.truncated = true;
                }
            }
        }
    }
    result
}
/// Returns preferred **installed** format/method/profile, never a compression guarantee.
pub fn recommend(
    f: &Sample,
    goal: u32,
    allowed: &[&str],
) -> Option<(String, &'static str, &'static str)> {
    if f.files == 0 {
        return None;
    }
    let store = f.compressed == f.files;
    let large = f.bytes >= 128 * 1024 * 1024 || f.files >= 100 || f.truncated;
    let little_ram = f.available_mib.is_some_and(|n| n < 1024);
    let list: &[&str] = if store || goal == 0 {
        &["zip", "7z", "tar"]
    } else if goal == 1 {
        if large {
            &["tar.zst", "tar.lz4", "zip"]
        } else {
            &["tar.lz4", "zip", "tar.zst"]
        }
    } else if little_ram {
        &["tar.zst", "zip", "7z"]
    } else {
        &["7z", "tar.xz", "tar.zst", "zip"]
    };
    let format = *list
        .iter()
        .find(|f| allowed.contains(f))
        .or_else(|| allowed.first())?;
    let (method, profile) = match format {
        "zip" | "7z" if store => ("store", "store"),
        "zip" => ("deflate", if goal == 1 { "fast" } else { "balanced" }),
        "7z" => (
            "lzma2",
            if goal == 2 && !little_ram {
                "high"
            } else {
                "fast"
            },
        ),
        "tar.zst" => ("zstd", if goal == 2 { "high" } else { "fast" }),
        "tar.lz4" => ("lz4", "fast"),
        "tar.xz" => ("xz", "high"),
        "tar.gz" => ("gzip", "balanced"),
        "tar.bz2" => ("bzip2", "balanced"),
        _ => ("store", "store"),
    };
    Some((format.into(), method, profile))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn heuristic_respects_available_formats_and_resource_signal() {
        let mut f = Sample {
            files: 5,
            compressed: 5,
            bytes: 1024,
            cores: 4,
            ..Default::default()
        };
        assert_eq!(recommend(&f, 2, &["zip", "7z"]).unwrap().1, "store");
        f.compressed = 0;
        f.available_mib = Some(512);
        assert_eq!(recommend(&f, 2, &["7z", "tar.zst"]).unwrap().0, "tar.zst");
        assert_eq!(recommend(&f, 0, &["zip", "7z"]).unwrap().0, "zip");
        assert!(recommend(&f, 2, &[]).is_none());
    }
    #[test]
    fn credentials_are_not_profile_data() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("p.toml");
        fs::write(&file, "password = 'example'").unwrap();
        assert!(import(&file).is_err());
        let p = Preset::default();
        fs::remove_file(&file).unwrap();
        export(&file, &p).unwrap();
        assert!(export(&file, &p).is_err());
        assert!(import(&file).is_ok());
    }
    #[test]
    fn classic_preferences_are_backward_compatible_and_reject_relative_destinations() {
        let p: Preferences = toml::from_str("version = 1").unwrap();
        assert!(p.viewer_wrap && p.viewer_monospace);
        assert!(p.extraction_destination.is_none());
        let mut p = p;
        p.extraction_destination = Some(PathBuf::from("relative"));
        assert!(p.validate().is_err());
    }
    #[test]
    fn budgets_and_defaults_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("a/config.toml");
        let mut v = Preferences::default();
        v.save(&p).unwrap();
        assert_eq!(Preferences::load(&p).unwrap().parallel, 1);
        v.parallel = 0;
        assert!(v.save(&p).is_err());
        assert_eq!(bounds_level("ultra", 1, 22), 22);
    }
}
