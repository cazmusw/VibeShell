pub(super) use super::transfer::transfer;
use super::{
    commands, customize,
    data::{Index, Item, Source, clean},
    shell::{Tab, Window},
    tr,
};
use gtk::{gio, glib, prelude::*};
use mosaic_archive::backend::{
    AddMode, Availability, Change, FormatOperation, opened_availability,
};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};
pub fn wire(w: &Rc<Window>) {
    for c in commands::COMMANDS {
        let weak = Rc::downgrade(w);
        let id = c.0;
        let a = gio::SimpleAction::new(id, None);
        a.connect_activate(move |_, _| {
            if let Some(w) = weak.upgrade() {
                run(&w, id)
            }
        });
        w.win.add_action(&a);
    }
}
fn supports(ix: &Index, op: FormatOperation) -> bool {
    !ix.directory && opened_availability(&ix.format, ix.update, op) == Availability::Available
}
pub(super) fn write_in_flight(path: &Path, jobs: &[mosaic_archive::scheduler::Job]) -> bool {
    use mosaic_archive::scheduler::Kind;
    jobs.iter().any(|j| {
        j.status.active()
            && matches!(
                j.kind,
                Kind::Create | Kind::Convert | Kind::Repair | Kind::Update
            )
            && j.archive_path.as_deref().is_none_or(|p| p == path)
    })
}
pub fn sensitivity(w: &Window, t: &Tab, ix: Option<&Index>, rows: &[Arc<Item>]) {
    let archive = ix.is_some_and(|i| !i.directory);
    let temporary = t.source.borrow().as_ref().is_none_or(|s| s.temp.is_some());
    let writable = ix.is_some_and(|i| {
        super::classic::source_can_change(
            supports(i, FormatOperation::Update),
            i.writable_location,
            temporary,
            w.mutation_busy.get(),
        )
    });
    let reason = if temporary {
        tr(
            "Временная копия доступна только для чтения",
            "Temporary copies are read-only",
        )
    } else if w.mutation_busy.get() {
        tr(
            "Дождитесь завершения записи архива",
            "Wait for the archive write to finish",
        )
    } else if ix.is_some_and(|i| !i.writable_location) {
        tr(
            "Нет права записи в файл или каталог",
            "The file or its directory is not writable",
        )
    } else {
        tr(
            "Только чтение. Чтобы изменить файлы, конвертируйте их в отдельную копию ZIP.",
            "Read-only. To edit the files, convert them to a separate ZIP copy.",
        )
    };
    let named = t.source.borrow().is_some();
    let single = rows.len() == 1 && !rows[0].folder;
    let parent_only = rows.is_empty() && w.table.parent_selected();
    let path = t.source.borrow().as_ref().is_some_and(|s| s.temp.is_none());
    let can_back = t.nav.borrow().can_back();
    let can_fwd = t.nav.borrow().can_next();
    for c in commands::COMMANDS {
        let (ok, reason) = match c.0 {
            "add" => (
                writable || !archive && (!named || ix.is_some_and(|i| i.directory)),
                reason,
            ),
            "antivirus" => (
                false,
                tr(
                    "Обработчик антивирусной проверки не настроен",
                    "No virus scanner is configured",
                ),
            ),
            "sfx" => (
                false,
                tr(
                    "Поставляемый архивный движок не поддерживает создание SFX",
                    "The packaged archive engine cannot create SFX archives",
                ),
            ),
            "comment" => (
                writable && ix.is_some_and(|i| supports(i, FormatOperation::Comment)),
                tr(
                    "Для изменения комментария нужен обычный редактируемый ZIP",
                    "Changing a comment requires an editable ZIP archive",
                ),
            ),
            "paste" | "mkdir" | "sync" => (
                writable,
                tr(
                    "Требуется редактируемый архив",
                    "Requires a writable archive",
                ),
            ),
            "remove" => (
                writable && !rows.is_empty(),
                tr(
                    "Выберите записи в редактируемом архиве",
                    "Select entries in a writable archive",
                ),
            ),
            "rename" => (
                writable && single && rows[0].id.is_some(),
                tr(
                    "Выберите один файл в редактируемом архиве",
                    "Select one file in a writable archive",
                ),
            ),
            "drag-copy" => (
                archive
                    && single
                    && rows[0].kind == "file"
                    && rows[0].encrypted != Some(true)
                    && rows[0].size.is_some_and(|s| s <= 32 * 1024 * 1024),
                tr(
                    "Выберите один незашифрованный обычный файл до 32 МиБ",
                    "Select one unencrypted regular member of known size up to 32 MiB",
                ),
            ),
            "preview" | "open-default" | "copy-member" => (
                archive && single,
                tr("Выберите один файл архива", "Select one archived file"),
            ),
            "extract" => (
                ix.is_some_and(|i| supports(i, FormatOperation::Extract)) && !parent_only,
                tr(
                    "Выберите файлы архива, а не переход вверх",
                    "Select archive files, not the parent location",
                ),
            ),
            "paged" => (
                named && !ix.is_some_and(|i| i.directory),
                tr("Откройте архив", "Open an archive"),
            ),
            "test" => (
                ix.is_some_and(|i| supports(i, FormatOperation::Test)),
                tr(
                    "Нет доступного архивного движка или архива",
                    "No available archive engine or archive",
                ),
            ),
            "advanced" | "convert" | "compare" | "checksum" => (
                archive,
                tr("Сначала откройте архив", "Open an archive first"),
            ),
            "repair" => (
                named
                    && !temporary
                    && !w.mutation_busy.get()
                    && ix.map_or(!t.loading.get() && !t.error.borrow().is_empty(), |i| {
                        supports(i, FormatOperation::Repair)
                    }),
                tr(
                    "Нужен ZIP или одиночный RAR с отдельно подключённым RARLAB CLI",
                    "Requires a ZIP, or a single RAR with the optional RARLAB CLI",
                ),
            ),
            "info" => (
                named && !ix.is_some_and(|i| i.directory),
                tr(
                    "Откройте архив для просмотра сведений",
                    "Open an archive to view information",
                ),
            ),
            "unlock" | "refresh" | "copy-address" => {
                (named, tr("Нет открытого расположения", "No location open"))
            }
            "bookmark" => (
                named && path,
                tr(
                    "Временные копии нельзя сохранить в избранном",
                    "Temporary archives cannot be bookmarked",
                ),
            ),
            "copy" | "copy-paths" => (!rows.is_empty(), tr("Нет выделения", "Nothing selected")),
            "root" => (
                !t.nav.borrow().at.is_empty(),
                tr("Уже в корне", "Already at root"),
            ),
            "up" => (
                w.can_up(),
                tr("Нет родительского каталога", "No parent location"),
            ),
            "back" => (can_back, tr("Нет предыдущего пути", "No previous path")),
            "forward" => (can_fwd, tr("Нет следующего пути", "No next path")),
            _ => (true, ""),
        };
        if let Some(a) = w.win.lookup_action(c.0).and_downcast::<gio::SimpleAction>() {
            a.set_enabled(ok);
        }
        let mut widget = w.toolbar.first_child();
        while let Some(v) = widget {
            widget = v.next_sibling();
            if let Some(b) = v.downcast_ref::<gtk::Button>()
                && b.action_name().as_deref() == Some(&format!("win.{}", c.0))
            {
                let hint = if ok { commands::title(c.0) } else { reason };
                b.set_tooltip_text(Some(hint));
                b.update_property(&[gtk::accessible::Property::Description(if ok {
                    ""
                } else {
                    hint
                })]);
            }
        }
    }
}
pub fn tool(w: &Rc<Window>, key: &str, member: Option<PathBuf>) {
    let t = w.current();
    let src = t
        .as_ref()
        .and_then(|t| {
            t.source
                .borrow()
                .as_ref()
                .map(|s| (s.file.clone(), s.depth, s.label.clone()))
        })
        .unwrap_or_default();
    if let Some(m) = &member
        && t.as_ref()
            .and_then(|t| t.index.borrow().clone())
            .is_some_and(|ix| {
                ix.items
                    .iter()
                    .filter(|r| Path::new(&r.path) == m)
                    .take(2)
                    .count()
                    > 1
            })
    {
        w.notice(tr(
            "У нескольких записей одинаковый путь. Выберите извлечение по идентификатору.",
            "Several entries share this name. Extract the selected entry by ID instead.",
        ));
        return;
    }
    let parent_tab = t.as_ref().map(Rc::downgrade);
    let parent_route = t.as_ref().and_then(|t| t.nav.borrow().route());
    let weak = Rc::downgrade(w);
    let depth = src.1;
    let base = src.2;
    mosaic_archive::tools_ui::show(
        w.base(),
        &src.0,
        member.as_deref(),
        key,
        depth,
        move |tmp, file, label| {
            if let Some(w) = weak.upgrade() {
                w.open(Source {
                    nested_name: Some(
                        Path::new(&label)
                            .file_name()
                            .unwrap_or(label.as_ref())
                            .to_string_lossy()
                            .into(),
                    ),
                    file,
                    label: format!("{base} › {label}"),
                    depth: depth + 1,
                    temp: Some(tmp),
                    parent_tab: parent_tab.clone(),
                    parent_route: parent_route.clone(),
                });
            }
        },
    );
}
fn selected_ids(w: &Window) -> Vec<u64> {
    ids_for(w, &w.table.selected())
}
pub(super) fn ids_for(w: &Window, sel: &[Arc<Item>]) -> Vec<u64> {
    let Some(ix) = w.current().and_then(|t| t.index.borrow().clone()) else {
        return vec![];
    };
    let mut ids = std::collections::BTreeSet::new();
    let folders = sel
        .iter()
        .filter(|e| e.folder)
        .map(|e| clean(&e.path))
        .collect::<std::collections::HashSet<_>>();
    for i in sel {
        ids.extend(i.id)
    }
    if !folders.is_empty() {
        for e in &ix.items {
            if let Some(id) = e.id {
                let key = clean(&e.path);
                let mut p = key.as_str();
                while let Some((parent, _)) = p.rsplit_once('/') {
                    if folders.contains(parent) {
                        ids.insert(id);
                        break;
                    }
                    p = parent;
                }
            }
        }
    }
    ids.into_iter().collect()
}
pub fn picks(w: &Rc<Window>, folder: bool, done: impl FnOnce(&Rc<Window>, Vec<PathBuf>) + 'static) {
    let win = w.win.clone();
    let weak = Rc::downgrade(w);
    glib::spawn_future_local(async move {
        let dialog = gtk::FileDialog::new();
        let paths = if folder {
            dialog
                .select_folder_future(Some(&win))
                .await
                .map(|f| f.path().into_iter().collect())
        } else {
            dialog.open_multiple_future(Some(&win)).await.map(|m| {
                m.iter::<gio::File>()
                    .flatten()
                    .filter_map(|f| f.path())
                    .collect::<Vec<_>>()
            })
        };
        if let (Some(w), Ok(p)) = (weak.upgrade(), paths)
            && !p.is_empty()
        {
            done(&w, p);
        }
    });
}
pub fn alert(w: &Window, title: &str, text: &str) {
    gtk::AlertDialog::builder()
        .message(title)
        .detail(text)
        .build()
        .show(Some(w.base()));
}
pub fn confirm(
    w: &Rc<Window>,
    title: &str,
    details: &str,
    done: impl FnOnce(&Rc<Window>) + 'static,
) {
    let win = w.win.clone();
    let weak = Rc::downgrade(w);
    let dlg = gtk::AlertDialog::builder()
        .message(title)
        .detail(details)
        .buttons([tr("Отмена", "Cancel"), tr("Продолжить", "Continue")])
        .cancel_button(0)
        .default_button(0)
        .build();
    glib::spawn_future_local(async move {
        if dlg.choose_future(Some(&win)).await == Ok(1)
            && let Some(w) = weak.upgrade()
        {
            done(&w);
        }
    });
}
pub(super) fn identity(w: &Window) -> Option<(Rc<Tab>, PathBuf, Arc<Index>)> {
    let t = w.current()?;
    let f = t
        .source
        .borrow()
        .as_ref()
        .filter(|s| s.temp.is_none())?
        .file
        .clone();
    let i = t.index.borrow().clone()?;
    let allowed = super::classic::source_can_change(
        supports(&i, FormatOperation::Update),
        i.writable_location && mosaic_archive::backend::writable_existing_archive(&f),
        false,
        write_in_flight(&f, &w.app().dialogs.scheduler.list()),
    );
    allowed.then_some((t, f, i))
}
pub(super) fn update(w: &Rc<Window>, snapshot: (Rc<Tab>, PathBuf, Arc<Index>), change: Change) {
    update_drop(w, snapshot, change, None)
}
pub(super) fn update_drop(
    w: &Rc<Window>,
    snapshot: (Rc<Tab>, PathBuf, Arc<Index>),
    change: Change,
    mut receipt: Option<super::member_drag::Receipt>,
) {
    let (t, f, i) = snapshot;
    if !t
        .index
        .borrow()
        .as_ref()
        .is_some_and(|ix| Arc::ptr_eq(ix, &i))
        || !i.matches(&f)
    {
        let before = i
            .bytes
            .map(super::data::bytes)
            .unwrap_or_else(|| "—".into());
        let after = Index::fingerprint(&f)
            .map(|p| super::data::bytes(p.2))
            .unwrap_or_else(|| "—".into());
        let detail = format!(
            "{}: {before}\n{}: {after}\n{}",
            tr("До", "Before"),
            tr("Сейчас", "Now"),
            tr(
                "Состав или метаданные могли измениться даже при том же размере. Список будет перечитан. Выберите записи ещё раз.",
                "Members or metadata may change even at the same size. The list will be reloaded. Select entries again."
            )
        );
        w.load(&t);
        gtk::AlertDialog::builder()
            .message(tr("Архив изменился", "Archive changed"))
            .detail(detail)
            .modal(true)
            .build()
            .show(Some(w.base()));
        return;
    }
    if !mosaic_archive::backend::writable_existing_archive(&f)
        || write_in_flight(&f, &w.app().dialogs.scheduler.list())
    {
        w.notice(tr(
            "Архив сейчас недоступен для изменения",
            "This archive cannot currently be changed",
        ));
        return;
    }
    let weak = Rc::downgrade(w);
    let tt = Rc::downgrade(&t);
    let dialogs = w.app().dialogs.clone();
    let display = f
        .file_name()
        .unwrap_or(f.as_os_str())
        .to_string_lossy()
        .into_owned();
    // Bind member IDs to precisely the catalog reviewed in this window. A
    // freshly captured stamp inside the worker cannot stand in for it.
    let Some(reviewed) = i.fingerprint else {
        w.notice(tr(
            "Невозможно подтвердить версию архива",
            "Cannot verify the reviewed archive version",
        ));
        return;
    };
    let worker = Arc::new(move |ctx: &mosaic_archive::scheduler::Context| {
        ctx.archive_path(&f);
        if !i.matches(&f) || !mosaic_archive::backend::writable_existing_archive(&f) {
            return Err(std::io::Error::other(tr(
                "Архив изменился",
                "Archive changed",
            )));
        }
        mosaic_archive::backend::update_detailed(
            &f,
            &change,
            None,
            &ctx.cancel,
            &mut |n, member| ctx.progress(n, None, 0, member),
            Some(reviewed),
        )
    });
    match dialogs.enqueue(
        mosaic_archive::scheduler::Kind::Update,
        &display,
        worker,
        false,
    ) {
        Ok(id) => {
            glib::timeout_add_local(std::time::Duration::from_millis(330), move || {
                if let Some(j) = dialogs.scheduler.list().into_iter().find(|j| j.id == id) {
                    if j.status.active() {
                        return glib::ControlFlow::Continue;
                    }
                    if j.status == mosaic_archive::scheduler::Status::Completed {
                        if let Some(r) = receipt.take() {
                            r.accept();
                        }
                        if let (Some(t), Some(w)) = (tt.upgrade(), weak.upgrade()) {
                            w.load(&t)
                        }
                    } else if let (Some(e), Some(w)) = (j.message, weak.upgrade()) {
                        w.notice(&e)
                    }
                }
                glib::ControlFlow::Break
            });
        }
        Err(e) => w.notice(&e.to_string()),
    }
}
pub fn add_files(w: &Rc<Window>, paths: Vec<PathBuf>) {
    let Some(s) = identity(w) else { return };
    let detail = format!(
        "{}: {}\n{}\n{}",
        tr("Количество источников", "Source count"),
        paths.len(),
        s.1.display(),
        tr(
            "В корень архива будут добавлены только новые пути. Существующие записи не заменяются.",
            "Only new paths will be added to the archive root. Existing members are not replaced."
        )
    );
    confirm(w, commands::title("add"), &detail, move |w| {
        update(
            w,
            s,
            Change::Add {
                sources: paths,
                mode: AddMode::OnlyNew,
            },
        )
    });
}
pub fn run(w: &Rc<Window>, id: &str) {
    let app = w.app();
    let d = &app.dialogs;
    let path = w.file();
    let files = path.clone().into_iter().collect::<Vec<_>>();
    let tab = w.current();
    if matches!(
        id,
        "comment" | "paste" | "remove" | "rename" | "mkdir" | "sync"
    ) && identity(w).is_none()
    {
        w.notice(tr(
            "Архив сейчас недоступен для изменения",
            "This archive cannot currently be changed",
        ));
        return;
    }
    match id {
        "open" | "open-folder" => picks(w, id == "open-folder", |w, pp| {
            for p in pp {
                w.open(Source::plain(p));
            }
        }),
        "unlock" => {
            if let Some(t) = tab {
                customize::password(w, t);
            }
        }
        "close" => w.win.close(),
        "exit" => w.win.close(),
        "create" => d.create(w.base(), vec![]),
        "wizard" => d.wizard(w.base(), vec![]),
        "profiles" => d.profiles(w.base()),
        "jobs" => d.show_jobs(w.base()),
        "settings" => customize::settings(w, 0),
        "extract" => {
            let ids = selected_ids(w);
            if !w.table.selected().is_empty() && ids.is_empty() {
                w.notice(tr("Нет извлекаемых записей", "No extractable entries"));
            } else {
                d.extract(w.base(), files, ids);
            }
        }
        "test" => d.test(w.base(), files),
        "repair" => {
            if let Some(p) = path {
                d.repair(w.base(), p);
            }
        }
        "batch" => d.batch(w.base(), vec![]),
        "batch-extract" => picks(w, false, |w, pp| {
            w.app().dialogs.extract(w.base(), pp, vec![])
        }),
        "open-default" => tool(
            w,
            "edit-document",
            w.table.selected().first().map(|r| r.path.clone().into()),
        ),
        "preview" | "copy-member" => tool(
            w,
            id,
            w.table.selected().first().map(|r| r.path.clone().into()),
        ),
        "advanced" => tool(w, "find", None),
        "paged" => tool(w, "paged", None),
        "benchmark" => mosaic_archive::tools_ui::benchmark(w.base()),
        "info" | "comment" | "convert" | "compare" => tool(w, id, None),
        "checksum" => tool(
            w,
            id,
            w.table
                .selected()
                .first()
                .filter(|r| !r.folder)
                .map(|r| r.path.clone().into()),
        ),
        "refresh" => {
            if let Some(t) = tab {
                w.load(&t);
            }
        }
        "find" => {
            if tab
                .as_ref()
                .and_then(|t| t.index.borrow().clone())
                .is_some_and(|ix| !ix.directory)
            {
                tool(w, "find", None);
            } else {
                w.focus_filter();
            }
        }
        "filter" => {
            w.focus_filter();
        }
        "address" => {
            w.address.set_visible(true);
            w.address.grab_focus();
            w.address.select_region(0, -1);
        }
        "back" => w.navigate_back(),
        "forward" => w.navigate_forward(),
        "up" => w.navigate_up(),
        "root" => w.navigate_root(),
        "select-drive" => w.select_drive(),
        "select-all" => w.table.select_all_members(),
        "invert-selection" => w.table.invert_selection(),
        "copy" => transfer(w),
        "copy-paths" => {
            let text = w
                .table
                .selected()
                .iter()
                .map(|e| e.path.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if !text.is_empty() {
                w.win.clipboard().set_text(&text);
            }
        }
        "copy-address" => {
            if let Some(address) = w.display_address() {
                w.win.clipboard().set_text(&address);
            }
        }
        "paste" => {
            let weak = Rc::downgrade(w);
            let clip = w.win.clipboard();
            glib::spawn_future_local(async move {
                let pp = clip
                    .read_value_future(gtk::gdk::FileList::static_type(), glib::Priority::DEFAULT)
                    .await
                    .ok()
                    .and_then(|v| v.get::<gtk::gdk::FileList>().ok())
                    .map(|l| {
                        l.files()
                            .iter()
                            .filter_map(|f| f.path())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if let Some(w) = weak.upgrade() {
                    if pp.is_empty() {
                        w.notice(tr(
                            "В буфере нет локальных файлов",
                            "Clipboard contains no local files",
                        ));
                    } else {
                        add_files(&w, pp);
                    }
                }
            });
        }
        "add" => {
            if tab
                .as_ref()
                .and_then(|t| t.index.borrow().clone())
                .is_some_and(|ix| !ix.directory)
            {
                picks(w, false, add_files);
            } else if let Some(folder) = path.filter(|p| p.is_dir()) {
                let selected = w
                    .table
                    .selected()
                    .iter()
                    .map(|r| folder.join(&r.path))
                    .collect::<Vec<_>>();
                d.create(w.base(), selected);
            } else {
                d.create(w.base(), vec![]);
            }
        }
        "drag-copy" => super::drag::show(w),
        "sync" => super::sync::open(w),
        "mkdir" => {
            if let Some(s) = identity(w) {
                let base = s.0.nav.borrow().at.clone();
                customize::prompt(w, commands::title("mkdir"), "", move |w, name| {
                    if name.trim().is_empty() || name.contains('/') || name == "." || name == ".." {
                        w.notice(tr("Укажите одно имя папки.", "Enter one folder name."));
                        return;
                    }
                    let path = if base.is_empty() {
                        name
                    } else {
                        format!("{base}/{name}")
                    };
                    update(w, s, Change::NewFolder { path });
                });
            }
        }

        "remove" => {
            if let Some(s) = identity(w) {
                let ids = selected_ids(w);
                if ids.is_empty() {
                    return;
                }
                let msg = format!(
                    "{}: {}\n{}",
                    tr("Записей к удалению", "Members to remove"),
                    ids.len(),
                    s.1.display()
                );
                confirm(w, commands::title(id), &msg, move |w| {
                    update(w, s, Change::Remove { ids })
                });
            }
        }
        "rename" => {
            if let (Some(s), Some(r)) = (identity(w), w.table.selected().first())
                && let Some(id) = r.id
            {
                let old = r.path.clone();
                customize::prompt(w, commands::title("rename"), &r.path, move |w, new_path| {
                    if !new_path.is_empty() && new_path != old {
                        update(w, s, Change::Rename { id, new_path });
                    }
                });
            }
        }
        "bookmark" => {
            if let Some(p) = path {
                let mut prefs = app.prefs.borrow_mut();
                if !prefs.favorites.contains(&p) {
                    prefs.favorites.push(p);
                }
                drop(prefs);
                app.save();
                w.notice(tr(
                    "Расположение добавлено в избранное",
                    "Location added to favorites",
                ));
            }
        }
        "favorites" | "recent" | "saved-locations" => customize::locations(w, id == "recent"),
        "tree" | "details" => {
            let mut p = app.prefs.borrow_mut();
            if id == "tree" {
                p.tree = !p.tree;
            } else {
                p.details = !p.details;
            }
            drop(p);
            app.save();
            w.render();
        }
        "interface" | "toolbar-options" => customize::settings(w, 0),
        "file-list-options" => customize::settings(w, 3),
        "shortcuts" => customize::shortcuts(w),
        "themes" => customize::themes(w),
        "help" => alert(
            w,
            commands::title(id),
            tr(
                "Ctrl+O открывает архив, Ctrl+N создаёт новый. Двойной щелчок открывает папку или безопасный просмотр файла. Ctrl+F фильтрует текущую ветвь; расширенный поиск доступен в меню «Команды». Изменения подтверждаются и публикуются сразу: вручную сохранять архив не требуется.",
                "Ctrl+O opens an archive; Ctrl+N creates one. Double-click to enter a folder or preview a file. Ctrl+F filters the current branch; use Commands for advanced search. Confirmed edits are published directly; no separate Save is required.",
            ),
        ),
        "formats" => customize::formats(w),
        "about" => {
            gtk::AboutDialog::builder()
                .transient_for(w.base())
                .modal(true)
                .program_name(tr("Архиватор Mosaic", "Mosaic Archive Manager"))
                .version(env!("CARGO_PKG_VERSION"))
                .comments(tr(
                    "Нативный архиватор Mosaic для Linux.",
                    "Native Mosaic archive manager for Linux.",
                ))
                .build()
                .present();
        }
        "look" | "associations" => {
            let route = if id == "look" {
                "appearance"
            } else {
                "file-types"
            };
            // Use the sibling belonging to this exact Mosaic installation, not an arbitrary PATH entry.
            if let Err(e) = std::env::current_exe().and_then(|exe| {
                let mut child = std::process::Command::new(exe.with_file_name("mosaic-settings"))
                    .args(["--page", route])
                    .stdin(std::process::Stdio::null())
                    .spawn()?;
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                Ok(())
            }) {
                w.notice(&e.to_string());
            }
        }
        _ => {}
    }
}
