#[path = "mosaic_task_manager/dashboard.rs"]
mod dashboard;
#[path = "mosaic_task_manager/menu.rs"]
mod menu;
#[path = "mosaic_task_manager/metrics.rs"]
mod metrics;
#[path = "mosaic_task_manager/proc_stat.rs"]
mod proc_stat;
#[path = "mosaic_task_manager/processes.rs"]
mod processes;

use std::{cell::RefCell, rc::Rc};

use gtk::prelude::*;
use gtk::{gio, glib, pango};

use processes::{Identity, Process};

fn main() -> glib::ExitCode {
    let app = gtk::Application::builder()
        .application_id("org.mosaic.TaskManager")
        .build();
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }

        build_window(app).present();
    });
    app.run()
}

fn build_window(app: &gtk::Application) -> gtk::ApplicationWindow {
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Диспетчер задач Mosaic")
        .default_width(1080)
        .default_height(622)
        .build();
    let display = gtk::prelude::WidgetExt::display(&window);
    gtk::Settings::for_display(&display).set_gtk_theme_name(Some("Adwaita-dark"));
    window.add_css_class("tasks");
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("mosaic_task_manager/style.css"));
    gtk::style_context_add_provider_for_display(
        &gtk::prelude::WidgetExt::display(&window),
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let header = gtk::HeaderBar::new();
    header.add_css_class("tasks-head");
    let mark = gtk::DrawingArea::builder()
        .content_width(20)
        .content_height(20)
        .valign(gtk::Align::Center)
        .build();
    mark.set_draw_func(|_, ctx, _, _| {
        ctx.set_source_rgb(0.44, 0.75, 1.);
        for (x, h) in [(1., 7.), (6., 16.), (11., 10.), (16., 13.)] {
            ctx.rectangle(x, 18. - h, 3., h);
        }
        let _ = ctx.fill();
    });
    header.pack_start(&mark);
    header.pack_start(&gtk::Label::new(Some("Диспетчер задач")));
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Поиск по имени, PID или пользователю")
        .width_chars(36)
        .build();
    search.add_css_class("tasks-search");
    header.set_title_widget(Some(&search));
    window.set_titlebar(Some(&header));
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let dashboard = dashboard::Dashboard::new(&content);
    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    toolbar.add_css_class("actions");
    let count = gtk::Label::builder()
        .label("Процессы")
        .xalign(0.)
        .hexpand(true)
        .build();
    count.add_css_class("heading");
    toolbar.append(&count);
    let mine = gtk::CheckButton::with_label("Только мои");
    toolbar.append(&mine);
    let speed = gtk::DropDown::from_strings(&["1 с", "2 с", "5 с", "10 с"]);
    speed.set_selected(1);
    speed.set_tooltip_text(Some("Интервал обновления"));
    toolbar.append(&speed);
    let pause = gtk::ToggleButton::new();
    pause.set_icon_name("media-playback-pause-symbolic");
    pause.set_tooltip_text(Some("Приостановить обновление"));
    toolbar.append(&pause);
    let refresh = gtk::Button::from_icon_name("view-refresh-symbolic");
    refresh.set_tooltip_text(Some("Обновить (F5)"));
    toolbar.append(&refresh);
    let launch = gtk::Button::with_label("＋ Новая задача");
    launch.connect_clicked({
        let weak = window.downgrade();
        move |_| {
            let weak = weak.clone();
            glib::spawn_future_local(async move {
                let ok = gio::spawn_blocking(|| {
                    let exe = std::env::current_exe()?.with_file_name("shellctl");
                    std::process::Command::new(exe)
                        .arg("launcher")
                        .status()
                        .map(|s| s.success())
                })
                .await;
                if !matches!(ok, Ok(Ok(true)))
                    && let Some(win) = weak.upgrade()
                {
                    gtk::AlertDialog::builder()
                        .message("Не удалось открыть список приложений")
                        .build()
                        .show(Some(&win));
                }
            });
        }
    });
    toolbar.append(&launch);
    content.append(&toolbar);

    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let query = Rc::new(RefCell::new(String::new()));
    let filter = gtk::CustomFilter::new({
        let query = query.clone();
        let mine = mine.clone();
        move |obj| {
            let item = obj.downcast_ref::<glib::BoxedAnyObject>().unwrap();
            let process = item.borrow::<Process>();
            let q = query.borrow();
            (!mine.is_active() || process.own)
                && (q.is_empty()
                    || process.name.to_lowercase().contains(q.as_str())
                    || process.identity.pid.to_string().contains(q.as_str())
                    || process.user.to_lowercase().contains(q.as_str()))
        }
    });
    let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
    let weak_filter = filter.downgrade();
    mine.connect_toggled(move |_| {
        if let Some(filter) = weak_filter.upgrade() {
            filter.changed(gtk::FilterChange::Different);
        }
    });
    search.connect_search_changed(move |field| {
        *query.borrow_mut() = field.text().trim().to_lowercase();
        filter.changed(gtk::FilterChange::Different);
    });
    let view = gtk::ColumnView::new(None::<gtk::SingleSelection>);
    let name = text_column("Процесс", 0, |p| p.name.clone(), |a, b| a.name.cmp(&b.name));
    view.append_column(&name);
    view.append_column(&text_column(
        "PID",
        82,
        |p| p.identity.pid.to_string(),
        |a, b| a.identity.pid.cmp(&b.identity.pid),
    ));
    view.append_column(&text_column(
        "Состояние",
        -122,
        |p| p.state.into(),
        |a, b| a.state.cmp(b.state),
    ));
    let cpu = text_column(
        "ЦП",
        90,
        |p| dashboard::pct(p.cpu),
        |a, b| a.cpu.cmp(&b.cpu),
    );
    view.append_column(&cpu);
    view.append_column(&text_column(
        "Память",
        124,
        |p| mem(p.rss_kib),
        |a, b| a.rss_kib.cmp(&b.rss_kib),
    ));
    view.append_column(&text_column(
        "Диск",
        118,
        |p| p.disk.map(dashboard::rate).unwrap_or_else(|| "—".into()),
        |a, b| a.disk.cmp(&b.disk),
    ));
    view.append_column(&text_column(
        "Потоки",
        94,
        |p| p.threads.to_string(),
        |a, b| a.threads.cmp(&b.threads),
    ));
    view.append_column(&text_column(
        "Пользователь",
        -158,
        |p| p.user.clone(),
        |a, b| a.user.cmp(&b.user),
    ));
    view.sort_by_column(Some(&cpu), gtk::SortType::Descending);
    let sorted = gtk::SortListModel::new(Some(filtered.clone()), view.sorter());
    let selection = gtk::SingleSelection::new(None::<gio::ListModel>);
    selection.set_autoselect(false);
    selection.set_can_unselect(true);
    selection.set_model(Some(&sorted));
    view.set_model(Some(&selection));
    let scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .child(&view)
        .build();
    if let Some(sorter) = view.sorter() {
        let weak = view.downgrade();
        sorter.connect_changed(move |_, _| {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(view) = weak.upgrade()
                    && view.model().is_some_and(|m| m.n_items() > 0)
                {
                    view.scroll_to(0, None, gtk::ListScrollFlags::NONE, None);
                }
            });
        });
    }
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&scroll));
    let empty = gtk::Label::new(Some("Загрузка процессов…"));
    empty.set_can_target(false);
    overlay.add_overlay(&empty);
    content.append(&overlay);
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    footer.add_css_class("actions");
    let status = gtk::Label::builder()
        .label("Выберите процесс")
        .xalign(0.)
        .ellipsize(pango::EllipsizeMode::End)
        .hexpand(true)
        .build();
    status.add_css_class("dim-label");
    footer.append(&status);
    let info = gtk::Button::with_label("Сведения");
    info.set_sensitive(false);
    info.connect_clicked({
        let weak = window.downgrade();
        let selection = selection.clone();
        move |_| {
            if let Some(window) = weak.upgrade()
                && let Some(p) = selected_process(&selection)
            {
                details(&window, &p);
            }
        }
    });
    view.connect_activate({
        let weak = window.downgrade();
        let selection = selection.clone();
        move |_, index| {
            selection.set_selected(index);
            if let Some(window) = weak.upgrade()
                && let Some(p) = selected_process(&selection)
            {
                details(&window, &p);
            }
        }
    });
    footer.append(&info);
    let terminate = gtk::Button::with_label("Завершить…");
    let kill = gtk::Button::with_label("Принудительно…");
    kill.add_css_class("danger");
    for (button, force) in [(&terminate, false), (&kill, true)] {
        button.set_sensitive(false);
        button.connect_clicked({
            let weak = window.downgrade();
            let selection = selection.clone();
            move |_| {
                if let Some(win) = weak.upgrade()
                    && let Some(p) = selected_process(&selection).filter(|p| p.can_terminate)
                {
                    glib::spawn_future_local(confirm_termination(win, p, force));
                }
            }
        });
        footer.append(button);
    }
    selection.connect_selected_item_notify(move |s| {
        let p = selected_process(s);
        let allowed = p.as_ref().is_some_and(|p| p.can_terminate);
        terminate.set_sensitive(allowed);
        kill.set_sensitive(allowed);
        info.set_sensitive(p.is_some());
        status.set_text(&p.map_or_else(
            || "Выберите процесс".into(),
            |p| {
                format!(
                    "{}  ·  PID {}{}",
                    p.name,
                    p.identity.pid,
                    if allowed {
                        ""
                    } else {
                        "  ·  Только просмотр"
                    }
                )
            },
        ));
    });
    content.append(&footer);
    window.set_child(Some(&content));
    let update_count = {
        let count = count.clone();
        let store = store.clone();
        move |model: &gtk::FilterListModel| {
            let visible = model.n_items();
            let total = store.n_items();
            count.set_text(&if visible == total {
                format!("Процессы  ·  {total}")
            } else {
                format!("Процессы  ·  {visible} из {total}")
            });
            empty.set_visible(visible == 0);
            empty.set_text("Процессы не найдены");
        }
    };
    filtered.connect_items_changed({
        let update_count = update_count.clone();
        move |m, _, _, _| update_count(m)
    });

    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed({
        let refresh = refresh.clone();
        move |_, key, _, state| {
            if key == gtk::gdk::Key::F5 {
                refresh.emit_clicked();
            } else if state.contains(gtk::gdk::ModifierType::CONTROL_MASK)
                && key == gtk::gdk::Key::f
            {
                search.grab_focus();
                search.select_region(0, -1);
            } else {
                return glib::Propagation::Proceed;
            }
            glib::Propagation::Stop
        }
    });
    window.add_controller(keys);
    let (wake, requests) = async_channel::bounded(1);
    refresh.connect_clicked({
        let wake = wake.clone();
        move |_| {
            let _ = wake.try_send(());
        }
    });
    pause.connect_toggled({
        let wake = wake.clone();
        move |button| {
            let paused = button.is_active();
            button.set_icon_name(if paused {
                "media-playback-start-symbolic"
            } else {
                "media-playback-pause-symbolic"
            });
            button.set_tooltip_text(Some(if paused {
                "Продолжить обновление"
            } else {
                "Приостановить обновление"
            }));
            if !paused {
                let _ = wake.try_send(());
            }
        }
    });
    speed.connect_selected_notify({
        let wake = wake.clone();
        let pause = pause.clone();
        move |_| {
            if !pause.is_active() {
                let _ = wake.try_send(());
            }
        }
    });
    window.connect_destroy(move |_| {
        wake.close();
    });
    let owner = window.downgrade();
    glib::spawn_future_local(async move {
        let mut sampler = metrics::Sampler::default();
        let mut first = true;
        let mut requested = true;
        while owner.upgrade().is_some() {
            if !requested
                && owner
                    .upgrade()
                    .and_then(|w| w.surface())
                    .and_downcast::<gtk::gdk::Toplevel>()
                    .is_some_and(|s| s.state().contains(gtk::gdk::ToplevelState::MINIMIZED))
            {
                requested =
                    futures_lite::future::or(async { requests.recv().await.is_ok() }, async {
                        glib::timeout_future_seconds(2).await;
                        false
                    })
                    .await;
                continue;
            }
            let result = gio::spawn_blocking(move || {
                let result = sampler.sample();
                (sampler, result)
            })
            .await;
            if owner.upgrade().is_none() {
                break;
            }
            let Ok((next, result)) = result else {
                count.set_text("Сбор данных прерван");
                break;
            };
            sampler = next;
            if let Ok((load, previous)) = result {
                dashboard.update(
                    load,
                    sampler.rows.iter().map(|p| u64::from(p.threads)).sum(),
                );
                update_processes(&store, &selection, &previous, &sampler.rows);
                update_count(&filtered);
            } else {
                count.set_text("Не удалось обновить процессы");
            }
            let delay = if first {
                450
            } else {
                [1000, 2000, 5000, 10000][speed.selected() as usize]
            };
            first = false;
            requested = futures_lite::future::or(async { requests.recv().await.is_ok() }, async {
                glib::timeout_future(std::time::Duration::from_millis(delay)).await;
                false
            })
            .await;
            if !requested && pause.is_active() {
                if requests.recv().await.is_err() {
                    break;
                }
                requested = true;
            }
        }
    });
    window
}

