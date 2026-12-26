//! Only run via the private-display/PID/bus fixture. No user process, real Polkit agent,
//! filesystem service, or desktop session is a target. The test only CANCELS elevation.
use super::*;
use crate::actions::{self, Op};
use std::{
    cell::Cell,
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};
fn until<T>(what: &str, mut get: impl FnMut() -> Option<T>) -> T {
    let limit = Instant::now() + Duration::from_secs(5);
    let ctx = glib::MainContext::default();
    loop {
        for _ in 0..32 {
            if !ctx.pending() {
                break;
            }
            ctx.iteration(false);
        }
        if let Some(t) = get() {
            return t;
        }
        assert!(Instant::now() < limit, "Timed out: {what}");
        std::thread::sleep(Duration::from_millis(6));
    }
}
fn widgets(w: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut out = vec![w.clone()];
    let mut k = 0;
    while k < out.len() {
        let mut ch = out[k].first_child();
        while let Some(child) = ch {
            ch = child.next_sibling();
            out.push(child);
        }
        k += 1;
    }
    out
}
fn windows() -> impl Iterator<Item = gtk::Window> {
    gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Window>().ok())
        .filter(|w| w.is_visible())
}
fn btn(w: &gtk::Window, text: &str) -> Option<gtk::Button> {
    widgets(w.upcast_ref())
        .into_iter()
        .filter_map(|x| x.downcast::<gtk::Button>().ok())
        .find(|b| b.label().as_deref() == Some(text))
}
fn button_and_label(button: &str, needle: &str) -> Option<gtk::Button> {
    windows().find_map(|w| {
        let matching = widgets(w.upcast_ref())
            .into_iter()
            .filter_map(|x| x.downcast::<gtk::Label>().ok())
            .any(|l| l.text().contains(needle));
        matching.then(|| btn(&w, button)).flatten()
    })
}
#[test]
#[ignore = "requires private actions fixture with headless display, nonprivileged uid, isolated PID namespace and inert pkexec"]
fn private_actions_dialog_roundtrip() {
    let home = std::env::var_os("HOME").unwrap();
    assert!(
        Path::new(&home)
            .parent()
            .and_then(Path::file_name)
            .unwrap()
            .to_string_lossy()
            .starts_with("mosaic-table-")
    );
    let stub = fs::metadata("/usr/bin/pkexec").unwrap();
    let noop = fs::metadata("/run/current-system/sw/bin/true").unwrap();
    assert_eq!(
        (stub.dev(), stub.ino()),
        (noop.dev(), noop.ino()),
        "Only the inert private fixture is allowed"
    );
    assert!(!Path::new("/run/wrappers/bin/pkexec").exists());
    gtk::init().unwrap();
    let app = gtk::Application::builder()
        .application_id("org.mosaic.PrivateActionsFixture")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    let window = gtk::ApplicationWindow::builder()
        .application(&app)
        .title("Private actions fixture")
        .build();
    window.present();
    let pid = processes::launch_task(&["sleep".into(), "25".into()], None, None, None).unwrap();
    let p = processes::snapshot()
        .unwrap()
        .into_iter()
        .find(|p| p.identity.pid == pid as i32)
        .unwrap();
    let id = p.identity;
    let (old, mask) = processes::managed_policy(id).unwrap();
    let new = (old + 1).min(19);
    let go = |op, value: &str, approve: bool| {
        actions::invoke(&window, &p, op);
        let form = until("scheduling editor", || {
            windows().find(|w| w.title().as_deref() == Some(actions::name(op)))
        });
        let edit = widgets(form.upcast_ref())
            .into_iter()
            .find_map(|x| x.downcast::<gtk::Entry>().ok())
            .unwrap();
        edit.set_text(value);
        btn(&form, t("Продолжить…", "Continue…"))
            .unwrap()
            .emit_clicked();
        let button = if approve {
            t("Подтвердить", "Confirm")
        } else {
            t("Отмена", "Cancel")
        };
        until("confirmation for exact pinned PID", || {
            button_and_label(button, &format!("PID {}", id.pid))
        })
        .emit_clicked();
    };
    go(Op::Nice, &new.to_string(), false);
    assert_eq!(processes::managed_policy(id).unwrap().0, old);
    go(Op::Nice, &new.to_string(), true);
    until("kernel nice changed", || {
        (processes::managed_policy(id).unwrap().0 == new).then_some(())
    });
    let first = mask.split([',', '-']).next().unwrap();
    go(Op::Affinity, first, true);
    until("kernel affinity changed", || {
        (processes::managed_policy(id).unwrap().1 == first).then_some(())
    });
    let cancelled = Rc::new(Cell::new(None));
    let result = cancelled.clone();
    let w = window.clone();
    glib::spawn_future_local(async move {
        result.set(Some(
            actions::confirm_elevated(
                &w,
                &[
                    "/fixture/installed-program".into(),
                    "two literal words".into(),
                ],
            )
            .await,
        ));
    });
    until("literal argument visible in elevation confirmation", || {
        button_and_label(t("Отмена", "Cancel"), "two literal words")
    })
    .emit_clicked();
    assert!(!until("cancelled without launch", || cancelled.get()));
    processes::terminate(id, false).unwrap();
    window.close();
}
