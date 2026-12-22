use super::*;
use std::collections::BTreeSet;
use std::io::Read;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

pub(super) fn append(body: &gtk::Box, actions: &Actions) {
    let area = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&area);
    let monitor = gio::VolumeMonitor::get();
    let weak = area.downgrade();
    let actions = actions.clone();
    let update = move |m: &gio::VolumeMonitor| {
        if let Some(area) = weak.upgrade() {
            if let Some(previous) = area.first_child() {
                area.remove(&previous);
            }
            let grid = card_grid();
            area.append(&grid);
            populate(&grid, m, &actions);
        }
    };
    update(&monitor);
    let add = update.clone();
    let removed = update.clone();
    let handlers = std::cell::RefCell::new(vec![
        monitor.connect_mount_added(move |m, _| add(m)),
        monitor.connect_mount_removed(move |m, _| removed(m)),
        monitor.connect_mount_changed(move |m, _| update(m)),
    ]);
    area.connect_destroy(move |_| {
        for h in handlers.take() {
            monitor.disconnect(h);
        }
    });
}

fn populate(grid: &gtk::FlowBox, monitor: &gio::VolumeMonitor, actions: &Actions) {
    let root = gio::File::for_path("/");
    let mut listed = BTreeSet::from([root.uri().to_string()]);
    drive(
        grid,
        root,
        tr("Системный диск"),
        gtk::Image::from_icon_name("drive-harddisk-symbolic"),
        actions,
    );
    let mut mounts = monitor.mounts();
    mounts.sort_by_key(|m| glib::FilenameCollationKey::from(m.name().as_str()));
    for mount in mounts {
        let file = mount.root();
        if mount.is_shadowed() || !listed.insert(file.uri().to_string()) {
            continue;
        }
        drive(
            grid,
            file,
            &mount.name(),
            gtk::Image::from_gicon(&mount.icon()),
            actions,
        );
    }
    // Static fstab volumes need not have a GVolumeMonitor entry, especially without GVfs.
    let weak = grid.downgrade();
    let actions = actions.clone();
    glib::spawn_future_local(async move {
        let mounts = gio::spawn_blocking(|| {
            let mut raw = Vec::new();
            if std::fs::File::open("/proc/self/mountinfo")
                .and_then(|f| f.take(2 * 1024 * 1024).read_to_end(&mut raw))
                .is_err()
            {
                return Vec::new();
            }
            visible_device_mounts(&raw)
        })
        .await
        .unwrap_or_default();
        let Some(grid) = weak.upgrade() else { return };
        for path in mounts {
            let file = gio::File::for_path(&path);
            if listed.insert(file.uri().to_string()) {
                let name = crate::filesystem::display_location(&file);
                drive(
                    &grid,
                    file,
                    &name,
                    gtk::Image::from_icon_name("drive-harddisk-symbolic"),
                    &actions,
                );
            }
        }
    });
}

fn drive(grid: &gtk::FlowBox, file: gio::File, title: &str, icon: gtk::Image, actions: &Actions) {
    let card = cards::Card::new(title, &file.parse_name(), icon, Some(&file), actions, false);
    let meter = gtk::ProgressBar::new();
    meter.set_visible(false);
    meter.update_property(&[gtk::accessible::Property::Label(tr("Место на диске"))]);
    let size = label(tr("Загрузка…"));
    size.set_max_width_chars(28);
    size.add_css_class("files-dashboard-secondary");
    card.detail.append(&meter);
    card.detail.append(&size);
    grid.append(&card.row);
    let meter = meter.downgrade();
    let size = size.downgrade();
    glib::spawn_future_local(async move {
        let info = file
            .query_filesystem_info_future(
                "filesystem::size,filesystem::free",
                glib::Priority::DEFAULT_IDLE,
            )
            .await;
        let (Some(meter), Some(size)) = (meter.upgrade(), size.upgrade()) else {
            return;
        };
        let space = info.ok().and_then(|i| {
            (i.has_attribute("filesystem::size") && i.has_attribute("filesystem::free"))
                .then(|| {
                    (
                        i.attribute_uint64("filesystem::size"),
                        i.attribute_uint64("filesystem::free"),
                    )
                })
                .and_then(|(total, free)| Space::new(total, free))
        });
        let Some(space) = space else {
            size.set_text(tr("Объём недоступен"));
            size.set_tooltip_text(Some(tr("Объём недоступен")));
            return;
        };
        let mut detail = format!(
            "{}: {} {} {}",
            tr("Свободно"),
            glib::format_size(space.free),
            tr("из"),
            glib::format_size(space.total)
        );
        if space.is_low() {
            detail = format!("{} · {detail}", tr("Мало места"));
            meter.add_css_class("files-dashboard-warning");
            size.add_css_class("files-dashboard-warning");
        }
        meter.set_fraction((space.total - space.free) as f64 / space.total as f64);
        meter.update_property(&[gtk::accessible::Property::Description(&detail)]);
        meter.set_tooltip_text(Some(&detail));
        meter.set_visible(true);
        size.set_text(&detail);
        size.set_tooltip_text(Some(&detail));
    });
}