fn mem(rss: Option<u64>) -> String {
    match rss {
        Some(kib) if kib >= 1024 => format!("{:.1} МиБ", kib as f64 / 1024.).replace('.', ","),
        Some(kib) => format!("{kib} КиБ"),
        None => "—".into(),
    }
}

fn details(window: &gtk::ApplicationWindow, p: &Process) {
    let exe = processes::executable(p.identity)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "Недоступно".into());
    let detail = format!(
        "PID {}   ·   Родительский PID {}\n{}   ·   {}\n\nЦП  {}      Память  {}\nПотоков  {}      Nice  {}\n\nИсполняемый файл\n{}",
        p.identity.pid,
        p.parent,
        p.user,
        p.state,
        dashboard::pct(p.cpu),
        mem(p.rss_kib),
        p.threads,
        p.nice,
        exe
    );
    let dialog = gtk::AlertDialog::builder()
        .message(&p.name)
        .detail(detail)
        .modal(true)
        .build();
    dialog.set_buttons(&["Закрыть", "Копировать PID"]);
    dialog.set_cancel_button(0);
    dialog.set_default_button(0);
    let pid = p.identity.pid;
    let win = window.clone();
    glib::spawn_future_local(async move {
        if dialog.choose_future(Some(&win)).await == Ok(1) {
            win.clipboard().set_text(&pid.to_string());
        }
    });
}

