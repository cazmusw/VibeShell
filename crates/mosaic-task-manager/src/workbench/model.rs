use std::collections::VecDeque;
const HOUR: u64 = 3_600_000;

#[derive(Default, Debug)]
pub struct SeriesHistory(VecDeque<(u64, Option<f64>)>);

impl SeriesHistory {
    pub fn push(&mut self, now: u64, value: Option<f64>) {
        while self
            .0
            .front()
            .is_some_and(|(t, _)| now.saturating_sub(*t) > HOUR)
            || self.0.len() >= 14_401
        {
            self.0.pop_front();
        }
        let value = value.filter(|x| x.is_finite());
        self.0.push_back((now, value));
    }
    pub fn recent(&self, now: u64, range: u64) -> impl Iterator<Item = (u64, Option<f64>)> + '_ {
        let cutoff = now.saturating_sub(range);
        let at = self.0.partition_point(|(ms, _)| *ms < cutoff);
        self.0.range(at..).copied()
    }
    pub fn stats(&self, now: u64, range: u64) -> Option<(f64, f64, f64)> {
        let mut points = self.recent(now, range).filter_map(|(_, v)| v);
        let first = points.next()?;
        let (min, max, sum, n) = points.fold((first, first, first, 1u32), |(a, b, s, n), v| {
            (a.min(v), b.max(v), s + v, n + 1)
        });
        Some((min, max, sum / f64::from(n)))
    }
}
pub fn limits(min: f64, max: f64, unit: &str, fixed: Option<f64>) -> (f64, f64) {
    let bottom = if min.is_finite() && min < 0. {
        min * 1.08
    } else {
        0.
    };
    let upper = fixed
        .filter(|v| v.is_finite() && *v > 0.)
        .unwrap_or_else(|| {
            if unit == "%" {
                max.max(100.)
            } else if max > 0. && max.is_finite() {
                max * 1.08
            } else if bottom < 0. {
                0.
            } else {
                1.
            }
        });
    (bottom, upper)
}
pub fn interval(index: u32) -> Option<u64> {
    [250, 500, 1000, 2000, 5000].get(index as usize).copied()
}
#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
