//! Scope and process ancestry are identities, not display names. Keep different users separate.
use super::{Identity, Process};
use std::collections::{BTreeMap, HashMap, HashSet};

pub(crate) fn shared_runner(name: &str) -> bool {
    let n = name
        .trim_start_matches('.')
        .strip_suffix("-wrapped")
        .unwrap_or(name.trim_start_matches('.'));
    [
        "env", "sh", "bash", "zsh", "fish", "dash", "java", "flatpak", "snap", "wine", "python",
        "node", "electron", "perl", "ruby", "mono",
    ]
    .iter()
    .any(|base| {
        n.strip_prefix(base).is_some_and(|tail| {
            tail.is_empty()
                || tail
                    .trim_start_matches('-')
                    .starts_with(|c: char| c.is_ascii_digit())
        })
    })
}
pub struct ProcessGroup {
    pub root: Identity,
    pub members: Vec<Identity>,
    pub name: String,
    pub cpu: Option<u32>,
    pub rss_kib: Option<u64>,
}

pub(super) fn scope_key(cgroup: &str) -> Option<String> {
    let path = cgroup.lines().find_map(|s| s.strip_prefix("0::"))?;
    let mut prefix = String::new();
    for part in path.split('/').filter(|p| !p.is_empty()) {
        prefix.push('/');
        prefix.push_str(part);
        if part.starts_with("app-") && (part.ends_with(".scope") || part.ends_with(".service")) {
            return Some(prefix);
        }
    }
    None
}
// A parent edge is only meaningful in this snapshot. Memoization lives for one call,
// never across PID reuse. Defend against malformed/self-parent cycles without recursion.
fn ancestor<'a>(
    mut p: &'a Process,
    by_pid: &HashMap<i32, &'a Process>,
    roots: &mut HashMap<i32, i32>,
) -> i32 {
    if let Some(&known) = roots.get(&p.identity.pid) {
        return known;
    }
    let mut path = Vec::new();
    let mut seen = HashMap::new();
    let root = loop {
        let pid = p.identity.pid;
        if let Some(&known) = roots.get(&pid) {
            break known;
        }
        if let Some(&at) = seen.get(&pid) {
            break *path[at..].iter().min().unwrap_or(&pid);
        }
        seen.insert(pid, path.len());
        path.push(pid);
        let Some(&parent) = by_pid.get(&p.parent) else {
            break pid;
        };
        if parent.uid != p.uid
            || parent.name != p.name
            || p.exe_identity.is_none()
            || parent.exe_identity != p.exe_identity
            || shared_runner(&p.name)
            || p.exe_name.as_deref().is_some_and(shared_runner)
            || parent.exe_name.as_deref().is_some_and(shared_runner)
            || parent.identity.start_time > p.identity.start_time
            || parent.app_scope.is_some()
        {
            break pid;
        }
        p = parent;
    };
    for id in path {
        roots.insert(id, root);
    }
    root
}
pub fn groups(rows: &[Process]) -> Vec<ProcessGroup> {
    let mut result = Vec::new();
    let mut buckets: BTreeMap<(u32, String), Vec<&Process>> = BTreeMap::new();
    let by_pid: HashMap<_, _> = rows.iter().map(|p| (p.identity.pid, p)).collect();
    let mut roots = HashMap::with_capacity(rows.len());
    for p in rows {
        let key = p
            .app_scope
            .clone()
            .unwrap_or_else(|| format!("pid:{}", ancestor(p, &by_pid, &mut roots)));
        buckets.entry((p.uid, key)).or_default().push(p);
    }
    for mut bucket in buckets.into_values() {
        bucket.sort_unstable_by_key(|r| (r.identity.start_time, r.identity.pid));
        let pids: HashSet<_> = bucket.iter().map(|p| p.identity.pid).collect();
        let root = bucket
            .iter()
            .find(|p| !pids.contains(&p.parent))
            .unwrap_or(&bucket[0]);
        result.push(ProcessGroup {
            root: root.identity,
            name: root.name.clone(),
            cpu: bucket
                .iter()
                .try_fold(0u32, |n, p| Some(n.saturating_add(p.cpu?))),
            rss_kib: bucket
                .iter()
                .try_fold(0u64, |n, p| Some(n.saturating_add(p.rss_kib?))),
            members: bucket.iter().map(|p| p.identity).collect(),
        });
    }
    result.sort_unstable_by_key(|g| g.root.pid);
    result
}

#[cfg(test)]
mod tests {
    use super::super::tree::tests::row;
    #[test]
    fn deep_chains_are_compressed_and_separated_by_ownership_or_pid_reuse() {
        let mut rows: Vec<_> = (1..=6000)
            .rev()
            .map(|n| row(n, n - 1, n as u64, true))
            .collect();
        assert_eq!(super::groups(&rows)[0].members.len(), 6000);
        rows[5997].uid = 3456; // PID 3 has a different owner
        rows[5995].identity.start_time = 2; // PID 5 predates its claimed parent (4)
        let g = super::groups(&rows);
        assert_eq!(
            g.iter().map(|g| g.root.pid).collect::<Vec<_>>(),
            vec![1, 3, 4, 5]
        );
        assert_eq!(g[3].members.len(), 5996);
    }
    #[test]
    fn unrelated_shared_runtimes_or_comm_without_exe_are_not_groups() {
        let mut a = row(11, 2, 1, true);
        let mut b = row(12, 11, 2, true);
        for n in ["python3.13", "electron", "electron-35", "bash"] {
            n.clone_into(&mut a.name);
            n.clone_into(&mut b.name);
            assert_eq!(super::groups(&[a.clone(), b.clone()]).len(), 2);
        }
        a.name = "viewer".into();
        b.name = "viewer".into();
        b.exe_identity = None;
        assert_eq!(super::groups(&[a.clone(), b.clone()]).len(), 2);
        b.exe_identity = Some((7, 99));
        assert_eq!(super::groups(&[a, b]).len(), 2);
    }
    #[test]
    fn renamed_processes_on_a_shared_interpreter_remain_independent() {
        let mut a = row(11, 2, 1, true);
        let mut b = row(12, 11, 2, true);
        for p in [&mut a, &mut b] {
            p.name = "worker".into();
            p.exe_name = Some("python3.13".into());
        }
        assert_eq!(super::groups(&[a, b]).len(), 2);
    }
    #[test]
    fn malformed_equal_age_cycle_has_one_stable_group() {
        let rows = [
            row(13, 11, 1, true),
            row(11, 12, 1, true),
            row(12, 13, 1, true),
            row(14, 12, 2, true),
        ];
        let g = super::groups(&rows);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].root.pid, 11);
        assert_eq!(g[0].members.len(), 4);
    }
    #[test]
    fn app_scope_is_not_login_session_or_unrelated_service() {
        use super::*;
        assert_eq!(scope_key("0::/user.slice/session-3.scope"), None);
        assert_eq!(
            scope_key("0::/user.slice/app.slice/app-native-2.scope/sub"),
            Some("/user.slice/app.slice/app-native-2.scope".into())
        );
        assert_eq!(scope_key("4:cpu:/app-x.scope"), None);
    }
}
