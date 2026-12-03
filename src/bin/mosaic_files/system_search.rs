use crate::locale::tr;
use gtk::{glib, pango, prelude::*};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const LIMIT: usize = 200;
static SEARCH_RUNNING: AtomicBool = AtomicBool::new(false);

struct SearchPermit;

impl SearchPermit {
    fn acquire() -> Option<Self> {
        SEARCH_RUNNING
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| Self)
    }
}

impl Drop for SearchPermit {
    fn drop(&mut self) {
        SEARCH_RUNNING.store(false, Ordering::Release);
    }
}

pub fn show(
    parent: &gtk::Window,
    query: &str,
    hidden: bool,
    reveal: impl Fn(&Path) + Clone + 'static,
) {
    let Some(permit) = SearchPermit::acquire() else {
        gtk::AlertDialog::builder()
            .message(tr("Предыдущий поиск ещё завершается."))
            .buttons([tr("ОК")])
            .build()
            .show(Some(parent));
        return;
    };
    let window = gtk::Window::builder()
        .application(parent.application().as_ref().expect("Mosaic Files window"))
        .title(tr("Поиск по системе"))
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .default_width(620)
        .default_height(440)
        .build();
    window.add_css_class("mosaic-files");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.set_margin_top(12);
    content.set_margin_bottom(12);
    content.set_margin_start(12);
    content.set_margin_end(12);
    let heading = gtk::Label::new(Some(query));
    heading.add_css_class("heading");
    heading.set_xalign(0.0);
    heading.set_ellipsize(pango::EllipsizeMode::End);
    content.append(&heading);
    let results = gtk::ListBox::new();
    results.set_selection_mode(gtk::SelectionMode::None);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&results)
        .build();
    content.append(&scroll);
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let status = gtk::Label::new(Some(tr("Поиск по доступным каталогам…")));
    status.set_xalign(0.0);
    status.set_hexpand(true);
    let stop = gtk::Button::with_label(tr("Остановить поиск"));
    footer.append(&status);
    footer.append(&stop);
    content.append(&footer);
    window.set_child(Some(&content));

    let cancel = Arc::new(AtomicBool::new(false));
    let (sender, receiver) = async_channel::bounded(16);
    let stop_search = {
        let cancel = cancel.clone();
        let receiver = receiver.clone();
        move || {
            cancel.store(true, Ordering::Relaxed);
            receiver.close();
        }
    };
    let stop_click = stop_search.clone();
    stop.connect_clicked(move |_| stop_click());
    window.connect_destroy(move |_| stop_search());
    let win = window.downgrade();
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gtk::gdk::Key::Escape
            && let Some(window) = win.upgrade()
        {
            window.close();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);
    let query = query.to_owned();
    let token = cancel.clone();
    let worker = gtk::gio::spawn_blocking(move || {
        let _permit = permit;
        search(Path::new("/"), &query, hidden, &token, |path| {
            sender.send_blocking(path).is_ok()
        })
    });
    let win = window.downgrade();
    glib::spawn_future_local(async move {
        let mut count = 0;
        while let Ok(path) = receiver.recv().await {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            count += 1;
            let button = gtk::Button::new();
            button.add_css_class("flat");
            let row = gtk::Box::new(gtk::Orientation::Vertical, 2);
            let name = gtk::Label::new(Some(&glib::filename_display_basename(&path)));
            let location = gtk::Label::new(Some(&path.parent().unwrap_or(&path).to_string_lossy()));
            location.add_css_class("dim-label");
            for label in [&name, &location] {
                label.set_xalign(0.0);
                label.set_ellipsize(pango::EllipsizeMode::Middle);
                row.append(label);
            }
            button.set_child(Some(&row));
            button.set_tooltip_text(Some(&path.to_string_lossy()));
            let reveal = reveal.clone();
            let win = win.clone();
            button.connect_clicked(move |_| {
                if let Some(window) = win.upgrade() {
                    window.close();
                    reveal(&path);
                }
            });
            results.append(&button);
        }
        let limited = !cancel.load(Ordering::Relaxed) && worker.await.unwrap_or(false);
        let detail = if cancel.load(Ordering::Relaxed) {
            tr("Поиск остановлен")
        } else if limited {
            tr("Достигнут предел результатов. Уточните запрос.")
        } else if count == 0 {
            tr("По этому запросу ничего не найдено")
        } else {
            tr("Поиск завершён")
        };
        status.set_text(&format!("{detail} · {count}"));
        stop.set_sensitive(false);
    });
    window.present();
}

fn search(
    root: &Path,
    query: &str,
    hidden: bool,
    cancel: &AtomicBool,
    mut found: impl FnMut(PathBuf) -> bool,
) -> bool {
    let query = glib::casefold(query);
    let home = (root == Path::new("/")).then(glib::home_dir);
    let mut walk = Vec::new();
    if let Ok(entries) = fs::read_dir(root) {
        walk.push(entries);
    }
    if let Some(home) = &home
        && let Ok(entries) = fs::read_dir(home)
    {
        walk.push(entries);
    }
    let mut count = 0;
    while let Some(entries) = walk.last_mut() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(entry) = entries.next() else {
            walk.pop();
            continue;
        };
        let Ok(entry) = entry else { continue };
        let name = entry.file_name();
        if !hidden && name.as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let path = entry.path();
        if ["/dev", "/proc", "/sys"]
            .iter()
            .any(|skip| path == Path::new(skip))
        {
            continue;
        }
        if entry.file_type().is_ok_and(|kind| kind.is_dir())
            && home.as_ref() != Some(&path)
            && let Ok(entries) = fs::read_dir(&path)
        {
            walk.push(entries);
        }
        if glib::casefold(name.to_string_lossy()).contains(query.as_str()) {
            if !found(path) {
                break;
            }
            count += 1;
            if count == LIMIT {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_only_one_worker_until_its_permit_is_released() {
        let permit = SearchPermit::acquire().unwrap();
        assert!(SearchPermit::acquire().is_none());
        drop(permit);
        assert!(SearchPermit::acquire().is_some());
    }

    #[test]
    fn searches_nested_names_without_entering_symlinks_or_hidden_directories() {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("elsewhere/ПЛАН.txt");
        fs::create_dir(target.parent().unwrap()).unwrap();
        fs::write(&target, b"").unwrap();
        fs::create_dir(root.path().join(".private")).unwrap();
        fs::write(root.path().join(".private/план.txt"), b"").unwrap();
        std::os::unix::fs::symlink(root.path().join("elsewhere"), root.path().join("link"))
            .unwrap();
        let cancel = AtomicBool::new(false);
        let mut results = Vec::new();
        let limited = search(root.path(), "план", false, &cancel, |path| {
            results.push(path);
            true
        });
        assert!(!limited);
        assert_eq!(results, [target]);
    }

    #[test]
    fn stops_when_cancelled() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("hit"), b"").unwrap();
        let cancel = AtomicBool::new(true);
        assert!(!search(root.path(), "hit", true, &cancel, |_| panic!(
            "cancelled"
        )));
    }
}
