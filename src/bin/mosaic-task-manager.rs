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
        .default_width(650)
        .default_height(530)
        .build();
    window.set_titlebar(Some(&gtk::HeaderBar::new()));

    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let query = Rc::new(RefCell::new(String::new()));
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Поиск по имени или PID"));
    let filter = gtk::CustomFilter::new({
        let query = query.clone();
        move |object| {
            let item = object
                .downcast_ref::<glib::BoxedAnyObject>()
                .expect("process list item");
            let process = item.borrow::<Process>();
            let query = query.borrow();
            query.is_empty()
                || process.name.to_lowercase().contains(query.as_str())
                || process.identity.pid.to_string().contains(query.as_str())
        }
    });
    let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
    let selection = gtk::SingleSelection::new(Some(filtered.clone()));
    selection.set_autoselect(false);
    selection.set_can_unselect(true);

    search.connect_search_changed(move |search| {
        *query.borrow_mut() = search.text().trim().to_lowercase();
        filter.changed(gtk::FilterChange::Different);
    });

    let view = gtk::ColumnView::new(Some(selection.clone()));
    view.set_show_row_separators(true);
    let name = text_column("Процесс", 0.0, |process| process.name.clone());
    name.set_expand(true);
    view.append_column(&name);
    let pid = text_column("PID", 1.0, |process| process.identity.pid.to_string());
    pid.set_fixed_width(90);
    view.append_column(&pid);
    let memory = text_column("Память (RSS)", 1.0, |process| match process.rss_kib {
        Some(kib) if kib >= 1024 => format!("{:.1} МиБ", kib as f64 / 1024.0),
        Some(kib) => format!("{kib} КиБ"),
        None => "—".into(),
    });
    memory.set_fixed_width(152);
    view.append_column(&memory);

    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&view)
        .build();
    scroll.add_css_class("frame");

    let count = gtk::Label::builder()
        .label("Загрузка списка процессов…")
        .xalign(0.0)
        .hexpand(true)
        .css_classes(["dim-label"])
        .build();
    let terminate = gtk::Button::with_label("Завершить принудительно…");
    terminate.add_css_class("destructive-action");
    update_terminate_button(&selection, &terminate);
    selection.connect_selected_item_notify({
        let terminate = terminate.clone();
        move |selection| update_terminate_button(selection, &terminate)
    });
    terminate.connect_clicked({
        let window = window.downgrade();
        let selection = selection.clone();
        move |_| {
            let Some(process) =
                selected_process(&selection).filter(|process| process.can_terminate)
            else {
                return;
            };
            let Some(window) = window.upgrade() else {
                return;
            };
            glib::spawn_future_local(confirm_termination(window, process));
        }
    });

    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    footer.append(&count);
    footer.append(&terminate);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(14);
    content.set_margin_bottom(14);
    content.set_margin_start(14);
    content.set_margin_end(14);
    content.append(&search);
    content.append(&scroll);
    content.append(&footer);
    window.set_child(Some(&content));

    let update_count = {
        let count = count.clone();
        move |model: &gtk::FilterListModel| {
            let visible = model.n_items();
            let text = format!("Процессов: {visible}");
            count.set_text(&text);
        }
    };
    filtered.connect_items_changed({
        let update_count = update_count.clone();
        move |model, _, _, _| update_count(model)
    });

    glib::spawn_future_local({
        let window = window.downgrade();
        async move {
            let mut previous = Vec::new();
            while window.upgrade().is_some() {
                let snapshot = gio::spawn_blocking(processes::snapshot).await;
                if window.upgrade().is_none() {
                    break;
                }
                match snapshot {
                    Ok(Ok(snapshot)) => {
                        update_processes(&store, &selection, &previous, &snapshot);
                        previous = snapshot;
                        update_count(&filtered);
                    }
                    Ok(Err(_)) | Err(_) => {
                        update_processes(&store, &selection, &previous, &[]);
                        previous.clear();
                        count.set_text("Не удалось прочитать список процессов");
                    }
                }
                glib::timeout_future_seconds(2).await;
            }
        }
    });

    window
}

fn text_column(
    title: &str,
    alignment: f32,
    text: impl Fn(&Process) -> String + 'static,
) -> gtk::ColumnViewColumn {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let item = item
            .downcast_ref::<gtk::ListItem>()
            .expect("column list item");
        let label = gtk::Label::builder()
            .xalign(alignment)
            .ellipsize(pango::EllipsizeMode::End)
            .margin_top(5)
            .margin_bottom(5)
            .margin_start(5)
            .margin_end(5)
            .build();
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
        label.set_text(&text(&object.borrow::<Process>()));
    });
    gtk::ColumnViewColumn::new(Some(title), Some(factory))
}

fn selected_process(selection: &gtk::SingleSelection) -> Option<Process> {
    let item = selection
        .selected_item()
        .and_downcast::<glib::BoxedAnyObject>()?;
    let process = item.borrow::<Process>().clone();
    Some(process)
}

fn update_terminate_button(selection: &gtk::SingleSelection, button: &gtk::Button) {
    let selected = selected_process(selection);
    button.set_sensitive(
        selected
            .as_ref()
            .is_some_and(|process| process.can_terminate),
    );
    button.set_tooltip_text(match selected {
        Some(process) if !process.can_terminate => Some("Процесс недоступен или защищён"),
        None => Some("Выберите процесс"),
        _ => None,
    });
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

async fn confirm_termination(window: gtk::ApplicationWindow, process: Process) {
    let dialog = gtk::AlertDialog::builder()
        .modal(true)
        .message(format!(
            "Принудительно завершить {} (PID {})?",
            process.name, process.identity.pid
        ))
        .detail("Процесс остановится сразу. Несохранённые данные могут быть потеряны.")
        .build();
    dialog.set_buttons(&["Отмена", "Завершить принудительно"]);
    dialog.set_cancel_button(0);
    dialog.set_default_button(0);
    if dialog.choose_future(Some(&window)).await != Ok(1) {
        return;
    }

    let result = gio::spawn_blocking(move || processes::force_terminate(process.identity)).await;
    let error = match result {
        Ok(Ok(())) => return,
        Ok(Err(error)) => error.to_string(),
        Err(_) => "Не удалось выполнить запрос".to_owned(),
    };
    gtk::AlertDialog::builder()
        .modal(true)
        .message("Не удалось принудительно завершить процесс")
        .detail(error)
        .build()
        .show(Some(&window));
}
