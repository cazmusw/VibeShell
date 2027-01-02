//! GIO owns desktop visibility, localization, and application discovery. No
//! .desktop Exec entry is executed for metadata or store-path resolution.
use super::command;
use std::{
    collections::HashMap,
    ffi::{c_char, c_void, CStr},
    fs,
    path::Path,
    time::Duration,
};
pub(super) struct App {
    pub(super) legacy: [String; 5],
    pub(super) file: Option<String>,
    pub(super) id: String,
}
#[repr(C)]
struct Node {
    data: *mut c_void,
    next: *mut Node,
    prev: *mut Node,
}
#[link(name = "gio-2.0")]
extern "C" {
    fn g_app_info_get_all() -> *mut Node;
    fn g_app_info_get_id(app: *mut c_void) -> *const c_char;
    fn g_app_info_should_show(app: *mut c_void) -> i32;
    fn g_app_info_get_display_name(app: *mut c_void) -> *const c_char;
    fn g_app_info_get_executable(app: *mut c_void) -> *const c_char;
    fn g_desktop_app_info_get_type() -> usize;
    fn g_desktop_app_info_get_string(app: *mut c_void, key: *const c_char) -> *mut c_char;
    fn g_desktop_app_info_get_filename(app: *mut c_void) -> *const c_char;
}
#[link(name = "gobject-2.0")]
extern "C" {
    fn g_type_check_instance_is_a(app: *mut c_void, ty: usize) -> i32;
    fn g_object_unref(app: *mut c_void);
}
#[link(name = "glib-2.0")]
extern "C" {
    fn g_list_free_full(node: *mut Node, free: Option<unsafe extern "C" fn(*mut c_void)>);
    fn g_free(p: *mut c_void);
}
struct Apps(*mut Node);
impl Drop for Apps {
    fn drop(&mut self) {
        unsafe {
            g_list_free_full(self.0, Some(g_object_unref));
        }
    }
}
unsafe fn txt(p: *const c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    CStr::from_ptr(p).to_string_lossy().into_owned()
}
unsafe fn get(app: *mut c_void, k: &CStr) -> String {
    let ptr = g_desktop_app_info_get_string(app, k.as_ptr());
    let s = txt(ptr);
    g_free(ptr.cast());
    s
}
pub(super) fn apps() -> Result<Vec<App>, String> {
    let versions = if command::program("flatpak").is_some() {
        command::run(
            "flatpak",
            &["list", "--app", "--columns=application,version"],
            None,
            Duration::from_secs(8),
        )
        .unwrap_or_default()
    } else {
        String::new()
    };
    let fp: HashMap<_, _> = versions
        .lines()
        .filter_map(|s| s.split_once('\t'))
        .collect();
    let all = Apps(unsafe { g_app_info_get_all() });
    let mut node = all.0;
    let mut result = Vec::new();
    while !node.is_null() {
        unsafe {
            let app = (*node).data;
            node = (*node).next;
            if app.is_null() || g_app_info_should_show(app) == 0 {
                continue;
            }
            let id = txt(g_app_info_get_id(app));
            if id.is_empty() {
                continue;
            }
            if result.len() >= 50000 {
                return Err("desktop inventory limit".into());
            }
            let title = txt(g_app_info_get_display_name(app));
            let exe = txt(g_app_info_get_executable(app));
            let resolved = command::program(&exe).and_then(|p| fs::canonicalize(p).ok());
            let store = resolved
                .as_deref()
                .and_then(Path::to_str)
                .and_then(|s| s.strip_prefix("/nix/store/"))
                .map(|x| x.split("/bin/").next().unwrap_or(x))
                .unwrap_or("");
            let store_parts = if store.is_empty() {
                serde_json::Value::Null
            } else {
                mosaic_updater_core::evaluate(
                    serde_json::json!({"op":"legacy_versions","paths":[store]}),
                )?
            };
            let name = store_parts[0][0].as_str().unwrap_or_default().to_owned();
            let mut ver = store_parts[0][1].as_str().unwrap_or_default().to_owned();
            let mut file = None;
            if g_type_check_instance_is_a(app, g_desktop_app_info_get_type()) != 0 {
                let filename = g_desktop_app_info_get_filename(app);
                if !filename.is_null() {
                    // A lossy filename could resolve to a different launcher.
                    // Invalid native encoding remains unverified.
                    file = CStr::from_ptr(filename)
                        .to_str()
                        .ok()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                }
                if ver.is_empty() {
                    ver = get(app, c"X-AppImage-Version");
                    if ver.is_empty() {
                        ver = fp
                            .get(get(app, c"X-Flatpak").as_str())
                            .copied()
                            .unwrap_or("")
                            .into();
                    }
                }
            }
            result.push(App {
                legacy: [
                    id.strip_suffix(".desktop").unwrap_or(&id).into(),
                    title,
                    name,
                    Path::new(&exe)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default()
                        .into(),
                    ver,
                ],
                id,
                file,
            });
        }
    }
    Ok(result)
}
