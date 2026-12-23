//! Explicit outbound copy. Never advertise the archive, its other members or a source path.
use super::{actions, commands, shell::Window, tr};
use gtk::{gdk, gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    fs,
    io::{self, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
const MAX: usize = 32 * 1024 * 1024;
const LIFETIME: Duration = Duration::from_secs(120);
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
struct Ticket;
impl Ticket {
    fn take() -> Option<Self> {
        ACTIVE
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < 2).then_some(n + 1)
            })
            .is_ok()
            .then(|| Self)
    }
}
impl Drop for Ticket {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::Release);
    }
}
struct CopyFile {
    _dir: tempfile::TempDir,
    file: PathBuf,
    _slot: Ticket,
}
const PARENT: &str = "mosaic-archive-transfers";
fn private(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| {
        m.is_dir() && m.uid() == rustix::process::getuid().as_raw() && m.mode() & 0o077 == 0
    })
}
/// Clean only expired transfer folders from a previous crashed instance. Never descend into
/// unexpected entries and never follow a link. The XDG runtime itself is also session-scoped.
pub fn reap(runtime: &Path) {
    let root = runtime.join(PARENT);
    if !private(runtime) || !private(&root) {
        return;
    }
    let Ok(list) = fs::read_dir(root) else { return };
    for d in list.flatten().take(128) {
        let p = d.path();
        if !d.file_name().to_string_lossy().starts_with("copy-") || !private(&p) {
            continue;
        }
        let Some(age) = p
            .symlink_metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|m| m.elapsed().ok())
        else {
            continue;
        };
        if age < Duration::from_secs(605) {
            continue;
        }
        let Ok(files) = fs::read_dir(&p) else {
            continue;
        };
        let vals = files.take(2).collect::<io::Result<Vec<_>>>();
        if let Ok(vals) = vals
            && vals.len() <= 1
        {
            if let Some(v) = vals.first() {
                let f = v.path();
                if !f.symlink_metadata().is_ok_and(|m| {
                    m.is_file()
                        && m.nlink() == 1
                        && m.uid() == rustix::process::getuid().as_raw()
                        && m.mode() & 0o077 == 0
                }) {
                    continue;
                }
                if fs::remove_file(f).is_err() {
                    continue;
                }
            }
            let _ = fs::remove_dir(p);
        }
    }
}
fn materialize(
    runtime: &Path,
    source: &Path,
    id: u64,
    path: &Path,
    stop: &AtomicBool,
    lease: Ticket,
) -> io::Result<CopyFile> {
    let info = runtime.symlink_metadata()?;
    if !info.is_dir()
        || info.uid() != rustix::process::getuid().as_raw()
        || info.mode() & 0o077 != 0
    {
        return Err(io::Error::other(
            "A private user runtime directory is required",
        ));
    }
    let ent = mosaic_archive::workflows::selected(source, path, None, stop)?;
    if ent.id != id || ent.encrypted == Some(true) || ent.size.is_none_or(|s| s > MAX as u64) {
        return Err(io::Error::other(
            "An unencrypted regular member of known size up to 32 MiB is required",
        ));
    }
    let valid = mosaic_archive::security::validate_name(&ent.path, 64)?;
    let basename = valid
        .file_name()
        .ok_or_else(|| io::Error::other("Missing file name"))?;
    let parent = runtime.join(PARENT);
    use std::os::unix::fs::DirBuilderExt;
    match fs::DirBuilder::new().mode(0o700).create(&parent) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    if !private(&parent) {
        return Err(io::Error::other("Transfer directory is not private"));
    }
    let dir = tempfile::Builder::new()
        .prefix("copy-")
        .tempdir_in(&parent)?;
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))?;
    let target = dir.path().join(basename);
    let mut out = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&target)?;
    let (data, _) = mosaic_archive::workflows::member_bytes(source, &ent, None, stop, MAX, false)?;
    if stop.load(Ordering::Acquire) {
        return Err(io::ErrorKind::Interrupted.into());
    }
    out.write_all(&data)?;
    out.sync_all()?;
    Ok(CopyFile {
        _dir: dir,
        file: target,
        _slot: lease,
    })
}
pub fn show(w: &Rc<Window>) {
    let Some(t) = w.current() else { return };
    let Some(src) = w.file() else { return };
    let Some(index) = t.index.borrow().clone() else {
        return;
    };
    let Some(row) = w.table.selected().first().cloned() else {
        return;
    };
    let Some(id) = row.id else { return };
    let title = commands::title("drag-copy");
    let prompt = format!(
        "{}\n{}",
        row.path,
        tr(
            "Будет создана закрытая копия только этого файла (до 32 МиБ). Перетащите её в окно назначения. Это не запускает файл.",
            "Prepare a private copy of this file only (up to 32 MiB), then drag it to the destination window. This does not open or run the file."
        )
    );
    actions::confirm(w, title, &prompt, move |w| {
        let Some(lease) = Ticket::take() else {
            w.notice(tr(
                "Две передачи уже подготовлены",
                "Two transfers are already reserved",
            ));
            return;
        };
        let tst = gtk::Window::builder()
            .transient_for(w.base())
            .application(&w.app().gtk)
            .title(tr("Передача файла", "File transfer"))
            .default_width(345)
            .default_height(180)
            .build();
        tst.add_css_class("mosaic-surface");
        let bx = gtk::Box::new(gtk::Orientation::Vertical, 8);
        for f in [
            gtk::prelude::WidgetExt::set_margin_bottom,
            gtk::prelude::WidgetExt::set_margin_top,
            gtk::prelude::WidgetExt::set_margin_start,
            gtk::prelude::WidgetExt::set_margin_end,
        ] {
            f(&bx, 12)
        }
        let note = gtk::Label::builder()
            .label(tr("Подготовка закрытой копии…", "Preparing private copy…"))
            .wrap(true)
            .xalign(0.)
            .build();
        bx.append(&note);
        tst.set_child(Some(&bx));
        tst.present();
        let stop = Arc::new(AtomicBool::new(false));
        let c = stop.clone();
        tst.connect_close_request(move |_| {
            c.store(true, Ordering::Release);
            glib::Propagation::Proceed
        });
        let dir = glib::user_runtime_dir();
        let item = PathBuf::from(&row.path);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let r = if index.matches(&src) {
                materialize(&dir, &src, id, &item, &stop, lease)
            } else {
                Err(io::Error::other("The archive changed before transfer"))
            };
            let _ = tx.send_blocking(r);
        });
        let win = tst.downgrade();
        let a = w.app().gtk.clone();
        glib::spawn_future_local(async move {
            let Ok(r) = rx.recv().await else { return };
            let Some(win) = win.upgrade().filter(|w| w.is_visible()) else {
                return;
            };
            let copy = match r {
                Ok(c) => c,
                Err(e) => {
                    note.set_text(&e.to_string());
                    return;
                }
            };
            let cached = Rc::new(RefCell::new(Some(copy)));
            let (file, label) = {
                let cache = cached.borrow();
                let p = &cache.as_ref().unwrap().file;
                (
                    gio::File::for_path(p),
                    p.file_name().unwrap().to_string_lossy().to_string(),
                )
            };
            note.set_text(tr("Перетащите файл из этой области. Копия удалится через две минуты после передачи или ожидания.","Drag the file from this area. The copy expires after two minutes of inactivity or after a completed drop."));
            let handle = gtk::Button::with_label(&label);
            handle.set_vexpand(true);
            handle.add_css_class("suggested-action");
            handle.update_property(&[gtk::accessible::Property::Description(tr(
                "Источник перетаскивания. Для клавиатуры используйте кнопку «Извлечь».",
                "Drag source. For keyboard access use the Extract button.",
            ))]);
            let drag = gtk::DragSource::new();
            drag.set_actions(gdk::DragAction::COPY);
            let offer = gdk::ContentProvider::new_union(&[
                gdk::ContentProvider::for_value(
                    &gdk::FileList::from_array(std::slice::from_ref(&file)).to_value(),
                ),
                gdk::ContentProvider::for_bytes(
                    "text/uri-list",
                    &glib::Bytes::from_owned(format!("{}\r\n", file.uri())),
                ),
            ]);
            drag.set_content(Some(&offer));
            drag.set_propagation_phase(gtk::PropagationPhase::Capture);
            let deadline = Rc::new(Cell::new(Instant::now() + LIFETIME));
            let dragging = Rc::new(Cell::new(false));
            let ever = Rc::new(Cell::new(false));
            let busy = dragging.clone();
            let seen = ever.clone();
            drag.connect_drag_begin(move |_, _| {
                busy.set(true);
                seen.set(true)
            });
            let busy = dragging.clone();
            let until = deadline.clone();
            drag.connect_drag_end(move |_, _, _| {
                busy.set(false);
                until.set(Instant::now() + LIFETIME)
            });
            handle.add_controller(drag.clone());
            bx.append(&handle);
            let save = gtk::Button::with_label(commands::title("extract"));
            let destwin = win.downgrade();
            let srcw = a.downgrade();
            let archive = t.source.borrow().as_ref().map(|s| s.file.clone());
            save.connect_clicked(move |_| {
                if let (Some(app), Some(win), Some(path)) =
                    (srcw.upgrade(), destwin.upgrade(), archive.as_ref())
                {
                    let _ = app;
                    crate::app_state()
                        .dialogs
                        .extract(&win, vec![path.clone()], vec![id]);
                }
            });
            bx.append(&save);
            let visible = win.downgrade();
            let hold = a.hold();
            let hard = Instant::now() + Duration::from_secs(600);
            glib::timeout_add_local(Duration::from_secs(1), move || {
                let shown = visible.upgrade().is_some_and(|w| w.is_visible());
                if Instant::now() >= hard
                    || (!ever.get() && !shown)
                    || (!dragging.get() && Instant::now() >= deadline.get())
                {
                    drag.set_content(None::<&gdk::ContentProvider>);
                    cached.borrow_mut().take();
                    if let Some(win) = visible.upgrade() {
                        win.close();
                    }
                    let _guard = &hold;
                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            });
        });
    });
}
