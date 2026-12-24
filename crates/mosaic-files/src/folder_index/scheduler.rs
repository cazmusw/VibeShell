//! Bounded, deduplicated ready queue. Waiting jobs age across consumed slices.
use super::{DirId, Priority};
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy, Debug)]
pub(super) struct Job {
    pub id: DirId,
    pub priority: Priority,
    pub active: bool,
    age: u64,
}

fn rank(p: Priority) -> usize {
    match p {
        Priority::Background => 0,
        Priority::Recent => 1,
        Priority::Open => 2,
        Priority::Selected => 3,
        Priority::Visible => 4,
    }
}

pub(super) struct Scheduler {
    jobs: HashMap<DirId, Job>,
    queues: [[BTreeSet<(u64, i64)>; 5]; 2],
    limit: usize,
    epoch: u64,
}

impl Scheduler {
    pub fn new(limit: usize) -> Self {
        Self {
            jobs: HashMap::new(),
            queues: Default::default(),
            limit,
            epoch: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.jobs.len()
    }

    pub fn contains(&self, id: DirId) -> bool {
        self.jobs.contains_key(&id)
    }
    pub fn set_priority(&mut self, id: DirId, priority: Priority) {
        if let Some(job) = self.jobs.get_mut(&id) {
            self.queues[usize::from(job.active)][rank(job.priority)].remove(&(job.age, id.0));
            job.priority = priority;
            self.queues[usize::from(job.active)][rank(priority)].insert((job.age, id.0));
        }
    }
    pub fn has_runnable(&self, allow_new: bool, allow_background: bool) -> bool {
        self.queues.iter().enumerate().any(|(active, qs)| {
            (active != 0 || allow_new)
                && qs
                    .iter()
                    .enumerate()
                    .any(|(p, q)| (allow_background || p >= rank(Priority::Open)) && !q.is_empty())
        })
    }
    pub fn push(&mut self, id: DirId, priority: Priority, active: bool) -> bool {
        let job = if let Some(old) = self.jobs.remove(&id) {
            self.queues[usize::from(old.active)][rank(old.priority)].remove(&(old.age, id.0));
            Job {
                priority: if rank(old.priority) > rank(priority) {
                    old.priority
                } else {
                    priority
                },
                active: active || old.active,
                ..old
            }
        } else {
            if self.jobs.len() >= self.limit {
                return false;
            }
            Job {
                id,
                priority,
                active,
                age: self.epoch,
            }
        };
        self.queues[usize::from(job.active)][rank(job.priority)].insert((job.age, id.0));
        self.jobs.insert(id, job);
        true
    }

    #[cfg(test)]
    pub fn pop(&mut self, allow_new: bool) -> Option<Job> {
        self.pop_filtered(allow_new, true)
    }
    pub fn pop_filtered(&mut self, allow_new: bool, allow_background: bool) -> Option<Job> {
        let mut best: Option<(usize, u64, i64)> = None;
        for (active, queues) in self.queues.iter().enumerate() {
            if active == 0 && !allow_new {
                continue;
            }
            for (p, queue) in queues.iter().enumerate() {
                if !allow_background && p < rank(Priority::Open) {
                    continue;
                }
                if let Some(&(age, id)) = queue.first() {
                    let effective =
                        (p + (self.epoch.saturating_sub(age) / 8).min(4) as usize).min(4);
                    // Highest aged priority, then oldest insertion, stable id tie-breaker.
                    if best.is_none_or(|(b, t, i)| {
                        effective > b || (effective == b && (age, id) < (t, i))
                    }) {
                        best = Some((effective, age, id));
                    }
                }
            }
        }
        let (_, _, id) = best?;
        let job = self.jobs.remove(&DirId(id))?;
        self.queues[usize::from(job.active)][rank(job.priority)].remove(&(job.age, id));
        self.epoch = self.epoch.saturating_add(1);
        Some(job)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_promotes_unique_job_without_restarting_cursor() {
        let mut q = Scheduler::new(4);
        assert!(q.push(DirId(1), Priority::Background, false));
        assert!(q.push(DirId(2), Priority::Open, false));
        assert!(q.push(DirId(1), Priority::Visible, false));
        assert_eq!(q.len(), 2);
        let a = q.pop(true).unwrap();
        assert_eq!(a.id, DirId(1));
        assert!(q.push(a.id, a.priority, true));
        assert_eq!(q.pop(false).unwrap().id, DirId(1));
        assert!(q.pop(false).is_none());
        assert_eq!(q.pop(true).unwrap().id, DirId(2));
    }

    #[test]
    fn long_background_job_eventually_runs_amid_visible_work() {
        let mut q = Scheduler::new(2);
        q.push(DirId(1), Priority::Background, false);
        q.push(DirId(2), Priority::Visible, false);
        for _ in 0..100 {
            let job = q.pop(true).unwrap();
            if job.id == DirId(1) {
                return;
            }
            q.push(job.id, job.priority, false);
        }
        panic!("background starved");
    }

    #[test]
    fn bounded_queue_rejects_new_jobs_but_accepts_promotions() {
        let mut q = Scheduler::new(2);
        q.push(DirId(1), Priority::Background, false);
        q.push(DirId(2), Priority::Open, false);
        assert!(!q.push(DirId(3), Priority::Visible, false));
        assert!(q.push(DirId(1), Priority::Visible, false));
        assert_eq!(q.pop(true).unwrap().id, DirId(1));
        assert_eq!(q.len(), 1);
    }
    #[test]
    fn priority_demotion_and_background_budget_keep_visible_work_ready() {
        let mut q = Scheduler::new(4);
        q.push(DirId(1), Priority::Visible, false);
        q.push(DirId(2), Priority::Open, false);
        q.set_priority(DirId(1), Priority::Recent);
        assert_eq!(q.pop_filtered(true, false).unwrap().id, DirId(2));
        assert!(!q.has_runnable(true, false));
        assert!(q.has_runnable(true, true));
        assert_eq!(q.pop(true).unwrap().id, DirId(1));
    }
}
