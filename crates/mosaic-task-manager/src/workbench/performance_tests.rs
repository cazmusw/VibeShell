use super::*;
use std::time::Duration;
fn spin(until: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !until() && Instant::now() < end {
        let c = glib::MainContext::default();
        for _ in 0..15 {
            if !c.iteration(false) {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(6));
    }
    assert!(until(), "timed out waiting for isolated chart frame");
}

fn find_button(w: &gtk::Widget, icon: &str) -> Option<gtk::Button> {
    if let Some(b) = w.downcast_ref::<gtk::Button>()
        && b.icon_name().as_deref() == Some(icon)
    {
        return Some(b.clone());
    }
    let mut child = w.first_child();
    while let Some(c) = child {
        if let Some(b) = find_button(&c, icon) {
            return Some(b);
        }
        child = c.next_sibling();
    }
    None
}

#[test]
fn hover_uses_rendered_viewport_not_newer_timestamp() {
    let slide = Slide::default();
    let mut series = SeriesHistory::default();
    for (ms, v) in [
        (25_000, Some(12.)),
        (30_000, Some(21.)),
        (35_000, Some(99.)),
    ] {
        series.push(ms, v);
    }
    slide.to.set(35_000);
    slide.displayed_end.set(Some(30_500.));
    assert_eq!(
        slide.hover_reading(&series, 30_000, 1.),
        Some((30_000, Some(21.)))
    );
    slide.displayed_end.set(Some(35_000.));
    assert_eq!(
        slide.hover_reading(&series, 30_000, 1.),
        Some((35_000, Some(99.)))
    );
}
#[test]
#[ignore = "run under the private Wayland/PID/network GTK harness"]
fn timestamped_hardware_gallery_and_missing_sources() {
    gtk::init().unwrap();
    let app = gtk::Application::builder()
        .application_id("org.mosaic.ChartFixture")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    let win = gtk::ApplicationWindow::builder()
        .application(&app)
        .default_width(760)
        .default_height(530)
        .build();
    let ch = Charts::new(&win);
    win.set_child(Some(&ch.root));
    win.present();
    spin(|| plot_visible(ch.canvas.upcast_ref()));
    let scroll = ch
        .root
        .first_child()
        .unwrap()
        .downcast::<gtk::ScrolledWindow>()
        .unwrap();
    let export = find_button(ch.root.upcast_ref(), "document-save-as-symbolic").unwrap();
    assert!(
        !export.is_sensitive(),
        "CSV must be disabled before the first measurement"
    );
    let make = |ms, mem, gpu| {
        let mut t = Telemetry {
            collected_at: Some(ch.origin + Duration::from_millis(ms)),
            ..Default::default()
        };
        t.gauge("cpu:cpu", "CPU", "%", Some(40.));
        for n in 0..12 {
            t.gauge(
                format!("cpu:cpu{n}"),
                format!("CPU{n}"),
                "%",
                Some(10. + n as f64),
            );
        }
        if mem {
            t.gauge("memory:used", "Used memory", "B", Some(8000.));
        }
        if gpu {
            t.gauge_generation(
                "gpu:card0:busy",
                "GPU busy",
                "%",
                Some(87.),
                Some("card-instance-a".into()),
            );
        }
        t
    };
    let id = || {
        ch.data
            .borrow()
            .keys
            .get(ch.picker.selected() as usize)
            .cloned()
    };
    ch.update(&make(100, false, false), true);
    assert!(export.is_sensitive());
    ch.select_section("gpu");
    assert!(
        !export.is_sensitive()
            && export
                .tooltip_text()
                .as_deref()
                .is_some_and(|s| !s.is_empty())
    );
    assert_eq!(id(), None, "a missing GPU must not silently open CPU");
    ch.update(&make(200, true, false), true);
    assert_eq!(
        id(),
        None,
        "a new unrelated counter must not replace the missing GPU"
    );
    ch.update(&make(400, true, true), true);
    assert!(export.is_sensitive());
    let source_a = id().unwrap();
    assert!(source_a.starts_with("gpu:card0") && source_a.ends_with(":busy"));
    ch.update(&make(600, true, false), false);
    assert_eq!(
        id(),
        None,
        "device loss must not silently switch the inspected graph"
    );
    ch.update(&make(800, true, true), true);
    assert_eq!(id().as_deref(), Some(source_a.as_str()));
    assert_eq!(
        ch.data.borrow().all[&source_a]
            .history
            .recent(800, 800)
            .collect::<Vec<_>>(),
        vec![(400, Some(87.)), (600, None), (800, Some(87.))]
    );
    // Two different physical/source instances have the very same display name.
    // Replacing A with B must neither display B silently nor mix histories.
    let mut swapped = make(850, true, false);
    swapped.gauge_generation(
        "gpu:card0:busy",
        "GPU busy",
        "%",
        Some(26.),
        Some("card-instance-b".into()),
    );
    ch.update(&swapped, true);
    assert_eq!(id(), None);
    assert!(!export.is_sensitive());
    ch.select_section("gpu");
    let source_b = id().unwrap();
    assert_ne!(source_a, source_b);
    assert_eq!(
        ch.data.borrow().all[&source_b]
            .history
            .recent(850, 850)
            .collect::<Vec<_>>(),
        vec![(850, Some(26.))]
    );
    assert!(export.is_sensitive());
    assert_eq!(
        ch.data.borrow().all[&source_b].name,
        "GPU busy",
        "opaque generation must not leak into display names"
    );
    // Returning to known A preserves only A's legitimate points; no B values in A.
    ch.update_memory(Some((6, 16)));
    ch.select_section("memory");
    assert!(ch.memory.is_visible());
    assert_eq!(ch.memory.fraction(), 0.375);
    ch.search("cpu:cpu3");
    ch.quick.deck.set_expanded(true);
    spin(|| ch.quick.deck.is_mapped());
    assert_eq!(id().as_deref(), Some("cpu:cpu3"));
    assert!(!ch.memory.is_visible());
    // Changing the selected counter must not replace its picker model or its history.
    ch.update(&make(900, true, true), true);
    let old_model = ch.picker.model().unwrap();
    ch.update(&make(950, true, true), true);
    assert_eq!(ch.picker.model().unwrap(), old_model);
    assert_eq!(
        ch.data.borrow().all["cpu:cpu3"]
            .history
            .recent(950, 1000)
            .count(),
        8
    );
    let opts = ch.canvas.settings();
    let old = opts.property::<bool>("gtk-enable-animations");
    opts.set_property("gtk-enable-animations", false);
    ch.update(&make(1100, true, true), true);
    assert!(ch.slide.tick.borrow().is_none());
    assert_eq!(ch.slide.end(), 1100.);
    opts.set_property("gtk-enable-animations", true);
    scroll.vadjustment().set_value(0.);
    spin(|| plot_visible(ch.canvas.upcast_ref()));
    ch.update(&make(1300, true, true), true);
    assert!(ch.slide.tick.borrow().is_some());
    spin(|| ch.slide.tick.borrow().is_none());
    // Force vertical overflow, then scroll while a graph animation has started.
    // The canvas remains mapped: the old state-only check would keep ticking.
    let spacer = gtk::Box::new(gtk::Orientation::Vertical, 0);
    spacer.set_height_request(900);
    let viewport_content = scroll
        .child()
        .unwrap()
        .downcast::<gtk::Viewport>()
        .unwrap()
        .child()
        .unwrap()
        .downcast::<gtk::Box>()
        .unwrap();
    viewport_content.append(&spacer);
    spin(|| scroll.vadjustment().upper() - scroll.vadjustment().page_size() > 700.);
    ch.update(&make(1550, true, true), true);
    assert!(
        ch.slide.tick.borrow().is_some(),
        "must begin an actual visible transition"
    );
    // Make time expiry impossible during the assertion. This isolates clipping
    // from a timeout on slower test hardware.
    ch.slide
        .start
        .set(Some(Instant::now() + Duration::from_secs(30)));
    scroll
        .vadjustment()
        .set_value(scroll.vadjustment().upper() - scroll.vadjustment().page_size());
    spin(|| {
        ch.canvas
            .compute_bounds(&scroll)
            .is_some_and(|b| b.y() + b.height() <= 0.)
    });
    assert!(
        ch.canvas.is_mapped(),
        "scrolling should not unmap the fixture"
    );
    spin(|| ch.slide.tick.borrow().is_none());
    assert!(
        !plot_visible(ch.canvas.upcast_ref()),
        "fully clipped canvas must not be visible"
    );
    ch.update(&make(1600, true, true), true);
    assert!(
        ch.slide.tick.borrow().is_none(),
        "offscreen sample must not start a new tick"
    );
    scroll.vadjustment().set_value(0.);
    spin(|| plot_visible(ch.canvas.upcast_ref()));
    ch.update(&make(1650, true, true), true);
    assert!(ch.slide.tick.borrow().is_some(), "visible graph resumes");
    ch.root.set_visible(false);
    spin(|| !ch.canvas.is_mapped());
    assert!(ch.slide.tick.borrow().is_none());
    ch.update(&make(1700, true, true), true);
    assert!(ch.slide.tick.borrow().is_none());
    // Unknown source identity must not permit fabricated continuity.
    let mut unknown = make(1800, true, false);
    unknown.gauge("gpu:card0:busy", "Unknown GPU", "%", Some(11.));
    ch.update(&unknown, false);
    let mut again = make(1900, true, false);
    again.gauge("gpu:card0:busy", "Unknown GPU", "%", Some(55.));
    ch.update(&again, false);
    let d = ch.data.borrow();
    let key = d.keys.iter().find(|k| k.starts_with("gpu:card0")).unwrap();
    assert_eq!(
        d.all[key].history.recent(1900, 1900).collect::<Vec<_>>(),
        vec![(1900, Some(55.))]
    );
    drop(d);
    opts.set_property("gtk-enable-animations", old);
    win.close();
}
#[test]
fn copied_summary_reports_the_visible_source_and_range_without_carrying_a_missing_current_reading()
{
    let mut stream = Stream {
        name: "Fixture metric".into(),
        unit: "%".into(),
        ..Default::default()
    };
    stream.history.push(1000, Some(990.));
    stream.history.push(65000, Some(7.));
    stream.history.push(70000, None);
    let data = Data {
        last: 70000,
        keys: vec!["cpu:pc".into()],
        all: BTreeMap::from([("cpu:pc".into(), stream)]),
        notes: vec![],
        memory: None,
    };
    let text = summary_text(&data, 0, 1);
    assert!(text.contains("Fixture metric") && text.contains('7') && !text.contains("990"));
    assert!(text.contains(t("нет данных", "no reading")));
    assert!(!summary_text(&data, 99, 1).contains("Fixture metric"));
}
