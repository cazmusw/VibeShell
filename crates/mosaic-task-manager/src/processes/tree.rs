//! Freeze the exact membership at confirmation time. Never signal new descendants or recycled PIDs.
use super::{Identity, Process, ProcessFiles, ProcessSignal, signal};
use std::{
    collections::{HashMap, HashSet},
    io,
};

pub struct TreeReport {
    pub sent: usize,
    pub skipped: usize,
}
pub fn tree_targets(root: Identity, rows: &[Process]) -> io::Result<Vec<Identity>> {
    let by_pid: HashMap<_, _> = rows.iter().map(|p| (p.identity.pid, p)).collect();
    let target = by_pid
        .get(&root.pid)
        .filter(|p| p.identity == root)
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    if !target.can_terminate {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Protected root process",
        ));
    }
    let mut children: HashMap<i32, Vec<&Process>> = HashMap::new();
    for p in rows {
        children.entry(p.parent).or_default().push(p);
    }
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    let mut stack = vec![*target];
    while let Some(p) = stack.pop() {
        if !seen.insert(p.identity) {
            continue;
        }
        // All-or-nothing preview: a protected child cannot be silently included or ignored.
        if !p.can_terminate || p.uid != target.uid {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Tree includes a protected process",
            ));
        }
        result.push(p.identity);
        for c in children.get(&p.identity.pid).into_iter().flatten() {
            if c.identity.start_time >= p.identity.start_time {
                stack.push(c);
            }
        }
    }
    result.reverse();
    Ok(result)
}
fn still_child(id: Identity, root: Identity, allowed: &HashMap<i32, Identity>) -> bool {
    let mut current = id;
    let mut seen = HashSet::new();
    loop {
        if !seen.insert(current) {
            return false;
        }
        let Ok(stat) = ProcessFiles::open(current.pid).and_then(|f| f.stat()) else {
            return false;
        };
        if Identity::from(&stat) != current {
            return false;
        }
        if current == root {
            return true;
        }
        let Some(p) = allowed.get(&stat.parent_pid) else {
            return false;
        };
        current = *p;
    }
}
pub fn terminate_tree(root: Identity, confirmed: &[Identity]) -> io::Result<TreeReport> {
    if confirmed.is_empty() || confirmed.last() != Some(&root) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid confirmed tree",
        ));
    }
    let allowed: HashMap<_, _> = confirmed.iter().map(|id| (id.pid, *id)).collect();
    if allowed.len() != confirmed.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Duplicate process ID",
        ));
    }
    // Re-check the root guard immediately, before any descendant is signalled.
    let scope = super::control::ProcessScope::current();
    let files = ProcessFiles::open(root.pid)?;
    let st = files.stat()?;
    if Identity::from(&st) != root
        || !scope.can_terminate(
            &files,
            &st,
            &String::from_utf8_lossy(&files.read("status")?),
        )
    {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
    }
    let mut report = TreeReport {
        sent: 0,
        skipped: 0,
    };
    for &id in confirmed {
        if still_child(id, root, &allowed) && signal(id, ProcessSignal::Terminate).is_ok() {
            report.sent += 1;
        } else {
            report.skipped += 1;
        }
    }
    Ok(report)
}
#[cfg(test)]
pub(super) mod tests {
    use super::*;
    pub(in crate::processes) fn row(
        pid: i32,
        parent: i32,
        stamp: u64,
        can_terminate: bool,
    ) -> Process {
        Process {
            identity: Identity {
                pid,
                start_time: stamp,
            },
            name: "fixture".into(),
            exe_name: None,
            exe_identity: Some((7, 1)),
            fd_count: None,
            tcp_bps: None,
            tcp_observed_bytes: None,
            elapsed_seconds: None,
            service: None,
            rss_kib: Some(1),
            vm_kib: Some(3),
            gpu_vram_bytes: None,
            gpu_busy_pct: None,
            read_write_bps: None,
            uid: 1000,
            app_scope: None,
            user: "fixture".into(),
            own: true,
            state: "S",
            threads: 1,
            nice: 0,
            parent,
            ticks: 0,
            cpu: None,
            cpu_core: None,
            io: None,
            disk: None,
            can_terminate,
        }
    }
    #[test]
    fn preview_pins_members_excludes_older_parent_pid_reuse_and_orders_children_first() {
        let a = row(100, 10, 20, true);
        let b = row(101, 100, 21, true);
        let c = row(102, 101, 22, true);
        let recycled = row(103, 100, 8, true);
        let targets =
            tree_targets(a.identity, &[a.clone(), b.clone(), c.clone(), recycled]).unwrap();
        assert_eq!(targets, vec![c.identity, b.identity, a.identity]);
        let stale = Identity {
            pid: a.identity.pid,
            start_time: 999,
        };
        assert!(tree_targets(stale, &[a]).is_err());
    }
    #[test]
    fn any_protected_member_or_other_owner_blocks_entire_preview() {
        let a = row(200, 2, 20, true);
        let mut b = row(201, 200, 30, false);
        assert!(tree_targets(a.identity, &[a.clone(), b.clone()]).is_err());
        b.can_terminate = true;
        b.uid = 42;
        assert!(tree_targets(a.identity, &[a.clone(), b]).is_err());
    }
}
