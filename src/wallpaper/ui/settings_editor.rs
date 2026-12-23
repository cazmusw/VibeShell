//! The Settings process edits the same per-output file watched by the compositor client.
//! This controller has no power/session watchers, D-Bus service or desktop surfaces.
use super::*;

pub(super) struct Editor {
    pub(super) parent: glib::WeakRef<gtk::Window>,
    pub(super) display: gdk::Display,
    pub(super) path: PathBuf,
}
impl Editor {
    pub(super) fn new(parent: &gtk::Window) -> Rc<Self> {
        Rc::new(Self {
            display: gtk::prelude::WidgetExt::display(parent),
            parent: parent.downgrade(),
            path: super::super::config_path(),
        })
    }
    pub(super) fn monitors(&self) -> Vec<gdk::Monitor> {
        let model = self.display.monitors();
        (0..model.n_items())
            .filter_map(|i| model.item(i)?.downcast::<gdk::Monitor>().ok())
            .filter(|m| m.is_valid() && m.connector().is_some())
            .collect()
    }
    pub(super) fn attached(&self, name: &str) -> Option<gdk::Monitor> {
        self.monitors()
            .into_iter()
            .find(|m| m.connector().as_deref() == Some(name))
    }
    fn initial(
        &self,
        parent: &gtk::Window,
        supplied: Option<&gdk::Monitor>,
    ) -> Option<gdk::Monitor> {
        supplied
            .filter(|m| m.is_valid() && m.display() == self.display)
            .cloned()
            .or_else(|| {
                parent
                    .surface()
                    .and_then(|s| self.display.monitor_at_surface(&s))
            })
            .or_else(|| self.monitors().into_iter().next())
    }
    pub(super) async fn save_targets(
        &self,
        names: Vec<String>,
        value: Option<Preference>,
    ) -> std::io::Result<()> {
        let first = names
            .first()
            .and_then(|n| self.attached(n))
            .ok_or_else(|| {
                std::io::Error::other(super::super::tr(
                    "Нет подключённых дисплеев",
                    "No connected displays",
                ))
            })?;
        if let Some(mut pending) = value.clone() {
            pending.playlist.validate()?;
            pending.live_connector = first.connector().map(|s| s.to_string());
            pending.live_viewport = viewport(&first);
            if pending.span_displays
                && let Some(r) = panorama::region(&self.monitors(), &first)
            {
                pending.live_viewport = Some((r.pixel_w, r.pixel_h));
                pending.live_connector = None;
            }
            pending.fps = super::super::render_policy::Rate::display_cap(
                pending.fps,
                pending.match_monitor_rate,
                first.refresh_rate(),
            );
            if let super::super::playlist::Timing::Daily { .. } = pending.playlist.timing {
                let slot = super::super::playlist::local_minute()
                    .and_then(|m| pending.playlist.timing.daily_slot(m))
                    .ok_or_else(|| std::io::Error::other("Invalid local schedule"))?;
                rotation::use_entry(&mut pending, slot);
            }
            // Validate media before replacing a working desktop. Do not start audio capture for validation.
            pending.spectrum_project = None;
            drop(prepare(pending).await?);
        }
        let attached = self.monitors();
        if names.iter().any(|n| {
            !attached
                .iter()
                .any(|m| m.connector().as_deref() == Some(n.as_str()))
        }) {
            return Err(std::io::Error::other(super::super::tr(
                "Монитор отключён. Повторите применение.",
                "Display disconnected. Apply again.",
            )));
        }
        // Re-read after the decode: preserve concurrent edits to other displays.
        let mut next = Settings::load(&self.path)?;
        for name in names {
            if let Some(v) = &value {
                next.outputs.insert(name, v.clone());
            } else {
                next.outputs.remove(&name);
            }
        }
        next.save(&self.path)
    }
}

/// Creates only native settings widgets; viewing this page does not create/write the config.
pub fn settings_page(parent: &gtk::Window, initial: Option<&gdk::Monitor>) -> gtk::Box {
    let editor = Editor::new(parent);
    let monitor = editor.initial(parent, initial);
    let page = editor.page(monitor.as_ref());
    // Event closures borrow weak references; this particular page owns the controller.
    page.connect_destroy(move |_| {
        let _ = &editor;
    });
    page
}

