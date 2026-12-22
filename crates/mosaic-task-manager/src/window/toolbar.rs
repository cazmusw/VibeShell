use gtk::{gio, glib, prelude::*};

pub(super) struct Toolbar {
    pub(super) count: gtk::Label,
    pub(super) mine: gtk::CheckButton,
    pub(super) speed: gtk::DropDown,
    pub(super) pause: gtk::ToggleButton,
    pub(super) refresh: gtk::Button,
}

impl Toolbar {
    pub(super) fn append_to(content: &gtk::Box, window: &gtk::ApplicationWindow) -> Self {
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
        Self {
            count,
            mine,
            speed,
            pause,
            refresh,
        }
    }
}
