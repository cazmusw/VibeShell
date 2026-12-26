//! Read a bounded preference snapshot before the event loop; serialize writes off-main.
use crate::{
    locale::t,
    workbench::{self, preferences::Prefs},
};
use gtk::{gio, glib, prelude::*};
use std::{
    cell::{Cell, RefCell},
    fs,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    rc::Rc,
};
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Geometry {
    i: i32,
    j: i32,
    max: bool,
}
impl Default for Geometry {
    fn default() -> Self {
        Self {
            i: 1100,
            j: 720,
            max: false,
        }
    }
}
fn parse(s: &str) -> Option<Geometry> {
    let mut parts = s.split_whitespace();
    let i: i32 = parts.next()?.parse().ok()?;
    let j: i32 = parts.next()?.parse().ok()?;
    let max = match parts.next()? {
        "0" => false,
        "1" => true,
        _ => return None,
    };
    (parts.next().is_none() && (350..=8192).contains(&i) && (250..=8192).contains(&j))
        .then_some(Geometry { i, j, max })
}
fn path() -> std::path::PathBuf {
    glib::user_config_dir().join("mosaic-task-manager/window-v1")
}
thread_local! {static GEOM:Cell<Geometry>=Cell::new(Geometry::default());static PREFS:Cell<Prefs>=Cell::new(Prefs::default());}
pub fn preload() {
    PREFS.set(Prefs::read());
    let mut s = String::new();
    if let Ok(f) = fs::File::open(path())
        && f.take(128).read_to_string(&mut s).is_ok()
        && let Some(g) = parse(&s)
    {
        GEOM.set(g);
    }
}
pub fn prefs() -> Prefs {
    PREFS.get()
}
pub fn writer(win: &gtk::ApplicationWindow) -> impl Fn(Prefs) + Clone + 'static {
    let (wake, rx) = async_channel::bounded(1);
    let latest = Rc::new(RefCell::new(None::<Prefs>));
    let pending = latest.clone();
    let weak = win.downgrade();
    glib::spawn_future_local(async move {
        while rx.recv().await.is_ok() {
            let val = pending.borrow_mut().take();
            let Some(p) = val else { continue };
            let _guard = weak
                .upgrade()
                .and_then(|w| w.application())
                .map(|a| a.hold());
            if let Ok(Err(e)) = gio::spawn_blocking(move || p.save()).await
                && let Some(w) = weak.upgrade()
            {
                workbench::show_text(
                    &w,
                    t("Настройки не сохранены", "Preferences were not saved"),
                    &e.to_string(),
                );
            }
        }
    });
    move |p| {
        PREFS.set(p);
        *latest.borrow_mut() = Some(p);
        let _ = wake.try_send(());
    }
}
fn save(g: Geometry) -> std::io::Result<()> {
    let path = path();
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        ".window-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    let result =
        writeln!(f, "{} {} {}", g.i, g.j, u8::from(g.max)).and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
pub fn attach(w: &gtk::ApplicationWindow) {
    let g = GEOM.get();
    w.set_default_size(g.i, g.j);
    if g.max {
        w.maximize();
    }
    let normal = Rc::new(Cell::new(g));
    let cached = normal.clone();
    w.connect_realize(move |w| {
        if let Some(s) = w.surface() {
            let weak = w.downgrade();
            let cache = cached.clone();
            s.connect_layout(move |_, width, height| {
                if weak
                    .upgrade()
                    .is_some_and(|w| !w.is_maximized() && !w.is_fullscreen())
                    && (350..=8192).contains(&width)
                    && (250..=8192).contains(&height)
                {
                    cache.set(Geometry {
                        i: width,
                        j: height,
                        max: false,
                    });
                }
            });
        }
    });
    w.connect_close_request(move |w| {
        let g = Geometry {
            max: w.is_maximized(),
            ..normal.get()
        };
        if GEOM.replace(g) != g {
            let guard = w.application().map(|a| a.hold());
            glib::spawn_future_local(async move {
                let _guard = guard;
                if let Ok(Err(e)) = gio::spawn_blocking(move || save(g)).await {
                    eprintln!("Window size could not be saved: {e}");
                }
            });
        }
        glib::Propagation::Proceed
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn geometry_is_bounded_and_invalid_flags_rejected() {
        assert!(parse("8192 250 1").unwrap().max);
        for s in ["8193 250 1", "500 0 0", "500 400 2", "500 400 0 garbage"] {
            assert!(parse(s).is_none());
        }
    }
    #[test]
    #[ignore = "requires private Wayland display and temporary XDG_CONFIG_HOME"]
    fn geometry_reopens_at_last_nonmaximized_size() {
        gtk::init().unwrap();
        let app = gtk::Application::builder()
            .application_id("org.mosaic.TaskGeometryFixture")
            .flags(gio::ApplicationFlags::NON_UNIQUE)
            .build();
        app.register(None::<&gio::Cancellable>).unwrap();
        fn wait(f: impl Fn() -> bool) {
            let limit = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let ctx = glib::MainContext::default();
            while !f() && std::time::Instant::now() < limit {
                for _ in 0..15 {
                    if !ctx.iteration(false) {
                        break;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(f());
        }
        let w = gtk::ApplicationWindow::builder().application(&app).build();
        attach(&w);
        w.set_default_size(710, 450);
        w.present();
        wait(|| w.is_mapped() && w.width() > 350);
        let (width, height) = (w.width(), w.height());
        w.close();
        wait(|| path().exists());
        let saved = parse(&std::fs::read_to_string(path()).unwrap()).unwrap();
        assert_eq!((saved.i, saved.j), (width, height));
        preload();
        let reopened = gtk::ApplicationWindow::builder().application(&app).build();
        attach(&reopened);
        reopened.present();
        wait(|| reopened.is_mapped() && reopened.width() > 350);
        assert_eq!(
            (reopened.width(), reopened.height()),
            (width, height),
            "restoring must not grow with client-side decorations"
        );
        reopened.close();
    }
}
