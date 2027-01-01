//! Standard Wayland file offers. Selection identities never leave this process;
//! cross-process peers receive URIs only after the actual files have been staged.
use super::{
    actions,
    data::{Index, Item, Source, clean},
    rows::row,
    shell::Window,
    tr, transfer,
};
use gtk::{gdk, gio, glib, glib::subclass::prelude::*, prelude::*};
use std::{
    cell::{Cell, OnceCell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const URI: &str = "text/uri-list";
const MARKER: &str = "application/vnd.mosaic.archive-files-v1";
const MAX_INPUTS: usize = 2047;
const MAX_URI: usize = 1024 * 1024;
type Snapshot = (PathBuf, Arc<Index>, Vec<Arc<Item>>, Vec<u64>);
fn err(msg: &str) -> glib::Error {
    glib::Error::new(gio::IOErrorEnum::Failed, msg)
}
static LIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
struct Slot;
impl Slot {
    fn take() -> Option<Self> {
        LIVE.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
            (n < 4).then_some(n + 1)
        })
        .ok()
        .map(|_| Self)
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::AcqRel);
    }
}
mod imp {
    use super::*;
    use gdk::subclass::prelude::*;
    #[derive(Default)]
    pub struct Offer {
        pub(super) snapshot: OnceCell<Snapshot>,
        pub(super) stop: Arc<AtomicBool>,
        pub(super) ready: OnceCell<transfer::Transfer>,
        pub(super) slot: OnceCell<Slot>,
        pub(super) busy: Cell<bool>,
        pub(super) window: RefCell<std::rc::Weak<Window>>,
        pub(super) owner: glib::WeakRef<gtk::ApplicationWindow>,
    }
    #[glib::object_subclass]
    impl ObjectSubclass for Offer {
        const NAME: &'static str = "MosaicArchiveMemberOffer";
        type Type = super::Offer;
        type ParentType = gdk::ContentProvider;
    }
    impl ObjectImpl for Offer {}
    impl ContentProviderImpl for Offer {
        fn formats(&self) -> gdk::ContentFormats {
            gdk::ContentFormats::new(&[URI, MARKER])
        }
        fn write_mime_type_future(
            &self,
            mime: &str,
            stream: &gio::OutputStream,
            priority: glib::Priority,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), glib::Error>> + 'static>>
        {
            let offer = self.obj().clone();
            let stream = stream.clone();
            let mime = mime.to_owned();
            Box::pin(async move {
                let bytes = match mime.as_str() {
                    MARKER => b"1".to_vec(),
                    URI => offer.uris().await?,
                    _ => return Err(err("Unsupported drag format")),
                };
                match stream.write_all_future(bytes, priority).await {
                    Ok((_, _, None)) => Ok(()),
                    Ok((_, _, Some(e))) | Err((_, e)) => Err(e),
                }
            })
        }
    }
}
glib::wrapper! {pub struct Offer(ObjectSubclass<imp::Offer>) @extends gdk::ContentProvider;}
impl Offer {
    async fn uris(&self) -> Result<Vec<u8>, glib::Error> {
        let state = self.imp();
        if state.stop.load(Ordering::Acquire) {
            return Err(err("Cancelled"));
        }
        if state.ready.get().is_none() {
            if state.slot.get().is_none() {
                let _ = state
                    .slot
                    .set(Slot::take().ok_or_else(|| err("Too many concurrent transfer leases"))?);
            }
            if state.busy.replace(true) {
                return Err(err("Transfer already preparing"));
            }
            let (src, idx, rows, ids) = state
                .snapshot
                .get()
                .ok_or_else(|| err("Missing selection"))?
                .clone();
            struct Idle<'a>(&'a Cell<bool>);
            impl Drop for Idle<'_> {
                fn drop(&mut self) {
                    self.0.set(false)
                }
            }
            let _busy = Idle(&state.busy);
            let cancel = state.stop.clone();
            let runtime = glib::user_runtime_dir();
            let protected = idx.items.iter().any(|r| {
                r.encrypted == Some(true) && r.id.is_some_and(|id| ids.binary_search(&id).is_ok())
            });
            let w = state
                .window
                .borrow()
                .upgrade()
                .ok_or_else(|| err("Window closed"))?;
            let password = if protected {
                Some(transfer_prompt(&w, &cancel).await?)
            } else {
                None
            };
            let display = TransferProgress::new(&w, &cancel);
            let progress = display.latest.clone();
            let result = gio::spawn_blocking(move || {
                let mut last = std::time::Instant::now() - Duration::from_secs(1);
                transfer::prepare(
                    &src,
                    &idx,
                    &rows,
                    ids,
                    transfer::Extraction {
                        runtime: &runtime,
                        cancel: &cancel,
                        secret: password.as_deref().map(|s| s.as_str()),
                        progress: &mut |p| {
                            if last.elapsed() >= Duration::from_millis(100) {
                                if let Ok(mut v) = progress.lock() {
                                    *v = Some((p.bytes, p.current.clone().unwrap_or_default()));
                                }
                                last = std::time::Instant::now();
                            }
                        },
                    },
                )
            })
            .await;
            let batch = match result {
                Ok(Ok(b)) => b,
                other => {
                    let why = if protected {
                        tr(
                            "Извлечение не выполнено. Проверьте пароль и свободное место.",
                            "No files transferred. Check the password and free space.",
                        )
                        .to_string()
                    } else {
                        match other {
                            Ok(Err(e)) => e.to_string(),
                            _ => tr("Передача прервана", "Transfer interrupted").into(),
                        }
                    };
                    w.notice(&why);
                    return Err(err(&why));
                }
            };
            if state.stop.load(Ordering::Acquire) {
                return Err(err("Cancelled"));
            }
            let _ = state.ready.set(batch);
        }
        let batch = state.ready.get().ok_or_else(|| err("No files"))?;
        let mut bytes = Vec::new();
        for path in &batch.files {
            let uri = gio::File::for_path(path).uri();
            if bytes.len() + uri.len() + 2 > MAX_URI {
                return Err(err("Too many transfer paths"));
            }
            bytes.extend_from_slice(uri.as_bytes());
            bytes.extend_from_slice(b"\r\n");
        }
        Ok(bytes)
    }
}
type ProgressCell = Arc<std::sync::Mutex<Option<(u64, String)>>>;
struct TransferProgress {
    root: gtk::Box,
    line: gtk::Box,
    tick: Option<glib::SourceId>,
    latest: ProgressCell,
}
impl Drop for TransferProgress {
    fn drop(&mut self) {
        if let Some(id) = self.tick.take() {
            id.remove()
        }
        self.root.remove(&self.line)
    }
}
impl TransferProgress {
    fn new(w: &Window, stop: &Arc<AtomicBool>) -> Self {
        let root = w
            .message
            .parent()
            .and_downcast::<gtk::Box>()
            .expect("notice row belongs to root box");
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let label = super::table::label(tr("Извлечение → файлы…", "Extracting → files…"));
        label.set_hexpand(true);
        line.append(&label);
        let button = gtk::Button::with_label(tr("Отменить передачу", "Cancel transfer"));
        let flag = stop.clone();
        button.connect_clicked(move |b| {
            flag.store(true, Ordering::Release);
            b.set_sensitive(false)
        });
        line.append(&button);
        line.set_visible(false);
        root.insert_child_after(&line, Some(&w.message));
        let latest: ProgressCell = Default::default();
        let state = latest.clone();
        let show = line.clone();
        let tick = glib::timeout_add_local(Duration::from_millis(300), move || {
            show.set_visible(true);
            if let Ok(mut value) = state.lock()
                && let Some((bytes, path)) = value.take()
            {
                label.set_text(&format!(
                    "{} · {} · {}",
                    tr("Извлечение → файлы", "Extracting → files"),
                    super::data::bytes(bytes),
                    path
                ));
            }
            glib::ControlFlow::Continue
        });
        Self {
            root,
            line,
            latest,
            tick: Some(tick),
        }
    }
}
async fn transfer_prompt(
    w: &Window,
    stop: &Arc<AtomicBool>,
) -> Result<zeroize::Zeroizing<String>, glib::Error> {
    let win = gtk::Window::builder()
        .transient_for(w.base())
        .destroy_with_parent(true)
        .modal(true)
        .title(tr("Пароль архива", "Archive password"))
        .default_width(340)
        .build();
    let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
    let entry = gtk::PasswordEntry::new();
    entry.set_activates_default(true);
    entry.update_property(&[gtk::accessible::Property::Label(tr(
        "Пароль для извлечения",
        "Extraction password",
    ))]);
    body.append(&entry);
    let cancel = gtk::Button::with_label(tr("Отмена", "Cancel"));
    let ok = gtk::Button::with_label(tr("Извлечь", "Extract"));
    body.append(&cancel);
    body.append(&ok);
    win.set_child(Some(&body));
    win.set_default_widget(Some(&ok));
    let (tx, rx) = async_channel::bounded(1);
    let t = tx.clone();
    ok.connect_clicked(move |_| {
        let _ = t.try_send(true);
    });
    let t = tx.clone();
    cancel.connect_clicked(move |_| {
        let _ = t.try_send(false);
    });
    win.connect_close_request(move |_| {
        let _ = tx.try_send(false);
        glib::Propagation::Proceed
    });
    win.present();
    entry.grab_focus();
    let yes = futures_lite::future::or(async { rx.recv().await.unwrap_or(false) }, async {
        while !stop.load(Ordering::Acquire) {
            glib::timeout_future(Duration::from_millis(200)).await;
        }
        false
    })
    .await;
    let secret = zeroize::Zeroizing::new(entry.text().to_string());
    entry.set_text("");
    win.close();
    if !yes || secret.is_empty() || secret.len() > 4096 || secret.contains(['\n', '\r', '\0']) {
        Err(err("Password unavailable"))
    } else {
        Ok(secret)
    }
}
fn source(w: &Rc<Window>) {
    let weak = Rc::downgrade(w);
    let source = gtk::DragSource::new();
    source.set_actions(gdk::DragAction::COPY);
    source.set_propagation_phase(gtk::PropagationPhase::Capture);
    source.connect_prepare(move |_, x, y| {
        let w = weak.upgrade()?;
        let idx = w.document.index.borrow().clone()?;
        if idx.directory {
            return None;
        }
        let p = w.table.position_at(x, y)?;
        if w.table.parent_at(p) {
            return None;
        }
        if !w.table.sel.is_selected(p) {
            w.table.sel.select_item(p, true);
        }
        let rows = w.table.selected();
        if rows.is_empty() || rows.len() > MAX_INPUTS {
            return None;
        }
        let ids = actions::ids_for(&w, &rows);
        if ids.is_empty() {
            return None;
        }
        let offer: Offer = glib::Object::new();
        offer.imp().owner.set(Some(&w.win));
        *offer.imp().window.borrow_mut() = Rc::downgrade(&w);
        offer.imp().snapshot.set((w.file()?, idx, rows, ids)).ok()?;
        Some(offer.upcast())
    });
    source.connect_drag_begin(|_, drag| {
        if let Ok(o) = drag.content().downcast::<Offer>()
            && let Some((_, _, rows, _)) = o.imp().snapshot.get()
        {
            let count = gtk::Label::new(Some(&format!(
                "{} · {}",
                tr("Копировать", "Copy"),
                rows.len()
            )));
            count.add_css_class("archive-drag-count");
            gtk::DragIcon::for_drag(drag).set_child(Some(&count));
        }
    });
    let weak = Rc::downgrade(w);
    source.connect_drag_cancel(move |_, drag, _| {
        if let Ok(o) = drag.content().downcast::<Offer>() {
            o.imp().stop.store(true, Ordering::Release)
        }
        if let Some(w) = weak.upgrade() {
            w.notice(tr(
                "Перенос отменён. Можно воспользоваться «Извлечь в…».",
                "Transfer cancelled. You can use Extract To instead.",
            ))
        }
        false
    });
    source.connect_drag_end(move |_, drag, _| {
        if let Ok(o) = drag.content().downcast::<Offer>()
            && !o.imp().stop.load(Ordering::Acquire)
            && (o.imp().ready.get().is_some() || o.imp().busy.get())
        {
            // The receiver should finish only after copying. Additional grace
            // also supports apps which acknowledge receipt before opening URIs.
            let hold = o
                .imp()
                .owner
                .upgrade()
                .and_then(|w| w.application())
                .map(|a| a.hold());
            glib::timeout_add_local_once(Duration::from_secs(120), move || drop((o, hold)));
        }
    });
    w.table.stack.add_controller(source);
}

