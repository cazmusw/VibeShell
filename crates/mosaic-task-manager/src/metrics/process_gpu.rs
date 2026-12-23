//! Per-process values are populated only when the driver actually reports them.
use super::Process;
use nvml_wrapper::{Nvml, enums::device::UsedGpuMemory};
use std::{
    collections::HashMap,
    time::{SystemTime, UNIX_EPOCH},
};
pub(super) fn enrich(rows: &mut [Process], api: Option<&Nvml>) {
    let Some(api) = api else { return };
    let mut used = HashMap::<u32, u64>::new();
    let mut busy = HashMap::<u32, u32>::new();
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_micros()).ok())
        .and_then(|n| n.checked_sub(2_000_000));
    for i in 0..api.device_count().unwrap_or(0) {
        let Ok(device) = api.device_by_index(i) else {
            continue;
        };
        let mut memory = HashMap::<u32, u64>::new();
        // One PID can occur in both graphics and compute on the same GPU. The two
        // records reflect the same allocation; count once per device then sum devices.
        for process in device
            .running_graphics_processes()
            .into_iter()
            .flatten()
            .chain(device.running_compute_processes().into_iter().flatten())
        {
            if let UsedGpuMemory::Used(bytes) = process.used_gpu_memory {
                memory
                    .entry(process.pid)
                    .and_modify(|v| *v = (*v).max(bytes))
                    .or_insert(bytes);
            }
        }
        for (pid, n) in memory {
            used.entry(pid)
                .and_modify(|v| *v = v.saturating_add(n))
                .or_insert(n);
        }
        if let Some(since) = since
            && let Ok(samples) = device.process_utilization_stats(since)
        {
            let mut last = HashMap::<u32, (u64, u32)>::new();
            for sample in samples {
                if sample.timestamp < since || sample.sm_util > 100 {
                    continue;
                }
                let pair = last.entry(sample.pid).or_insert((0, 0));
                if sample.timestamp >= pair.0 {
                    *pair = (sample.timestamp, sample.sm_util);
                }
            }
            // Peak of simultaneous GPU SM percentages, not a fictional machine-wide sum.
            for (pid, (_, percent)) in last {
                busy.entry(pid)
                    .and_modify(|v| *v = (*v).max(percent))
                    .or_insert(percent);
            }
        }
    }
    for p in rows {
        let Ok(pid) = u32::try_from(p.identity.pid) else {
            continue;
        };
        // NVML identifies a process only by PID. Never associate a cached sample with a
        // new owner; suppress the historical SM window completely for very young rows.
        if !(used.contains_key(&pid) || busy.contains_key(&pid))
            || !crate::processes::same_identity(p.identity)
        {
            continue;
        }
        p.gpu_vram_bytes = used.get(&pid).copied();
        p.gpu_busy_pct = p
            .elapsed_seconds
            .filter(|age| *age >= 3)
            .and_then(|_| busy.get(&pid).copied());
    }
}
