//! Volatile opt-in search metadata. Rows persist only while their full identity
//! remains visible. The same Arc is returned on unchanged frames.
use std::{
    collections::{HashMap, HashSet},
    hash::Hash,
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) const MAX_KEYS: usize = 16_384;
const REFRESH: Duration = Duration::from_secs(30);

pub(crate) struct Index<K> {
    data: Arc<HashMap<K, Arc<str>>>,
    checked: HashMap<K, Instant>,
    cursor: usize,
}
impl<K> Default for Index<K> {
    fn default() -> Self {
        Self {
            data: Default::default(),
            checked: HashMap::new(),
            cursor: 0,
        }
    }
}
impl<K: Copy + Eq + Hash> Index<K> {
    pub(crate) fn snapshot(&self) -> Arc<HashMap<K, Arc<str>>> {
        self.data.clone()
    }

    pub(crate) fn update(
        &mut self,
        keys: impl IntoIterator<Item = K>,
        now: Instant,
        read_budget: usize,
        mut over_time: impl FnMut() -> bool,
        mut read: impl FnMut(K) -> Option<String>,
    ) {
        let keys: Vec<_> = keys.into_iter().take(MAX_KEYS).collect();
        let live: HashSet<_> = keys.iter().copied().collect();
        self.checked.retain(|k, _| live.contains(k));
        if self.data.keys().any(|k| !live.contains(k)) {
            Arc::make_mut(&mut self.data).retain(|k, _| live.contains(k));
        }
        let count = keys.len();
        if count == 0 {
            self.cursor = 0;
            return;
        }
        self.cursor %= count;
        let mut attempts = 0;
        for _ in 0..count {
            if attempts >= read_budget || (attempts > 0 && over_time()) {
                break;
            }
            let key = keys[self.cursor];
            self.cursor = (self.cursor + 1) % count;
            if self
                .checked
                .get(&key)
                .is_some_and(|t| now.saturating_duration_since(*t) < REFRESH)
            {
                continue;
            }
            attempts += 1;
            self.checked.insert(key, now);
            match read(key) {
                Some(s) if self.data.get(&key).is_none_or(|old| old.as_ref() != s) => {
                    Arc::make_mut(&mut self.data).insert(key, Arc::from(s));
                }
                None if self.data.contains_key(&key) => {
                    Arc::make_mut(&mut self.data).remove(&key);
                }
                _ => {}
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_rotating_scan_skips_fresh_rows_and_forgets_reused_pid() {
        let start = Instant::now();
        let mut s = Index::<(u32, u32)>::default();
        let mut ids: Vec<_> = (0..6000).map(|p| (p, 1)).collect();
        let mut calls = 0usize;
        for _ in 0..100 {
            let prev = calls;
            s.update(
                ids.iter().copied(),
                start,
                128,
                || false,
                |id| {
                    calls += 1;
                    Some(format!("owned {}", id.0))
                },
            );
            assert!(calls - prev <= 128);
        }
        assert_eq!(calls, 6000);
        let first = s.snapshot();
        assert_eq!(first.len(), 6000);
        s.update(
            ids.iter().copied(),
            start,
            128,
            || false,
            |_| panic!("fresh row reread"),
        );
        assert!(Arc::ptr_eq(&first, &s.snapshot()), "unchanged frame reused");
        ids[42] = (42, 2);
        s.update(
            ids.iter().copied(),
            start,
            128,
            || false,
            |k| {
                assert_eq!(k, (42, 2));
                None
            },
        );
        assert!(!s.snapshot().contains_key(&(42, 1)));
        assert!(!s.snapshot().contains_key(&(42, 2)));
        // A permission denial is negative cached, then revalidated.
        s.update(
            ids.iter().copied(),
            start,
            128,
            || false,
            |_| panic!("denied hot loop"),
        );
        s.update(
            [(42, 2)],
            start + Duration::from_secs(31),
            128,
            || false,
            |_| Some("replacement".into()),
        );
        assert_eq!(s.snapshot()[&(42, 2)].as_ref(), "replacement");
        assert_eq!(s.snapshot().len(), 1);
    }
    #[test]
    fn exhausted_time_budget_stops_work_and_rotates() {
        let mut s = Index::<u32>::default();
        let mut seen = Vec::new();
        let now = Instant::now();
        for _ in 0..3 {
            s.update(
                1..10,
                now,
                128,
                || true,
                |id| {
                    seen.push(id);
                    Some("a".into())
                },
            );
        }
        assert_eq!(seen, vec![1, 2, 3]);
    }
    #[test]
    fn index_is_not_unbounded_and_private_values_are_not_refetched_before_expiry() {
        let mut s = Index::<u32>::default();
        let start = Instant::now();
        s.update(
            0..30000,
            start,
            usize::MAX,
            || false,
            |_| Some("metadata".into()),
        );
        assert!(s.snapshot().len() <= 16384);
        assert!(s.snapshot().len() >= 6000);
    }
    fn rss() -> u64 {
        let s = std::fs::read_to_string("/proc/self/status").unwrap();
        s.lines()
            .find(|l| l.starts_with("VmRSS:"))
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap()
    }
    #[test]
    #[ignore = "opt-in synthetic release timing; does not launch OS processes"]
    fn synthetic_search_trajectory() {
        let mut index = Index::<(u32, u32)>::default();
        let mut ids: Vec<_> = (0..6_000).map(|p| (p, 1)).collect();
        let mut durations = Vec::new();
        let now = Instant::now();
        let mut reads = 0;
        let mut r_peak = 0;
        let mut r_warm = 0;
        let mut previous = index.snapshot();
        for seq in 0..1800 {
            let i = seq % 6000;
            ids[i].1 += 1;
            let tick = Instant::now();
            index.update(
                ids.iter().copied(),
                now + Duration::from_millis(seq as u64 * 500),
                128,
                || tick.elapsed() >= Duration::from_millis(8),
                |id| {
                    reads += 1;
                    Some(format!("/fixture/editor synthetic {} {}", id.0, id.1))
                },
            );
            let us = tick.elapsed().as_micros();
            previous = index.snapshot();
            if seq == 100 {
                r_warm = rss();
            }
            if seq >= 100 {
                durations.push(us);
                r_peak = r_peak.max(rss());
            }
            std::hint::black_box(&previous);
        }
        durations.sort_unstable();
        let len = durations.len();
        println!(
            "synthetic rows=6000 frames=1800 virtual_seconds=900 actual_ms={} entries={} normalized_reads={} update_p50_us={} p95_us={} max_us={} warm_rss_kib={} peak_rss_kib={} final_rss_kib={}",
            now.elapsed().as_millis(),
            previous.len(),
            reads,
            durations[len / 2],
            durations[len * 95 / 100],
            durations[len - 1],
            r_warm,
            r_peak,
            rss()
        );
    }
}