fn target_dir(w: &Window, x: f64, y: f64) -> String {
    w.table
        .position_at(x, y)
        .and_then(|p| w.table.sel.item(p))
        .map(|o| row(&o))
        .filter(|r| r.folder && !r.is_parent())
        .map(|r| clean(&r.path))
        .unwrap_or_else(|| w.document.nav.borrow().at.clone())
}

fn parse_uris(text: &str) -> Result<Vec<PathBuf>, glib::Error> {
    let mut paths = Vec::new();
    for line in text
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        if paths.len() >= MAX_INPUTS
            || !line.starts_with("file:///")
            || line.contains(['\0', '?', '#'])
        {
            return Err(err("Only local file URIs are accepted"));
        }
        let (p, host) = glib::filename_from_uri(line)?;
        if host.is_some()
            || !p.is_absolute()
            || p.components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            || p.file_name().is_none()
        {
            return Err(err("Expected a local absolute path"));
        }
        paths.push(p);
    }
    if paths.is_empty() {
        return Err(err("No local files"));
    }
    Ok(paths)
}
async fn paths(drop: &gdk::Drop) -> Result<Vec<PathBuf>, glib::Error> {
    let (stream, _) = drop.read_future(&[URI], glib::Priority::DEFAULT).await?;
    let mut buf = Vec::new();
    loop {
        let b = stream
            .read_bytes_future(16384, glib::Priority::DEFAULT)
            .await?;
        if b.is_empty() {
            break;
        }
        if buf.len() + b.len() > MAX_URI {
            return Err(err("URI list exceeds limit"));
        }
        buf.extend_from_slice(&b);
    }
    parse_uris(std::str::from_utf8(&buf).map_err(|_| err("Invalid URI list"))?)
}

