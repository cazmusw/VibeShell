use crate::processes::Process;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Resources {
    pub vm: Option<u64>,
    pub io: Option<(u64, u64)>,
    pub tcp: Option<(u64, u64)>,
    pub threads: u64,
    pub fds: Option<usize>,
    pub gpu: Option<u32>,
    pub vram: Option<u64>,
}
impl Resources {
    pub fn one(p: &Process) -> Self {
        Self {
            vm: p.vm_kib,
            io: p.read_write_bps,
            tcp: p.tcp_bps,
            threads: u64::from(p.threads),
            fds: p.fd_count,
            gpu: p.gpu_busy_pct,
            vram: p.gpu_vram_bytes,
        }
    }
    /// Rates, descriptor count and memory sum only when every group member was observed.
    /// GPU utilization/VRAM show the largest measured process, never double-count shared memory.
    pub fn group<'a>(members: impl Iterator<Item = &'a Process>) -> Self {
        let pair = |a: Option<(u64, u64)>, b: Option<(u64, u64)>| {
            a.zip(b)
                .map(|((r, w), (a, b))| (r.saturating_add(a), w.saturating_add(b)))
        };
        members
            .map(Self::one)
            .reduce(|a, b| Self {
                vm: a.vm.zip(b.vm).map(|(x, y)| x.saturating_add(y)),
                io: pair(a.io, b.io),
                tcp: pair(a.tcp, b.tcp),
                threads: a.threads.saturating_add(b.threads),
                fds: a.fds.zip(b.fds).map(|(x, y)| x.saturating_add(y)),
                gpu: a.gpu.max(b.gpu),
                vram: a.vram.max(b.vram),
            })
            .unwrap_or_default()
    }
}
