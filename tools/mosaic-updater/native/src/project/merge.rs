use super::*;
use std::collections::BTreeSet;
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub path: Vec<String>,
    pub before: Option<Value>,
    pub after: Option<Value>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Mine,
    Disk,
}
#[derive(Debug)]
pub struct Conflict {
    pub paths: Vec<Vec<String>>,
    pub message: String,
}
impl From<String> for Conflict {
    fn from(message: String) -> Self {
        Self {
            paths: vec![],
            message,
        }
    }
}
fn union<'a>(maps: &[&'a Obj]) -> Vec<&'a String> {
    let mut seen = BTreeSet::new();
    maps.iter()
        .flat_map(|m| m.keys())
        .filter(|k| seen.insert(*k))
        .collect()
}
fn diff(a: Option<&Value>, b: Option<&Value>, p: &mut P, out: &mut Vec<Change>) {
    if a == b {
        return;
    }
    if let (Some(Value::Object(x)), Some(Value::Object(y))) = (a, b) {
        for k in union(&[x, y]) {
            p.push(k.clone());
            diff(x.get(k), y.get(k), p, out);
            p.pop();
        }
    } else {
        out.push(Change {
            path: p.clone(),
            before: a.cloned(),
            after: b.cloned(),
        })
    }
}
pub(super) fn changes(a: &Value, b: &Value) -> Vec<Change> {
    let mut out = vec![];
    diff(Some(a), Some(b), &mut vec![], &mut out);
    out
}
fn merge(
    b: Option<&Value>,
    m: Option<&Value>,
    d: Option<&Value>,
    p: &mut P,
    r: &BTreeMap<P, Choice>,
    conf: &mut Vec<P>,
) -> Option<Value> {
    if m == b {
        return d.cloned();
    }
    if d == b || m == d {
        return m.cloned();
    }
    if let (Some(Value::Object(x)), Some(Value::Object(y)), Some(Value::Object(z))) = (b, m, d) {
        let mut out = Obj::new();
        for k in union(&[z, y, x]) {
            p.push(k.clone());
            if let Some(v) = merge(x.get(k), y.get(k), z.get(k), p, r, conf) {
                out.insert(k.clone(), v);
            }
            p.pop();
        }
        return Some(Value::Object(out));
    }
    match r.get(p) {
        Some(Choice::Mine) => m.cloned(),
        Some(Choice::Disk) => d.cloned(),
        None => {
            conf.push(p.clone());
            d.cloned()
        }
    }
}
pub(super) fn rebase(s: &mut Project, raw: &[u8], r: &BTreeMap<P, Choice>) -> Result<(), Conflict> {
    if raw == s.raw {
        return Ok(());
    }
    let mut disk = Project::parse(raw)?;
    disk.channels = s.channels.clone();
    let mut conflicts = vec![];
    let merged = merge(
        Some(&s.base),
        Some(&s.doc),
        Some(&disk.doc),
        &mut vec![],
        r,
        &mut conflicts,
    )
    .unwrap();
    if !conflicts.is_empty() {
        return Err(Conflict {
            paths: conflicts,
            message: "Conflicting changes; choose mine or disk for each field".into(),
        });
    }
    if merged != disk.doc {
        let baseline = disk.doc.clone();
        for old in &s.history {
            let historical = strict_json::decode(old)?;
            let h = merge(
                Some(&s.base),
                Some(&historical),
                Some(&baseline),
                &mut vec![],
                r,
                &mut vec![],
            )
            .unwrap();
            // Never reintroduce a stale or no-longer-authorised intermediate state.
            if queue::allowed_delta(&baseline, &h, &s.channels).is_ok() {
                disk.push(h)?;
            }
        }
        queue::allowed_delta(&baseline, &merged, &s.channels)?;
        disk.push(merged)?;
    }
    *s = disk;
    Ok(())
}