/// Always complete the Wayland transaction, including dialog dismissal,
/// a changed document, failure to enqueue or a rejected worker operation.
pub(super) struct Receipt(Option<gdk::Drop>);
impl Receipt {
    pub fn accept(mut self) {
        if let Some(d) = self.0.take() {
            d.finish(gdk::DragAction::COPY)
        }
    }
}
impl Drop for Receipt {
    fn drop(&mut self) {
        if let Some(d) = self.0.take() {
            d.finish(gdk::DragAction::empty())
        }
    }
}
async fn review(
    w: &Window,
    rows: Vec<mosaic_archive::backend::DropConflict>,
) -> Option<Vec<mosaic_archive::backend::DropDecision>> {
    use mosaic_archive::backend::{DropChoice, DropDecision};
    let count = rows.len();
    let mut remaining = None;
    let mut result = Vec::with_capacity(count);
    for (i, row) in rows.iter().enumerate() {
        let action = if let Some(action) = remaining {
            action
        } else {
            let description = format!(
                "{} ({}/{})\n{}: {} · {} B · {}\n{}: {} · {} B · {}",
                tr("Совпадение имени", "Name conflict"),
                i + 1,
                count,
                tr("В архиве", "In archive"),
                row.name,
                row.prior_size,
                row.prior_date,
                tr("Добавляется", "Incoming"),
                row.name,
                row.size,
                row.date
            );
            let dialog = gtk::AlertDialog::builder()
                .message(tr("Файл уже существует", "File already exists"))
                .detail(description)
                .buttons([
                    tr("Отмена", "Cancel"),
                    tr("Пропустить", "Skip"),
                    tr("Переименовать автоматически", "Rename automatically"),
                    tr("Заменить", "Replace"),
                ])
                .default_button(0)
                .cancel_button(0)
                .build();
            let action = match dialog.choose_future(Some(w.base())).await.ok()? {
                1 => DropChoice::Skip,
                2 => DropChoice::Rename,
                3 => DropChoice::Replace,
                _ => return None,
            };
            if i + 1 < count {
                let batch = gtk::Window::builder()
                    .title(tr(
                        "Решение для остальных совпадений",
                        "Remaining conflicts",
                    ))
                    .transient_for(w.base())
                    .destroy_with_parent(true)
                    .modal(true)
                    .default_width(550)
                    .default_height(320)
                    .build();
                let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
                content.append(&gtk::Label::new(Some(tr(
                    "Архив и добавляемые файлы: имя, размер, дата",
                    "Archive and incoming files: name, size, date",
                ))));
                let view = gtk::TextView::builder()
                    .editable(false)
                    .cursor_visible(false)
                    .wrap_mode(gtk::WrapMode::WordChar)
                    .build();
                view.buffer().set_text(
                    &rows[i + 1..]
                        .iter()
                        .map(|r| {
                            format!(
                                "{}\n{}: {} B · {}\n{}: {} B · {}",
                                r.name,
                                tr("В архиве", "In archive"),
                                r.prior_size,
                                r.prior_date,
                                tr("Добавляется", "Incoming"),
                                r.size,
                                r.date
                            )
                        })
                        .collect::<Vec<_>>()
                        .join("\n\n"),
                );
                content.append(
                    &gtk::ScrolledWindow::builder()
                        .vexpand(true)
                        .child(&view)
                        .build(),
                );
                let (tx, rx) = async_channel::bounded(1);
                for (id, text) in [
                    (0, tr("Отмена", "Cancel")),
                    (1, tr("Только этот файл", "Only this file")),
                    (2, tr("Применить ко всем", "Apply to all")),
                ] {
                    let button = gtk::Button::with_label(text);
                    let channel = tx.clone();
                    button.connect_clicked(move |_| {
                        let _ = channel.try_send(id);
                    });
                    content.append(&button);
                }
                batch.set_child(Some(&content));
                batch.connect_close_request(move |_| {
                    let _ = tx.try_send(0);
                    glib::Propagation::Proceed
                });
                batch.present();
                let choice = rx.recv().await.ok()?;
                batch.close();
                match choice {
                    1 => (),
                    2 => remaining = Some(action),
                    _ => return None,
                };
            }
            action
        };
        result.push(DropDecision {
            row: row.clone(),
            action,
        });
    }
    Some(result)
}
fn blank(w: &Rc<Window>, files: Vec<PathBuf>, receipt: Receipt, deferred: bool, create_only: bool) {
    let weak = Rc::downgrade(w);
    let serial = w.document.revision.get();
    let runtime = glib::user_runtime_dir();
    let stop = w.document.cancel.borrow().clone();
    glib::spawn_future_local(async move {
        let result = gio::spawn_blocking(move || -> std::io::Result<_> {
            for p in &files {
                if p.canonicalize()? != *p || !(p.is_file() || p.is_dir()) {
                    return Err(std::io::Error::other(
                        "Only ordinary local files or directories are accepted",
                    ));
                }
            }
            let (temp, files) = if deferred {
                let (t, paths) =
                    mosaic_archive::security::own_drop_inputs(&files, &runtime, &stop)?;
                (Some(t), paths)
            } else {
                (None, files)
            };
            let recognized = !create_only
                && files.len() == 1
                && files[0].is_file()
                && mosaic_archive::backend::inspect(&files[0], None, &stop).is_ok();
            Ok((temp, files, recognized))
        })
        .await;
        let Some(w) = weak.upgrade() else { return };
        if w.document.revision.get() != serial {
            return;
        }
        let (temp, files, recognized) = match result {
            Ok(Ok(result)) => result,
            Ok(Err(e)) => {
                w.notice(&e.to_string());
                return;
            }
            Err(_) => return,
        };
        if recognized {
            let mut src = Source::plain(files[0].clone());
            src.temp = temp;
            w.open(src)
        } else {
            w.app()
                .dialogs
                .create_with_lease(w.base(), files, "", temp.map(Arc::new))
        };
        receipt.accept();
    });
}
struct Hover {
    timer: Option<glib::SourceId>,
    cell: Option<gtk::Widget>,
    path: Option<String>,
}
impl Hover {
    fn clear(&mut self) {
        if let Some(id) = self.timer.take() {
            id.remove()
        }
        if let Some(cell) = self.cell.take() {
            cell.remove_css_class("archive-drop-here")
        }
        self.path.take();
    }
}
#[derive(Default)]
struct Edge {
    timer: RefCell<Option<glib::SourceId>>,
    step: Cell<i32>,
}
impl Edge {
    fn stop(&self) {
        if let Some(id) = self.timer.take() {
            id.remove()
        }
        self.step.set(0);
    }
    fn motion(self: &Rc<Self>, w: &Window, y: f64, hover: &Rc<RefCell<Hover>>) {
        let h = f64::from(w.table.stack.height());
        let step = if y < 24. {
            -12
        } else if y > h - 24. {
            12
        } else {
            0
        };
        if step == 0 {
            self.stop();
            return;
        }
        self.step.set(step);
        if self.timer.borrow().is_some() {
            return;
        }
        let Some(sw) = w
            .table
            .stack
            .visible_child()
            .and_downcast::<gtk::ScrolledWindow>()
        else {
            return;
        };
        let a = sw.vadjustment();
        let state = Rc::downgrade(self);
        let hover = hover.clone();
        let id = glib::timeout_add_local(Duration::from_millis(55), move || {
            let Some(edge) = state.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let before = a.value();
            a.set_value(
                (before + f64::from(edge.step.get()))
                    .clamp(a.lower(), (a.upper() - a.page_size()).max(a.lower())),
            );
            if a.value() != before {
                hover.borrow_mut().clear();
            }
            glib::ControlFlow::Continue
        });
        self.timer.replace(Some(id));
    }
}
pub(super) fn wire(w: &Rc<Window>) {
    source(w);
    let dst = gtk::DropTargetAsync::new(
        Some(gdk::ContentFormats::new(&[URI])),
        gdk::DragAction::COPY,
    );
    let state = Rc::new(RefCell::new(Hover {
        timer: None,
        cell: None,
        path: None,
    }));
    let weak = Rc::downgrade(w);
    let edge = Rc::new(Edge::default());
    let moving = edge.clone();
    let hover = state.clone();
    dst.connect_drag_motion(move |_, drop, x, y| {
        let Some(w) = weak.upgrade() else {
            return gdk::DragAction::empty();
        };
        // Pointer motion must not stat files or query the scheduler. Recheck
        // current permissions and document identity at drop and publication.
        let writable = !w.mutation_busy.get()
            && w.document
                .source
                .borrow()
                .as_ref()
                .is_some_and(|s| s.temp.is_none())
            && w.document
                .index
                .borrow()
                .as_ref()
                .is_some_and(|i| i.update && i.writable_location && !i.directory);
        let blank = w.document.source.borrow().is_none()
            || w.document
                .index
                .borrow()
                .as_ref()
                .is_some_and(|i| i.directory);
        let read_only = !writable
            && !blank
            && !w.mutation_busy.get()
            && !w.document.loading.get()
            && w.document.index.borrow().is_some();
        if (!writable && !blank && !read_only) || !drop.actions().contains(gdk::DragAction::COPY) {
            hover.borrow_mut().clear();
            moving.stop();
            return gdk::DragAction::empty();
        }
        moving.motion(&w, y, &hover);
        let pos = w.table.position_at(x, y);
        let folder = pos
            .and_then(|p| w.table.sel.item(p))
            .map(|o| row(&o))
            .filter(|r| writable && r.folder && !r.is_parent());
        let path = folder.map(|r| clean(&r.path));
        if path != hover.borrow().path {
            hover.borrow_mut().clear();
            if let Some(path) = path {
                let name = format!("archive-row-{}", pos.unwrap());
                let mut cell = w.table.stack.pick(x, y, gtk::PickFlags::DEFAULT);
                while let Some(c) = cell.as_ref() {
                    if c.widget_name() == name {
                        break;
                    }
                    cell = c.parent();
                }
                if let Some(c) = &cell {
                    c.add_css_class("archive-drop-here");
                }
                let state = hover.clone();
                let weak = Rc::downgrade(&w);
                let next = path.clone();
                let id = glib::timeout_add_local_once(Duration::from_millis(600), move || {
                    {
                        let mut h = state.borrow_mut();
                        h.timer.take();
                        h.clear();
                    }
                    if let Some(w) = weak.upgrade() {
                        w.go(next);
                    }
                });
                *hover.borrow_mut() = Hover {
                    timer: Some(id),
                    cell,
                    path: Some(path),
                };
            }
        }
        gdk::DragAction::COPY
    });
    let hover = state.clone();
    let leaving = edge.clone();
    dst.connect_drag_leave(move |_, _| {
        hover.borrow_mut().clear();
        leaving.stop()
    });
    let weak = Rc::downgrade(w);
    dst.connect_drop(move |_, drop, x, y| {
        state.borrow_mut().clear();edge.stop();
        let Some(w) = weak.upgrade() else {
            return false;
        };
        let prefix = target_dir(&w, x, y);
        let snapshot = actions::identity(&w);
        let blank_target = w.document.source.borrow().is_none()
            || w.document
                .index
                .borrow()
                .as_ref()
                .is_some_and(|i| i.directory);
        let read_only=snapshot.is_none() && !blank_target && !w.mutation_busy.get() && !w.document.loading.get() && w.document.index.borrow().is_some();
        if snapshot.is_none() && !blank_target && !read_only {return false;}
        let receipt = Receipt(Some(drop.clone()));
        let local = drop
            .drag()
            .and_then(|d| d.content().downcast::<Offer>().ok());
        if let (Some(s), Some(o)) = (snapshot.as_ref(), local.as_ref())
            && let Some((src, idx, rows, _)) = o.imp().snapshot.get()
            && idx.fingerprint == s.2.fingerprint
            && src == &s.1
        {
            let roots = rows.iter().map(|r| clean(&r.path)).collect::<Vec<_>>();
            if roots
                .iter()
                .any(|r| prefix == *r || prefix.strip_prefix(r).is_some_and(|s| s.starts_with('/')))
            {
                w.notice(tr(
                    "Нельзя перенести папку в неё саму.",
                    "A folder cannot be dropped into itself.",
                ));
                return true;
            }
            let dlg = gtk::AlertDialog::builder()
                .message(tr("Перенос внутри архива", "Transfer within archive"))
                .detail(format!("{} → /{}", roots.len(), prefix))
                .buttons([
                    tr("Отмена", "Cancel"),
                    tr("Копировать", "Copy"),
                    tr("Переместить", "Move"),
                ])
                .cancel_button(0)
                .default_button(0)
                .build();
            let s = s.clone();
            glib::spawn_future_local(async move {
                if let Ok(button @ (1 | 2)) = dlg.choose_future(Some(w.base())).await {
                    actions::update_drop(
                        &w,
                        s,
                        mosaic_archive::backend::Change::Relocate {
                            roots,
                            prefix,
                            move_entries: button == 2,
                        },
                        Some(receipt),
                    );
                }
            });
            return true;
        }
        let drop = drop.clone();
        let before = w.document.revision.get();
        glib::spawn_future_local(async move {
            let deadline = if drop.formats().contain_mime_type(MARKER) {
                1800
            } else {
                30
            };
            let paths = futures_lite::future::or(paths(&drop), async {
                glib::timeout_future(Duration::from_secs(deadline)).await;
                Err(err("Transfer timed out"))
            })
            .await;
            let files = match paths {
                Ok(f) => f,
                Err(e) => {
                    w.notice(e.message());
                    return;
                }
            };
            if w.document.revision.get() != before {
                return;
            }
            if let Some(s) = snapshot {
                let path=s.1.clone();let incoming=files.clone();let dst=prefix.clone();let stop=w.document.cancel.borrow().clone();
                let (rows,manifest)=match gio::spawn_blocking(move|| mosaic_archive::backend::drop_plan(&path,&incoming,&dst,&stop)).await {
                    Ok(Ok(rows))=>rows,Ok(Err(e))=>{w.notice(&e.to_string());return},Err(_)=>return,
                };
                if w.document.revision.get()!=before {return}
                let Some(decisions)=review(&w,rows).await else{return};
                let dlg = gtk::AlertDialog::builder()
                    .message(tr("Добавить в архив?", "Add to archive?"))
                    .detail(format!(
                        "{}: {}\n{}: /{}\n{}",
                        tr("Источники", "Sources"),
                        files.len(),
                        tr("Папка в архиве", "Archive folder"),
                        prefix,
                        tr(
                            "Будут применены только согласованные изменения. Исходные файлы сохраняются.",
                            "Only the reviewed changes will be applied. Source files are kept."
                        )
                    ))
                    .buttons([tr("Отмена", "Cancel"), tr("Добавить новые", "Add new")])
                    .cancel_button(0)
                    .default_button(0)
                    .build();
                if dlg.choose_future(Some(w.base())).await == Ok(1) {
                    actions::update_drop(
                        &w,
                        s,
                        mosaic_archive::backend::Change::AddAt {
                            sources: files,
                            prefix,
                            decisions,manifest,
                        },
                        Some(receipt),
                    );
                }
            } else {
                if read_only {
                    let ask=gtk::AlertDialog::builder().message(tr("Этот архив доступен только для чтения","This archive is read-only")).detail(tr("Создать отдельный архив из перетащенных файлов? Исходный архив не изменится.","Create a separate archive with the dropped files? The original archive will not change.")).buttons([tr("Отмена","Cancel"),tr("Новый архив…","New archive…")]).default_button(0).cancel_button(0).build();
                    if ask.choose_future(Some(w.base())).await!=Ok(1) {return;}
                }
                blank(&w, files, receipt, drop.formats().contain_mime_type(MARKER),read_only)
            }
        });
        true
    });
    w.table.stack.add_controller(dst);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn uri_batch_is_all_or_nothing() {
        let files = parse_uris("# comment\r\nfile:///tmp/a%20b\r\nfile:///tmp/%D1%8F\r\n").unwrap();
        assert_eq!(
            files,
            vec![PathBuf::from("/tmp/a b"), PathBuf::from("/tmp/я")]
        );
        for bad in [
            "smb://server/file",
            "file://remote/file",
            "file:///tmp/x?query",
            "file:///tmp/x#frag",
            "file:///tmp/%00",
            "file:///tmp/%2e%2e/f",
            "file:///",
        ] {
            assert!(
                parse_uris(&format!("file:///tmp/first\r\n{bad}")).is_err(),
                "{bad}"
            );
        }
        assert!(parse_uris(&"file:///tmp/f\n".repeat(MAX_INPUTS + 1)).is_err());
    }
}
