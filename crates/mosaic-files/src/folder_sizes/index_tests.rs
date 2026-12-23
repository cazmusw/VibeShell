use super::{
    index::Index,
    worker::{self, Command},
    *,
};
use std::{fs, os::unix::fs::symlink, sync::mpsc, time::Instant};

fn total(path: &Path) -> u64 {
    scan(path, &AtomicBool::new(false)).unwrap().0
}
fn measure(index: &mut Index, path: &Path) -> Value {
    index.events();
    if let Some(value) = index.fresh(path, false) {
        return value;
    }
    index
        .measure(path, &AtomicBool::new(false))
        .expect("fixture is quiescent")
        .0
}
fn quiescent(index: &mut Index, path: &Path) -> Value {
    let value = measure(index, path);
    assert_eq!(value, Value::Measured(total(path)));
    value
}

#[test]
fn unchanged_tree_is_not_reread_and_nested_writes_touch_only_one_page() {
    let temp = tempfile::tempdir().unwrap();
    let tree = temp.path().join("tree");
    let leaf = tree.join("a/b");
    let peer = tree.join("sibling/x/y");
    fs::create_dir_all(&leaf).unwrap();
    fs::create_dir_all(&peer).unwrap();
    let file = leaf.join("content");
    fs::write(&file, b"x").unwrap();
    let mut index = Index::default();
    let initial = quiescent(&mut index, &tree);
    let cold = index.page_reads;
    assert_eq!(cold, 6);
    for _ in 0..32 {
        assert_eq!(measure(&mut index, &tree), initial);
    }
    assert_eq!(index.page_reads, cold);
    fs::write(&file, vec![42u8; 65536]).unwrap();
    let new_size = quiescent(&mut index, &tree);
    assert_ne!(initial, new_size);
    assert_eq!(index.page_reads - cold, 1);
    // Opening the sibling as a distinct root reuses directory pages as well.
    quiescent(&mut index, &peer);
    assert_eq!(index.page_reads - cold, 1);
}

#[test]
fn rename_cross_root_deletion_insertion_and_link_cycles() {
    let temp = tempfile::tempdir().unwrap();
    let a = temp.path().join("a");
    let b = temp.path().join("b");
    let child = a.join("child");
    fs::create_dir_all(&child).unwrap();
    fs::create_dir(&b).unwrap();
    fs::write(child.join("file"), vec![1u8; 32768]).unwrap();
    symlink(&a, child.join("loop")).unwrap();
    let mut index = Index::default();
    quiescent(&mut index, &a);
    quiescent(&mut index, &b);
    let moved = b.join("renamed");
    fs::rename(&child, &moved).unwrap();
    quiescent(&mut index, &a);
    quiescent(&mut index, &b);
    fs::remove_dir_all(&moved).unwrap();
    quiescent(&mut index, &b);
    fs::create_dir(&child).unwrap();
    fs::write(child.join("new.bin"), vec![7u8; 49152]).unwrap();
    quiescent(&mut index, &a);
}

#[test]
fn external_hard_link_writes_are_observed_without_double_counting() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("root");
    fs::create_dir(&root).unwrap();
    let a = root.join("a");
    let alias = temp.path().join("outside");
    fs::write(&a, b"test").unwrap();
    fs::hard_link(&a, root.join("b")).unwrap();
    fs::hard_link(&a, &alias).unwrap();
    let mut index = Index::default();
    let before = quiescent(&mut index, &root);
    fs::write(&alias, vec![42u8; 65536]).unwrap();
    assert_ne!(before, quiescent(&mut index, &root));
}

#[test]
fn change_between_scan_and_commit_discards_mixed_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let nested = tmp.path().join("child");
    fs::create_dir(&nested).unwrap();
    let data = nested.join("fixture");
    fs::write(&data, b"first").unwrap();
    let mut index = Index::default();
    let result = index.measure_then(tmp.path(), &AtomicBool::new(false), || {
        fs::write(&data, vec![71u8; 32768]).unwrap();
    });
    assert!(result.is_none());
    assert!(index.hint(tmp.path()).is_none());
    quiescent(&mut index, tmp.path());
    let cancel = AtomicBool::new(false);
    assert!(
        index
            .measure_then(tmp.path(), &cancel, || cancel
                .store(true, Ordering::Relaxed))
            .is_none()
    );
}

