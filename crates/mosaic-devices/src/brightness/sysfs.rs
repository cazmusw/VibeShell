use super::Device;
use std::{fs, os::unix::fs::MetadataExt, path::Path};

pub(super) fn devices(root: &Path) -> Vec<Device> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut devices: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = name.to_str().filter(|name| valid_name(name))?;
            let device = read_device(root, name)?;
            let kind = fs::read_to_string(entry.path().join("type")).unwrap_or_default();
            let rank = match kind.trim() {
                "raw" => 0,
                "platform" => 1,
                "firmware" => 2,
                _ => 3,
            };
            Some((rank, device))
        })
        .collect();
    devices.sort_by(|(a, left), (b, right)| a.cmp(b).then_with(|| left.name.cmp(&right.name)));
    devices.into_iter().map(|(_, device)| device).collect()
}

pub(super) fn read_device(root: &Path, name: &str) -> Option<Device> {
    let dir = root.join(name);
    let meta = dir.metadata().ok()?;
    let read = |attribute| {
        fs::read_to_string(dir.join(attribute))
            .ok()?
            .trim()
            .parse::<u32>()
            .ok()
    };
    let max = read("max_brightness")?;
    let level = read("actual_brightness")
        .filter(|&level| level <= max)
        .or_else(|| read("brightness"))?;
    if max == 0 || level > max {
        return None;
    }
    Some(Device {
        name: name.into(),
        identity: format!("{}:{}", meta.dev(), meta.ino()),
        level,
        max,
        percent: percent(level, max),
    })
}

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !matches!(name, "." | "..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
}

fn percent(level: u32, max: u32) -> u32 {
    ((u64::from(level) * 100 + u64::from(max) / 2) / u64::from(max)) as u32
}

pub(super) fn level_for_percent(value: u32, max: u32) -> u32 {
    ((u64::from(value) * u64::from(max) + 50) / 100).clamp(1, u64::from(max)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brightness_scales_and_preserves_external_zero() {
        assert_eq!(percent(0, 17), 0);
        assert_eq!(percent(9, 17), 53);
        assert_eq!(percent(u32::MAX, u32::MAX), 100);
        assert_eq!(level_for_percent(1, 17), 1);
        assert_eq!(level_for_percent(50, 17), 9);
        assert_eq!(level_for_percent(100, u32::MAX), u32::MAX);
    }

    #[test]
    fn accepts_class_filenames_without_path_traversal() {
        for name in ["intel_backlight", "acpi_video0", "panel0-backlight"] {
            assert!(valid_name(name));
        }
        for name in ["", ".", "..", "../device", "/dev/backlight", "alpha\n"] {
            assert!(!valid_name(name));
        }
    }
}
