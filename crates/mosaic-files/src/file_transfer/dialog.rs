//! One operation session for Files and Desktop: GTK stays on its main context,
//! metadata, enumeration, copy and *all* conflict decisions run through one worker.
use super::ObjectType;
use super::*;
use gtk::{glib, prelude::*};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant, UNIX_EPOCH},
};

#[derive(Default)]
pub struct Report {
    pub completed: HashSet<PathBuf>,
    pub errors: usize,
    pub first_error: Option<TransferError>,
    pub changed: bool,
    pub cancelled: bool,
    pub metadata_warning: bool,
}
impl Report {
    fn fail(&mut self, e: TransferError) {
        self.errors += 1;
        self.first_error.get_or_insert(e);
    }
}
#[derive(Default)]
struct Progress {
    index: usize,
    total: usize,
    bytes: u64,
    total_bytes: u64,
    current: PathBuf,
    measuring: bool,
    unknown: bool,
}
#[derive(Default)]
struct Control {
    state: Mutex<Progress>,
    cancel: AtomicBool,
    pause: AtomicBool,
}
type Choice = (ConflictPolicy, bool);
enum Message {
    Ask(Box<Conflict>, mpsc::Sender<Choice>),
    Finished(Report),
}
struct Worker {
    ctl: Arc<Control>,
    tx: mpsc::Sender<Message>,
    rules: HashMap<(ObjectType, ObjectType), ConflictPolicy>,
    changed: bool,
    warning: bool,
}
impl Observer for Worker {
    fn decide(&mut self, c: &Conflict) -> ConflictPolicy {
        let key = (c.incoming.ty, c.existing.ty);
        if let Some(policy) = self.rules.get(&key) {
            return policy.clone();
        }
        let (answer, rx) = mpsc::channel();
        if self
            .tx
            .send(Message::Ask(Box::new(c.clone()), answer))
            .is_err()
        {
            return ConflictPolicy::Cancel;
        }
        loop {
            if self.ctl.cancel.load(Ordering::Acquire) {
                return ConflictPolicy::Cancel;
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok((choice, all)) => {
                    if all
                        && !matches!(
                            choice,
                            ConflictPolicy::Rename(_)
                                | ConflictPolicy::Ask
                                | ConflictPolicy::Cancel
                        )
                    {
                        self.rules.insert(key, choice.clone());
                    }
                    return choice;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return ConflictPolicy::Cancel,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
    fn checkpoint(&mut self) -> Result<()> {
        loop {
            if self.ctl.cancel.load(Ordering::Acquire) {
                return Err(TransferError::Cancelled);
            }
            if !self.ctl.pause.load(Ordering::Acquire) {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(60));
        }
    }
    fn begin_entry(&mut self, p: &Path) {
        self.ctl.state.lock().unwrap().current = p.to_owned();
    }
    fn bytes(&mut self, n: u64) {
        let mut s = self.ctl.state.lock().unwrap();
        s.bytes = s.bytes.saturating_add(n);
    }
    fn metadata_warning(&mut self) {
        self.warning = true;
    }
    fn published(&mut self, _: &Path) {
        self.changed = true;
    }
}
fn perform(batch: Batch, dest: &Path, w: &mut Worker, guard: Option<&DropDirectory>) -> Report {
    let mut report = Report::default();
    let mut sizes = Vec::new();
    for p in &batch.sources {
        w.begin_entry(p);
        let size = staged::measure(p, w);
        if matches!(size, Err(TransferError::Cancelled)) {
            report.cancelled = true;
            return report;
        }
        let mut s = w.ctl.state.lock().unwrap();
        if let Ok((_, n)) = size {
            sizes.push(n);
            s.total_bytes = s.total_bytes.saturating_add(n);
        } else {
            sizes.push(0);
            s.unknown = true;
        }
    }
    w.ctl.state.lock().unwrap().measuring = false;
    for (i, p) in batch.sources.iter().enumerate() {
        let start = {
            let mut s = w.ctl.state.lock().unwrap();
            s.index = i + 1;
            s.bytes
        };
        match transfer_checked(p, dest, batch.kind, w, guard) {
            Ok(Outcome::Published(_) | Outcome::PublishedWithMetadataWarning(_)) => {
                report.completed.insert(p.clone());
                let mut s = w.ctl.state.lock().unwrap();
                s.bytes = s.bytes.max(start.saturating_add(sizes[i]));
            }
            Ok(Outcome::Skipped) => {}
            Err(TransferError::Cancelled) => {
                report.cancelled = true;
                break;
            }
            Err(e) => report.fail(e),
        }
    }
    report.changed = w.changed;
    report.metadata_warning = w.warning;
    report
}
fn kind(ty: ObjectType) -> (&'static str, &'static str) {
    match ty {
        ObjectType::File => (tr("Файл"), "text-x-generic-symbolic"),
        ObjectType::Directory => (tr("Папка"), "folder-symbolic"),
        ObjectType::Link => (tr("Символическая ссылка"), "emblem-symbolic-link-symbolic"),
        ObjectType::Other => (tr("Другой объект"), "dialog-question-symbolic"),
    }
}
fn date(t: Option<SystemTime>) -> String {
    t.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .and_then(|ts| glib::DateTime::from_unix_local(ts).ok())
        .and_then(|dt| dt.format("%Y-%m-%d %H:%M:%S").ok())
        .map_or_else(|| tr("Неизвестно").into(), |s| s.to_string())
}
fn panel(title: &str, p: &Path, s: &Snapshot) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 4);
    b.set_hexpand(true);
    let (ty, icon) = kind(s.ty);
    let heading = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    heading.append(&gtk::Image::from_icon_name(icon));
    let label = gtk::Label::new(Some(title));
    label.add_css_class("heading");
    heading.append(&label);
    b.append(&heading);
    let path = gtk::Label::new(Some(&p.to_string_lossy()));
    path.set_selectable(true);
    path.set_xalign(0.0);
    path.set_wrap(true);
    path.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    path.set_max_width_chars(32);
    b.append(&path);
    let bytes = if s.ty == ObjectType::Directory {
        tr("Размер содержимого не подсчитан").to_owned()
    } else {
        format!("{} {}", s.size, tr("байт"))
    };
    let text = gtk::Label::new(Some(&format!(
        "{ty} · {bytes}\n{}: {}",
        tr("Изменён"),
        date(s.modified)
    )));
    text.set_xalign(0.);
    text.set_wrap(true);
    b.append(&text);
    b
}
fn padded(b: &gtk::Box) {
    b.set_margin_top(12);
    b.set_margin_bottom(12);
    b.set_margin_start(14);
    b.set_margin_end(14);
    b.set_spacing(10);
}
#[allow(deprecated)] // Native GTK response future and accessible actions; no nested GTK main loop.
async fn choose(parent: &gtk::Window, c: &Conflict) -> Choice {
    let dlg = gtk::Dialog::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .title(tr("Объект с таким именем уже существует"))
        .default_width(530)
        .build();
    let content = dlg.content_area();
    padded(&content);
    let title = gtk::Label::new(
        c.source
            .file_name()
            .map(glib::filename_display_name)
            .as_deref(),
    );
    title.add_css_class("title-3");
    title.set_xalign(0.);
    title.set_wrap(true);
    title.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    content.append(&title);
    let compare = gtk::FlowBox::new();
    compare.set_selection_mode(gtk::SelectionMode::None);
    compare.set_homogeneous(true);
    compare.set_min_children_per_line(1);
    compare.set_max_children_per_line(2);
    compare.set_column_spacing(12);
    compare.set_row_spacing(8);
    compare.insert(&panel(tr("Исходный объект"), &c.source, &c.incoming), -1);
    compare.insert(
        &panel(tr("Существующий объект"), &c.target, &c.existing),
        -1,
    );
    content.append(&compare);
    let mut options = vec![
        (tr("Пропустить"), ConflictPolicy::Skip),
        (tr("Сохранить оба"), ConflictPolicy::KeepBoth),
        (tr("Переименовать"), ConflictPolicy::Rename(OsString::new())),
    ];
    if c.incoming.ty == ObjectType::Directory
        && c.existing.ty == ObjectType::Directory
        && !c.incoming.same_id(&c.existing)
    {
        options.push((
            tr("Объединить содержимое"),
            ConflictPolicy::MergeDirectories,
        ));
    } else if matches!(c.incoming.ty, ObjectType::File | ObjectType::Link)
        && matches!(c.existing.ty, ObjectType::File | ObjectType::Link)
        && !c.incoming.same_id(&c.existing)
    {
        options.extend([
            (tr("Заменить"), ConflictPolicy::Replace),
            (tr("Заменить, если новее"), ConflictPolicy::ReplaceIfNewer),
            (
                tr("Заменить, если размер отличается"),
                ConflictPolicy::ReplaceIfSizeDiffers,
            ),
        ]);
    }
    let names = options.iter().map(|(s, _)| *s).collect::<Vec<_>>();
    let list = gtk::DropDown::from_strings(&names);
    let lbl = gtk::Label::new(Some(tr("Действие")));
    lbl.set_xalign(0.);
    lbl.set_mnemonic_widget(Some(&list));
    content.append(&lbl);
    content.append(&list);
    let rename = gtk::Entry::builder()
        .placeholder_text(tr("Новое имя"))
        .build();
    rename.set_visible(false);
    content.append(&rename);
    let all = gtk::CheckButton::with_label(tr("Применить ко всем аналогичным конфликтам"));
    content.append(&all);
    let cancel = dlg.add_button(tr("Отмена"), gtk::ResponseType::Cancel);
    dlg.add_button(tr("Применить"), gtk::ResponseType::Accept);
    dlg.set_default_response(gtk::ResponseType::Cancel);
    cancel.grab_focus();
    let name = rename.clone();
    let many = all.clone();
    let weak = dlg.downgrade();
    list.connect_selected_notify(move |l| {
        let renaming = l.selected() == 2;
        name.set_visible(renaming);
        many.set_sensitive(!renaming);
        if let Some(dlg) = weak.upgrade() {
            dlg.set_response_sensitive(
                gtk::ResponseType::Accept,
                !renaming || checked_name(OsStr::new(name.text().as_str())),
            );
        }
        if renaming {
            name.grab_focus();
        }
    });
    let weak = dlg.downgrade();
    rename.connect_changed(move |e| {
        if let Some(dlg) = weak.upgrade() {
            dlg.set_response_sensitive(
                gtk::ResponseType::Accept,
                checked_name(OsStr::new(e.text().as_str())),
            );
        }
    });
    let weak = dlg.downgrade();
    let closed = parent.connect_destroy(move |_| {
        if let Some(dlg) = weak.upgrade() {
            dlg.response(gtk::ResponseType::Cancel);
        }
    });
    let accepted = dlg.run_future().await == gtk::ResponseType::Accept;
    parent.disconnect(closed);
    dlg.close();
    if !accepted {
        return (ConflictPolicy::Cancel, false);
    }
    let choice = options
        .get(list.selected() as usize)
        .map(|p| p.1.clone())
        .unwrap_or(ConflictPolicy::Cancel);
    if matches!(choice, ConflictPolicy::Rename(_)) {
        (ConflictPolicy::Rename(rename.text().as_str().into()), false)
    } else {
        (choice, all.is_active())
    }
}

pub async fn run(parent: &gtk::Window, batch: Batch, destination: PathBuf) -> Report {
    run_checked(parent, batch, destination, None).await
}

pub async fn run_checked(
    parent: &gtk::Window,
    batch: Batch,
    destination: PathBuf,
    guard: Option<DropDirectory>,
) -> Report {
    let ctl = Arc::new(Control::default());
    {
        let mut s = ctl.state.lock().unwrap();
        s.total = batch.sources.len();
        s.measuring = true;
    }
    let (tx, rx) = mpsc::channel();
    let mut w = Worker {
        ctl: ctl.clone(),
        tx,
        rules: HashMap::new(),
        changed: false,
        warning: false,
    };
    if let Err(e) = std::thread::Builder::new()
        .name("mosaic-transfer".into())
        .spawn(move || {
            let r = perform(batch, &destination, &mut w, guard.as_ref());
            let _ = w.tx.send(Message::Finished(r));
        })
    {
        let mut r = Report::default();
        r.fail(e.into());
        return r;
    }
    let win = gtk::Window::builder()
        .title(tr("Файловая операция"))
        .transient_for(parent)
        .destroy_with_parent(true)
        .default_width(420)
        .build();
    let b = gtk::Box::new(gtk::Orientation::Vertical, 8);
    padded(&b);
    let label = gtk::Label::new(None);
    label.set_xalign(0.);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_max_width_chars(46);
    let bar = gtk::ProgressBar::new();
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let pause = gtk::ToggleButton::with_label(tr("Пауза"));
    let cancel = gtk::Button::with_label(tr("Отмена"));
    actions.append(&pause);
    actions.append(&cancel);
    b.append(&label);
    b.append(&bar);
    b.append(&actions);
    win.set_child(Some(&b));
    let c = ctl.clone();
    pause.connect_toggled(move |p| {
        c.pause.store(p.is_active(), Ordering::Release);
        p.set_label(if p.is_active() {
            tr("Продолжить")
        } else {
            tr("Пауза")
        });
    });
    let c = ctl.clone();
    cancel.connect_clicked(move |_| c.cancel.store(true, Ordering::Release));
    let c = ctl.clone();
    win.connect_close_request(move |_| {
        c.cancel.store(true, Ordering::Release);
        glib::Propagation::Proceed
    });
    let c = ctl.clone();
    let parent_watch = parent.connect_destroy(move |_| c.cancel.store(true, Ordering::Release));
    let start = Instant::now();
    let mut presented = false;
    let report = loop {
        match rx.try_recv() {
            Ok(Message::Ask(info, reply)) => {
                if ctl.cancel.load(Ordering::Acquire) {
                    let _ = reply.send((ConflictPolicy::Cancel, false));
                } else {
                    let ans = choose(if presented { &win } else { parent }, &info).await;
                    let _ = reply.send(ans);
                }
            }
            Ok(Message::Finished(r)) => break r,
            Err(mpsc::TryRecvError::Disconnected) => {
                let mut r = Report::default();
                r.fail(io::Error::other(tr("Фоновая операция завершилась ошибкой")).into());
                break r;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
        let elapsed = start.elapsed();
        if elapsed >= Duration::from_millis(350) && !ctl.cancel.load(Ordering::Acquire) {
            let s = ctl.state.lock().unwrap();
            let rate = (s.bytes as f64 / elapsed.as_secs_f64().max(0.001)) as u64;
            let name = s
                .current
                .file_name()
                .map(glib::filename_display_name)
                .unwrap_or_default();
            if s.measuring {
                label.set_text(&format!("{}\n{}", tr("Подсчёт объектов"), name));
                bar.pulse();
            } else {
                let eta = if !s.unknown && rate > 0 && !ctl.pause.load(Ordering::Acquire) {
                    format!(
                        "{} {}",
                        s.total_bytes.saturating_sub(s.bytes) / rate,
                        tr("с")
                    )
                } else {
                    tr("Неизвестно").to_owned()
                };
                let total = if s.unknown {
                    tr("Неизвестно").to_owned()
                } else {
                    glib::format_size(s.total_bytes).to_string()
                };
                label.set_text(&format!(
                    "{} {} / {} · {}\n{} / {} · {}/{} · {}: {}",
                    tr("Объект"),
                    s.index,
                    s.total,
                    name,
                    glib::format_size(s.bytes),
                    total,
                    glib::format_size(rate),
                    tr("с"),
                    tr("Осталось"),
                    eta
                ));
                if !s.unknown && s.total_bytes > 0 {
                    bar.set_fraction((s.bytes as f64 / s.total_bytes as f64).clamp(0., 1.));
                } else {
                    bar.pulse();
                }
            }
            if !presented {
                win.present();
                presented = true;
            }
        }
        glib::timeout_future(Duration::from_millis(65)).await;
    };
    parent.disconnect(parent_watch);
    win.close();
    if report.metadata_warning {
        gtk::AlertDialog::builder().message(tr("Содержимое скопировано"))
            .detail(tr("Владелец, режим или дополнительные атрибуты копии отличаются от источника. Источник сохранён."))
            .buttons([tr("Закрыть")]).default_button(0).cancel_button(0).build().show(Some(parent));
    }
    report
}

#[cfg(test)]
mod drop_tests {
    use super::*;
    fn guarded_run(sources: Vec<PathBuf>, path: &Path, guard: &DropDirectory) -> Report {
        let (tx, _rx) = mpsc::channel();
        let mut w = Worker {
            ctl: Default::default(),
            tx,
            rules: Default::default(),
            changed: false,
            warning: false,
        };
        w.rules
            .insert((ObjectType::File, ObjectType::File), ConflictPolicy::Cancel);
        perform(
            Batch {
                sources,
                kind: Kind::Copy,
            },
            path,
            &mut w,
            Some(guard),
        )
    }
    #[test]
    fn foreign_copy_preserves_staging_and_nested_unicode_bytes_and_empty_directories() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("стадия");
        let target = root.path().join("приёмник");
        let folder = source.join("архив ①");
        let nested = folder.join("ещё");
        fs::create_dir_all(nested.join("пусто")).unwrap();
        fs::create_dir(&target).unwrap();
        let guard = DropDirectory::capture(&target).unwrap();
        let mut batch = vec![folder.clone()];
        for i in 0..100u16 {
            let item = source.join(format!("файл {i}.bin"));
            fs::write(&item, [0, i as u8, 0xff]).unwrap();
            batch.push(item);
        }
        let leaf = nested.join("кириллица 🎵.bin");
        fs::write(&leaf, [0xff, 0, 0x82, 0x3f]).unwrap();
        let result = guarded_run(batch.clone(), &target, &guard);
        assert!(result.errors == 0 && !result.cancelled && result.changed);
        assert_eq!(result.completed.len(), batch.len());
        for item in &batch[1..] {
            assert_eq!(
                fs::read(item).unwrap(),
                fs::read(target.join(item.file_name().unwrap())).unwrap()
            );
        }
        assert_eq!(
            fs::read(&leaf).unwrap(),
            fs::read(target.join(leaf.strip_prefix(&source).unwrap())).unwrap()
        );
        assert!(target.join("архив ①/ещё/пусто").is_dir());
        assert!(nested.join("пусто").is_dir());
    }
    #[test]
    fn foreign_drop_conflict_cancel_or_changed_destination_never_reports_success() {
        let root = tempfile::tempdir().unwrap();
        let src = root.path().join("тест");
        let target = root.path().join("target");
        fs::create_dir(&target).unwrap();
        let guard = DropDirectory::capture(&target).unwrap();
        fs::write(&src, b"source").unwrap();
        fs::write(target.join("тест"), b"keep original").unwrap();
        let report = guarded_run(vec![src.clone()], &target, &guard);
        assert!(report.cancelled && !report.changed && report.completed.is_empty());
        assert_eq!(fs::read(target.join("тест")).unwrap(), b"keep original");
        fs::rename(&target, root.path().join("old")).unwrap();
        fs::create_dir(&target).unwrap();
        let report = guarded_run(vec![src.clone()], &target, &guard);
        assert_eq!(report.errors, 1);
        assert!(report.completed.is_empty() && !report.changed);
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
        assert_eq!(fs::read(src).unwrap(), b"source");
    }
}
