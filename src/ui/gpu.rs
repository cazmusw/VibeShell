use super::*;
use settings::ShellGpu;
use std::{env, os::unix::process::CommandExt, process::Command as Process};

const MARK: &str = "MOSAIC_SHELL_GPU_ACTIVE";
const KEYS: [&str; 2] = ["VK_DRIVER_FILES", "GSK_RENDERER"];

fn driver(gpu: ShellGpu) -> Option<(&'static str, &'static str)> {
    match gpu {
        ShellGpu::Auto => None,
        ShellGpu::Amd => Some(("0x1002", "radeon_icd.x86_64.json")),
        ShellGpu::Nvidia => Some(("0x10de", "nvidia_icd.json")),
        ShellGpu::Intel => Some(("0x8086", "intel_icd.x86_64.json")),
    }
}

// Select the Vulkan driver before GTK opens the display, without mutating
// process environment in a potentially multithreaded Rust program.
pub fn configure() {
    if env::var_os(MARK).is_some() {
        return;
    }
    let preference = env::var_os("MOSAIC_PROFILE")
        .and_then(|path| std::fs::read(path).ok())
        .filter(|data| data.len() <= 65536)
        .and_then(|data| serde_json::from_slice::<serde_json::Value>(&data).ok())
        .and_then(|profile| serde_json::from_value(profile["general"]["shell_gpu"].clone()).ok())
        .or_else(|| {
            settings::load(&config_path())
                .ok()
                .map(|s| s.general.shell_gpu)
        })
        .unwrap_or_default();
    let Some((vendor, file)) = driver(preference) else {
        return;
    };
    let path = PathBuf::from("/run/opengl-driver/share/vulkan/icd.d").join(file);
    let available = std::fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            entry.file_name().to_string_lossy().starts_with("renderD")
                && std::fs::read_to_string(entry.path().join("device/vendor"))
                    .is_ok_and(|v| v.trim() == vendor)
                && std::fs::File::open(PathBuf::from("/dev/dri").join(entry.file_name())).is_ok()
        });
    if !available || !path.is_file() {
        eprintln!("Shell GPU {preference:?} unavailable, using system default");
        return;
    }
    let Ok(exe) = env::current_exe() else {
        return;
    };
    let mut cmd = Process::new(exe);
    for key in KEYS {
        let saved = format!("MOSAIC_ORIGINAL_{key}");
        cmd.env_remove(&saved);
        if let Some(value) = env::var_os(key) {
            cmd.env(saved, value);
        }
    }
    let error = cmd
        .args(env::args_os().skip(1))
        .env(MARK, "1")
        .env(KEYS[0], path)
        .env(KEYS[1], "vulkan")
        .exec();
    eprintln!("Could not select shell GPU: {error}");
}

fn original(mut set: impl FnMut(&str, Option<std::ffi::OsString>)) {
    if env::var_os(MARK).is_none() {
        return;
    }
    set(MARK, None);
    for key in KEYS {
        let saved = format!("MOSAIC_ORIGINAL_{key}");
        set(key, env::var_os(&saved));
        set(&saved, None);
    }
}
pub(crate) fn context(display: &gdk::Display) -> gdk::AppLaunchContext {
    let context = display.app_launch_context();
    original(|k, v| match v {
        Some(v) => context.setenv(k, v),
        None => context.unsetenv(k),
    });
    context
}
pub(super) fn restore(cmd: &mut Process) {
    original(|k, v| {
        if let Some(v) = v {
            cmd.env(k, v);
        } else {
            cmd.env_remove(k);
        }
    });
}
