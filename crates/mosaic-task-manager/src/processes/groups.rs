//! Scope and process ancestry are identities, not display names. Keep different users separate.
use super::{Identity, Process};
use std::collections::{BTreeMap, HashMap, HashSet};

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
pub fn groups(rows: &[Process]) -> Vec<ProcessGroup> {
    let mut result = Vec::new();
    let mut buckets: BTreeMap<(u32, String), Vec<&Process>> = BTreeMap::new();
    let by_pid: HashMap<_, _> = rows.iter().map(|p| (p.identity.pid, p)).collect();
    for p in rows {
        let key = p.app_scope.clone().unwrap_or_else(|| {
            let mut r = p;
            let mut visited = HashSet::new();
            while visited.insert(r.identity.pid) {
                let Some(parent) = by_pid.get(&r.parent) else {
                    break;
                };
                if parent.uid != p.uid
                    || parent.name != p.name
                    || parent.identity.start_time > r.identity.start_time
                    || parent.app_scope.is_some()
                {
                    break;
                }
                r = parent;
            }
            format!("pid:{}", r.identity.pid)
        });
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
