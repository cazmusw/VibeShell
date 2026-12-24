use super::*;
use std::path::Path;

fn meta(ino: u64, directory: bool, logical: u64, allocated: u64) -> EntryMeta {
    EntryMeta {
        identity: Identity {
            dev: 1,
            ino,
            mount_id: 1,
            birth: Some((ino as i64, 0)),
            ctime: (1, 0),
        },
        kind: if directory {
            EntryKind::Directory
        } else {
            EntryKind::Regular
        },
        totals: Totals { logical, allocated },
        nlink: 1,
        mode: 0o700,
    }
}
fn entry(name: &[u8], meta: EntryMeta) -> ScanEntry {
    ScanEntry {
        name: name.to_vec(),
        meta,
    }
}
fn setup() -> (tempfile::TempDir, Store, DirId) {
    let tmp = tempfile::tempdir().unwrap();
    let mut store =
        Store::open(&tmp.path().join("private/index.sqlite"), Limits::default()).unwrap();
    let root = store
        .resolve(
            Path::new("/fixture"),
            meta(1, true, 0, 512),
            MountPolicy::SameMount,
        )
        .unwrap();
    (tmp, store, root)
}
#[test]
fn cache_first_delta_and_restart_stale() {
    let (tmp, mut store, root) = setup();
    let generation = store.begin_directory(root).unwrap();
    let dirs = store
        .observe_batch(
            root,
            generation,
            &[
                entry(b"a", meta(2, true, 0, 512)),
                entry(b"plain", meta(3, false, 19, 512)),
            ],
        )
        .unwrap();
    let a = dirs[0].1;
    store
        .finish_directory(root, generation, true, None)
        .unwrap();
    assert_eq!(store.lookup(root).unwrap().last, None);
    let generation = store.begin_directory(a).unwrap();
    store
        .observe_batch(a, generation, &[entry(b"leaf", meta(4, false, 7, 512))])
        .unwrap();
    store.finish_directory(a, generation, true, None).unwrap();
    assert_eq!(
        store.lookup(root).unwrap().last,
        Some(Totals {
            logical: 26,
            allocated: 2048
        })
    );
    store
        .apply_entry(a, b"leaf", Some(meta(4, false, 17, 1024)))
        .unwrap();
    assert_eq!(
        store.lookup(root).unwrap().last,
        Some(Totals {
            logical: 36,
            allocated: 2560
        })
    );
    store.mark_stale(a, Reason::Changed).unwrap();
    assert_eq!(
        store.lookup(root).unwrap().last,
        Some(Totals {
            logical: 36,
            allocated: 2560
        })
    );
    assert_eq!(store.lookup(root).unwrap().freshness, Freshness::Stale);
    drop(store);
    let store = Store::open(&tmp.path().join("private/index.sqlite"), Limits::default()).unwrap();
    let (_, snapshot) = store
        .lookup_cached(Path::new("/fixture"), MountPolicy::SameMount)
        .unwrap()
        .unwrap();
    assert_eq!(
        snapshot.last,
        Some(Totals {
            logical: 36,
            allocated: 2560
        })
    );
    assert_eq!(snapshot.freshness, Freshness::Stale);
}

