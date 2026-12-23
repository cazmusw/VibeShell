use super::super::{playlist::Timing, tr};
use super::*;
pub(super) struct Controls {
    pub body: gtk::Box,
    mode: gtk::DropDown,
    h1: gtk::SpinButton,
    m1: gtk::SpinButton,
    h2: gtk::SpinButton,
    m2: gtk::SpinButton,
}
impl Controls {
    pub fn new(interval: &gtk::SpinButton, shuffle: &gtk::Switch) -> Self {
        let body = gtk::Box::new(gtk::Orientation::Vertical, 5);
        let mode = gtk::DropDown::from_strings(&[
            tr("По интервалу", "Timed rotation"),
            tr("День и вечер", "Day and evening"),
            tr("Только вручную", "Manual only"),
        ]);
        mode.update_property(&[gtk::accessible::Property::Label(tr(
            "Режим смены фона",
            "Wallpaper change mode",
        ))]);
        body.append(&mode);
        let panel = gtk::Box::new(gtk::Orientation::Vertical, 4);
        body.append(&panel);
        let message=gtk::Label::builder().xalign(0.).wrap(true).label(tr("Добавьте два файла: первый для дня, второй для вечера. Используется местное время. Чтобы назначить другой фон вручную, выберите «Только вручную» и нажмите «Применить».","Add two files: the first for daytime, the second for evening. Times are local. To keep a manually chosen wallpaper, choose Manual only and Apply.")).build();
        panel.append(&message);
        let time = |label: &str, initial| {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
            let name = gtk::Label::new(Some(label));
            name.set_xalign(0.);
            name.set_hexpand(true);
            row.append(&name);
            let h = gtk::SpinButton::with_range(0., 23., 1.);
            let m = gtk::SpinButton::with_range(0., 59., 1.);
            h.set_value(initial);
            for (b, part) in [(&h, tr("часы", "hour")), (&m, tr("минуты", "minute"))] {
                b.set_width_chars(2);
                b.set_numeric(true);
                let desc = format!("{label}: {part}");
                b.update_property(&[gtk::accessible::Property::Label(&desc)]);
            }
            row.append(&h);
            row.append(&gtk::Label::new(Some(":")));
            row.append(&m);
            panel.append(&row);
            (h, m)
        };
        let (h1, m1) = time(tr("Начало дня", "Day begins"), 7.);
        let (h2, m2) = time(tr("Начало вечера", "Evening begins"), 19.);
        panel.set_visible(false);
        let i = interval.downgrade();
        let s = shuffle.downgrade();
        mode.connect_selected_notify(move |m| {
            let n = m.selected();
            panel.set_visible(n == 1);
            if let Some(i) = i.upgrade() {
                i.set_sensitive(n == 0);
            }
            if let Some(s) = s.upgrade() {
                s.set_sensitive(n == 0);
            }
        });
        Self {
            body,
            mode,
            h1,
            m1,
            h2,
            m2,
        }
    }
    pub fn set(&self, value: Timing) {
        let n = match value {
            Timing::Interval => 0,
            Timing::Manual => 2,
            Timing::Daily {
                day_minute: d,
                evening_minute: e,
            } => {
                self.h1.set_value((d / 60).into());
                self.m1.set_value((d % 60).into());
                self.h2.set_value((e / 60).into());
                self.m2.set_value((e % 60).into());
                1
            }
        };
        self.mode.set_selected(n);
    }
    pub fn get(&self) -> Timing {
        match self.mode.selected() {
            1 => Timing::Daily {
                day_minute: (self.h1.value_as_int() * 60 + self.m1.value_as_int()) as u16,
                evening_minute: (self.h2.value_as_int() * 60 + self.m2.value_as_int()) as u16,
            },
            2 => Timing::Manual,
            _ => Timing::Interval,
        }
    }
}

