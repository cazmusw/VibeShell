//! Optional accounting of observed, exclusively owned TCP sockets. A namespace-wide
//! /proc/net/dev value is never assigned to individual processes. Endpoints are not retained.
use crate::processes::{self, Identity, Process};
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};
type Counts = (u64, u64); // RX, TX
type Raw = HashMap<(Identity, u64), Counts>;
type Report = Result<(Instant, Raw), String>;
const EVERY: Duration = Duration::from_secs(3);
#[derive(Default)]
pub(super) struct TcpTracker {
    enabled: bool,
    discard_pending: bool,
    pending: Option<Receiver<Report>>,
    requested: Option<Instant>,
    previous: Option<(Instant, Raw)>,
    total: HashMap<Identity, Counts>,
    rates: HashMap<Identity, Counts>,
    status: String,
}
impl TcpTracker {
    pub(super) fn enabled(&mut self, enabled: bool) {
        if self.enabled != enabled {
            // Never abandon a live helper on a toggle. Drain and discard its old
            // result before admitting another job; do not retain other raw observations.
            *self = Self {
                enabled,
                discard_pending: self.pending.is_some(),
                pending: self.pending.take(),
                requested: self.requested,
                ..Self::default()
            };
        }
    }
    // Keep the receiver until its existing helper completes. No owner data from
    // an invalidated interval may be used, and no new helper starts here.
    pub(super) fn reset_rates(&mut self) {
        self.discard_pending = self.pending.is_some();
        self.previous = None;
        self.rates.clear();
        self.status.clear();
        self.discard_obsolete();
    }
    pub(super) fn discard_obsolete(&mut self) -> bool {
        if self.discard_pending {
            if matches!(
                self.pending.as_ref().map(Receiver::try_recv),
                Some(Err(mpsc::TryRecvError::Empty))
            ) {
                return true;
            }
            self.pending = None;
            self.discard_pending = false;
        }
        false
    }
    pub(super) fn sample(&mut self, rows: &mut [Process], now: Instant) -> Option<&str> {
        if self.discard_obsolete() {
            return self.enabled.then_some("Collecting baseline");
        }
        if !self.enabled {
            return None;
        }
        if let Some(rx) = &self.pending {
            let completed = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err("Sampler interrupted".into())),
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(r) = completed {
                self.pending = None;
                match r {
                    Ok((at, raw)) => {
                        if let Some((before, old)) = &self.previous {
                            let dt = at.saturating_duration_since(*before);
                            let deltas = measure(old, &raw, dt);
                            self.rates.clear();
                            for (id, (rx, tx)) in deltas {
                                let sum = self.total.entry(id).or_default();
                                sum.0 = sum.0.saturating_add(rx);
                                sum.1 = sum.1.saturating_add(tx);
                                self.rates.insert(
                                    id,
                                    (
                                        (rx as f64 / dt.as_secs_f64()) as u64,
                                        (tx as f64 / dt.as_secs_f64()) as u64,
                                    ),
                                );
                            }
                        }
                        self.status = if self.previous.is_none() {
                            "Collecting baseline"
                        } else if self.rates.is_empty() {
                            "No comparable owned TCP counters"
                        } else {
                            "Owned TCP samples available"
                        }
                        .into();
                        self.previous = Some((at, raw));
                    }
                    Err(reason) => {
                        self.previous = None;
                        self.rates.clear();
                        self.status = reason;
                    }
                }
            }
        }
        let live: HashMap<_, _> = rows
            .iter()
            .filter(|p| p.own)
            .map(|p| (p.identity.pid, p.identity))
            .collect();
        self.total.retain(|id, _| live.get(&id.pid) == Some(id));
        if self.pending.is_none()
            && self
                .requested
                .is_none_or(|t| now.saturating_duration_since(t) >= EVERY)
        {
            let (tx, rx) = mpsc::sync_channel(1);
            self.requested = Some(now);
            self.pending = Some(rx);
            let task = std::thread::Builder::new()
                .name("mosaic-owned-tcp".into())
                .spawn(move || {
                    let r = super::catalog::command(
                        "ss",
                        &["-H", "-O", "-n", "-t", "-i", "-e", "-p"],
                        Duration::from_secs(3),
                    )
                    .map(|txt| {
                        let mut raw = parse(&txt, &live, rustix::process::getuid().as_raw());
                        raw.retain(|(id, _), _| processes::same_identity(*id));
                        (Instant::now(), raw)
                    })
                    .map_err(|e| {
                        if e.kind() == std::io::ErrorKind::NotFound {
                            "ss is unavailable".into()
                        } else {
                            "TCP accounting unavailable".into()
                        }
                    });
                    let _ = tx.send(r);
                });
            if task.is_err() {
                self.pending = None;
                self.status = "Sampler unavailable".into();
            }
        }
        if self
            .previous
            .as_ref()
            .is_some_and(|(t, _)| now.saturating_duration_since(*t) <= EVERY * 3)
        {
            for p in rows {
                if let Some(rate) = self.rates.get(&p.identity) {
                    p.tcp_bps = Some(*rate);
                    p.tcp_observed_bytes = self.total.get(&p.identity).copied();
                }
            }
        }
        Some(if self.status.is_empty() {
            "Collecting baseline"
        } else {
            &self.status
        })
    }
}
fn measure(old: &Raw, new: &Raw, dt: Duration) -> HashMap<Identity, Counts> {
    let mut deltas = HashMap::<Identity, Counts>::new();
    if dt.is_zero() || dt > EVERY * 4 {
        return deltas;
    }
    for (key, &(rx, tx)) in new {
        let Some((pr, pt)) = old.get(key) else {
            continue;
        };
        let (Some(rx), Some(tx)) = (rx.checked_sub(*pr), tx.checked_sub(*pt)) else {
            continue;
        };
        let sum = deltas.entry(key.0).or_default();
        sum.0 = sum.0.saturating_add(rx);
        sum.1 = sum.1.saturating_add(tx);
    }
    deltas
}
fn owner(block: &str) -> Option<i32> {
    // Accept only the ordinary ss users tuple grammar; unusual names are omitted,
    // not trusted as output syntax or used as a fallback identifier.
    let text = block.strip_prefix("users:((")?.strip_suffix("))")?;
    let mut found = None;
    for tuple in text.split("),(") {
        let mut f = tuple.split(',');
        let comm = f.next()?.strip_prefix('"')?.strip_suffix('"')?;
        if comm.is_empty()
            || !comm
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._+-/@:".contains(&b))
        {
            return None;
        }
        let pid = f.next()?.strip_prefix("pid=")?.parse::<i32>().ok()?;
        let _fd = f.next()?.strip_prefix("fd=")?.parse::<u32>().ok()?;
        if f.next().is_some() || pid <= 0 || found.is_some_and(|p| p != pid) {
            return None;
        }
        found = Some(pid);
    }
    found
}
fn parse(text: &str, live: &HashMap<i32, Identity>, uid: u32) -> Raw {
    let mut raw = Raw::new();
    let mut seen = HashSet::new();
    for line in text.lines() {
        let mut own = None;
        let mut socket = None;
        let mut owner_uid = None;
        let mut rx = None;
        let mut tx = None;
        for token in line.split_ascii_whitespace() {
            if token.starts_with("users:") {
                own = owner(token)
            } else if let Some(s) = token.strip_prefix("sk:") {
                socket = u64::from_str_radix(s, 16).ok()
            } else if let Some(s) = token.strip_prefix("uid:") {
                owner_uid = s.parse::<u32>().ok()
            } else if let Some(s) = token.strip_prefix("bytes_received:") {
                rx = s.parse::<u64>().ok()
            } else if let Some(s) = token.strip_prefix("bytes_sent:") {
                tx = s.parse::<u64>().ok()
            }
        }
        // Reject lines with quotes outside the one normal users: field.
        if line.matches("users:").count() != 1
            || line
                .split_ascii_whitespace()
                .any(|t| t.contains('"') && !t.starts_with("users:"))
        {
            continue;
        }
        let (Some(pid), Some(cookie), Some(rx), Some(tx)) = (own, socket, rx, tx) else {
            continue;
        };
        if cookie == 0 || owner_uid != Some(uid) {
            continue;
        }
        let Some(id) = live.get(&pid) else { continue };
        if !seen.insert(cookie) {
            raw.retain(|(_, c), _| *c != cookie);
            continue;
        }
        raw.insert((*id, cookie), (rx, tx));
    }
    raw
}
#[cfg(test)]
mod tests {
    use super::*;
    fn line(name: &str, process: &str, cookie: &str, rx: u64, tx: u64) -> String {
        format!(
            "ESTAB 0 0 127.0.0.1:42 127.0.0.1:43 users:((\"{name}\",pid={process},fd=3)) uid:1000 ino:132 sk:{cookie} cubic bytes_sent:{tx} bytes_received:{rx}"
        )
    }
    #[test]
    fn does_not_use_ambiguous_names_shared_cookies_or_stale_identities() {
        let a = Identity::fixture(517, 100);
        let b = Identity::fixture(517, 200);
        let pid = HashMap::from([(517, a)]);
        let t = line("app", "517", "a9", 16, 4);
        let r = parse(&t, &pid, 1000);
        assert_eq!(r.get(&(a, 169)), Some(&(16, 4)));
        assert!(parse(&t, &pid, 1001).is_empty());
        assert!(parse(&(t.clone() + "\n" + &t), &pid, 1000).is_empty());
        assert!(
            parse(
                &t.replace("fd=3))", "fd=3),(\"other\",pid=111,fd=9))"),
                &pid,
                1000
            )
            .is_empty()
        );
        assert!(parse(&line("bad name", "517", "a9", 4, 5), &pid, 1000).is_empty());
        let next = parse(&line("app", "517", "a9", 116, 34), &pid, 1000);
        assert_eq!(
            measure(&r, &next, Duration::from_secs(2)).get(&a),
            Some(&(100, 30))
        );
        assert!(
            measure(
                &r,
                &Raw::from([((b, 169), (999, 999))]),
                Duration::from_secs(2)
            )
            .is_empty()
        );
        assert!(measure(&next, &r, Duration::from_secs(2)).is_empty());
        assert!(measure(&r, &next, Duration::ZERO).is_empty());
    }
}

