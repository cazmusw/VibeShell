use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
};
#[derive(Clone, Copy)]
pub struct Prefs {
    pub interval: u32,
    pub compact: bool,
    pub full_navigation: bool,
    pub remember: bool,
    pub tcp: bool,
    pub drm: bool,
    pub repaint: u32,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            interval: 2,
            compact: false,
            full_navigation: false,
            remember: false,
            tcp: false,
            drm: false,
            repaint: 1,
        }
    }
}
fn path() -> PathBuf {
    gtk::glib::user_config_dir().join("mosaic-task-manager/preferences-v1")
}
impl Prefs {
    pub fn read() -> Self {
        let mut p = Self {
            full_navigation: path().with_file_name("columns-v1").is_file(),
            ..Self::default()
        };
        let mut data = String::new();
        if let Ok(f) = fs::File::open(path())
            && f.take(4096).read_to_string(&mut data).is_ok()
        {
            p.full_navigation = true; // Existing installations keep all 13 routes visible until they opt in.
            for line in data.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    match k {
                        "interval" => {
                            p.interval = v
                                .parse::<u32>()
                                .ok()
                                .filter(|i| *i <= 5)
                                .unwrap_or(p.interval)
                        }
                        "compact" => p.compact = v == "true",
                        "full-navigation" => p.full_navigation = v == "true",
                        "record" => p.remember = v == "true",
                        "tcp" => p.tcp = v == "true",
                        "drm" => p.drm = v == "true",
                        "repaint" => {
                            p.repaint = v
                                .parse::<u32>()
                                .ok()
                                .filter(|v| *v <= 3)
                                .unwrap_or(p.repaint)
                        }
                        _ => {}
                    }
                }
            }
        }
        p
    }
    pub fn save(self) -> std::io::Result<()> {
        let path = path();
        let parent = path.parent().unwrap();
        fs::create_dir_all(parent)?;
        let tmp = parent.join(format!(
            ".prefs-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        let result = (|| {
            writeln!(
                f,
                "interval={}\ncompact={}\nfull-navigation={}\nrecord={}\ntcp={}\ndrm={}\nrepaint={}",
                self.interval,
                self.compact,
                self.full_navigation,
                self.remember,
                self.tcp,
                self.drm,
                self.repaint
            )?;
            f.sync_all()?;
            fs::rename(&tmp, path)
        })();
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}