/// Handle an explicit Files preview inside Settings. It opens a transient, not a desktop layer.
pub fn preview_in_settings(
    parent: &gtk::Window,
    connector: &str,
    path: PathBuf,
) -> Result<(), String> {
    let editor = Editor::new(parent);
    if !path.is_absolute() {
        return Err(super::super::tr(
            "Требуется абсолютный путь к локальному файлу.",
            "Choose an absolute local path.",
        )
        .to_owned());
    }
    let monitor = if connector.is_empty() {
        editor.initial(parent, None)
    } else {
        editor.attached(connector)
    }
    .ok_or_else(|| super::super::tr("Монитор недоступен", "Display unavailable").to_owned())?;
    editor.preview_external(&monitor, path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        path::Path,
        time::{Duration, Instant},
    };
    fn child<T: IsA<gtk::Widget> + glib::types::StaticType + Clone>(
        w: &gtk::Widget,
        accept: &impl Fn(&T) -> bool,
    ) -> Option<T> {
        if let Some(v) = w.downcast_ref::<T>()
            && accept(v)
        {
            return Some(v.clone());
        }
        let mut next = w.first_child();
        while let Some(c) = next {
            if let Some(found) = child(&c, accept) {
                return Some(found);
            }
            next = c.next_sibling();
        }
        None
    }
    fn wait(ok: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(3);
        while !ok() {
            assert!(
                Instant::now() < until,
                "timed out waiting for Settings Apply"
            );
            let c = glib::MainContext::default();
            while c.pending() {
                c.iteration(false);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    #[ignore = "requires a fresh private XDG, Wayland and D-Bus fixture"]
    fn edit_and_preview_in_settings_without_starting_shell() {
        let root = PathBuf::from(std::env::var("MOSAIC_TEST_LIBRARY_ROOT").unwrap())
            .canonicalize()
            .unwrap();
        assert!(root.starts_with("/tmp"));
        for k in [
            "HOME",
            "XDG_CONFIG_HOME",
            "XDG_RUNTIME_DIR",
            "XDG_DATA_HOME",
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
        let parent = gtk::Window::new();
        let model = gtk::prelude::WidgetExt::display(&parent).monitors();
        let m = model.item(0).and_downcast::<gdk::Monitor>().unwrap();
        let name = m.connector().unwrap();
        let file = super::super::super::config_path();
        assert!(!file.exists());
        let page = settings_page(&parent, Some(&m));
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_child(Some(&page));
        parent.set_child(Some(&scroll));
        parent.present();
        let page: gtk::Widget = page.upcast();
        let min = page.measure(gtk::Orientation::Horizontal, -1).0;
        assert!(
            min <= 420,
            "Wallpaper settings content requires {min}px before the sidebar"
        );
        let apply = child::<gtk::Button>(&page, &|b| {
            matches!(b.label().as_deref(), Some("Apply" | "Применить"))
        })
        .unwrap();
        let color = child::<gtk::Entry>(&page, &|e| {
            e.placeholder_text().is_some_and(|s| s.starts_with('#'))
        })
        .unwrap();
        assert!(
            child::<gtk::Button>(&page, &|b| b
                .label()
                .is_some_and(|v| v.contains("Workshop")))
            .is_some()
        );
        assert!(
            child::<gtk::CheckButton>(&page, &|b| b
                .label()
                .is_some_and(|v| v.contains("Span all") || v.contains("Панорама")))
            .is_some()
        );
        assert!(
            !file.exists(),
            "viewing a native Settings page must not change wallpaper configuration"
        );
        color.set_text("#4671a0");
        apply.emit_clicked();
        wait(|| file.is_file());
        assert_eq!(
            Settings::load(&file).unwrap().outputs[name.as_str()].color,
            [0x46, 0x71, 0xa0]
        );
        let committed = fs::read(&file).unwrap();
        let picture = root.join("preview.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([120, 50, 100, 255]))
            .save(&picture)
            .unwrap();
        preview_in_settings(&parent, &name, picture).unwrap();
        let preview = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Window>().ok())
            .find(|w| w.transient_for().as_ref() == Some(&parent))
            .unwrap();
        assert!(!parent.is_layer_window() && !preview.is_layer_window());
        let test = Editor::new(&parent);
        assert!(
            glib::MainContext::default()
                .block_on(test.save_targets(
                    vec![name.to_string()],
                    Some(Preference {
                        image: Some(root.join("absent.png")),
                        ..Preference::default()
                    })
                ))
                .is_err()
        );
        assert_eq!(fs::read(file).unwrap(), committed);
        preview.close();
        parent.close();
    }
}