struct Space {
    total: u64,
    free: u64,
}
impl Space {
    fn new(total: u64, free: u64) -> Option<Self> {
        (total != 0 && free <= total).then_some(Self { total, free })
    }
    fn is_low(&self) -> bool {
        u128::from(self.free) * 10 <= u128::from(self.total)
    }
}

// mountinfo's fifth field is the mount point. Work in bytes: Linux filenames need not be UTF-8.
fn visible_device_mounts(raw: &[u8]) -> Vec<PathBuf> {
    let mut paths = BTreeSet::new();
    for line in raw.split(|b| *b == b'\n') {
        let fields: Vec<_> = line.split(|b| *b == b' ').collect();
        let Some(sep) = fields.iter().position(|f| *f == b"-") else {
            continue;
        };
        if sep < 6 || !fields.get(sep + 2).is_some_and(|s| s.starts_with(b"/dev/")) {
            continue;
        }
        let mount = decode_path(fields[4]);
        if !mount.is_absolute() || mount == Path::new("/") {
            continue;
        }
        // Exclude OS internals, per-file binds, subdirectory binds, and container mounts.
        if [
            "/dev",
            "/proc",
            "/sys",
            "/etc",
            "/boot",
            "/nix/store",
            "/var/lib",
            "/snap",
        ]
        .iter()
        .any(|p| mount.starts_with(p))
            || (mount.starts_with("/run") && !mount.starts_with("/run/media"))
            || (fields[3] != b"/" && fields[sep + 1] != b"btrfs")
        {
            continue;
        }
        paths.insert(mount);
    }
    paths.into_iter().collect()
}

fn decode_path(raw: &[u8]) -> PathBuf {
    let mut path = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'\\' && i + 3 < raw.len() {
            let bytes = &raw[i + 1..i + 4];
            let literal = match bytes {
                b"040" => Some(b' '),
                b"011" => Some(b'\t'),
                b"012" => Some(b'\n'),
                b"134" => Some(b'\\'),
                _ => None,
            };
            if let Some(c) = literal {
                path.push(c);
                i += 4;
                continue;
            }
        }
        path.push(raw[i]);
        i += 1;
    }
    std::ffi::OsString::from_vec(path).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_actual_visible_volume_paths_are_added() {
        let mounts = b"10 1 8:1 / / rw - ext4 /dev/sda1 rw\n11 1 8:2 / /mnt/Work\\040Drive rw - ext4 /dev/sdb1 rw\n12 1 0:1 / /proc rw - proc proc rw\n13 1 8:1 /etc/hosts /etc/hosts rw - ext4 /dev/sda1 rw\n14 1 8:2 / /mnt/Work\\040Drive rw - ext4 /dev/sdb1 rw\n";
        assert_eq!(
            visible_device_mounts(mounts),
            vec![PathBuf::from("/mnt/Work Drive")]
        );
    }
    #[test]
    fn missing_invalid_and_boundary_sizes_do_not_produce_fake_capacity() {
        assert!(Space::new(0, 0).is_none());
        assert!(Space::new(1, 2).is_none());
        assert!(Space::new(100, 10).unwrap().is_low());
        assert!(!Space::new(100, 11).unwrap().is_low());
        assert!(!Space::new(u64::MAX, u64::MAX).unwrap().is_low());
    }
}