fn text_column(
    title: &'static str,
    width: i32,
    text: impl Fn(&Process) -> String + 'static,
    compare: fn(&Process, &Process) -> std::cmp::Ordering,
) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let item = item
            .downcast_ref::<gtk::ListItem>()
            .expect("column list item");
        let label = gtk::Label::builder()
            .xalign(if width > 0 { 1. } else { 0. })
            .ellipsize(pango::EllipsizeMode::End)
            .margin_top(3)
            .margin_bottom(3)
            .margin_start(5)
            .margin_end(5)
            .build();
        menu::install(&label, item);
        item.set_child(Some(&label));
    });
    factory.connect_bind(move |_, item| {
        let item = item
            .downcast_ref::<gtk::ListItem>()
            .expect("column list item");
        let label = item
            .child()
            .and_downcast::<gtk::Label>()
            .expect("column label");
        let object = item
            .item()
            .and_downcast::<glib::BoxedAnyObject>()
            .expect("process row");
        let process = object.borrow::<Process>();
        let value = text(&process);
        label.set_text(&value);
        label.set_tooltip_text(Some(&value));
        if title == "ЦП" && process.cpu.unwrap_or_default() >= 30 {
            label.add_css_class("busy");
        } else {
            label.remove_css_class("busy");
        }
    });
    let col = gtk::ColumnViewColumn::new(Some(title), Some(factory));
    if width == 0 {
        col.set_expand(true);
    } else {
        col.set_fixed_width(width.abs());
    }
    col.set_resizable(true);
    col.set_sorter(Some(&gtk::CustomSorter::new(move |a, b| {
        let a = a.downcast_ref::<glib::BoxedAnyObject>().unwrap();
        let b = b.downcast_ref::<glib::BoxedAnyObject>().unwrap();
        compare(&a.borrow(), &b.borrow()).into()
    })));
    col
}

