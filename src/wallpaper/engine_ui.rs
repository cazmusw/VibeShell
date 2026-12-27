//! The selector only changes the preview. The parent editor retains the explicit Apply step.
mod catalog;
mod catalog_actions;
mod collections;
mod online;
mod poster;
mod properties;
mod thumbs;
mod transfers;
use super::engine::{
    Project,
    library::{self, Entry, Index, ScanInfo},
    steam_roots,
};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    io,
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

fn t<'a>(ru: &'a str, en: &'a str) -> &'a str {
    if let Some(english) = mosaic_design::language_override() {
        return if english { en } else { ru };
    }
    let code = std::env::var("LC_ALL")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var("LC_MESSAGES").ok().filter(|v| !v.is_empty()))
        .or_else(|| std::env::var("LANG").ok())
        .unwrap_or_default();
    if code.to_ascii_lowercase().starts_with("en")
        || crate::files_locale::current() == crate::files_locale::Language::English
    {
        en
    } else {
        ru
    }
}
fn note(s: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(s)
        .xalign(0.)
        .wrap(true)
        .selectable(true)
        .build()
}
fn pad(w: &impl IsA<gtk::Widget>, n: i32) {
    w.set_margin_start(n);
    w.set_margin_end(n);
    w.set_margin_top(n);
    w.set_margin_bottom(n);
}
fn scroller(w: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .child(w)
        .hexpand(true)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build()
}
fn action(label: &str) -> gtk::Button {
    gtk::Button::with_label(label)
}
fn actions() -> gtk::FlowBox {
    gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .column_spacing(4)
        .row_spacing(4)
        .min_children_per_line(1)
        .max_children_per_line(8)
        .homogeneous(false)
        .build()
}
fn add(flow: &gtk::FlowBox, w: &impl IsA<gtk::Widget>) {
    flow.insert(w, -1);
}
fn uri(anchor: &impl IsA<gtk::Widget>, url: String, status: &gtk::Label) {
    let context = crate::ui::gpu::context(&anchor.display());
    let status = status.downgrade();
    glib::spawn_future_local(async move {
        if let Err(e) = gio::AppInfo::launch_default_for_uri_future(&url, Some(&context)).await
            && let Some(s) = status.upgrade()
        {
            s.set_text(&e.to_string());
        }
    });
}

