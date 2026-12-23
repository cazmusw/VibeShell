use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Local civil time; this never writes the clock or registers host/user timers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum Timing {
    #[default]
    Interval,
    Manual,
    Daily {
        day_minute: u16,
        evening_minute: u16,
    },
}
impl Timing {
    pub fn daily_slot(self, minute: u16) -> Option<usize> {
        let Self::Daily {
            day_minute: d,
            evening_minute: e,
        } = self
        else {
            return None;
        };
        if d == e || d >= 1440 || e >= 1440 || minute >= 1440 {
            return None;
        }
        let day = if d < e {
            (d..e).contains(&minute)
        } else {
            minute >= d || minute < e
        };
        Some(usize::from(!day))
    }
    fn is_interval(&self) -> bool {
        matches!(self, Self::Interval)
    }
}
pub(super) fn local_minute() -> Option<u16> {
    let d = gtk::glib::DateTime::now_local().ok()?;
    Some((d.hour() * 60 + d.minute()) as u16)
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Playlist {
    pub entries: Vec<PathBuf>,
    pub interval_seconds: u32,
    pub shuffle: bool,
    #[serde(skip_serializing_if = "Timing::is_interval")]
    pub timing: Timing,
}
impl Default for Playlist {
    fn default() -> Self {
        Self {
            entries: vec![],
            interval_seconds: 300,
            shuffle: false,
            timing: Timing::Interval,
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
        if matches!(self.timing, Timing::Daily { .. })
            && (self.entries.len() != 2
                || self.entries[0] == self.entries[1]
                || self.timing.daily_slot(0).is_none())
        {
            return Err(std::io::Error::other(super::tr(
                "Для расписания нужны два разных файла и два разных времени (00:00–23:59).",
                "A daily schedule needs two distinct files and two different times (00:00–23:59).",
            )));
        }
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

#[cfg(test)]
mod daily_tests {
    use super::*;
    #[test]
    fn exact_edges_midnight_and_wrapping_are_local_civil_time() {
        let normal = Timing::Daily {
            day_minute: 420,
            evening_minute: 1140,
        };
        for (m, slot) in [(0, 1), (419, 1), (420, 0), (1139, 0), (1140, 1), (1439, 1)] {
            assert_eq!(normal.daily_slot(m), Some(slot));
        }
        let wrap = Timing::Daily {
            day_minute: 1320,
            evening_minute: 360,
        };
        for (m, slot) in [(1319, 1), (1320, 0), (1439, 0), (0, 0), (359, 0), (360, 1)] {
            assert_eq!(wrap.daily_slot(m), Some(slot));
        }
        assert_eq!(normal.daily_slot(1440), None);
        assert_eq!(Timing::Manual.daily_slot(720), None);
    }
    #[test]
    fn legacy_rotation_and_manually_paused_playlist_survive_roundtrip() {
        let old = r#"entries=["/a.png","/b.mp4"]
interval_seconds=7
shuffle=true"#;
        let mut p: Playlist = toml::from_str(old).unwrap();
        assert_eq!(p.timing, Timing::Interval);
        assert!(p.validate().is_ok());
        p.timing = Timing::Manual;
        let text = toml::to_string(&p).unwrap();
        assert_eq!(toml::from_str::<Playlist>(&text).unwrap(), p);
        p.timing = Timing::Daily {
            day_minute: 20,
            evening_minute: 20,
        };
        assert!(p.validate().is_err());
        p.timing = Timing::Daily {
            day_minute: 7,
            evening_minute: 1440,
        };
        assert!(p.validate().is_err());
        p.timing = Timing::Daily {
            day_minute: 25,
            evening_minute: 0,
        };
        assert!(p.validate().is_ok());
        p.entries.pop();
        assert!(p.validate().is_err());
    }
}
