pub mod process;
pub mod system;

use crate::model::{Snapshot, UsageStore};
use process::ProcessTracker;
use system::SystemSampler;

pub struct Monitor {
    pub system: SystemSampler,
    pub processes: ProcessTracker,
    pub last_snapshot: Option<Snapshot>,
    pub usage: UsageStore,
    ticks: u32,
}

impl Monitor {
    pub fn new() -> Self {
        Self {
            system: SystemSampler::new(),
            processes: ProcessTracker::new(),
            last_snapshot: None,
            usage: UsageStore::load(),
            ticks: 0,
        }
    }

    pub fn sample(&mut self) -> Snapshot {
        let mut sys = self.system.sample();
        let global_net = sys.nets.iter().map(|n| n.rx_bps + n.tx_bps).sum();
        let procs = self
            .processes
            .sample(sys.cpu.logical, sys.mem.total, global_net);
        sys.processes = procs.len();
        sys.threads = procs.iter().map(|p| p.threads as usize).sum();
        sys.handles = procs.iter().map(|p| p.handles as usize).sum();
        let snap = Snapshot {
            sys,
            processes: procs,
            stamp: std::time::Instant::now(),
        };
        // Accumulate app usage history every ~1s of wall time.
        let dt = self
            .last_snapshot
            .as_ref()
            .map(|s| snap.stamp.duration_since(s.stamp).as_secs_f64())
            .unwrap_or(0.0);
        if dt > 0.0 && dt < 30.0 {
            for p in &snap.processes {
                if p.name.is_empty() || p.pid == 0 {
                    continue;
                }
                let e = self.usage.apps.entry(p.name.clone()).or_default();
                e.cpu_seconds += p.cpu / 100.0 * dt * snap.sys.cpu.logical as f64;
                e.bytes_rx += (p.net_rx * dt).max(0.0) as u64;
                e.bytes_tx += (p.net_tx * dt).max(0.0) as u64;
            }
            self.ticks += 1;
            if self.ticks % 10 == 0 {
                self.usage.save();
            }
        }
        self.last_snapshot = Some(snap.clone());
        snap
    }
}
