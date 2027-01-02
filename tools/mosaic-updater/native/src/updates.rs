use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

fn components(s: &str) -> Option<(&str, Vec<&str>)> {
    let first = s.find(|c: char| c.is_ascii_digit())?;
    let (prefix, numbers) = s.split_at(first);
    if !prefix.bytes().all(|c| c.is_ascii_alphabetic() || c == b'-') {
        return None;
    }
    let mut nums = Vec::new();
    for token in numbers.split(['.', '-']) {
        if token.is_empty() || !token.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let n = token.trim_start_matches('0');
        nums.push(if n.is_empty() { "0" } else { n });
    }
    Some((prefix, nums))
}
pub fn classification(current: &str, latest: &str) -> &'static str {
    if latest == current {
        return "same";
    }
    let (Some((a, x)), Some((b, y))) = (components(current), components(latest)) else {
        return "changed";
    };
    if a != b {
        return "changed";
    }
    use std::cmp::Ordering::*;
    match y
        .iter()
        .map(|s| (s.len(), s))
        .cmp(x.iter().map(|s| (s.len(), s)))
    {
        Greater => "update",
        Less => "downgrade",
        Equal => "changed",
    }
}
pub fn affected(old: &Map<String, Value>, new: &Map<String, Value>) -> Value {
    let keys: BTreeSet<_> = old.keys().chain(new.keys()).collect();
    let projection = |row: Option<&Value>| -> Value {
        Value::Object(
            ["storePath", "desiredVersion", "source", "inSystemProfile"]
                .map(|k| {
                    (
                        k.to_owned(),
                        row.and_then(|r| r.get(k)).cloned().unwrap_or(Value::Null),
                    )
                })
                .into_iter()
                .collect(),
        )
    };
    json!(keys
        .into_iter()
        .filter_map(|key| {
            let before = projection(old.get(key));
            let after = projection(new.get(key));
            (before != after).then(|| json!({"key":key,"before":before,"after":after}))
        })
        .collect::<Vec<_>>())
}
