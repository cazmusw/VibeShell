//! Optional, bounded DRM sampling; no user GPU client is opened or modified.
use crate::processes::{
    Identity, Process,
    drm::{self, Clients, EngineHistory, Key},
};
use std::{
    collections::{HashMap, HashSet},
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant},
};
type Capture = Vec<(Identity, Instant, Clients)>;
#[derive(Default)]
struct Last {
    history: EngineHistory,
    keys: HashSet<Key>,
    when: Option<Instant>,
    busy: Option<u32>,
    vram: Option<u64>,
}
#[derive(Default)]
pub(super) struct DrmTracker {
    enabled: bool,
    discard_pending: bool,
    pending: Option<Receiver<(Capture, usize)>>,
    cursor: usize,
    requested: Option<Instant>,
    by_id: HashMap<Identity, Last>,
    status: &'static str,
}
impl DrmTracker {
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
    fn record(&mut self, received: &mut Capture) {
        // Rotation can observe inherited DRM FDs in different batches. Keep the recent
        // client IDs, not just this batch, so that learning of sharing invalidates both rows.
        for (id, at, clients) in &*received {
            let state = self.by_id.entry(*id).or_default();
            state.keys = clients.keys().cloned().collect();
            state.when = Some(*at);
        }
        let mut owners = HashMap::<Key, Option<Identity>>::new();
        for (id, state) in &self.by_id {
            for k in &state.keys {
                owners
                    .entry(k.clone())
                    .and_modify(|owner| {
                        if *owner != Some(*id) {
                            *owner = None
                        }
                    })
                    .or_insert(Some(*id));
            }
        }
        let ambiguous = |keys: &HashSet<Key>| keys.iter().any(|k| owners.get(k) == Some(&None));
        for state in self.by_id.values_mut().filter(|s| ambiguous(&s.keys)) {
            state.history = EngineHistory::default();
            state.busy = None;
            state.vram = None;
        }
        let mut observed = false;
        for (id, at, clients) in received {
            let state = self.by_id.get_mut(id).expect("just inserted");
            if ambiguous(&state.keys) {
                continue;
            }
            observed |= !clients.is_empty();
            state.busy = state
                .history
                .update(clients, *at)
                .values()
                .copied()
                .reduce(f64::max)
                .map(|p| p.round() as u32);
            state.vram = drm::resident_vram(clients);
        }
        self.status = if observed {
            "Observed DRM clients"
        } else {
            "No unambiguous DRM counters in sample"
        };
    }
    // Keep the receiver until its existing helper completes. No owner data from
    // an invalidated interval may be used, and no new helper starts here.
    pub(super) fn reset_rates(&mut self) {
        self.discard_pending = self.pending.is_some();
        self.by_id.clear();
        self.status = "";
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
    pub(super) fn sample(&mut self, rows: &mut [Process], now: Instant) -> Option<&'static str> {
        if self.discard_obsolete() {
            return self.enabled.then_some("Collecting baseline");
        }
        if !self.enabled {
            return None;
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((mut received, cursor)) => {
                    self.pending = None;
                    self.cursor = cursor;
                    self.record(&mut received);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.status = "Sampler interrupted";
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let live: Vec<_> = rows.iter().filter(|p| p.own).map(|p| p.identity).collect();
        let ids: HashSet<_> = live.iter().copied().collect();
        self.by_id.retain(|id, s| {
            ids.contains(id)
                && s.when
                    .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(60))
        });
        if self.pending.is_none()
            && self
                .requested
                .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(3))
            && !live.is_empty()
        {
            self.requested = Some(now);
            let (tx, rx) = mpsc::sync_channel(1);
            self.pending = Some(rx);
            let start = self.cursor % live.len();
            if std::thread::Builder::new()
                .name("mosaic-owned-drm".into())
                .spawn(move || {
                    let deadline = Instant::now() + Duration::from_millis(120);
                    let mut budget = 16_384;
                    let mut result = Vec::new();
                    let mut next = start;
                    for _ in 0..live.len() {
                        if budget == 0 || Instant::now() >= deadline {
                            break;
                        }
                        let id = live[next];
                        next = (next + 1) % live.len();
                        if let Ok(c) = drm::capture(id, deadline, &mut budget) {
                            result.push((id, Instant::now(), c));
                        }
                    }
                    let _ = tx.send((result, next));
                })
                .is_err()
            {
                self.pending = None;
                self.status = "Sampler unavailable";
            }
        }
        for p in rows {
            if let Some(s) = self.by_id.get(&p.identity).filter(|s| {
                s.when
                    .is_some_and(|t| now.saturating_duration_since(t) <= Duration::from_secs(12))
            }) {
                // NVML and fdinfo may describe the same adapter. Never add the two reports.
                p.gpu_busy_pct = p.gpu_busy_pct.into_iter().chain(s.busy).max();
                if p.gpu_vram_bytes.is_none() {
                    p.gpu_vram_bytes = s.vram
                }
            }
        }
        Some(if self.status.is_empty() {
            "Collecting baseline"
        } else {
            self.status
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inherited_drm_client_seen_in_later_batch_invalidates_previous_measurement() {
        let t = Instant::now();
        let a = Identity::fixture(87, 332);
        let b = Identity::fixture(91, 338);
        let mut tracker = DrmTracker::default();
        let raw = "drm-driver: amdgpu\ndrm-client-id: 7\ndrm-memory-vram: 8 KiB";
        tracker.record(&mut vec![(a, t, drm::test_clients(raw))]);
        assert_eq!(tracker.by_id[&a].vram, Some(8192));
        tracker.record(&mut vec![(
            b,
            t + Duration::from_secs(3),
            drm::test_clients(raw),
        )]);
        assert_eq!(tracker.by_id[&a].vram, None);
        assert_eq!(tracker.by_id[&b].vram, None);
        tracker.record(&mut vec![
            (a, t + Duration::from_secs(6), Clients::new()),
            (b, t + Duration::from_secs(6), drm::test_clients(raw)),
        ]);
        assert_eq!(tracker.by_id[&b].vram, Some(8192));
    }
}

#[cfg(test)]
mod toggle_tests {
    use super::*;

    #[test]
    fn pause_and_manual_refresh_keep_held_worker_until_non_sampling_drain() {
        let mut tracker = DrmTracker::default();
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
        tx.send((Vec::new(), 77)).unwrap();
        assert!(!tracker.discard_obsolete());
        assert!(tracker.pending.is_none() && !tracker.discard_pending);
        assert!(tracker.by_id.is_empty() && tracker.cursor != 77);
    }
    #[test]
    fn disabled_frames_drain_a_delayed_private_report_without_admitting_a_second_worker() {
        let mut tracker = DrmTracker::default();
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
        tx.send((Vec::new(), 77)).unwrap();
        for _ in 0..5 {
            assert_eq!(tracker.sample(&mut [], now), None);
            assert!(tracker.pending.is_none());
            assert!(!tracker.discard_pending);
        }
        tracker.enabled(true);
        assert!(tracker.pending.is_none());
        assert!(tracker.by_id.is_empty() && tracker.cursor == 0);
    }
    #[test]
    fn toggling_does_not_detach_or_replay_an_inflight_sample() {
        let mut tracker = DrmTracker::default();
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
        tx.send((Vec::new(), 77)).unwrap();
        tracker.sample(&mut [], now);
        assert!(tracker.pending.is_none());
        assert_ne!(tracker.cursor, 77);
    }
}
