use super::*;
use std::time::{Duration, Instant};
fn fixture(i: i32) -> Process {
    let root = 1 + ((i - 1) / 60) * 60;
    Process {
        identity: Identity::fixture(i, i as u64),
        name: format!("fixture-{i:05}"),
        fd_count: Some(21),
        elapsed_seconds: Some(16),
        service: None,
        tcp_bps: Some((1500, 300)),
        tcp_observed_bytes: Some((123400, 3000)),
        rss_kib: Some(if i % 20 == 0 { 7 * 1024 * 1024 } else { 500 }),
        vm_kib: Some(32768),
        gpu_vram_bytes: (i % 4 == 0).then_some(32 << 20),
        gpu_busy_pct: (i % 11 == 0).then_some(98),
        read_write_bps: Some((7, 90)),
        uid: 1000,
        app_scope: Some(format!("app-test-{root}.scope")),
        user: "fixture".into(),
        own: true,
        state: "Работает",
        threads: 2,
        nice: 0,
        parent: if i == root { 0 } else { root },
        ticks: i as u64,
        cpu: Some(if i % 13 == 0 { 999 } else { 1 }),
        io: Some((30, 80)),
        disk: Some(97),
        can_terminate: false,
    }
}
fn spin(until: impl Fn() -> bool) {
    let ctx = glib::MainContext::default();
    let end = Instant::now() + Duration::from_secs(8);
    while !until() && Instant::now() < end {
        for _ in 0..15 {
            if !ctx.iteration(false) {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(until(), "timed out while filtering synthetic GTK model");
}
#[test]
#[ignore = "run under the isolated Labwc smoke harness with a private Wayland display"]
fn virtualized_model_retains_identity_across_six_thousand_rows() {
    gtk::init().unwrap();
    let search = gtk::SearchEntry::new();
    let mine = gtk::CheckButton::new();
    let filters = gtk::DropDown::from_strings(&["All"]);
    let table = Table::new(&mine, &search, &filters);
    let window = gtk::Window::builder()
        .default_width(680)
        .default_height(440)
        .child(&table.scroll)
        .build();
    window.present();
    spin(|| table.view.is_mapped());
    let mut rows: Vec<_> = (1..=6000).map(fixture).collect();
    let now = Instant::now();
    table.update(&rows, None);
    spin(|| table.filtered.pending() == 0 && table.selection.n_items() == 100);
    let head = table
        .selection
        .item(0)
        .and_downcast::<glib::BoxedAnyObject>()
        .unwrap();
    assert_eq!(head.borrow::<Row>().members, 60);
    assert_eq!(head.borrow::<Row>().resources.fds, Some(1260));
    table.selection.set_selected(0);
    assert!(table.toggle_group());
    spin(|| table.filtered.pending() == 0 && table.selection.n_items() == 159);
    table.set_grouped(false);
    spin(|| table.filtered.pending() == 0 && table.selection.n_items() == 6000);
    table.selection.set_selected(3711);
    let id = selected_process(&table.selection).unwrap().identity;
    for p in &mut rows {
        p.ticks += 1;
    }
    table.update(&rows, None);
    spin(|| {
        table.filtered.pending() == 0
            && selected_process(&table.selection).is_some_and(|p| p.identity == id)
    });
    // A reused PID is a different identity; do not silently select its replacement.
    rows.retain(|p| p.identity != id);
    let mut new = fixture(id.pid);
    new.identity = Identity::fixture(id.pid, 999_999);
    rows.push(new);
    table.update(&rows, None);
    spin(|| table.filtered.pending() == 0);
    assert!(selected_process(&table.selection).is_none());
    println!(
        "6000 generated rows, 100 groups, ascending and high counters + missing values, stable selection and PID replacement: {:.2?}",
        now.elapsed()
    );
    window.close();
}
