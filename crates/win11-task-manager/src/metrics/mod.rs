mod gpu;
pub mod process;
pub mod system;

use crate::model::{GroupRow, Snapshot, UsageStore};
use process::ProcessTracker;
use system::SystemSampler;

pub struct Monitor {
    pub system: SystemSampler,
    pub processes: ProcessTracker,
    pub last_snapshot: Option<std::time::Instant>,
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
        let logical = self.system.cpu_base.logical;
        let (mut sys, mut procs) = std::thread::scope(|scope| {
            let hardware = scope.spawn(|| self.system.sample());
            let procs = self.processes.sample(logical);
            (hardware.join().expect("system sampler"), procs)
        });
        for p in &mut procs {
            if let Some(usage) = self.system.nvidia_processes.remove(&p.pid) {
                p.gpu.prefer_driver(usage);
            }
        }
        let totals = crate::model::GpuUsage::combine(procs.iter());
        self.system.finish_gpu_sample(&totals);
        sys.gpus.clone_from(&self.system.gpus);
        sys.processes = procs.len();
        sys.threads = procs.iter().map(|p| p.threads as usize).sum();
        sys.handles = procs.iter().map(|p| p.handles as usize).sum();
        let snap = Snapshot {
            sys,
            processes: procs,
            stamp: std::time::Instant::now(),
        };
        // Integrate using the exact same interval used to calculate rates.
        let dt = self.processes.interval;
        if self.last_snapshot.is_some() && dt < 30.0 {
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
        self.last_snapshot = Some(snap.stamp);
        snap
    }
}

// Only one outstanding sample. Repeated manual requests collapse into one.
pub struct Worker {
    request: std::sync::mpsc::Sender<(bool, Vec<String>)>,
    result: std::sync::mpsc::Receiver<(Snapshot, Vec<GroupRow>, UsageStore)>,
    thread: std::thread::JoinHandle<()>,
    busy: std::cell::Cell<bool>,
    pub again: std::cell::Cell<bool>,
}

impl Worker {
    pub fn new() -> Self {
        let (request, jobs) = std::sync::mpsc::channel::<(bool, Vec<String>)>();
        let (results, result) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let mut monitor = Monitor::new();
            for (clear, names) in jobs {
                let snapshot = monitor.sample();
                if clear || !names.is_empty() {
                    if clear {
                        monitor.usage.apps.clear();
                    }
                    for name in names {
                        monitor.usage.apps.remove(&name);
                    }
                    monitor.usage.save();
                }
                let groups = process::build_groups(&snapshot.processes);
                if results
                    .send((snapshot, groups, monitor.usage.clone()))
                    .is_err()
                {
                    break;
                }
            }
            monitor.usage.save();
        });
        Self {
            request,
            result,
            thread,
            busy: false.into(),
            again: false.into(),
        }
    }

    pub fn is_busy(&self) -> bool {
        self.busy.get()
    }

    pub fn request(&self) {
        if self.busy.replace(true) {
            self.again.set(true);
        } else {
            let _ = self.request.send(crate::pages::app_history::take_pending());
        }
    }

    pub fn receive(&self) -> Option<(Snapshot, Vec<GroupRow>, UsageStore)> {
        let result = self.result.try_recv().ok()?;
        self.busy.set(false);
        Some(result)
    }

    pub fn finish(self) {
        let pending = crate::pages::app_history::take_pending();
        if pending.0 || !pending.1.is_empty() {
            let _ = self.request.send(pending);
        }
        drop(self.request);
        let _ = self.thread.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "live Linux sampler benchmark"]
    fn live_samples() {
        let mut m = Monitor::new();
        let mut times = Vec::new();
        for i in 0..8 {
            let start = std::time::Instant::now();
            let snap = m.sample();
            let elapsed = start.elapsed().as_micros();
            if i > 0 {
                times.push(elapsed);
            }
            println!("sample {i} processes {} us {elapsed}", snap.processes.len());
            assert!(snap.processes.iter().any(|p| p.pid == std::process::id()));
            assert_eq!(snap.sys.cpu.logical, snap.sys.cpu.per_core.len());
            assert_eq!(snap.sys.mem.history.len(), 60);
            for g in &snap.sys.gpus {
                if g.util_pct.is_finite() {
                    assert!((0.0..=100.0).contains(&g.util_pct));
                    assert_eq!(g.history.back(), Some(&g.util_pct));
                }
            }
            for p in &snap.processes {
                assert!((0.0..=100.0).contains(&p.gpu.peak()));
            }
            if i == 7 {
                for p in &snap.processes {
                    if p.comm.contains("vkcube") {
                        println!("Vulkan pid {} usage {:?}", p.pid, p.gpu);
                    }
                }
                println!(
                    "GPUs {:?}",
                    snap.sys
                        .gpus
                        .iter()
                        .map(|g| (&g.name, g.util_pct))
                        .collect::<Vec<_>>()
                );
                assert!(snap.sys.cpu.per_core.iter().any(|v| *v > 0.0));
            }
        }
        times.sort();
        println!("median {} us", times[3]);
    }
}
