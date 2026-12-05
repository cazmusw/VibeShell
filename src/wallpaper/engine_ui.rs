use super::{
    engine::{Project, discover, load_project, steam_roots},
    ui::pick_file,
};
use gtk::{gio, glib, prelude::*};
use std::{cell::Cell, path::PathBuf, rc::Rc};

const WORKSHOP_URL: &str = "https://steamcommunity.com/app/431960/workshop/";

pub(super) fn button(
    monitor: &gtk::DropDown,
    status: &gtk::Label,
    selected: impl Fn(Project) + 'static,
) -> gtk::MenuButton {
    let selected = Rc::new(selected);
    let menu = gtk::MenuButton::builder()
        .label("Из Wallpaper Engine")
        .build();
    let popup = gtk::Popover::new();
    popup.add_css_class("mosaic-popup");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.set_width_request(320);
    content.set_margin_top(8);
    content.set_margin_bottom(8);
    content.set_margin_start(10);
    content.set_margin_end(10);

    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let workshop = gtk::Button::with_label("Открыть Steam Workshop");
    let refresh = gtk::Button::with_label("Обновить список");
    toolbar.append(&workshop);
    toolbar.append(&refresh);
    content.append(&toolbar);

    let manual = gtk::Button::with_label("Открыть project.json…");
    manual.set_halign(gtk::Align::Start);
    content.append(&manual);
    let notice = gtk::Label::new(None);
    notice.set_xalign(0.);
    notice.set_wrap(true);
    notice.set_max_width_chars(40);
    content.append(&notice);
    let rows = gtk::Box::new(gtk::Orientation::Vertical, 3);
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(220)
        .min_content_width(300)
        .child(&rows)
        .build();
    content.append(&scroll);
    popup.set_child(Some(&content));
    menu.set_popover(Some(&popup));

    let refresh_projects = Rc::new({
        let pending = Rc::new(Cell::new(false));
        let popup = popup.downgrade();
        let rows = rows.downgrade();
        let notice = notice.downgrade();
        let selected = selected.clone();
        move || {
            if pending.replace(true) {
                return;
            }
            let (Some(rows), Some(notice)) = (rows.upgrade(), notice.upgrade()) else {
                pending.set(false);
                return;
            };
            while let Some(row) = rows.first_child() {
                rows.remove(&row);
            }
            notice.set_text("Поиск локальных видеопроектов…");
            notice.set_visible(true);
            let rows = rows.downgrade();
            let notice = notice.downgrade();
            let popup = popup.clone();
            let pending = pending.clone();
            let selected = selected.clone();
            glib::spawn_future_local(async move {
                let projects = gio::spawn_blocking(|| discover(&steam_roots())).await;
                pending.set(false);
                let (Some(rows), Some(notice)) = (rows.upgrade(), notice.upgrade()) else {
                    return;
                };
                match projects {
                    Ok(projects) if !projects.is_empty() => {
                        notice.set_visible(false);
                        for project in projects {
                            let row = gtk::Button::new();
                            let title = gtk::Label::new(Some(&project.title));
                            title.set_ellipsize(gtk::pango::EllipsizeMode::End);
                            title.set_xalign(0.);
                            title.set_max_width_chars(40);
                            row.set_child(Some(&title));
                            row.set_tooltip_text(Some(&project.video.to_string_lossy()));
                            row.connect_clicked({
                                let popup = popup.clone();
                                let selected = selected.clone();
                                let title = project.title;
                                let video = project.video;
                                move |_| {
                                    if let Some(popup) = popup.upgrade() {
                                        popup.popdown();
                                    }
                                    selected(Project {
                                        title: title.clone(),
                                        video: video.clone(),
                                    });
                                }
                            });
                            rows.append(&row);
                        }
                    }
                    Ok(_) => notice.set_text(
                        "Видеопроекты не найдены. После загрузки в Steam обновите список.",
                    ),
                    Err(_) => notice.set_text("Не удалось прочитать локальные библиотеки Steam."),
                }
            });
        }
    });
    menu.connect_active_notify({
        let refresh_projects = refresh_projects.clone();
        move |menu| {
            if menu.is_active() {
                refresh_projects();
            }
        }
    });
    refresh.connect_clicked(move |_| refresh_projects());
    workshop.connect_clicked({
        let popup = popup.downgrade();
        let status = status.downgrade();
        move |button| {
            let context = button.display().app_launch_context();
            if let Some(popup) = popup.upgrade() {
                popup.popdown();
            }
            let status = status.clone();
            glib::spawn_future_local(async move {
                if gio::AppInfo::launch_default_for_uri_future(WORKSHOP_URL, Some(&context))
                    .await
                    .is_err()
                    && let Some(status) = status.upgrade()
                {
                    status.set_text("Не удалось открыть Steam Workshop в браузере.");
                }
            });
        }
    });
    manual.connect_clicked({
        let menu = menu.downgrade();
        let monitor = monitor.downgrade();
        let popup = popup.downgrade();
        let status = status.clone();
        move |_| {
            let (Some(menu), Some(monitor)) = (menu.upgrade(), monitor.upgrade()) else {
                return;
            };
            if let Some(popup) = popup.upgrade() {
                popup.popdown();
            }
            let selected = selected.clone();
            let status = status.clone();
            let index = monitor.selected();
            glib::spawn_future_local(async move {
                let path = pick_file(
                    menu.upcast(),
                    "Выберите project.json",
                    "Манифесты проектов",
                    &["json"],
                )
                .await;
                match path {
                    Ok(Some(path)) => match read_project(path).await {
                        Ok(project) if monitor.selected() == index && monitor.root().is_some() => {
                            selected(project);
                        }
                        Ok(_) => {}
                        Err(error) => status.set_text(&error),
                    },
                    Ok(None) => {}
                    Err(error) => status.set_text(&error),
                }
            });
        }
    });
    menu
}

async fn read_project(path: PathBuf) -> Result<Project, String> {
    gio::spawn_blocking(move || load_project(&path))
        .await
        .map_err(|_| "Не удалось прочитать проект".to_owned())?
        .map_err(|error| error.to_string())
}
