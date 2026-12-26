use gtk::{gio, glib, prelude::*};
use std::time::{Duration, Instant};
fn wait(f: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(8);
    let ctx = glib::MainContext::default();
    while !f() && Instant::now() < end {
        for _ in 0..15 {
            if !ctx.iteration(false) {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(f(), "native sampling gate timed out");
}
fn find<T: IsA<gtk::Widget> + glib::types::StaticType>(
    root: &gtk::Widget,
    test: &impl Fn(&T) -> bool,
) -> Option<T> {
    if let Ok(widget) = root.clone().downcast::<T>()
        && test(&widget)
    {
        return Some(widget);
    }
    let mut child = root.first_child();
    while let Some(w) = child {
        child = w.next_sibling();
        if let Some(v) = find(&w, test) {
            return Some(v);
        }
    }
    None
}
fn count(s: &gtk::Label) -> Option<u32> {
    s.text().split_whitespace().find_map(|s| s.parse().ok())
}
#[test]
#[ignore = "uses only test-owned children in isolated PID+network namespaces and private GTK"]
fn pause_timer_manual_refresh_and_resume_use_real_sampler() {
    assert!(
        std::env::var("XDG_RUNTIME_DIR")
            .unwrap()
            .starts_with("/tmp/mosaic-table-")
    );
    gtk::init().unwrap();
    let app = gtk::Application::builder()
        .application_id("org.mosaic.TaskGateFixture")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    let win = crate::window::build(&app);
    win.present();
    let root = win.clone().upcast::<gtk::Widget>();
    let status = find::<gtk::Label>(&root, &|s| s.has_css_class("task-readout")).unwrap();
    let toolbar = find::<gtk::Box>(&root, &|w| w.has_css_class("task-instruments"))
        .unwrap()
        .upcast::<gtk::Widget>();
    let speed = find::<gtk::DropDown>(&toolbar, &|_| true).unwrap();
    speed.set_selected(0);
    let button = find::<gtk::Button>(&toolbar, &|b| {
        b.icon_name().as_deref() == Some("view-refresh-symbolic")
    })
    .unwrap();
    wait(|| count(&status).is_some());
    let baseline = count(&status).unwrap();
    gio::prelude::ActionGroupExt::activate_action(&win, "paused", None);
    let paused = status.text();
    let mut children = Vec::new();
    for _ in 0..2 {
        children.push(
            std::process::Command::new("/run/current-system/sw/bin/sleep")
                .arg("4")
                .spawn()
                .unwrap(),
        );
    }
    let until = Instant::now() + Duration::from_millis(650);
    wait(|| Instant::now() >= until);
    assert_eq!(
        status.text(),
        paused,
        "old scheduled wake published a post-pause reading"
    );
    button.emit_clicked();
    wait(|| count(&status).is_some_and(|n| n >= baseline + 2));
    let manual = status.text();
    children.push(
        std::process::Command::new("/run/current-system/sw/bin/sleep")
            .arg("4")
            .spawn()
            .unwrap(),
    );
    speed.set_selected(1);
    let until = Instant::now() + Duration::from_millis(650);
    wait(|| Instant::now() >= until);
    assert_eq!(
        status.text(),
        manual,
        "changing the interval must not sample while paused"
    );
    gio::prelude::ActionGroupExt::activate_action(&win, "paused", None);
    wait(|| count(&status).is_some_and(|n| n >= baseline + 3));
    println!(
        "PASS native Pause blocked stale 250ms timer; explicit Refresh sampled two private children, settings wake stayed paused, Resume sampled third"
    );
    win.close();
    for mut child in children {
        let _ = child.wait();
    }
}
