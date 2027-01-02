use mosaic_updater_service::*;
use std::sync::Arc;
use tempfile::tempdir;
fn c(n: u32) -> Caller {
    Caller {
        uid: 1000,
        unique: format!(":1.{n}"),
        bus: "bus".into(),
    }
}
fn s(n: char) -> Snapshot {
    Snapshot {
        generation: "/nix/store/00000000000000000000000000000000-system".into(),
        hashes: [
            "hardware", "manifest", "lock", "policy", "machine", "source",
        ]
        .into_iter()
        .map(|k| (k.into(), n.to_string().repeat(64)))
        .collect(),
    }
}
fn proposal() -> Proposal {
    Proposal {
        before: s('a'),
        after: s('b'),
        changes: vec![serde_json::json!({"action":"install","id":"hello"})],
        affected: vec!["hello".into()],
    }
}
fn broker(t: &tempfile::TempDir) -> Broker {
    Broker::open(t.path(), unsafe { libc::geteuid() }).unwrap()
}
#[test]
fn authority_identity_and_expiry() {
    let t = tempdir().unwrap();
    let b = broker(&t);
    let p = b.prepare(c(3), proposal(), 10).unwrap();
    assert_eq!(
        b.begin(&c(4), &p.id, &s('a'), 11, false).unwrap_err(),
        "not-plan-owner"
    );
    assert_eq!(
        b.begin(&c(3), &p.id, &s('a'), 11, false).unwrap_err(),
        "not-authorized"
    );
    assert_eq!(
        b.begin(&c(3), &p.id, &s('a'), 10 + TTL, true).unwrap_err(),
        "expired"
    );
    assert_eq!(b.status(&c(4), &p.id).unwrap().state, Stage::Prepared);
}
#[test]
fn staleness_never_erases_other_changes() {
    let t = tempdir().unwrap();
    let b = broker(&t);
    let p = b.prepare(c(3), proposal(), 3).unwrap();
    let mut changed = s('a');
    changed.hashes.insert("hardware".into(), "9".repeat(64));
    assert_eq!(
        b.begin(&c(3), &p.id, &changed, 4, true).unwrap_err(),
        "changed-inputs"
    );
    assert_eq!(b.status(&c(3), &p.id).unwrap().state, Stage::Prepared);
}
#[test]
fn concurrent_apply_is_exclusive() {
    let t = tempdir().unwrap();
    let b = Arc::new(broker(&t));
    let p = b.prepare(c(3), proposal(), 1).unwrap();
    let q = b.prepare(c(4), proposal(), 1).unwrap();
    let results = std::thread::scope(|h| {
        let a = h.spawn(|| b.begin(&c(3), &p.id, &s('a'), 2, true));
        let d = h.spawn(|| b.begin(&c(4), &q.id, &s('a'), 2, true));
        [a.join().unwrap(), d.join().unwrap()]
    });
    assert_eq!(results.iter().filter(|v| v.is_ok()).count(), 1);
}
#[test]
fn restart_during_commit_never_claims_success() {
    let t = tempdir().unwrap();
    let b = broker(&t);
    let p = b.prepare(c(3), proposal(), 1).unwrap();
    b.begin(&c(3), &p.id, &s('a'), 2, true).unwrap();
    b.built(&p.id, &s('a'), &s('b'), 2).unwrap();
    assert_eq!(b.cancel(&c(3), &p.id).unwrap_err(), "commit-in-progress");
    drop(b);
    let b = broker(&t);
    assert_eq!(
        b.status(&c(4), &p.id).unwrap().state,
        Stage::RecoveryRequired
    );
    assert_eq!(
        b.prepare(c(4), proposal(), 2).unwrap_err(),
        "recovery-required"
    );
}
#[test]
fn malformed_journal_and_two_daemons_fail_closed() {
    let t = tempdir().unwrap();
    let b = broker(&t);
    assert!(Broker::open(t.path(), unsafe { libc::geteuid() }).is_err());
    drop(b);
    std::fs::write(t.path().join("transactions-v1.json"), "{}").unwrap();
    assert!(Broker::open(t.path(), unsafe { libc::geteuid() }).is_err());
}
#[test]
fn verification_before_success() {
    let t = tempdir().unwrap();
    let b = broker(&t);
    let p = b.prepare(c(3), proposal(), 1).unwrap();
    b.begin(&c(3), &p.id, &s('a'), 2, true).unwrap();
    b.built(&p.id, &s('a'), &s('b'), 2).unwrap();
    b.switched(&p.id).unwrap();
    assert_eq!(b.verify(&p.id, &s('a')).unwrap_err(), "verification-failed");
    assert_eq!(
        b.status(&c(3), &p.id).unwrap().state,
        Stage::RecoveryRequired
    );
}
#[test]
fn typed_wire_only() {
    assert!(validate(&[("install".into(), "hello".into())]).is_ok());
    for p in [
        ("shell", "hello"),
        ("install", "../x"),
        ("install", "https://example"),
        ("install", "--option"),
    ] {
        assert!(validate(&[(p.0.into(), p.1.into())]).is_err());
    }
    assert!(validate(&[]).is_err());
}
#[test]
fn authorized_build_may_outlast_preview_but_drift_releases_lock() {
    let t = tempdir().unwrap();
    let b = broker(&t);
    let p = b.prepare(c(3), proposal(), 1).unwrap();
    b.begin(&c(3), &p.id, &s('a'), 2, true).unwrap();
    assert!(b.built(&p.id, &s('a'), &s('b'), 3 + TTL).is_ok());
    let t2 = tempdir().unwrap();
    let b2 = broker(&t2);
    let p = b2.prepare(c(3), proposal(), 1).unwrap();
    b2.begin(&c(3), &p.id, &s('a'), 2, true).unwrap();
    assert!(b2.built(&p.id, &s('c'), &s('b'), 3 + TTL).is_err());
    assert_eq!(b2.status(&c(3), &p.id).unwrap().state, Stage::BuildFailed);
    assert!(b2.prepare(c(3), proposal(), 4 + TTL).is_ok());
}
#[test]
fn restart_status_only_abandons_a_never_started_plan() {
    let t = tempdir().unwrap();
    let b = broker(&t);
    let p = b.prepare(c(3), proposal(), 1).unwrap();
    assert_eq!(
        b.reconcile_preview(&c(4), &p.id, 2, false).unwrap().state,
        Stage::Prepared
    );
    assert_eq!(
        b.reconcile_preview(&c(4), &p.id, 2, true).unwrap().state,
        Stage::Cancelled
    );
    assert!(b.begin(&c(3), &p.id, &s('a'), 2, true).is_err());
    let p = b.prepare(c(3), proposal(), 3).unwrap();
    b.begin(&c(3), &p.id, &s('a'), 4, true).unwrap();
    assert_eq!(
        b.reconcile_preview(&c(4), &p.id, 5, true).unwrap().state,
        Stage::Building
    );
    let t2 = tempdir().unwrap();
    let b = broker(&t2);
    let p = b.prepare(c(3), proposal(), 1).unwrap();
    assert_eq!(
        b.reconcile_preview(&c(3), &p.id, 2 + TTL, false)
            .unwrap()
            .state,
        Stage::Cancelled
    );
}
