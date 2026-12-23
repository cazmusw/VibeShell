use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Playlist {
    pub entries: Vec<PathBuf>,
    pub interval_seconds: u32,
    pub shuffle: bool,
}
impl Default for Playlist {
    fn default() -> Self {
        Self {
            entries: vec![],
            interval_seconds: 300,
            shuffle: false,
        }
    }
}
impl Playlist {
    pub const MAX: usize = 64;
    pub fn allows(path: &Path) -> bool {
        path.is_absolute()
            && path
                .extension()
                .and_then(|v| v.to_str())
                .is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "avif"
                            | "jpg"
                            | "jpeg"
                            | "png"
                            | "apng"
                            | "gif"
                            | "webp"
                            | "mp4"
                            | "m4v"
                            | "mov"
                            | "mkv"
                            | "webm"
                    )
                })
    }
    pub fn validate(&self) -> std::io::Result<()> {
        if self.entries.len() > Self::MAX
            || !(5..=86400).contains(&self.interval_seconds)
            || self.entries.iter().any(|e| !Self::allows(e))
        {
            return Err(std::io::Error::other(
                "Playlist needs 0–64 supported local media files and an interval of 5–86400 seconds",
            ));
        }
        Ok(())
    }
    /// The first sequential step is entry zero. Shuffling never chooses the current index twice.
    pub(crate) fn next(&self, last: Option<usize>, seed: usize) -> Option<usize> {
        match self.entries.len() {
            0 => None,
            1 => Some(0),
            n if self.shuffle => Some(last.map_or(seed % n, |p| (p + 1 + seed % (n - 1)) % n)),
            n => Some(last.map_or(0, |p| (p + 1) % n)),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cycles_without_immediate_repeats() {
        let mut p = Playlist::default();
        assert_eq!(p.next(None, 0), None);
        p.entries = ["/a.png", "/b.mkv", "/c.webp"].map(PathBuf::from).to_vec();
        assert_eq!(p.next(None, 12), Some(0));
        assert_eq!(p.next(Some(2), 12), Some(0));
        p.shuffle = true;
        for i in 0..3 {
            for seed in 0..64 {
                assert_ne!(p.next(Some(i), seed), Some(i));
            }
        }
        assert!(p.validate().is_ok());
        p.entries.push("https://unused.invalid/clip.mp4".into());
        assert!(p.validate().is_err());
    }
}
