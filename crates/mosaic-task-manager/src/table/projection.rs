//! GTK-free projection. Expensive lookup, grouping, resource aggregation, search and sort run on a worker.
use super::{Icons, Row, columns::Compare, query, resources::Resources};
use crate::processes::{self, Identity, Process};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub type Extra = Arc<HashMap<Identity, Arc<str>>>;
pub struct Input {
    pub raw: Arc<[Process]>,
    pub icons: Arc<Icons>,
    pub grouped: bool,
    pub expanded: HashSet<Identity>,
    pub query: String,
    pub pin: Option<Identity>,
    pub mine: bool,
    pub filter: u32,
    pub extra: Extra,
    pub sort: Option<(Compare, bool)>,
    pub previous: Option<Arc<Vec<Identity>>>,
    pub old_order: Arc<Vec<Identity>>,
}
pub struct Output {
    pub scale: super::columns::Scale,
    pub patches: Vec<(usize, usize, std::ops::Range<usize>)>,
    pub own_total: usize,
    pub rows: Vec<Row>,
    pub order: Arc<Vec<Identity>>,
    pub expanded: HashSet<Identity>,
}
fn matched(r: &Row, p: &Input) -> bool {
    let x = &r.process;
    let q = &p.query;
    if p.mine && !x.own {
        return false;
    }
    match p.filter {
        1 if r.category != "app" => return false,
        2 if r.category != "system" => return false,
        3 if x.state != "Работает" => return false,
        4 if r.aggregate_cpu.is_none_or(|v| v < 100) => return false,
        5 if r.aggregate_ram.is_none_or(|v| v < 512 * 1024) => return false,
        6 if !r.resources.io.is_some_and(|(a, b)| a > 0 || b > 0) => return false,
        7 if r.resources.gpu.unwrap_or(0) == 0 && r.resources.vram.unwrap_or(0) == 0 => {
            return false;
        }
        8 if !r.resources.tcp.is_some_and(|(a, b)| a > 0 || b > 0) => return false,
        9 if r.category != "background" => return false,
        _ => {}
    }
    if let Some(exact) = query::exact(q) {
        return match exact {
            query::Exact::Pid(pid) => {
                x.identity.pid == pid && p.pin.is_none_or(|id| id == x.identity)
            }
            query::Exact::Uid(uid) => x.uid == uid,
            query::Exact::Unit { system, name } => x
                .service
                .as_ref()
                .is_some_and(|s| s.system == system && s.unit == name),
        };
    }
    q.is_empty()
        || r.name.to_lowercase().contains(q)
        || r.description
            .as_ref()
            .is_some_and(|s| s.to_lowercase().contains(q))
        || x.name.to_lowercase().contains(q)
        || x.user.to_lowercase().contains(q)
        || x.identity.pid.to_string().contains(q)
        || x.service
            .as_ref()
            .is_some_and(|s| s.unit.to_lowercase().contains(q))
        || (x.own && p.extra.get(&x.identity).is_some_and(|s| s.contains(q)))
}
/// Attach unscoped helpers to an observed desktop process, across executable-name changes.
/// Never absorb a different app, a separately scoped app, a different UID or a reused parent PID.
fn desktop_roots(raw: &[Process], icons: &Icons) -> HashMap<Identity, Identity> {
    let by_pid: HashMap<_, _> = raw.iter().map(|p| (p.identity.pid, p)).collect();
    let mut known = HashMap::<Identity, Option<(Identity, &str)>>::new();
    for row in raw {
        if row.app_scope.is_some() || known.contains_key(&row.identity) {
            continue;
        }
        let mut path = Vec::new();
        let mut seen = HashSet::new();
        let mut cur = row;
        let mut anchor = loop {
            if let Some(v) = known.get(&cur.identity) {
                break *v;
            }
            if !seen.insert(cur.identity) {
                break None;
            }
            path.push(cur);
            let Some(parent) = by_pid.get(&cur.parent).copied() else {
                break None;
            };
            if parent.uid != cur.uid
                || parent.app_scope.is_some()
                || parent.identity.start_time > cur.identity.start_time
                || parent.identity == cur.identity
            {
                break None;
            }
            cur = parent;
        };
        for x in path.into_iter().rev() {
            if let Some(d) = icons.resolve(x)
                && anchor.is_none_or(|(_, app)| app != d.id)
            {
                anchor = Some((x.identity, &d.id));
            }
            known.insert(x.identity, anchor);
        }
    }
    known
        .into_iter()
        .filter_map(|(id, v)| Some((id, v?.0)))
        .collect()
}
struct Bundle {
    root: Identity,
    name: String,
    members: Vec<Identity>,
    cpu: Option<u32>,
    rss_kib: Option<u64>,
}
fn bundles(raw: &[Process], icons: &Icons, by_id: &HashMap<Identity, &Process>) -> Vec<Bundle> {
    let base = processes::groups(raw);
    let anchors = desktop_roots(raw, icons);
    let mut bundles = Vec::<Bundle>::new();
    let mut positions = HashMap::new();
    for g in base {
        let root = anchors.get(&g.root).copied().unwrap_or(g.root);
        let at = *positions.entry(root).or_insert_with(|| {
            let i = bundles.len();
            bundles.push(Bundle {
                root,
                name: if root == g.root {
                    g.name
                } else {
                    by_id[&root].name.clone()
                },
                members: Vec::new(),
                cpu: Some(0),
                rss_kib: Some(0),
            });
            i
        });
        let bundle = &mut bundles[at];
        bundle.members.extend(g.members);
        bundle.cpu = bundle.cpu.zip(g.cpu).map(|(a, b)| a.saturating_add(b));
        bundle.rss_kib = bundle
            .rss_kib
            .zip(g.rss_kib)
            .map(|(a, b)| a.saturating_add(b));
    }
    bundles
}
pub fn run(p: Input) -> Output {
    let rank: HashMap<_, _> = p
        .previous
        .iter()
        .flat_map(|ids| ids.iter().copied().enumerate().map(|(i, k)| (k, i)))
        .collect();
    let cmp = |a: &Row, b: &Row| {
        let rank_order = if rank.is_empty() {
            Ordering::Equal
        } else {
            rank.get(&a.process.identity)
                .copied()
                .unwrap_or(usize::MAX)
                .cmp(&rank.get(&b.process.identity).copied().unwrap_or(usize::MAX))
        };
        rank_order
            .then_with(|| {
                p.sort.map_or_else(
                    || b.aggregate_cpu.cmp(&a.aggregate_cpu),
                    |(f, desc)| if desc { f(b, a) } else { f(a, b) },
                )
            })
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.process.identity.pid.cmp(&b.process.identity.pid))
    };
    let make = |x: &Process| {
        let desktop = p.icons.resolve(x);
        let image = x.exe_name.as_deref().unwrap_or(&x.name);
        Row {
            process: x.clone(),
            resources: Resources::one(x),
            name: if p.grouped {
                desktop.map_or_else(|| image.to_owned(), |d| d.name.clone())
            } else {
                image.to_owned()
            },
            description: desktop.map(|d| d.name.clone()),
            category: if desktop.is_some() || x.app_scope.is_some() {
                "app"
            } else if x.uid == 0 || x.parent == 0 {
                "system"
            } else {
                "background"
            },
            aggregate_cpu: x.cpu,
            aggregate_ram: x.rss_kib,
            icon: desktop.and_then(|d| d.icon.clone()),
            group: x.identity,
            members: 1,
            nested: false,
            depth: 0,
            expanded: false,
        }
    };
    let mut rows = Vec::with_capacity(p.raw.len());
    let present: HashSet<_> = p.raw.iter().map(|x| x.identity).collect();
    let mut valid: HashSet<_> = p.expanded.intersection(&present).copied().collect();
    if !p.grouped || !p.query.is_empty() {
        rows.extend(p.raw.iter().map(&make).filter(|r| matched(r, &p)));
        rows.sort_unstable_by(&cmp);
    } else {
        let by_id: HashMap<_, _> = p.raw.iter().map(|x| (x.identity, x)).collect();
        let mut blocks = Vec::new();
        for g in bundles(&p.raw, &p.icons, &by_id) {
            let Some(root) = by_id.get(&g.root).copied() else {
                continue;
            };
            let mut r = make(root);
            if r.name == root.name {
                r.name = g.name;
            }
            r.aggregate_cpu = g.cpu;
            r.aggregate_ram = g.rss_kib;
            r.members = g.members.len();
            r.resources =
                Resources::group(g.members.iter().filter_map(|id| by_id.get(id).copied()));
            if r.members > 1
                && (p.expanded.contains(&g.root)
                    || p.pin
                        .is_some_and(|id| id != g.root && g.members.contains(&id)))
            {
                valid.insert(g.root);
                r.expanded = true;
            }
            if !matched(&r, &p) {
                continue;
            }
            // Within a real scope build the observed parent hierarchy, not a flat PID list.
            // Detached or cyclic components remain inspectable once, directly below the group.
            let mut children = Vec::new();
            if r.expanded {
                let category = r.category;
                let mut local = HashMap::with_capacity(g.members.len());
                for &id in &g.members {
                    local.insert(id.pid, id);
                }
                let mut edges: HashMap<Identity, Vec<Row>> = HashMap::new();
                for &id in &g.members {
                    if id == g.root {
                        continue;
                    }
                    let x = by_id[&id];
                    let parent = local
                        .get(&x.parent)
                        .copied()
                        .filter(|parent| *parent != id && parent.start_time <= id.start_time)
                        .unwrap_or(g.root);
                    let mut child = make(x);
                    child.group = g.root;
                    child.nested = true;
                    child.category = category;
                    edges.entry(parent).or_default().push(child);
                }
                for v in edges.values_mut() {
                    v.sort_unstable_by(&cmp);
                    v.reverse();
                }
                let mut seen = HashSet::from([g.root]);
                let mut pending: Vec<_> = edges
                    .remove(&g.root)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|r| (r, 1usize))
                    .collect();
                for &candidate in &g.members {
                    if pending.is_empty() && seen.insert(candidate) && candidate != g.root {
                        let mut x = make(by_id[&candidate]);
                        x.group = g.root;
                        x.nested = true;
                        x.category = category;
                        seen.remove(&candidate);
                        pending.push((x, 1));
                    }
                    while let Some((mut child, depth)) = pending.pop() {
                        let id = child.process.identity;
                        if !seen.insert(id) {
                            continue;
                        }
                        child.depth = depth;
                        children.push(child);
                        pending.extend(
                            edges
                                .remove(&id)
                                .unwrap_or_default()
                                .into_iter()
                                .map(|x| (x, depth.saturating_add(1))),
                        );
                    }
                }
            }
            blocks.push((r, children));
        }
        blocks
            .sort_unstable_by(|(a, _), (b, _)| a.category.cmp(b.category).then_with(|| cmp(a, b)));
        for (root, children) in blocks {
            rows.push(root);
            rows.extend(children);
        }
    }
    let mut scale = super::columns::Scale::default();
    for row in &rows {
        if let Some((a, b)) = row.resources.io {
            scale.disk = scale.disk.max(a.saturating_add(b));
            scale.io.0 = scale.io.0.max(a);
            scale.io.1 = scale.io.1.max(b);
        }
        if let Some((a, b)) = row.resources.tcp {
            scale.network = scale.network.max(a.saturating_add(b));
            scale.tcp.0 = scale.tcp.0.max(a);
            scale.tcp.1 = scale.tcp.1.max(b);
        }
    }
    let order: Arc<Vec<Identity>> = Arc::new(rows.iter().map(|r| r.process.identity).collect());
    let patches = if *p.old_order == *order {
        Vec::new()
    } else {
        super::sequence::edits(&p.old_order, &order)
    };
    Output {
        patches,
        own_total: p.raw.iter().filter(|x| x.own).count(),
        scale,
        rows,
        order,
        expanded: valid,
    }
}

#[cfg(test)]
#[path = "projection_tests.rs"]
mod tests;
