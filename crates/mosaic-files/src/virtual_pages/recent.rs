//! The desktop's own recent index is authoritative; never build a new log or walk HOME.
use super::*;

const LIMIT: i32 = 12;
const MAX_CHECKED: usize = 36;

#[allow(deprecated)] // GTK's native recent manager reads the shared desktop XBEL list and privacy hints.
pub(super) fn append(body: &gtk::Box, actions: &Surface) {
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
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list.add_css_class("files-home-recent");
        area.append(&list);
        let list = list.downgrade();
        let status = status.downgrade();
        let actions = actions.clone();
        let max_age = settings.gtk_recent_files_max_age();
        // GTK objects stay on the main thread. Individual path checks are asynchronous and bounded.
        glib::idle_add_local_once(move || {
            if list.upgrade().is_none() {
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
            candidates.sort_by_cached_key(|info| std::cmp::Reverse(info.visited().to_unix()));
            candidates.truncate(MAX_CHECKED);
            glib::spawn_future_local(async move {
                let mut n = 0;
                for recent in candidates {
                    if list.upgrade().is_none() || n >= LIMIT {
                        break;
                    }
                    let file = gio::File::for_uri(&recent.uri());
                    let Some(path) = file.path() else { continue };
                    let Ok(info) = file
                        .query_info_future(
                            "standard::type,standard::display-name,standard::content-type,standard::icon",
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
                    let Some(list) = list.upgrade() else { return };
                    if n == 0 {
                        append_header(&list);
                        if let Some(status) = status.upgrade() {
                            status.set_visible(false);
                        }
                    }
                    n += 1;
                    let date = recent.visited().to_local().ok().and_then(|d| {
                        d.format(match crate::locale::current() {
                            crate::locale::Language::Russian => "%d.%m.%Y %H:%M",
                            crate::locale::Language::English => "%x %H:%M",
                        })
                        .ok()
                    });
                    append_entry(
                        &list,
                        &actions,
                        file,
                        &info,
                        path.parent()
                            .map(cards::path_label)
                            .as_deref()
                            .unwrap_or("—"),
                        date.as_deref().unwrap_or("—"),
                    );
                }
                if n == 0
                    && let Some(status) = status.upgrade()
                {
                    status.set_text(tr("Недавних файлов пока нет."));
                }
            });
        });
    };
    reload(&settings);
    let index = gtk::RecentManager::default();
    let on_index = reload.clone();
    let desktop = settings.downgrade();
    let changed = std::cell::RefCell::new(Some(index.connect_changed(move |_| {
        if let Some(settings) = desktop.upgrade() {
            on_index(&settings);
        }
    })));
    let age = reload.clone();
    let handlers = std::cell::RefCell::new(vec![
        settings.connect_gtk_recent_files_enabled_notify(move |s| reload(s)),
        settings.connect_gtk_recent_files_max_age_notify(move |s| age(s)),
    ]);
    area.connect_destroy(move |_| {
        if let Some(id) = changed.take() {
            index.disconnect(id);
        }
        for h in handlers.take() {
            settings.disconnect(h);
        }
    });
}

fn append_header(list: &gtk::Box) {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    line.add_css_class("files-home-column-headings");
    for (name, class) in [
        ("Имя", "files-home-col-name"),
        ("Дата доступа", "files-home-date"),
        ("Действие", "files-home-action"),
    ] {
        let l = label(tr(name));
        l.add_css_class(class);
        l.set_hexpand(name == "Имя");
        if name != "Имя" {
            l.set_max_width_chars(1);
        }
        line.append(&l);
    }
    list.append(&line);
}

fn append_entry(
    list: &gtk::Box,
    actions: &Surface,
    file: gio::File,
    info: &gio::FileInfo,
    parent: &str,
    date: &str,
) {
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    line.add_css_class("files-home-recent-row");
    actions.track(&line);
    let name = info.display_name();
    let open = gtk::Button::new();
    open.add_css_class("flat");
    open.add_css_class("files-home-open-recent");
    open.set_hexpand(true);
    open.set_tooltip_text(Some(&file.parse_name()));
    open.update_property(&[
        gtk::accessible::Property::Label(&name),
        gtk::accessible::Property::Description(&format!(
            "{parent} · {}: {date}",
            tr("Дата доступа")
        )),
    ]);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let icon = gtk::Image::from_gicon(&crate::explorer_icons::file_gicon(
        &name,
        false,
        info.content_type().as_deref(),
        info.icon(),
    ));
    icon.set_pixel_size(28);
    row.append(&icon);
    let labels = gtk::Box::new(gtk::Orientation::Vertical, 1);
    labels.set_hexpand(true);
    labels.set_valign(gtk::Align::Center);
    labels.set_margin_start(10);
    for (text, secondary) in [(name.as_str(), false), (parent, true)] {
        let value = label(text);
        value.set_ellipsize(pango::EllipsizeMode::End);
        value.set_max_width_chars(1);
        if secondary {
            value.add_css_class("files-dashboard-secondary");
        }
        labels.append(&value);
    }
    row.append(&labels);
    let stamp = label(date);
    stamp.set_max_width_chars(1);
    stamp.add_css_class("files-home-date");
    stamp.add_css_class("files-dashboard-secondary");
    row.append(&stamp);
    open.set_child(Some(&row));
    let tab = actions.tab.clone();
    let target = file.clone();
    open.connect_clicked(move |_| {
        if let Some(tab) = tab.upgrade() {
            tab.open_dashboard_file(target.clone());
        }
    });
    line.append(&open);
    // This is a real reveal operation, not an invented cloud activity or annotation.
    let reveal = gtk::Button::new();
    let glyph = gtk::Image::from_icon_name("folder-open-symbolic");
    glyph.set_halign(gtk::Align::Start);
    reveal.set_child(Some(&glyph));
    reveal.add_css_class("flat");
    reveal.add_css_class("files-home-action");
    let caption = format!("{}: {name}", tr("Показать в папке"));
    reveal.set_tooltip_text(Some(&caption));
    reveal.update_property(&[gtk::accessible::Property::Label(&caption)]);
    let tab = actions.tab.clone();
    reveal.connect_clicked(move |_| {
        if let Some(tab) = tab.upgrade()
            && let Some(parent) = file.parent()
        {
            tab.reveal(parent, vec![file.clone()]);
        }
    });
    line.append(&reveal);
    list.append(&line);
}