fn selected_process(selection: &gtk::SingleSelection) -> Option<Process> {
    let item = selection
        .selected_item()
        .and_downcast::<glib::BoxedAnyObject>()?;
    let process = item.borrow::<Process>().clone();
    Some(process)
}

fn update_processes(
    store: &gio::ListStore,
    selection: &gtk::SingleSelection,
    previous: &[Process],
    current: &[Process],
) {
    if previous == current {
        return;
    }
    let identity = selected_process(selection).map(|process| process.identity);

    // Keep unchanged rows at either end of the model.
    let prefix = previous
        .iter()
        .zip(current)
        .take_while(|(left, right)| left == right)
        .count();
    let suffix = previous[prefix..]
        .iter()
        .rev()
        .zip(current[prefix..].iter().rev())
        .take_while(|(left, right)| left == right)
        .count();
    let replacement = current[prefix..current.len() - suffix]
        .iter()
        .cloned()
        .map(glib::BoxedAnyObject::new)
        .collect::<Vec<_>>();
    store.splice(
        prefix as u32,
        (previous.len() - prefix - suffix) as u32,
        &replacement,
    );

    if let Some(identity) = identity {
        select_identity(selection, identity);
    }
}

fn select_identity(selection: &gtk::SingleSelection, identity: Identity) {
    let position = (0..selection.n_items()).find(|position| {
        selection
            .item(*position)
            .and_downcast::<glib::BoxedAnyObject>()
            .is_some_and(|item| item.borrow::<Process>().identity == identity)
    });
    selection.set_selected(position.unwrap_or(gtk::INVALID_LIST_POSITION));
}

