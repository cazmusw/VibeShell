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
    for n in ["desk-app", "other"] {
        icons.insert(
            n,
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