fn scan(store: &mut Store, id: DirId, entries: &[ScanEntry]) -> Vec<(Vec<u8>, DirId)> {
    let generation = store.begin_directory(id).unwrap();
    let dirs = store.observe_batch(id, generation, entries).unwrap();
    store.finish_directory(id, generation, true, None).unwrap();
    dirs
}
fn total(store: &Store, id: DirId) -> Totals {
    store.lookup(id).unwrap().last.unwrap()
}
#[test]
fn hardlinks_per_subtree_and_move_no_duplicate() {
    let (_tmp, mut s, root) = setup();
    let dirs = scan(
        &mut s,
        root,
        &[
            entry(b"a", meta(2, true, 0, 512)),
            entry(b"b", meta(3, true, 0, 512)),
            entry(b"c", meta(4, true, 0, 512)),
        ],
    );
    let (a, b, c) = (dirs[0].1, dirs[1].1, dirs[2].1);
    let mut shared = meta(5, false, 10, 1024);
    shared.nlink = 2;
    scan(&mut s, a, &[entry(b"one", shared)]);
    scan(&mut s, b, &[entry(b"two", shared)]);
    scan(&mut s, c, &[]);
    assert_eq!(
        total(&s, a),
        Totals {
            logical: 10,
            allocated: 1536
        }
    );
    assert_eq!(total(&s, b), total(&s, a));
    assert_eq!(
        total(&s, root),
        Totals {
            logical: 10,
            allocated: 3072
        }
    );
    shared.totals = Totals {
        logical: 20,
        allocated: 2048,
    };
    shared.identity.ctime = (2, 0);
    s.apply_entry(a, b"one", Some(shared)).unwrap();
    assert_eq!(
        total(&s, b),
        Totals {
            logical: 20,
            allocated: 2560
        }
    );
    assert_eq!(
        total(&s, root),
        Totals {
            logical: 20,
            allocated: 4096
        }
    );
    let before = total(&s, root);
    let move_id = s
        .move_entry(root, b"a", c, b"renamed", meta(2, true, 0, 512))
        .unwrap();
    assert_eq!(move_id, Some(a));
    assert_eq!(
        s.path(a).unwrap(),
        Some(Path::new("/fixture/c/renamed").to_path_buf())
    );
    assert_eq!(total(&s, root), before);
    assert_eq!(
        s.lookup_cached(Path::new("/fixture/a"), MountPolicy::SameMount)
            .unwrap(),
        None
    );
    assert_eq!(
        s.lookup_cached(Path::new("/fixture/c/renamed"), MountPolicy::SameMount)
            .unwrap()
            .unwrap()
            .0,
        a
    );
    s.apply_entry(b, b"two", None).unwrap();
    assert_eq!(total(&s, root), before);
    shared.nlink = 1;
    s.apply_entry(a, b"one", Some(shared)).unwrap();
    assert_eq!(total(&s, root), before);
    s.apply_entry(a, b"one", None).unwrap();
    assert_eq!(
        total(&s, root),
        Totals {
            logical: 0,
            allocated: 2048
        }
    );
}
#[test]
fn descendant_index_first_then_ancestor_deduplicates_and_query_uses_parent_edges() {
    let (_tmp, mut s, root) = setup();
    let child = s
        .resolve(
            Path::new("/fixture/a"),
            meta(2, true, 0, 512),
            MountPolicy::SameMount,
        )
        .unwrap();
    scan(&mut s, child, &[entry(b"file", meta(3, false, 19, 1024))]);
    let original = s.lookup(child).unwrap();
    let dirs = scan(&mut s, root, &[entry(b"a", meta(2, true, 0, 512))]);
    assert_eq!(dirs[0].1, child);
    assert_eq!(
        total(&s, root),
        Totals {
            logical: 19,
            allocated: 2048
        }
    );
    assert_eq!(s.lookup(child).unwrap(), original);
    assert_eq!(
        s.lookup_cached(Path::new("/fixture/a"), MountPolicy::SameMount)
            .unwrap()
            .unwrap()
            .0,
        child
    );
}
#[test]
fn complete_unwatched_snapshot_is_stale_idle_and_partial_keeps_last() {
    let (_tmp, mut s, root) = setup();
    let generation = s.begin_directory(root).unwrap();
    s.observe_batch(root, generation, &[entry(b"file", meta(2, false, 12, 512))])
        .unwrap();
    s.finish_directory(root, generation, true, Some(Reason::Unwatched))
        .unwrap();
    let snap = s.lookup(root).unwrap();
    assert_eq!(
        snap.last,
        Some(Totals {
            logical: 12,
            allocated: 1024
        })
    );
    assert_eq!(snap.completeness, Completeness::Complete);
    assert_eq!(snap.freshness, Freshness::Stale);
    assert_eq!(snap.work, WorkState::Idle);
    assert!(!s.pending(10).unwrap().contains(&root));
    let generation = s.begin_directory(root).unwrap();
    s.finish_directory(root, generation, false, Some(Reason::Permission))
        .unwrap();
    let snap = s.lookup(root).unwrap();
    assert_eq!(
        snap.last,
        Some(Totals {
            logical: 12,
            allocated: 1024
        })
    );
    assert_eq!(snap.completeness, Completeness::Partial);
    assert_eq!(snap.reason, Some(Reason::Permission));
}
#[test]
fn resume_generation_observed_event_and_overflow_atomic_failure() {
    let (_tmp, mut s, root) = setup();
    scan(&mut s, root, &[entry(b"file", meta(2, false, 7, 512))]);
    let old = s.begin_directory(root).unwrap();
    let new = s.begin_directory(root).unwrap();
    assert!(
        s.observe_batch(root, old, &[entry(b"ghost", meta(5, false, 99, 512))])
            .is_err()
    );
    s.observe_batch(root, new, &[entry(b"file", meta(2, false, 7, 512))])
        .unwrap();
    s.apply_entry(root, b"event", Some(meta(6, false, 13, 512)))
        .unwrap();
    s.finish_directory(root, new, true, None).unwrap();
    assert_eq!(total(&s, root).logical, 20);
    assert!(
        s.apply_entry(root, b"huge", Some(meta(7, false, u64::MAX, 0)))
            .is_err()
    );
    assert!(
        s.apply_entry(root, b"a", Some(meta(7, false, i64::MAX as u64, 0)))
            .is_err()
    );
    assert_eq!(total(&s, root).logical, 20);
    assert!(
        s.apply_entry(root, b"../escape", Some(meta(8, false, 0, 0)))
            .is_err()
    );
    assert!(
        s.apply_entry(root, b"x\0y", Some(meta(8, false, 0, 0)))
            .is_err()
    );
}
#[test]
fn mount_policy_and_non_utf8_symlink_entry() {
    let (_tmp, mut s, root) = setup();
    let mut outside = meta(2, true, 0, 512);
    outside.identity.mount_id = 2;
    let mut link = meta(3, false, 6, 0);
    link.kind = EntryKind::Symlink;
    let dirs = scan(
        &mut s,
        root,
        &[entry(b"mount", outside), entry(b"bad\xff", link)],
    );
    assert!(dirs.is_empty());
    assert_eq!(
        total(&s, root),
        Totals {
            logical: 6,
            allocated: 512
        }
    );
    assert!(
        s.lookup_cached(Path::new("/fixture/mount"), MountPolicy::SameMount)
            .unwrap()
            .is_none()
    );
}
#[test]
fn private_lock_symlink_corrupt_and_reopen() {
    use std::fs;
    use std::os::unix::fs::symlink;
    let (tmp, s, _) = setup();
    let p = tmp.path().join("private/index.sqlite");
    assert!(
        matches!(Store::open(&p,Limits::default()),Err(e) if e.kind()==std::io::ErrorKind::WouldBlock)
    );
    drop(s);
    fs::write(&p, b"corrupt-not-a-database").unwrap();
    let repaired = Store::open(&p, Limits::default()).unwrap();
    assert!(fs::read_dir(p.parent().unwrap()).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".invalid-")
    }));
    drop(repaired);
    let destination = tmp.path().join("sentinel");
    fs::write(&destination, b"unchanged").unwrap();
    let other = tmp.path().join("private/link.sqlite");
    symlink(&destination, &other).unwrap();
    assert!(Store::open(&other, Limits::default()).is_err());
    assert_eq!(fs::read(&destination).unwrap(), b"unchanged");
}
#[test]
fn inode_reuse_changes_key_and_cache_remains_provisional() {
    let (_tmp, mut s, root) = setup();
    let child = scan(&mut s, root, &[entry(b"a", meta(2, true, 0, 512))])[0].1;
    scan(&mut s, child, &[entry(b"old", meta(3, false, 500, 512))]);
    let mut reuse = meta(2, true, 0, 512);
    reuse.identity.birth = Some((999, 0));
    let new = s.apply_entry(root, b"a", Some(reuse)).unwrap().unwrap();
    assert_ne!(new, child);
    assert_eq!(s.lookup(root).unwrap().last.unwrap().logical, 500);
    assert_eq!(s.lookup(root).unwrap().freshness, Freshness::Stale);
    scan(&mut s, new, &[]);
    assert_eq!(total(&s, root).logical, 0);
}
#[test]
fn new_root_identity_does_not_leave_old_active_path_or_pending_descendants() {
    let (_tmp, mut s, root) = setup();
    let child = scan(&mut s, root, &[entry(b"a", meta(2, true, 0, 512))])[0].1;
    scan(&mut s, child, &[]);
    let newer = s
        .resolve(
            Path::new("/fixture"),
            meta(99, true, 0, 512),
            MountPolicy::SameMount,
        )
        .unwrap();
    assert_ne!(root, newer);
    assert_eq!(s.path(root).unwrap(), None);
    assert_eq!(s.path(child).unwrap(), None);
    assert_eq!(s.pending(32).unwrap(), vec![newer]);
    s.mark_all_stale(Reason::Overflow).unwrap();
    assert_eq!(s.pending(32).unwrap(), vec![newer]);
}
#[test]
fn vanished_subtree_never_starves_pending_valid_work() {
    let (_tmp, mut s, root) = setup();
    let child = scan(&mut s, root, &[entry(b"a", meta(2, true, 0, 512))])[0].1;
    let grand = scan(&mut s, child, &[entry(b"b", meta(3, true, 0, 512))])[0].1;
    scan(&mut s, grand, &[]);
    s.apply_entry(root, b"a", None).unwrap();
    assert_eq!(s.path(grand).unwrap(), None);
    s.mark_all_stale(Reason::Overflow).unwrap();
    assert!(!s.pending(32).unwrap().contains(&grand));
    let restored = s
        .apply_entry(root, b"a", Some(meta(2, true, 0, 512)))
        .unwrap()
        .unwrap();
    assert_eq!(restored, child);
    assert_eq!(
        s.path(grand).unwrap(),
        Some(Path::new("/fixture/a/b").to_path_buf())
    );
    assert!(s.pending(32).unwrap().contains(&grand));
}
#[test]
fn changed_identity_ctime_is_not_a_certificate_and_paired_move_avoids_rescan() {
    let (_tmp, mut s, root) = setup();
    let child = scan(&mut s, root, &[entry(b"a", meta(2, true, 0, 512))])[0].1;
    scan(&mut s, child, &[]);
    let mut changed = meta(2, true, 0, 512);
    changed.identity.ctime = (2, 0);
    s.resolve(Path::new("/fixture/a"), changed, MountPolicy::SameMount)
        .unwrap();
    assert_eq!(s.lookup(child).unwrap().freshness, Freshness::Stale);
    scan(&mut s, child, &[]);
    changed.identity.ctime = (3, 0);
    s.move_entry(root, b"a", root, b"b", changed).unwrap();
    assert_eq!(s.lookup(child).unwrap().freshness, Freshness::Verified);
    assert!(!s.pending(32).unwrap().contains(&child));
}
#[test]
fn allocation_refresh_updates_only_ancestors_and_link_transition() {
    let (_tmp, mut s, root) = setup();
    let ds = scan(
        &mut s,
        root,
        &[
            entry(b"a", meta(2, true, 0, 512)),
            entry(b"b", meta(3, true, 0, 512)),
        ],
    );
    let (a, b) = (ds[0].1, ds[1].1);
    let mut file = meta(5, false, 10, 1024);
    scan(&mut s, a, &[entry(b"file", file)]);
    scan(&mut s, b, &[]);
    let before_b = s.lookup(b).unwrap().generation;
    s.refresh_directory_meta(a, meta(2, true, 0, 1024)).unwrap();
    assert_eq!(s.lookup(b).unwrap().generation, before_b);
    assert_eq!(
        total(&s, root),
        Totals {
            logical: 10,
            allocated: 3072
        }
    );
    file.nlink = 2;
    file.identity.ctime = (2, 0);
    s.apply_entry(b, b"alias", Some(file)).unwrap();
    assert_eq!(
        total(&s, root),
        Totals {
            logical: 10,
            allocated: 3072
        }
    );
    s.apply_entry(b, b"alias", None).unwrap();
    file.nlink = 1;
    file.identity.ctime = (3, 0);
    s.apply_entry(a, b"file", Some(file)).unwrap();
    assert_eq!(
        total(&s, root),
        Totals {
            logical: 10,
            allocated: 3072
        }
    );
    assert_eq!(s.lookup(root).unwrap().freshness, Freshness::Verified);
}
#[test]
fn disk_limit_is_checked_and_existing_cache_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("private/index.sqlite");
    assert!(
        Store::open(
            &p,
            Limits {
                cache_kib: 64,
                max_db_bytes: 8192
            }
        )
        .is_err()
    );
}
#[test]
fn metadata_100k_batched_lookup_delta_and_restart() {
    let (tmp, mut s, root) = setup();
    let ds = scan(
        &mut s,
        root,
        &[
            entry(b"a", meta(2, true, 0, 512)),
            entry(b"b", meta(3, true, 0, 512)),
        ],
    );
    let (a, b) = (ds[0].1, ds[1].1);
    scan(&mut s, b, &[]);
    let t = std::time::Instant::now();
    let generation = s.begin_directory(a).unwrap();
    let n = 100_000u64;
    for start in (0..n).step_by(512) {
        let batch = (start..(start + 512).min(n))
            .map(|i| {
                entry(
                    format!("file-{i:06}").as_bytes(),
                    meta(100 + i, false, 100, 512),
                )
            })
            .collect::<Vec<_>>();
        s.observe_batch(a, generation, &batch).unwrap();
    }
    s.finish_directory(a, generation, true, None).unwrap();
    let scan_ms = t.elapsed().as_millis();
    assert_eq!(
        total(&s, root),
        Totals {
            logical: n * 100,
            allocated: n * 512 + 1536
        }
    );
    let before_b = s.lookup(b).unwrap().generation;
    let t = std::time::Instant::now();
    s.apply_entry(a, b"file-000001", Some(meta(101, false, 101, 512)))
        .unwrap();
    let delta_us = t.elapsed().as_micros();
    assert_eq!(total(&s, root).logical, n * 100 + 1);
    assert_eq!(s.lookup(b).unwrap().generation, before_b);
    let t = std::time::Instant::now();
    for _ in 0..1000 {
        assert_eq!(
            s.lookup_cached(Path::new("/fixture/a"), MountPolicy::SameMount)
                .unwrap()
                .unwrap()
                .1
                .last
                .unwrap()
                .logical,
            n * 100 + 1
        );
    }
    let lookup_ms = t.elapsed().as_millis();
    s.checkpoint().unwrap();
    drop(s);
    let p = tmp.path().join("private/index.sqlite");
    let db_bytes = std::fs::metadata(&p).unwrap().len();
    let t = std::time::Instant::now();
    let s = Store::open(&p, Limits::default()).unwrap();
    let restart_ms = t.elapsed().as_millis();
    let snap = s.lookup(root).unwrap();
    assert_eq!(snap.last.unwrap().logical, n * 100 + 1);
    assert_eq!(snap.freshness, Freshness::Stale);
    eprintln!(
        "INDEX_META100K insert_ms={scan_ms} delta_us={delta_us} lookup_1000_ms={lookup_ms} restart_ms={restart_ms} db_bytes={db_bytes}"
    );
}

