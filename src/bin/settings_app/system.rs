use gtk::{gio, glib, prelude::*};
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub fn english() -> bool {
    let v = std::env::var("MOSAIC_SETTINGS_LANGUAGE")
        .ok()
        .or_else(|| {
            fs::read_to_string(glib::user_config_dir().join("mosaic-settings/language")).ok()
        })
        .or_else(|| {
            ["LC_ALL", "LC_MESSAGES", "LANG"]
                .into_iter()
                .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        })
        .unwrap_or_default();
    let s = v.trim().to_ascii_lowercase();
    !s.starts_with("ru") && !s.is_empty() && s != "c" && !s.starts_with("c.") && s != "posix"
}
pub fn exe(name: &str) -> Option<PathBuf> {
    if name.starts_with("mosaic-") || name == "shellctl" {
        let p = std::env::current_exe().ok()?.parent()?.join(name);
        return p.is_file().then_some(p);
    }
    glib::find_program_in_path(name)
}
pub fn launch(name: &str, args: &[&str]) -> Result<(), String> {
    let p = exe(name).ok_or_else(|| format!("{name}: not installed"))?;
    let mut c = std::process::Command::new(p)
        .args(args)
        .stdin(std::process::Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        let _ = c.wait();
    });
    Ok(())
}
pub async fn report(program: &Path, args: &[&str]) -> Result<String, String> {
    let mut args_os = vec![program.as_os_str()];
    args_os.extend(args.iter().map(OsStr::new));
    let p = gio::Subprocess::newv(
        &args_os,
        gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_MERGE,
    )
    .map_err(|e| e.message().to_string())?;
    let stream = p.stdout_pipe().ok_or("Missing output pipe")?;
    let read = async {
        let mut buf = Vec::new();
        loop {
            let n = stream
                .read_bytes_future(4096, glib::Priority::DEFAULT)
                .await
                .map_err(|e| e.message().to_string())?;
            if n.is_empty() {
                break;
            }
            if buf.len() + n.len() > 65536 {
                p.force_exit();
                return Err("Report exceeds 64 KiB".into());
            }
            buf.extend_from_slice(n.as_ref());
        }
        let data = String::from_utf8_lossy(&buf).trim().to_owned();
        match p.wait_check_future().await {
            Ok(()) => Ok(data),
            Err(e) => Err(if data.is_empty() {
                e.message().to_string()
            } else {
                data
            }),
        }
    };
    let timer = async {
        glib::timeout_future(Duration::from_secs(8)).await;
        p.force_exit();
        Err("Timed out".to_string())
    };
    futures_lite::future::race(read, timer).await
}
fn read(path: &str) -> String {
    fs::read_to_string(path).unwrap_or_default()
}
pub fn profile() -> (String, String, String) {
    let user = glib::real_name().to_string_lossy().to_string();
    let username = glib::user_name().to_string_lossy().to_string();
    let name = if user.trim().is_empty() || user == "Unknown" || user == "&" {
        username
    } else {
        user
    };
    let os = read("/etc/os-release")
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .unwrap_or("Linux")
        .trim_matches('"')
        .to_owned();
    let cpu = read("/proc/cpuinfo")
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| matches!(k.trim(), "model name" | "Hardware" | "Processor"))
        .map_or(String::new(), |(_, v)| v.trim().to_owned());
    let ram = read("/proc/meminfo")
        .lines()
        .find(|l| l.starts_with("MemTotal:"))
        .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        .map(|n| format!("{:.1} GiB", n as f64 / 1048576.))
        .unwrap_or_default();
    (
        name,
        format!(
            "{} · {os} · Mosaic {}",
            read("/proc/sys/kernel/hostname").trim(),
            env!("CARGO_PKG_VERSION")
        ),
        [cpu, ram]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
    )
}
pub fn local_report(id: &str, en: bool) -> String {
    let t = |a: &'static str, b: &'static str| if en { b } else { a };
    match id {
        "about" | "account" => {
            let (n, d, h) = profile();
            format!("{n}\n{d}\n{h}")
        }
        "traffic" => read("/proc/net/dev")
            .lines()
            .skip(2)
            .filter_map(|line| {
                let (dev, values) = line.split_once(':')?;
                let v: Vec<_> = values.split_whitespace().collect();
                Some(format!(
                    "{}    ↓ {} MiB    ↑ {} MiB",
                    dev.trim(),
                    v.first()?.parse::<u64>().ok()? / 1048576,
                    v.get(8)?.parse::<u64>().ok()? / 1048576
                ))
            })
            .collect::<Vec<_>>()
            .join("\n"),
        "usb" => {
            let entries = fs::read_dir("/sys/bus/usb/devices");
            entries
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| {
                    let p = e.path();
                    let v = fs::read_to_string(p.join("idVendor")).ok()?;
                    let id = fs::read_to_string(p.join("idProduct")).ok()?;
                    let desc = fs::read_to_string(p.join("product")).unwrap_or_default();
                    Some(format!("{}:{}  {}", v.trim(), id.trim(), desc.trim()))
                })
                .collect::<Vec<_>>()
                .join("\n")
        }
        "input" => read("/proc/bus/input/devices")
            .lines()
            .filter_map(|l| l.strip_prefix("N: Name="))
            .map(|l| l.trim_matches('"'))
            .collect::<Vec<_>>()
            .join("\n"),
        "installed" => {
            let mut names: Vec<_> = gio::AppInfo::all()
                .into_iter()
                .filter(|a| a.should_show())
                .map(|a| a.display_name().to_string())
                .collect();
            names.sort();
            names.dedup();
            names.join("\n")
        }
        "startup" => {
            let mut dirs = vec![glib::user_config_dir()];
            dirs.extend(glib::system_config_dirs());
            let mut entries = std::collections::BTreeMap::new();
            for d in dirs {
                if let Ok(ls) = fs::read_dir(d.join("autostart")) {
                    for e in ls.flatten() {
                        if e.path().extension() == Some(OsStr::new("desktop")) {
                            let key = e.file_name().to_string_lossy().to_string();
                            if entries.contains_key(&key) {
                                continue;
                            }
                            let keyfile = glib::KeyFile::new();
                            if keyfile
                                .load_from_file(e.path(), glib::KeyFileFlags::NONE)
                                .is_err()
                            {
                                continue;
                            }
                            let hidden =
                                keyfile.boolean("Desktop Entry", "Hidden").unwrap_or(false);
                            let name = keyfile
                                .locale_string("Desktop Entry", "Name", None)
                                .map_or_else(|_| key.clone(), |s| s.to_string());
                            entries.insert(key, (!hidden).then_some(name));
                        }
                    }
                }
            }
            entries
                .into_values()
                .flatten()
                .collect::<Vec<_>>()
                .join("\n")
        }
        "language" => ["LANG", "LC_MESSAGES", "LC_TIME", "XKB_DEFAULT_LAYOUT"]
            .iter()
            .filter_map(|k| std::env::var(k).ok().map(|v| format!("{k}: {v}")))
            .collect::<Vec<_>>()
            .join("\n"),
        "workspaces" => {
            let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
            let sess = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
            format!(
                "{}: {desktop}\n{}: {sess}",
                t("Рабочий стол", "Desktop"),
                t("Сеанс", "Session")
            )
        }
        "versions" => {
            let active = fs::read_link("/run/current-system")
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or_default();
            let version = env!("CARGO_PKG_VERSION");
            format!("Mosaic Shell / Mosaic Settings: {version}\n{active}")
        }
        _ => String::new(),
    }
}
pub fn set_language(lang: &str) -> Result<(), std::io::Error> {
    use std::io::Write;
    let dir = glib::user_config_dir().join("mosaic-settings");
    fs::create_dir_all(&dir)?;
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    file.write_all(lang.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(dir.join("language")).map_err(|e| e.error)?;
    Ok(())
}
