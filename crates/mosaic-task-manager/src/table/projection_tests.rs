use super::*;
use crate::table::stress::fixture;
fn input(rows: Vec<Process>) -> Input {
    Input {
        raw: rows.into(),
        icons: Arc::default(),
        grouped: false,
        expanded: Default::default(),
        query: String::new(),
        pin: None,
        mine: false,
        filter: 0,
        extra: Arc::default(),
        sort: None,
        previous: None,
        old_order: Arc::default(),
    }
}
#[test]
fn opt_in_extra_is_own_only_and_pid_pin_checks_birth() {
    let mut a = fixture(2);
    let mut b = fixture(3);
    a.own = true;
    b.own = false;
    let mut i = input(vec![a.clone(), b.clone()]);
    i.extra = Arc::new(HashMap::from([
        (a.identity, Arc::from("fixture --unique-path")),
        (b.identity, Arc::from("fixture --unique-path")),
    ]));
    i.query = "--unique-path".into();
    let o = run(i);
    assert_eq!(*o.order, [a.identity]);
    let mut i = input(vec![a]);
    i.query = "pid:2".into();
    i.pin = Some(Identity::fixture(2, 9999));
    assert!(run(i).rows.is_empty());
}
#[test]
fn actual_parent_depth_clamped_on_draw_only_and_no_cycle_or_double_count() {
    let mut rows: Vec<_> = (1..=8).map(fixture).collect();
    for r in &mut rows {
        r.parent = r.identity.pid - 1;
    }
    rows[5].parent = 7;
    rows[6].parent = 6;
    let root = rows[0].identity;
    let mut req = input(rows);
    req.grouped = true;
    req.expanded.insert(root);
    let got = run(req);
    assert_eq!(got.order.iter().copied().collect::<HashSet<_>>().len(), 8);
    assert_eq!(got.rows[0].members, 8);
    assert_eq!(got.rows[0].resources.threads, 16);
    assert_eq!(
        got.rows
            .iter()
            .find(|r| r.process.identity.pid == 5)
            .unwrap()
            .depth,
        4
    );
}
#[test]
fn throttled_order_survives_resource_inversion_until_next_sort() {
    let mut rows = vec![fixture(1), fixture(2)];
    rows[0].cpu = Some(0);
    rows[1].cpu = Some(900);
    let prev: Vec<_> = rows.iter().map(|r| r.identity).collect();
    let mut req = input(rows.clone());
    req.previous = Some(Arc::new(prev.clone()));
    assert_eq!(*run(req).order, prev);
    assert_eq!(run(input(rows)).order[0], prev[1]);
}
#[test]
fn desktop_parent_claims_only_proven_unscoped_children() {
    use crate::table::desktop::Desktop;
    let mut rows: Vec<_> = (1..=5).map(fixture).collect();
    for r in &mut rows {
        r.app_scope = None;
    }
    rows[0].name = "desk-app".into();
    rows[1].name = "helper".into();
    rows[2].name = "other".into();
    rows[3].name = "rootless".into();
    rows[3].uid = 0;
    rows[4].identity = Identity::fixture(5, 0);
    let mut icons = Icons::default();
    for (n, file) in [
        ("desk-app", rows[0].exe_identity),
        ("other", rows[2].exe_identity),
    ] {
        icons.insert(
            n,
            file,
            Desktop {
                id: format!("{n}.desktop"),
                name: format!("Real {n}"),
                icon: None,
            },
        );
    }
    let mut q = input(rows);
    q.grouped = true;
    q.icons = Arc::new(icons);
    let out = run(q);
    assert_eq!(out.rows.len(), 4);
    let r = out.rows.iter().find(|r| r.name == "Real desk-app").unwrap();
    assert_eq!(r.members, 2);
    assert_eq!(r.aggregate_ram, Some(1000));
}

