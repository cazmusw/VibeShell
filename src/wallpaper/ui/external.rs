//! Inspect an explicitly selected local file. No configuration is written before Apply.
use super::*;
use crate::wallpaper::{
    engine::{ProjectKind, load_project},
    tr,
};
impl Editor {
    pub(super) fn preview_external(self: &Rc<Self>, monitor: &gdk::Monitor, path: PathBuf) {
        let Some(connector) = monitor.connector().map(|n| n.to_string()) else {
            return;
        };
        let Some(parent) = self.parent.upgrade() else {
            return;
        };
        let window = gtk::Window::builder()
            .transient_for(&parent)
            .destroy_with_parent(true)
            .title(tr("Предпросмотр обоев", "Wallpaper preview"))
            .default_width(650)
            .default_height(440)
            .build();
        window.add_css_class("mosaic-surface");
        window.add_css_class("mosaic-settings");
        let body = gtk::Box::new(gtk::Orientation::Vertical, 12);
        body.set_margin_start(16);
        body.set_margin_end(16);
        body.set_margin_top(16);
        body.set_margin_bottom(16);
        let preview = Preview::new();
        preview.set_connector(Some(connector.clone()));
        preview.widget.set_vexpand(true);
        let chosen = gtk::Label::builder()
            .xalign(0.)
            .wrap(true)
            .selectable(true)
            .build();
        let status = gtk::Label::builder().xalign(0.).wrap(true).build();
        let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let apply = gtk::Button::with_label(tr("Применить к монитору", "Apply to display"));
        apply.set_sensitive(false);
        let close = gtk::Button::with_label(tr("Закрыть", "Close"));
        let fullscreen = gtk::ToggleButton::with_label(tr("На весь экран", "Fullscreen"));
        let target = monitor.clone();
        let to_window = window.downgrade();
        fullscreen.connect_toggled(move |b| {
            if let Some(window) = to_window.upgrade() {
                if b.is_active() {
                    window.fullscreen_on_monitor(&target);
                } else {
                    window.unfullscreen();
                }
            }
        });
        actions.append(&fullscreen);
        actions.append(&preview.play);
        actions.append(&close);
        actions.append(&apply);
        body.append(&chosen);
        body.append(&preview.widget);
        body.append(&status);
        body.append(&actions);
        window.set_child(Some(&body));
        let weak = window.downgrade();
        close.connect_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                w.close();
            }
        });
        window.connect_destroy({
            let editor = self.clone();
            let preview = preview.clone();
            move |_| {
                let _ = &editor;
                preview.set_source(None);
            }
        });
        window.present();
        if !path.is_absolute() {
            status.set_text(tr(
                "Требуется абсолютный путь к локальному файлу.",
                "Choose a local file with an absolute path.",
            ));
            return;
        }
        let refresh = monitor.refresh_rate();
        let weak = Rc::downgrade(self);
        let window = window.downgrade();
        glib::spawn_future_local(async move {
            let result =
                gio::spawn_blocking(move || -> std::io::Result<(PathBuf, String, bool)> {
                    if path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.eq_ignore_ascii_case("project.json"))
                    {
                        let p = load_project(&path)?;
                        let preview_only =
                            matches!(p.kind, ProjectKind::ScenePreview | ProjectKind::WebPreview);
                        Ok((p.source, p.title, preview_only))
                    } else if path.is_file() {
                        let title = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned();
                        Ok((path, title, false))
                    } else {
                        Err(std::io::Error::other(tr(
                            "Файл недоступен",
                            "File unavailable",
                        )))
                    }
                })
                .await;
            let Some(window) = window.upgrade() else {
                return;
            };
            let (path, title, preview_only) = match result {
                Ok(Ok(value)) => value,
                Ok(Err(err)) => {
                    status.set_text(&err.to_string());
                    return;
                }
                Err(_) => {
                    status.set_text(tr("Не удалось прочитать файл", "Unable to read file"));
                    return;
                }
            };
            chosen.set_text(&format!("{title} · {connector}"));
            preview.set_source(Some(&path));
            if preview_only {
                status.set_text(tr("Это только эскиз. Движок этой сцены или веб-проекта недоступен; применение отключено.",
                    "Poster only. This scene or web engine is unavailable; Apply is disabled."));
                return;
            }
            let Some(state) = weak.upgrade() else {
                return;
            };
            let mut value = match Settings::load(&state.path) {
                Ok(cfg) => cfg.outputs.get(&connector).cloned().unwrap_or_default(),
                Err(error) => {
                    status.set_text(&error.to_string());
                    return;
                }
            };
            value.video = is_video(&path).then(|| path.clone());
            value.image = (!is_video(&path)).then_some(path);
            preview.set_color(value.color);
            preview.picture.set_content_fit(content_fit(value.fit));
            preview
                .shade
                .set_opacity(f64::from(value.dim.min(100)) / 100.);
            preview.set_options(
                crate::wallpaper::render_policy::Rate::display_cap(
                    value.fps,
                    value.match_monitor_rate,
                    refresh,
                ),
                value.loop_video,
                value.high_quality,
                value.native_quality,
                value.decoder,
            );
            status.set_text(tr(
                "До применения фон рабочего стола не изменится.",
                "Your desktop is unchanged until you choose Apply.",
            ));
            if state.path.is_symlink() {
                status.set_text(tr(
                    "Настройки управляются внешней конфигурацией.",
                    "Wallpaper settings are managed externally.",
                ));
                return;
            }
            apply.set_sensitive(true);
            let window = window.downgrade();
            apply.connect_clicked(move |button| {
                let Some(state) = weak.upgrade() else {
                    return;
                };
                if state.attached(&connector).is_none() {
                    status.set_text(tr("Монитор отключён", "Display disconnected"));
                    return;
                }
                button.set_sensitive(false);
                let button = button.downgrade();
                let (value, connector, status, window) = (
                    value.clone(),
                    connector.clone(),
                    status.clone(),
                    window.clone(),
                );
                glib::spawn_future_local(async move {
                    match state.save_targets(vec![connector], Some(value)).await {
                        Ok(()) => {
                            if let Some(w) = window.upgrade() {
                                w.close();
                            }
                        }
                        Err(err) => {
                            status.set_text(&err.to_string());
                            if let Some(b) = button.upgrade() {
                                b.set_sensitive(true);
                            }
                        }
                    }
                });
            });
        });
    }
}