#[test]
fn watch_loss_root_rebinding_and_bounded_eviction() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("A");
    let b = tmp.path().join("B");
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    let mut index = Index::new(1, 32);
    quiescent(&mut index, &a);
    quiescent(&mut index, &b);
    assert!(index.hint(&a).is_none());
    index.reset();
    assert!(index.hint(&b).is_none());
    fs::write(b.join("new"), vec![7u8; 40960]).unwrap();
    quiescent(&mut index, &b);
    let moved = tmp.path().join("old-B");
    fs::rename(&b, &moved).unwrap();
    fs::create_dir(&b).unwrap();
    quiescent(&mut index, &b);
    let mut uncovered = Index::new(1, 0);
    assert_eq!(measure(&mut uncovered, &b), Value::Cached(total(&b)));
    assert!(
        uncovered.fresh(&b, true).is_none(),
        "manual retry without watches"
    );
}

fn until(rx: &async_channel::Receiver<(PathBuf, Value)>, expected: Value) -> Vec<Value> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut values = vec![];
    while Instant::now() < deadline {
        if let Ok((_, v)) = rx.try_recv() {
            values.push(v);
            if v == expected {
                return values;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("expected {expected:?}; obtained {values:?}");
}
fn subscribe(
    tx: &mpsc::Sender<Command>,
    id: u64,
    root: &Path,
) -> async_channel::Receiver<(PathBuf, Value)> {
    let (to, from) = async_channel::bounded(8);
    tx.send(Command::Show(
        id,
        vec![root.into()],
        false,
        Arc::new(AtomicBool::new(false)),
        to,
    ))
    .unwrap();
    from
}

#[test]
fn worker_updates_multiple_views_without_refresh_and_revalidates_after_downtime() {
    let temp = tempfile::tempdir().unwrap();
    let cache = temp.path().join("private/index.json");
    let tree = temp.path().join("tree");
    let sub = tree.join("deeper");
    fs::create_dir_all(&sub).unwrap();
    let file = sub.join("file");
    fs::write(&file, b"begin").unwrap();
    fs::create_dir_all(cache.parent().unwrap()).unwrap();
    fs::write(&cache, b"{").unwrap();
    let run = || {
        let (tx, rx) = mpsc::channel();
        let p = cache.clone();
        let handle = std::thread::spawn(move || worker::serve(&p, rx));
        (tx, handle)
    };
    let (tx, t) = run();
    let first = subscribe(&tx, 1, &tree);
    let old = total(&tree);
    let expected = Value::Measured(old);
    assert_eq!(until(&first, expected), [expected]);
    let second = subscribe(&tx, 2, &tree);
    assert_eq!(until(&second, expected), [expected]);
    fs::write(&file, vec![3u8; 32768]).unwrap();
    let revised = Value::Measured(total(&tree));
    assert_ne!(expected, revised);
    assert_eq!(until(&first, revised), [Value::Cached(old), revised]);
    assert_eq!(until(&second, revised), [Value::Cached(old), revised]);
    drop(tx);
    t.join().unwrap();
    let before = total(&tree);
    fs::write(&file, vec![4u8; 98304]).unwrap();
    // A previous-process snapshot is explicitly approximate, never trusted based on root mtime.
    let (tx, t) = run();
    let first = subscribe(&tx, 1, &tree);
    let exact = Value::Measured(total(&tree));
    assert_eq!(until(&first, exact), [Value::Cached(before), exact]);
    drop(tx);
    t.join().unwrap();
}

#[test]
fn explicit_refresh_verifies_only_the_selected_directory_view() {
    let temp = tempfile::tempdir().unwrap();
    let a = temp.path().join("view/a");
    let b = temp.path().join("other/b");
    fs::create_dir_all(a.join("nested")).unwrap();
    fs::create_dir_all(b.join("nested")).unwrap();
    let mut index = Index::default();
    quiescent(&mut index, &a);
    quiescent(&mut index, &b);
    let initial = index.page_reads;
    index.verify_children(&temp.path().join("view"));
    quiescent(&mut index, &a);
    assert_eq!(index.page_reads - initial, 2);
    quiescent(&mut index, &b);
    assert_eq!(index.page_reads - initial, 2);
}

#[test]
fn gtk_subscription_keeps_value_static_until_change_and_stops_after_cancel() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("row");
    fs::create_dir(&path).unwrap();
    let file = path.join("file");
    fs::write(&file, b"x").unwrap();
    let cache = temp.path().join("private/index.json");
    let (tx, rx) = mpsc::channel();
    let t = std::thread::spawn(move || worker::serve(&cache, rx));
    let context = glib::MainContext::new();
    context
        .with_thread_default(|| {
            let q = Queue::with_driver(Rc::new(Driver(tx)));
            let states = Rc::new(RefCell::new(Vec::new()));
            let history = states.clone();
            q.submit(vec![path.clone()], false, move |_, v| {
                history.borrow_mut().push(v)
            });
            let wait = |v| {
                context.block_on(async {
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while states.borrow().last().copied() != Some(v) {
                        assert!(Instant::now() < deadline, "no view update");
                        glib::timeout_future(Duration::from_millis(8)).await;
                    }
                });
            };
            let old = total(&path);
            let first = Value::Measured(old);
            wait(first);
            fs::write(&file, vec![4u8; 65536]).unwrap();
            let second = Value::Measured(total(&path));
            wait(second);
            assert_eq!(&*states.borrow(), &[first, Value::Cached(old), second]);
            q.cancel();
            fs::write(&file, vec![4u8; 196608]).unwrap();
            context.block_on(glib::timeout_future(Duration::from_millis(300)));
            assert_eq!(&*states.borrow(), &[first, Value::Cached(old), second]);
        })
        .unwrap();
    t.join().unwrap();
}

#[test]
fn small_sibling_finishes_before_a_large_flat_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let large = tmp.path().join("large");
    let small = tmp.path().join("small");
    fs::create_dir(&large).unwrap();
    fs::create_dir(&small).unwrap();
    for n in 0..768 {
        fs::write(large.join(n.to_string()), b"x").unwrap();
    }
    let small_value = Value::Measured(total(&small));
    let large_value = Value::Measured(total(&large));
    let (to_worker, commands) = mpsc::channel();
    let (to_view, view) = async_channel::unbounded();
    let cache = tmp.path().join("cache/index.json");
    let thread = std::thread::spawn(move || worker::serve(&cache, commands));
    to_worker
        .send(Command::Show(
            0,
            vec![large.clone(), small.clone()],
            false,
            Arc::new(AtomicBool::new(false)),
            to_view,
        ))
        .unwrap();
    let mut resolved = Vec::new();
    let mut saw_preview = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while resolved.len() < 2 {
        let Ok((p, value)) = view.try_recv() else {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for both final sizes"
            );
            std::thread::sleep(Duration::from_millis(2));
            continue;
        };
        if p == large && matches!(value, Value::Deferred(n) if n > 0) {
            saw_preview = true;
        }
        if (p == large && value == large_value) || (p == small && value == small_value) {
            resolved.push(p);
        }
    }
    drop(to_worker);
    thread.join().unwrap();
    assert!(
        saw_preview,
        "large folder has a positive partial amount before completion"
    );
    assert_eq!(
        resolved,
        [small, large],
        "large tree must not block other rows"
    );
}

#[test]
fn blocked_root_is_not_left_pending_behind_a_large_tree() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("blocked");
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
    if open(&dir, DIRECTORY_FLAGS, Mode::empty()).is_err() {
        let mut index = Index::default();
        assert_eq!(
            index
                .attempt(&dir, &AtomicBool::new(false), true, || {}, &mut |_| {})
                .unwrap()
                .0,
            Value::Unavailable
        );
        assert_eq!(index.page_reads, 0);
    }
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
}