#[cfg(test)]
mod toggle_tests {
    use super::*;

    #[test]
    fn pause_and_manual_refresh_keep_held_worker_until_non_sampling_drain() {
        let mut tracker = TcpTracker::default();
        tracker.enabled(true);
        let now = Instant::now();
        let (tx, rx) = mpsc::channel();
        tracker.pending = Some(rx);
        tracker.requested = Some(now);
        for _ in 0..50 {
            // Pause, repeated F5, then rapid off/on while old helper is held.
            tracker.reset_rates();
            tracker.sample(&mut [], now);
            tracker.enabled(false);
            assert!(tracker.discard_obsolete());
            tracker.enabled(true);
            assert!(tracker.pending.is_some());
        }
        tracker.enabled(false);
        tx.send(Ok((
            now,
            Raw::from([((Identity::fixture(8, 1), 88), (20, 30))]),
        )))
        .unwrap();
        assert!(!tracker.discard_obsolete());
        assert!(tracker.pending.is_none() && !tracker.discard_pending);
        assert!(tracker.previous.is_none() && tracker.rates.is_empty());
    }
    #[test]
    fn disabled_frames_drain_a_delayed_private_report_without_admitting_a_second_worker() {
        let mut tracker = TcpTracker::default();
        tracker.enabled(true);
        let now = Instant::now();
        let (tx, rx) = mpsc::channel();
        tracker.pending = Some(rx);
        tracker.requested = Some(now);
        tracker.enabled(false);
        for _ in 0..5 {
            assert_eq!(tracker.sample(&mut [], now), None);
            assert!(tracker.pending.is_some());
        }
        tx.send(Ok((
            now,
            Raw::from([((Identity::fixture(8, 1), 88), (20, 30))]),
        )))
        .unwrap();
        for _ in 0..5 {
            assert_eq!(tracker.sample(&mut [], now), None);
            assert!(tracker.pending.is_none());
            assert!(!tracker.discard_pending);
        }
        tracker.enabled(true);
        assert!(tracker.pending.is_none());
        assert!(tracker.previous.is_none() && tracker.total.is_empty() && tracker.rates.is_empty());
    }
    #[test]
    fn toggling_does_not_detach_or_replay_an_inflight_sample() {
        let mut tracker = TcpTracker::default();
        tracker.enabled(true);
        let now = Instant::now();
        let (tx, rx) = mpsc::channel();
        tracker.pending = Some(rx);
        tracker.requested = Some(now);
        for _ in 0..50 {
            tracker.enabled(false);
            tracker.enabled(true);
        }
        assert!(
            tracker.pending.is_some(),
            "a replacement worker could start before the old one exits"
        );
        tx.send(Err("pre-toggle report".into())).unwrap();
        assert_ne!(tracker.sample(&mut [], now), Some("pre-toggle report"));
        assert!(tracker.pending.is_none());
    }
}
