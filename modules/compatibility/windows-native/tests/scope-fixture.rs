//! Compile-time provider for disposable maintenance tests only.
//! Never packaged, and no shell / real systemd calls.
use std::{env, fs, path::PathBuf, process, thread, time::Duration};
fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    let [user, action, load, active, pager, unit] = args.as_slice() else {
        process::exit(2)
    };
    if user != "--user"
        || action != "show"
        || load != "--property=LoadState"
        || active != "--property=ActiveState"
        || pager != "--no-pager"
    {
        process::exit(2)
    }
    let Some(id) = unit
        .strip_prefix("mosaic-windows-")
        .and_then(|u| u.strip_suffix(".scope"))
    else {
        process::exit(2)
    };
    if id.len() != 36 || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        process::exit(2)
    }
    let Some(data) = env::var_os("XDG_DATA_HOME") else {
        process::exit(2)
    };
    let data = PathBuf::from(data);
    let area = data.join("scope-fixtures");
    let mode = fs::read_to_string(area.join(id)).unwrap_or_else(|_| "inactive".into());
    let count_path = area.join(format!("{id}.count"));
    let count = fs::read_to_string(&count_path)
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or_default()
        + 1;
    if area.is_dir() {
        fs::write(&count_path, count.to_string()).expect("test count")
    }
    match mode.trim() {
        "inactive" => {
            println!("LoadState=loaded\nActiveState=inactive");
            process::exit(0)
        }
        "active" => {
            println!("LoadState=loaded\nActiveState=active");
            process::exit(0)
        }
        "unknown" => {
            println!("LoadState=unknown\nActiveState=unknown");
            process::exit(0)
        }
        "unavailable" => process::exit(1),
        "not-found" => {
            println!("LoadState=not-found\nActiveState=inactive");
            process::exit(0)
        }
        "malformed" => {
            println!("LoadState=loaded\nActiveState=inactive\nextra");
            process::exit(0)
        }
        "late-swap" if count == 2 => {
            let rel = fs::read_to_string(area.join("swap-source")).expect("test source");
            let rel = std::path::Path::new(rel.trim());
            assert!(rel
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_))));
            let source = data.join(rel);
            let held = source.with_file_name("held-original");
            assert!(!held.exists());
            let is_dir = source.is_dir();
            fs::rename(&source, held).expect("fixture substitution");
            if is_dir {
                fs::create_dir(&source).expect("synthetic replacement");
                fs::write(source.join("foreign"), b"foreign").unwrap();
            } else {
                fs::write(&source, b"foreign").expect("synthetic replacement");
            }
            println!("LoadState=loaded\nActiveState=inactive");
            process::exit(0)
        }
        "late-swap" => {
            println!("LoadState=loaded\nActiveState=inactive");
            process::exit(0)
        }
        "late-active" if count == 1 => {
            println!("LoadState=loaded\nActiveState=inactive");
            process::exit(0)
        }
        "late-active" => {
            println!("LoadState=loaded\nActiveState=active");
            process::exit(0)
        }
        "hang" => {
            thread::sleep(Duration::from_secs(30));
            process::exit(3)
        }
        _ => process::exit(2),
    }
}
