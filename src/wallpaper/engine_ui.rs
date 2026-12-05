use super::{
    engine::{Project, discover, load_project, steam_roots},
    ui::pick_file,
};
use gtk::{gio, glib, prelude::*};
use std::{cell::Cell, path::PathBuf, rc::Rc};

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
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.set_margin_top(8);
    content.set_margin_bottom(8);
    content.set_margin_start(10);
    content.set_margin_end(10);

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

    let pending = Rc::new(Cell::new(false));
    menu.connect_active_notify({
        let pending = pending.clone();
        let popup = popup.downgrade();
        let rows = rows.downgrade();
        let notice = notice.downgrade();
        let selected = selected.clone();
        move |menu| {
            if !menu.is_active() || pending.replace(true) {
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
                        "Видеопроекты Steam не найдены. Можно открыть project.json вручную.",
                    ),
                    Err(_) => notice.set_text("Не удалось прочитать локальные библиотеки Steam."),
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