#[test]
fn nested_query_rebinding_replaces_parent_edge_even_when_never_explicitly_subscribed() {
    let (_tmp, mut s, root) = setup();
    let old = scan(&mut s, root, &[entry(b"a", meta(2, true, 0, 512))])[0].1;
    scan(&mut s, old, &[entry(b"old", meta(3, false, 100, 512))]);
    let new = s
        .resolve(
            Path::new("/fixture/a"),
            meta(9, true, 0, 512),
            MountPolicy::SameMount,
        )
        .unwrap();
    assert_ne!(old, new);
    assert_eq!(s.path(old).unwrap(), None);
    assert_eq!(s.parent(new).unwrap(), Some(root));
    assert_eq!(s.lookup(root).unwrap().freshness, Freshness::Stale);
    assert_eq!(
        s.lookup_cached(Path::new("/fixture/a"), MountPolicy::SameMount)
            .unwrap()
            .unwrap()
            .0,
        new
    );
    scan(&mut s, new, &[entry(b"new", meta(10, false, 20, 512))]);
    scan(&mut s, root, &[entry(b"a", meta(9, true, 0, 512))]);
    assert_eq!(total(&s, root).logical, 20);
}

#[test]
fn aggregate_work_does_not_reschedule_completed_parent() {
    let (_tmp, mut s, root) = setup();
    assert!(s.directory_pending(root).unwrap());
    let child = scan(&mut s, root, &[entry(b"a", meta(2, true, 0, 512))])[0].1;
    assert_eq!(s.lookup(root).unwrap().work, WorkState::Queued);
    assert!(!s.directory_pending(root).unwrap());
    assert!(s.directory_pending(child).unwrap());
    let generation = s.begin_directory(child).unwrap();
    assert!(!s.directory_pending(child).unwrap());
    s.finish_directory(child, generation, true, Some(Reason::Unwatched))
        .unwrap();
    assert!(!s.directory_pending(child).unwrap());
    s.mark_stale(child, Reason::Changed).unwrap();
    assert!(s.directory_pending(child).unwrap());
    assert!(!s.directory_pending(root).unwrap());
}