async fn confirm_termination(window: gtk::ApplicationWindow, process: Process, force: bool) {
    let dialog = gtk::AlertDialog::builder()
        .modal(true)
        .message(format!(
            "{} {} (PID {})?",
            if force {
                "Принудительно завершить"
            } else {
                "Завершить"
            },
            process.name,
            process.identity.pid
        ))
        .detail(if force {
            "Процесс остановится сразу. Несохранённые данные могут быть потеряны."
        } else {
            "Приложение получит запрос на завершение. Сохраните изменения перед закрытием."
        })
        .build();
    dialog.set_buttons(&[
        "Отмена",
        if force {
            "Завершить принудительно"
        } else {
            "Завершить"
        },
    ]);
    dialog.set_cancel_button(0);
    dialog.set_default_button(0);
    if dialog.choose_future(Some(&window)).await != Ok(1) {
        return;
    }

    let result = gio::spawn_blocking(move || processes::terminate(process.identity, force)).await;
    let error = match result {
        Ok(Ok(())) => return,
        Ok(Err(error)) => error.to_string(),
        Err(_) => "Не удалось выполнить запрос".to_owned(),
    };
    gtk::AlertDialog::builder()
        .modal(true)
        .message("Не удалось завершить процесс")
        .detail(error)
        .build()
        .show(Some(&window));
}