#[test]
fn exact_routes_preserve_case_and_all_visible_filters() {
    let mut own = fixture(2);
    own.cpu = Some(5);
    own.service = Some(processes::ServiceRef {
        system: false,
        unit: "Example@Case.service".into(),
    });
    let mut foreign = fixture(3);
    foreign.own = false;
    foreign.uid = 42;
    foreign.service = own.service.clone();
    for query in ["pid:3", "uid:42", "unit:user:Example@Case.service"] {
        let mut i = input(vec![own.clone(), foreign.clone()]);
        i.query = query.into();
        i.mine = true;
        let out = run(i);
        assert!(
            out.rows.iter().all(|r| r.process.own),
            "{query} bypassed Only mine"
        );
    }
    for query in ["pid:2", "uid:1000", "unit:user:Example@Case.service"] {
        let mut i = input(vec![own.clone()]);
        i.query = query.into();
        i.filter = 4;
        assert!(run(i).rows.is_empty(), "{query} bypassed CPU filter");
    }
    let mut i = input(vec![own.clone()]);
    i.query = "unit:user:Example@Case.service".into();
    assert_eq!(*run(i).order, [own.identity]);
    let mut i = input(vec![own.clone()]);
    i.query = "unit:user:example@case.service".into();
    assert!(
        run(i).rows.is_empty(),
        "systemd unit names are case-sensitive"
    );
}

#[test]
fn details_names_are_process_names_but_localized_app_search_still_matches() {
    use crate::table::desktop::Desktop;
    let mut row = fixture(42);
    row.app_scope = Some("app-org.example.Viewer.scope".into());
    row.name = "viewer-bin".into();
    let mut icons = Icons::default();
    icons.insert(
        "viewer-bin",
        None,
        Desktop {
            id: "org.example.Viewer.desktop".into(),
            name: "Кинотеатр".into(),
            icon: None,
        },
    );
    let mut q = input(vec![row]);
    q.icons = Arc::new(icons);
    q.query = "кинотеатр".into();
    let out = run(q);
    assert_eq!(out.rows.len(), 1);
    assert_eq!(out.rows[0].name, "viewer-bin");
}

#[test]
fn reverse_route_reveals_exact_child_and_never_reused_pid() {
    let a = fixture(1);
    let b = fixture(2);
    let mut q = input(vec![a.clone(), b.clone()]);
    q.grouped = true;
    q.pin = Some(b.identity);
    assert!(
        run(q)
            .rows
            .iter()
            .any(|r| r.nested && r.process.identity == b.identity)
    );
    let mut q = input(vec![a, b.clone()]);
    q.grouped = true;
    q.pin = Some(Identity::fixture(b.identity.pid, 99999));
    assert_eq!(run(q).rows.len(), 1);
}

#[test]
fn own_per_core_column_can_exceed_one_hundred_but_never_invents_a_group_value() {
    let a = fixture(1);
    let mut b = fixture(2);
    b.cpu_core = Some(2160);
    let flat = run(input(vec![b.clone()]));
    let (_, value) =
        super::super::columns::clipboard_spec("cpu-core").expect("explicit core scale");
    assert_eq!(value(&flat.rows[0]), crate::display_values::pct(Some(2160)));
    b.cpu_core = None;
    assert_eq!(value(&run(input(vec![b.clone()])).rows[0]), "—");
    let mut q = input(vec![a, b]);
    q.grouped = true;
    let group = run(q);
    assert!(group.rows[0].members > 1);
    assert_eq!(value(&group.rows[0]), "—");
}

#[test]
fn details_names_the_executable_even_if_the_owned_process_renames_itself() {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
    };
    // The test shell names itself without execing. Do not query command lines or paths of other users.
    let mut child = Command::new("sh")
        .args([
            "-c",
            "printf mosaic-renamed > /proc/self/comm || exit 1; echo ready; read -r done",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert_eq!(ready.trim(), "ready");
    let pid = child.id() as i32;
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).unwrap();
    let expected = exe.file_name().unwrap().to_string_lossy().into_owned();
    let row = processes::snapshot()
        .unwrap()
        .into_iter()
        .find(|r| r.identity.pid == pid)
        .unwrap();
    drop(child.stdin.take());
    let _ = child.wait().unwrap();
    assert_eq!(row.name, "mosaic-renamed");
    let mut q = input(vec![row.clone()]);
    q.query = "mosaic-renamed".into();
    assert_eq!(run(q).rows[0].name, expected);
    let mut grouped = input(vec![row]);
    grouped.grouped = true;
    assert_eq!(run(grouped).rows[0].name, expected);
}
