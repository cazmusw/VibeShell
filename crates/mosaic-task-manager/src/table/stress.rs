use super::*;
use std::time::{Duration, Instant};
pub(crate) fn fixture(i: i32) -> Process {
    let root = 1 + ((i - 1) / 60) * 60;
    Process {
        identity: Identity::fixture(i, i as u64),
        name: format!("fixture-{i:05}"),
        exe_name: None,
        exe_identity: Some((7, i as u64)),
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
        cpu_core: None,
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
    super::layout::preload();
    let search = gtk::SearchEntry::new();
    let mine = gtk::CheckButton::new();
    let filters = gtk::DropDown::from_strings(&["All", "Apps", "System", "Running", "CPU ≥ 10%"]);
    let table = Table::new(&mine, &search, &filters);
    let window = gtk::Window::builder()
        .default_width(680)
        .default_height(440)
        .child(&table.scroll)
        .build();
    window.present();
    spin(|| table.view.is_mapped());
    // Native header menu and keyboard chooser must mutate the same live layout.
    let disk = (0..table.view.columns().n_items())
        .filter_map(|i| {
            table
                .view
                .columns()
                .item(i)
                .and_downcast::<gtk::ColumnViewColumn>()
        })
        .find(|c| c.id().as_deref() == Some("disk"))
        .unwrap();
    assert!(disk.header_menu().is_some() && disk.is_visible());
    table
        .view
        .activate_action("columns.show-disk", None)
        .unwrap();
    assert!(!disk.is_visible());
    table.view.activate_action("columns.reset", None).unwrap();
    assert!(disk.is_visible());
    let mut rows: Vec<_> = (1..=6000).map(fixture).collect();
    let unit = crate::processes::ServiceRef {
        system: false,
        unit: "Example@Case.service".into(),
    };
    rows[41].service = Some(unit.clone());
    rows[42].service = Some(unit);
    rows[42].own = false;
    let now = Instant::now();
    table.update(&rows, None);
    spin(|| !table.running.get() && table.selection.n_items() == 100);
    let head = table
        .selection
        .item(0)
        .and_downcast::<glib::BoxedAnyObject>()
        .unwrap();
    let expanded_root = head.borrow::<Row>().group;
    assert_eq!(head.borrow::<Row>().members, 60);
    assert_eq!(head.borrow::<Row>().resources.fds, Some(1260));
    table.selection.select_item(0, true);
    assert!(table.toggle_group());
    spin(|| !table.running.get() && table.selection.n_items() == 159);
    // Reproduce the upstream GTK lifetime bug before flattening the table:
    // a realized category header is a distinct widget, never a data row.
    fn section_labels(widget: &gtk::Widget) -> Vec<gtk::Widget> {
        let mut work = vec![widget.clone()];
        let mut labels = Vec::new();
        while let Some(w) = work.pop() {
            if w.has_css_class("task-category-heading") && w.is_mapped() {
                labels.push(w.clone());
            }
            let mut child = w.first_child();
            while let Some(c) = child {
                child = c.next_sibling();
                work.push(c);
            }
        }
        labels
    }
    let assert_headers = || {
        spin(|| !section_labels(table.view.upcast_ref()).is_empty());
        for label in section_labels(table.view.upcast_ref()) {
            let parent = label.parent().expect("realized header parent");
            assert_eq!(parent.first_child().as_ref(), Some(&label));
            assert_eq!(
                parent.last_child().as_ref(),
                Some(&label),
                "a native category header must not receive process column cells"
            );
        }
    };
    assert_headers();
    let section_sort_before = table.sections.section_sorter();
    let model_before = table.view.model();
    let factory_before = table.view.header_factory();
    let selected_before = selected_ids(&table.selection);
    let name = table
        .view
        .columns()
        .item(0)
        .and_downcast::<gtk::ColumnViewColumn>()
        .unwrap();
    assert_eq!(name.id().as_deref(), Some("name"));
    table.view.grab_focus();
    table
        .view
        .scroll_to(0, Some(&name), gtk::ListScrollFlags::FOCUS, None);
    spin(|| table.cells.focus_key(&table.view) == Some(expanded_root));

    let primary_before = table
        .view
        .sorter()
        .and_downcast::<gtk::ColumnViewSorter>()
        .and_then(|s| s.primary_sort_column())
        .expect("clean Processes sort");
    // Use the same accessible, stateful action as the real header menu.
    table
        .view
        .activate_action("columns.show-fds", None)
        .unwrap();
    let fds = (0..table.view.columns().n_items())
        .filter_map(|i| {
            table
                .view
                .columns()
                .item(i)
                .and_downcast::<gtk::ColumnViewColumn>()
        })
        .find(|c| c.id().as_deref() == Some("fds"))
        .unwrap();
    assert!(fds.is_visible());
    assert_headers();
    assert_eq!(selected_before, selected_ids(&table.selection));
    assert_eq!(
        table
            .view
            .sorter()
            .and_downcast::<gtk::ColumnViewSorter>()
            .and_then(|s| s.primary_sort_column()),
        Some(primary_before.clone())
    );
    table
        .view
        .activate_action("columns.show-fds", None)
        .unwrap();
    assert!(!fds.is_visible());
    assert_headers();
    let original_pos = (0..table.view.columns().n_items())
        .find(|i| table.view.columns().item(*i).as_ref() == Some(primary_before.upcast_ref()))
        .expect("primary column belongs to view");
    assert_ne!(original_pos, 0);
    super::layout::move_to(&table.view, &primary_before, 0);
    assert_eq!(
        table.view.columns().item(0).as_ref(),
        Some(primary_before.upcast_ref())
    );
    assert_eq!(
        table
            .view
            .sorter()
            .and_downcast::<gtk::ColumnViewSorter>()
            .and_then(|s| s.primary_sort_column()),
        Some(primary_before.clone()),
        "moving a sorted column must not clear its sort"
    );
    super::layout::move_to(&table.view, &primary_before, original_pos as usize);
    assert_headers();
    assert_eq!(selected_before, selected_ids(&table.selection));
    assert_eq!(table.sections.section_sorter(), section_sort_before);
    assert_eq!(table.view.model(), model_before);
    assert_eq!(table.view.header_factory(), factory_before);
    assert_eq!(table.cells.focus_key(&table.view), Some(expanded_root));
    println!("PASS grouped category headers remain free of column cells while toggling visibility");

    table.set_grouped(false);
    spin(|| !table.running.get() && table.selection.n_items() == 6000);
    table.selection.select_item(3711, true);
    let id = selected_process(&table.selection).unwrap().identity;
    let selected_object = table.selection.item(3711).unwrap();
    let splices = Rc::new(Cell::new(0));
    let observed = splices.clone();
    table
        .store
        .connect_items_changed(move |_, _, _, _| observed.set(observed.get() + 1));
    for p in &mut rows {
        p.ticks += 1;
        p.rss_kib = p.rss_kib.map(|n| n + 4);
    }
    table.update(&rows, None);
    spin(|| {
        !table.running.get() && selected_process(&table.selection).is_some_and(|p| p.identity == id)
    });
    assert_eq!(
        splices.get(),
        0,
        "counter-only samples must never churn model membership"
    );
    assert_eq!(
        table.selection.item(3711).unwrap(),
        selected_object,
        "GTK row identity must survive data refresh"
    );
    assert!(
        table.view.model().unwrap().is::<gtk::MultiSelection>(),
        "real accessible multi-select model"
    );
    table.selection.select_item(3712, false);
    let both = selected_ids(&table.selection);
    assert_eq!(both.len(), 2);
    assert!(selected_process(&table.selection).is_none());
    table.view.grab_focus();
    table.scroll.vadjustment().set_value(1790.);
    let scroll = table.scroll.vadjustment().value();
    for p in &mut rows {
        p.ticks += 1;
    }
    table.update(&rows, None);
    spin(|| !table.running.get());
    assert_eq!(selected_ids(&table.selection), both);
    assert_eq!(table.scroll.vadjustment().value(), scroll);
    assert!(gtk::prelude::GtkWindowExt::focus(&window).is_some_and(|f| f
        == table.view.clone().upcast::<gtk::Widget>()
        || f.is_ancestor(&table.view)));
    // Structural reorder/insert above the viewport. Keep a real visible cell anchor,
    // its pixel offset and both selected identities, not merely adjustment.value().
    let name = table
        .view
        .columns()
        .item(0)
        .and_downcast::<gtk::ColumnViewColumn>()
        .unwrap();
    table
        .view
        .sort_by_column(Some(&name), gtk::SortType::Ascending);
    spin(|| !table.running.get());
    table.scroll.vadjustment().set_value(12_390.);
    let end = Instant::now() + Duration::from_millis(150);
    spin(|| Instant::now() >= end);
    let anchor = table
        .cells
        .anchor(&table.view, &table.scroll)
        .expect("visible anchor");
    for p in rows.iter_mut().filter(|p| p.identity.pid > 5900).take(30) {
        p.name = format!("aaa-{}", p.identity.pid);
    }
    for i in 6001..=6035 {
        let mut p = fixture(i);
        p.name = format!("aaa-new-{i}");
        rows.push(p);
    }
    table.update(&rows, None);
    table.rebuild();
    spin(|| !table.running.get() && table.selection.n_items() == 6035);
    let end = Instant::now() + Duration::from_millis(200);
    spin(|| Instant::now() >= end);
    let after = table
        .cells
        .anchor(&table.view, &table.scroll)
        .expect("restored visible anchor");
    assert_eq!(
        after.id, anchor.id,
        "structural changes lost the visible identity"
    );
    assert!(
        (after.y - anchor.y).abs() <= 2.,
        "structural offset drift: {} -> {}",
        anchor.y,
        after.y
    );
    assert_eq!(
        selected_ids(&table.selection)
            .into_iter()
            .collect::<HashSet<_>>(),
        both.iter().copied().collect()
    );
    println!(
        "PASS structural reorder + 35 insertions above viewport retained same visible identity and offset {:.1}px -> {:.1}px",
        anchor.y, after.y
    );
    rows.retain(|p| p.identity.pid <= 6000);
    for p in &mut rows {
        p.name = format!("fixture-{:05}", p.identity.pid);
    }
    table.update(&rows, None);
    table.rebuild();
    spin(|| !table.running.get() && table.selection.n_items() == 6000);
    let pos = table.order.borrow().iter().position(|k| *k == id).unwrap();
    table.selection.select_item(pos as u32, true);
    // A reused PID is a different identity; do not silently select its replacement.
    rows.retain(|p| p.identity != id);
    let mut new = fixture(id.pid);
    new.identity = Identity::fixture(id.pid, 999_999);
    rows.push(new);
    table.update(&rows, None);
    spin(|| !table.running.get());
    assert!(selected_process(&table.selection).is_none());
    let pid = (0..table.view.columns().n_items())
        .filter_map(|i| {
            table
                .view
                .columns()
                .item(i)
                .and_downcast::<gtk::ColumnViewColumn>()
        })
        .find(|c| c.id().as_deref() == Some("pid"))
        .unwrap();
    table
        .view
        .sort_by_column(Some(&pid), gtk::SortType::Descending);
    spin(|| {
        !table.running.get()
            && table
                .selection
                .item(0)
                .and_downcast::<glib::BoxedAnyObject>()
                .is_some_and(|o| o.borrow::<Row>().process.identity.pid == 6000)
    });
    search.set_search_delay(0);
    search.set_text("unit:user:Example@Case.service");
    spin(|| !table.running.get() && table.selection.n_items() == 2);
    mine.set_active(true);
    spin(|| !table.running.get() && table.selection.n_items() == 1);
    filters.set_selected(4);
    spin(|| !table.running.get() && table.selection.n_items() == 0);
    filters.set_selected(0);
    mine.set_active(false);
    search.set_text("unit:user:example@case.service");
    spin(|| !table.running.get() && table.selection.n_items() == 0);
    println!("PASS actual GTK mixed-case unit search respects My processes and CPU filter");
    rows[42].own = true;
    table.update(&rows, None);
    search.set_text("fixture-00042");
    spin(|| !table.running.get() && table.selection.n_items() == 1);
    search.set_text("fixture");
    spin(|| !table.running.get() && table.selection.n_items() == 6000);
    let sample_id = rows.iter().find(|r| r.identity.pid == 42).unwrap().identity;
    table.index_search(true);
    table.set_search_snapshot(Arc::new(HashMap::from([(
        sample_id,
        Arc::from("fixture /tmp/synthetic-path --only-marker"),
    )])));
    search.set_text("--only-marker");
    spin(|| {
        !table.running.get()
            && table.selection.n_items() == 1
            && table.summary.text().contains("1 / 6000")
    });
    assert_eq!(
        table
            .selection
            .item(0)
            .and_downcast::<glib::BoxedAnyObject>()
            .unwrap()
            .borrow::<Row>()
            .process
            .identity,
        sample_id
    );
    table.index_search(false);
    spin(|| !table.running.get() && table.selection.n_items() == 0);
    search.set_text("");
    spin(|| !table.running.get() && table.selection.n_items() == 6000);
    pid.set_fixed_width(139);
    super::layout::move_to(&table.view, &pid, 0);
    table
        .view
        .sort_by_column(Some(&pid), gtk::SortType::Descending);
    let existing = table.view.columns();
    let fds = (0..existing.n_items())
        .filter_map(|i| existing.item(i).and_downcast::<gtk::ColumnViewColumn>())
        .find(|c| c.id().as_deref() == Some("fds"))
        .unwrap();
    table
        .view
        .activate_action("columns.show-fds", None)
        .unwrap();
    assert!(fds.is_visible());
    let config = glib::user_config_dir().join("mosaic-task-manager/columns-v2");
    spin(|| {
        std::fs::read_to_string(&config).is_ok_and(|s| {
            s.split_once("[details]\n").is_some_and(|(main, details)| {
                !main.starts_with("[processes]\npid\t1\t139")
                    && details.starts_with("pid\t1\t139")
                    && details.contains("fds\t1\t")
                    && details.contains("sort\tpid\tdesc")
            })
        })
    });
    super::layout::preload();
    let twin = Table::new(
        &gtk::CheckButton::new(),
        &gtk::SearchEntry::new(),
        &gtk::DropDown::from_strings(&["All"]),
    );
    let first_process = twin
        .view
        .columns()
        .item(0)
        .and_downcast::<gtk::ColumnViewColumn>()
        .unwrap();
    assert_eq!(
        first_process.id().as_deref(),
        Some("name"),
        "Details resize must not change Processes"
    );
    twin.update(&rows, None);
    spin(|| !twin.running.get() && twin.selection.n_items() > 0);
    // Sandboxes may deliberately withhold boot identity. Restoration must then fail closed.
    if super::layout::can_restore_groups() {
        assert!(
            twin.expanded.borrow().contains(&expanded_root),
            "reopening the same profile should preserve the live group"
        );
    }
    twin.set_grouped(false);
    let first = twin
        .view
        .columns()
        .item(0)
        .and_downcast::<gtk::ColumnViewColumn>()
        .unwrap();
    assert_eq!(first.id().as_deref(), Some("pid"));
    assert_eq!(first.fixed_width(), 139);
    assert!(super::columns::grouped_sort(&twin.view).unwrap().1);
    drop(twin);
    let cpu = (0..existing.n_items())
        .filter_map(|i| existing.item(i).and_downcast::<gtk::ColumnViewColumn>())
        .find(|c| c.id().as_deref() == Some("cpu"))
        .unwrap();
    table
        .view
        .sort_by_column(Some(&cpu), gtk::SortType::Descending);
    spin(|| !table.running.get());
    profile(&table, rows);
    println!(
        "6000 generated rows, 100 groups, ascending and high counters + missing values, stable selection and PID replacement: {:.2?}",
        now.elapsed()
    );
    window.close();
}

/// Two real immutable snapshots alternate at the fastest production sampling cadence.
/// This measures the GTK projection/display path, not host collection or compositor presentation.
fn profile(table: &Table, mut input: Vec<Process>) {
    let a: Arc<[Process]> = Arc::from(input.as_slice());
    for x in &mut input {
        x.cpu = x.cpu.map(|v| 999u32.saturating_sub(v));
        x.rss_kib = x.rss_kib.map(|v| v + 123);
        x.ticks += 100;
    }
    let b: Arc<[Process]> = input.into();
    let frames = Rc::new(RefCell::new(Vec::<i64>::new()));
    let vals = frames.clone();
    let handle = table.view.add_tick_callback(move |_, c| {
        vals.borrow_mut().push(c.frame_time());
        glib::ControlFlow::Continue
    });
    fn self_stats() -> (u64, u64) {
        let rss = std::fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .find_map(|s| {
                s.strip_prefix("VmRSS:")
                    .and_then(|v| v.split_whitespace().next()?.parse().ok())
            })
            .unwrap_or(0);
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
        let (_, fields) = stat.rsplit_once(") ").unwrap();
        let ticks = fields
            .split_ascii_whitespace()
            .skip(11)
            .take(2)
            .filter_map(|s| s.parse::<u64>().ok())
            .sum();
        (rss, ticks)
    }
    let warmup = self_stats();
    let mut hot = warmup;
    let mut max_rss = warmup.0;
    let start = Instant::now();
    for i in 0..40u32 {
        if i == 8 {
            hot = self_stats();
        }
        table
            .scroll
            .vadjustment()
            .set_value(1000. + f64::from(i % 6) * 210.);
        table.update_rows(if i % 2 == 0 { a.clone() } else { b.clone() }, None);
        spin(|| !table.running.get());
        max_rss = max_rss.max(self_stats().0);
        let at = start + Duration::from_millis(u64::from(i + 1) * 250);
        spin(|| Instant::now() >= at);
    }
    handle.remove();
    let after = self_stats();
    let mut deltas: Vec<_> = frames.borrow().windows(2).map(|w| w[1] - w[0]).collect();
    deltas.sort_unstable();
    assert!(deltas.len() >= 25);
    assert_eq!(table.selection.n_items(), 6000);
    assert_eq!(table.items.borrow().len(), 6000);
    let children = table.cells.bound_count();
    assert!(
        children > 0 && children < 6000,
        "cells must be virtualized, got {children}"
    );
    println!(
        "PROFILE samples=40 rows=6000 seconds={:.2} bound_cells={children} model_objects={} rss_start_kib={} rss_after_2s_kib={} peak_kib={} rss_end_kib={} cpu_ticks={} frame_intervals={} p95_us={} max_us={} over20ms={}",
        start.elapsed().as_secs_f64(),
        table.items.borrow().len(),
        warmup.0,
        hot.0,
        max_rss,
        after.0,
        after.1 - warmup.1,
        deltas.len(),
        deltas[deltas.len() * 95 / 100],
        deltas.last().unwrap(),
        deltas.iter().filter(|x| **x > 20000).count()
    );
}
