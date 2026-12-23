//! systemd's measured activation duration is neither boot delay nor CPU time.
use super::valid_service;
use std::collections::BTreeMap;
fn micros(word: &str) -> Option<u64> {
    let i = word.find(|c: char| !(c.is_ascii_digit() || c == '.'))?;
    let (n, suffix) = word.split_at(i);
    let scale: u64 = match suffix {
        "d" => 86_400_000_000,
        "h" => 3_600_000_000,
        "min" => 60_000_000,
        "s" => 1_000_000,
        "ms" => 1_000,
        "us" | "µs" | "μs" => 1,
        _ => return None,
    };
    let (a, b) = n.split_once('.').unwrap_or((n, ""));
    let v = a.parse::<u64>().ok()?.checked_mul(scale)?;
    if b.len() > 9 || !b.bytes().all(|c| c.is_ascii_digit()) || n.ends_with('.') {
        return None;
    }
    if b.is_empty() {
        Some(v)
    } else {
        v.checked_add(b.parse::<u64>().ok()?.checked_mul(scale)? / 10u64.pow(b.len() as u32))
    }
}
pub(super) fn measured(text: &str) -> BTreeMap<String, u64> {
    text.lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let unit = f.next_back()?;
            if !valid_service(unit) {
                return None;
            }
            let first = micros(f.next()?)?;
            let n = f.try_fold(first, |sum, w| sum.checked_add(micros(w)?))?;
            Some((unit.into(), n / 1000))
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn durations_are_measured_not_inferred() {
        let r = measured(
            "1min 2.013s demo.service\n320us tiny.service\n1s x.target\nother.service\n1 bad.service\n2.2.3s fake.service",
        );
        assert_eq!(r.len(), 2);
        assert_eq!(r["demo.service"], 62013);
        assert_eq!(r["tiny.service"], 0);
    }
}