#[cfg(test)]
mod smoke {
    use super::*;
    use crate::wallpaper::{
        Playlist,
        playlist::{Timing, local_minute},
    };
    use std::{path::Path, time::Instant};
    fn wait(ok: impl FnMut() -> bool) {
        wait_for(Duration::from_secs(8), ok);
    }
    fn wait_for(timeout: Duration, mut ok: impl FnMut() -> bool) {
        let end = Instant::now() + timeout;
        while !ok() {
            let c = glib::MainContext::default();
            for _ in 0..50 {
                if !c.iteration(false) {
                    break;
                }
            }
            assert!(Instant::now() < end, "scheduled frame did not arrive");
            std::thread::sleep(Duration::from_millis(8));
        }
    }
    #[test]
    #[ignore = "requires isolated Wayland/XDG/D-Bus test session"]
    fn native_editor_and_layer_follow_local_period_then_manual() {
        let root = PathBuf::from(std::env::var("MOSAIC_TEST_LIBRARY_ROOT").unwrap())
            .canonicalize()
            .unwrap();
        assert!(root.starts_with("/tmp"));
        for k in [
            "HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_RUNTIME_DIR",
        ] {
            assert!(
                Path::new(&std::env::var(k).unwrap())
                    .canonicalize()
                    .unwrap()
                    .starts_with(&root)
            );
        }
        assert!(
            std::env::var("DBUS_SESSION_BUS_ADDRESS")
                .unwrap()
                .contains(root.to_str().unwrap())
        );
        gtk::init().unwrap();
        let app = gtk::Application::builder()
            .application_id("org.mosaic.ScheduleTest")
            .build();
        app.register(gio::Cancellable::NONE).unwrap();
        let c = glib::MainContext::default();
        let bus = c.block_on(zbus::Connection::session()).unwrap();
        let shells = Wallpapers::new(&app, bus);
        let parent = gtk::Window::builder().application(&app).build();
        let client = super::super::settings_editor::Editor::new(&parent);
        let list = gdk::Display::default().unwrap().monitors();
        let output = list.item(0).and_downcast::<gdk::Monitor>().unwrap();
        let name = output.connector().unwrap().to_string();
        assert_eq!(name, "HEADLESS-1");
        shells.sync(&[output]);
        let source = Rc::new(RefCell::new(None));
        let status = gtk::Label::new(None);
        let editor = super::super::playlist_editor::Editor::new(source, &status);
        let files = ["day.png", "evening.png", "manual.png"].map(|s| root.join(s));
        let colors = [[202, 54, 30], [35, 92, 226], [12, 182, 89]];
        for (file, c) in files.iter().zip(colors) {
            image::RgbaImage::from_pixel(8, 8, image::Rgba([c[0], c[1], c[2], 255]))
                .save(file)
                .unwrap();
        }
        let minute = local_minute().unwrap();
        let mut cfg = Playlist {
            entries: files[..2].to_vec(),
            ..Default::default()
        };
        let set = |playlist: &Playlist, expected: [u8; 3]| {
            editor.set(playlist);
            let v = Preference {
                image: Some(files[2].clone()),
                playlist: editor.get(),
                ..Default::default()
            };
            c.block_on(client.save_targets(vec![name.clone()], Some(v)))
                .unwrap();
            wait(|| {
                shells
                    .layers
                    .borrow()
                    .get(&name)
                    .is_some_and(|o| o.playback.accent.get() == Some(expected))
            });
            assert_eq!(
                Settings::load(&shells.path).unwrap().outputs[&name].playlist,
                *playlist
            );
        };
        // Same actual clock. Move only this fixture's boundaries on either side of it.
        cfg.timing = Timing::Daily {
            day_minute: (minute + 1430) % 1440,
            evening_minute: (minute + 30) % 1440,
        };
        set(&cfg, colors[0]);
        assert!(shells.layers.borrow()[&name].rotation.is_some());
        cfg.timing = Timing::Daily {
            evening_minute: (minute + 1430) % 1440,
            day_minute: (minute + 30) % 1440,
        };
        set(&cfg, colors[1]);
        if std::env::var_os("MOSAIC_TEST_DAILY_ROLLOVER").is_some() {
            // Real clock: the active frame changes at the next minute, without rewriting config.
            let now = local_minute().unwrap();
            cfg.timing = Timing::Daily {
                day_minute: now,
                evening_minute: (now + 1) % 1440,
            };
            set(&cfg, colors[0]);
            let saved = std::fs::read(&shells.path).unwrap();
            wait_for(Duration::from_secs(82), || {
                shells.layers.borrow()[&name].playback.accent.get() == Some(colors[1])
            });
            assert_eq!(saved, std::fs::read(&shells.path).unwrap());
        }
        cfg.timing = Timing::Manual;
        set(&cfg, colors[2]);
        assert!(
            shells.layers.borrow()[&name].rotation.is_none(),
            "manual apply removes the previous daily timer"
        );
        let before = std::fs::read(&shells.path).unwrap();
        cfg.timing = Timing::Daily {
            day_minute: 1,
            evening_minute: 1,
        };
        assert!(
            c.block_on(client.save_targets(
                vec![name.clone()],
                Some(Preference {
                    playlist: cfg,
                    ..Default::default()
                })
            ))
            .is_err()
        );
        assert_eq!(before, std::fs::read(&shells.path).unwrap());
    }
}
