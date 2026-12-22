//! The desktop's own recent index is authoritative; never build a new log or walk HOME.
use super::*;

const LIMIT: i32 = 12;
const MAX_CHECKED: usize = 36;

#[allow(deprecated)] // GTK's native recent manager reads the shared desktop XBEL list and privacy hints.
pub(super) fn append(body: &gtk::Box, actions: &Actions) {
    let area = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&area);
    // Changes to the desktop privacy setting should remove previously rendered rows immediately.
    let settings = gtk::Settings::for_display(&body.display());
    let weak = area.downgrade();
    let actions = actions.clone();
    let reload = move |settings: &gtk::Settings| {
        let Some(area) = weak.upgrade() else { return };
        while let Some(c) = area.first_child() {
            area.remove(&c);
        }
        if !settings.is_gtk_recent_files_enabled() || settings.gtk_recent_files_max_age() == 0 {
            note(&area, tr("История недавних файлов отключена."));
            return;
        }
        let status = note(&area, tr("Загрузка…"));
        let grid = gtk::Grid::builder()
            .column_spacing(12)
            .row_spacing(4)
            .hexpand(true)
            .build();
        grid.add_css_class("files-dashboard-recent");
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Automatic)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .child(&grid)
            .build();
        area.append(&scroll);
        let grid = grid.downgrade();
        let scroll = scroll.downgrade();
        let status = status.downgrade();
        let actions = actions.clone();
        let max_age = settings.gtk_recent_files_max_age();
        // GTK objects stay on the main thread. Individual path checks are asynchronous and bounded.
        glib::idle_add_local_once(move || {
            if grid.upgrade().is_none() {
                return;
            }
            let mut candidates: Vec<_> = gtk::RecentManager::default()
                .items()
                .into_iter()
                .filter(|item| {
                    item.is_local()
                        && !item.is_private_hint()
                        && (max_age < 0 || item.age() <= max_age)
                })
                .collect();
            candidates.sort_by_cached_key(|info| std::cmp::Reverse(info.modified().to_unix()));
            candidates.truncate(MAX_CHECKED);
            glib::spawn_future_local(async move {
                let mut n = 0;
                for recent in candidates {
                    if grid.upgrade().is_none() || n >= LIMIT {
                        break;
                    }
                    let file = gio::File::for_uri(&recent.uri());
                    let Some(path) = file.path() else { continue };
                    let Ok(info) = file
                        .query_info_future(
                            "standard::type,standard::display-name,standard::size",
                            gio::FileQueryInfoFlags::NONE,
                            glib::Priority::DEFAULT_IDLE,
                        )
                        .await
                    else {
                        continue;
                    };
                    if info.file_type() != gio::FileType::Regular {
                        continue;
                    }
                    let Some(grid) = grid.upgrade() else {
                        return;
                    };
                    if n == 0 {
                        for (i, key) in ["Имя", "Последнее использование", "Расположение", "Размер"]
                            .into_iter()
                            .enumerate()
                        {
                            let text = label(tr(key));
                            text.add_css_class("files-dashboard-table-heading");
                            grid.attach(&text, i as i32, 0, 1, 1);
                        }
                        if let Some(status) = status.upgrade() {
                            status.set_visible(false);
                        }
                    }
                    n += 1;
                    let name = label(&info.display_name());
                    name.set_max_width_chars(28);
                    let open = gtk::Button::builder().child(&name).hexpand(true).build();
                    open.add_css_class("flat");
                    open.set_tooltip_text(Some(&file.parse_name()));
                    let tab = actions.tab.clone();
                    open.connect_clicked(move |_| {
                        if let Some(tab) = tab.upgrade() {
                            tab.open_dashboard_file(file.clone());
                        }
                    });
                    grid.attach(&open, 0, n, 1, 1);
                    let date = recent
                        .modified()
                        .to_local()
                        .ok()
                        .and_then(|d| d.format("%x").ok());
                    grid.attach(&label(date.as_deref().unwrap_or("—")), 1, n, 1, 1);
                    let parent = path.parent().map(glib::filename_display_name);
                    let location = label(parent.as_deref().unwrap_or("—"));
                    location.set_max_width_chars(25);
                    location.set_hexpand(true);
                    grid.attach(&location, 2, n, 1, 1);
                    let bytes = u64::try_from(info.size()).ok().map(glib::format_size);
                    grid.attach(&label(bytes.as_deref().unwrap_or("—")), 3, n, 1, 1);
                }
                if n == 0 {
                    if let Some(status) = status.upgrade() {
                        status.set_text(tr("Недавних файлов пока нет."));
                    }
                    if let Some(scroll) = scroll.upgrade() {
                        scroll.set_visible(false);
                    }
                }
            });
        });
    };
    reload(&settings);
    let age = reload.clone();
    let handlers = std::cell::RefCell::new(vec![
        settings.connect_gtk_recent_files_enabled_notify(move |s| reload(s)),
        settings.connect_gtk_recent_files_max_age_notify(move |s| age(s)),
    ]);
    area.connect_destroy(move |_| {
        for h in handlers.take() {
            settings.disconnect(h);
        }
    });
}