pub(super) fn button(
    monitor: &gtk::DropDown,
    status: &gtk::Label,
    selected: impl Fn(Project) + 'static,
) -> gtk::Button {
    let b = action(t("Библиотека и Workshop…", "Library and Workshop…"));
    let selected = Rc::new(selected);
    let monitor = monitor.downgrade();
    let status = status.downgrade();
    b.connect_clicked(move |anchor| {
        let Some(m) = monitor.upgrade() else { return };
        let Some(parent) = anchor.root().and_downcast::<gtk::Window>() else {
            return;
        };
        let index = m.selected();
        let sel = selected.clone();
        let m = m.downgrade();
        let status = status.clone();
        let output = monitor
            .upgrade()
            .and_then(|m| m.selected_item().and_downcast::<gtk::StringObject>())
            .map(|s| s.string().to_string());
        let outputs = monitor
            .upgrade()
            .and_then(|m| m.model())
            .map(|model| {
                (0..model.n_items())
                    .filter_map(|i| {
                        model
                            .item(i)
                            .and_downcast::<gtk::StringObject>()
                            .map(|s| s.string().to_string())
                    })
                    .collect()
            })
            .unwrap_or_default();
        open(
            &parent,
            output,
            outputs,
            Rc::new(move |p| {
                if m.upgrade()
                    .is_some_and(|m| m.selected() == index && m.root().is_some())
                {
                    sel(p);
                } else if let Some(s) = status.upgrade() {
                    s.set_text(t(
                        "Монитор изменился. Выберите проект ещё раз.",
                        "The monitor changed. Select the project again.",
                    ));
                }
            }),
        );
    });
    b
}
type Receiver = Rc<dyn Fn(Project)>;
struct App {
    window: glib::WeakRef<gtk::Window>,
    output: Option<String>,
    outputs: Vec<String>,
    status: gtk::Label,
    state: RefCell<Index>,
    source: RefCell<Vec<Entry>>,
    info: RefCell<ScanInfo>,
    config: PathBuf,
    loading: Cell<bool>,
    rescan: Cell<bool>,
    watching: Cell<bool>,
    catalog: catalog::Widgets,
    downloads: online::Downloads,
    transfers: Rc<transfers::Queue>,
    select: Receiver,
}
impl App {
    fn refresh(self: &Rc<Self>) {
        if self.loading.replace(true) {
            self.rescan.set(true);
            return;
        }
        let path = self.config.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                let state = Index::load(&path)?;
                let (entries, info) = library::scan(&steam_roots(), &state);
                Ok::<_, io::Error>((state, entries, info))
            })
            .await;
            let Some(app) = weak.upgrade() else { return };
            app.loading.set(false);
            match result {
                Ok(Ok((state, entries, info))) => {
                    app.state.replace(state);
                    app.source.replace(entries);
                    app.info.replace(info);
                    app.catalog.render(&app);
                    app.downloads.render(&app);
                    let first_seen: Vec<u64> = app
                        .state
                        .borrow()
                        .watched
                        .keys()
                        .copied()
                        .filter(|id| {
                            app.info.borrow().installed.contains(id)
                                && !app.state.borrow().observed.contains_key(id)
                        })
                        .collect();
                    if !first_seen.is_empty() {
                        let count = first_seen.len();
                        app.edit(
                            move |index| {
                                let now = std::time::SystemTime::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .unwrap_or_default()
                                    .as_secs();
                                for id in first_seen {
                                    if index.watched.contains_key(&id) {
                                        index.observed.entry(id).or_insert(now);
                                    }
                                }
                                Ok(())
                            },
                            move |app| {
                                let message = format!(
                                    "{}: {count}",
                                    t(
                                        "В библиотеке найдены отслеживаемые проекты",
                                        "Watched projects found in the local library"
                                    )
                                );
                                app.status.set_text(&message);
                                if let Some(application) = gio::Application::default()
                                    && application.is_registered()
                                {
                                    let n = gio::Notification::new(t(
                                        "Библиотека обоев",
                                        "Wallpaper library",
                                    ));
                                    n.set_body(Some(&message));
                                    application
                                        .send_notification(Some("mosaic-wallpaper-library"), &n);
                                }
                            },
                        );
                    }
                }
                Ok(Err(e)) => app.status.set_text(&format!(
                    "{}: {e}",
                    t(
                        "Не удалось прочитать библиотеку",
                        "Could not read the library"
                    )
                )),
                Err(_) => app
                    .status
                    .set_text(t("Сканирование прервано", "Scan interrupted")),
            }
            if app.rescan.replace(false) {
                app.refresh();
            }
        });
    }
    fn edit(
        self: &Rc<Self>,
        op: impl FnOnce(&mut Index) -> io::Result<()> + Send + 'static,
        after: impl FnOnce(&Rc<App>) + 'static,
    ) {
        let path = self.config.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let res = gio::spawn_blocking(move || Index::update(&path, op)).await;
            let Some(app) = weak.upgrade() else { return };
            match res {
                Ok(Ok(index)) => {
                    app.state.replace(index);
                    after(&app);
                    app.refresh();
                }
                Ok(Err(e)) => app.status.set_text(&format!(
                    "{}: {e}",
                    t("Не удалось сохранить", "Could not save")
                )),
                Err(_) => app
                    .status
                    .set_text(t("Запись прервана", "Write interrupted")),
            }
        });
    }
}
fn open(parent: &gtk::Window, output: Option<String>, outputs: Vec<String>, select: Receiver) {
    let window = gtk::Window::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .modal(true)
        .default_width(790)
        .default_height(590)
        .title(t("Библиотека обоев", "Wallpaper library"))
        .build();
    window.add_css_class("mosaic-surface");
    window.add_css_class("mosaic-settings");
    let outer = gtk::Box::new(gtk::Orientation::Vertical, 8);
    pad(&outer, 12);
    window.set_child(Some(&outer));
    let tabs = gtk::Stack::builder()
        .vexpand(true)
        .hhomogeneous(false)
        .vhomogeneous(false)
        .build();
    let switcher = gtk::StackSwitcher::builder().stack(&tabs).build();
    switcher.set_halign(gtk::Align::Center);
    outer.append(&switcher);
    outer.append(&tabs);
    let status = note("");
    outer.append(&status);
    let catalog = catalog::Widgets::new();
    let downloads = online::Downloads::new();
    let online = online::Workshop::new();
    let transfers = transfers::Queue::new();
    tabs.add_titled(&catalog.page, Some("library"), t("Библиотека", "Library"));
    tabs.add_titled(&online.page, Some("workshop"), "Workshop");
    tabs.add_titled(
        &downloads.page,
        Some("tracking"),
        t("Загрузки", "Downloads"),
    );
    tabs.add_titled(
        &transfers.page,
        Some("copies"),
        t("Личные копии", "My copies"),
    );
    let app = Rc::new(App {
        window: window.downgrade(),
        output,
        outputs,
        status,
        config: glib::user_config_dir().join("mosaic-shell/wallpaper-library.json"),
        state: Default::default(),
        source: Default::default(),
        info: Default::default(),
        loading: Cell::new(false),
        rescan: Cell::new(false),
        watching: Cell::new(false),
        catalog,
        downloads,
        transfers,
        select,
    });
    app.catalog.bind(&app);
    online.bind(&app);
    app.downloads.bind(&app);
    app.transfers.bind(&app);
    let weak = Rc::downgrade(&app);
    glib::timeout_add_local(Duration::from_secs(8), move || {
        let Some(app) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if app.window.upgrade().is_none_or(|w| !w.is_visible()) {
            return glib::ControlFlow::Break;
        }
        let watched: Vec<_> = app
            .state
            .borrow()
            .watched
            .keys()
            .map(|id| (*id, app.info.borrow().installed.contains(id)))
            .collect();
        if !watched.is_empty() && !app.loading.get() && !app.watching.replace(true) {
            let roots = app.info.borrow().roots.clone();
            let weak = Rc::downgrade(&app);
            glib::spawn_future_local(async move {
                let changed = gio::spawn_blocking(move || {
                    if roots.is_empty() {
                        return steam_roots().iter().any(|r| r.is_dir());
                    }
                    watched.into_iter().any(|(id, known)| {
                        let sub = format!("workshop/content/431960/{id}/project.json");
                        roots
                            .iter()
                            .any(|r| r.join(&sub).symlink_metadata().is_ok_and(|m| m.is_file()))
                            != known
                    })
                })
                .await;
                if let Some(app) = weak.upgrade() {
                    app.watching.set(false);
                    if matches!(changed, Ok(true)) {
                        app.refresh();
                    }
                }
            });
        }
        glib::ControlFlow::Continue
    });
    let keep = app.clone();
    window.connect_destroy(move |_| {
        let _ = &keep;
    });
    window.present();
    app.refresh();
}

#[cfg(test)]
mod gui_test;
