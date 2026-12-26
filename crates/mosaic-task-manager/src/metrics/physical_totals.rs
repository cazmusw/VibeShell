//! Aggregates only comparable physical devices. Missing counters invalidate a total
//! instead of silently turning an unknown device into zero.
#[derive(Clone, Debug, Default)]
pub(crate) struct Rates {
    first: f64,
    second: f64,
    seen: bool,
    missing: bool,
}
impl Rates {
    pub(crate) fn push(&mut self, a: Option<f64>, b: Option<f64>) {
        self.seen = true;
        match a.zip(b) {
            Some((a, b)) if a.is_finite() && b.is_finite() && a >= 0. && b >= 0. => {
                self.first += a;
                self.second += b;
            }
            _ => self.missing = true,
        }
    }
    pub(crate) fn value(&self) -> Option<(u64, u64)> {
        (self.seen && !self.missing).then_some((self.first as u64, self.second as u64))
    }
}
/// Magnitude of battery charge/discharge. The kernel's status defines direction.
pub(crate) fn watts(
    power: Option<i64>,
    current: Option<i64>,
    voltage: Option<u64>,
) -> Option<(f64, bool)> {
    if let Some(raw) = power {
        Some((raw.unsigned_abs() as f64 / 1e6, false))
    } else {
        Some((
            current?.unsigned_abs() as f64 * voltage? as f64 / 1e12,
            true,
        ))
    }
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Battery {
    total: f64,
    seen: bool,
    unknown: bool,
    estimated: bool,
}
impl Battery {
    pub(crate) fn push(&mut self, status: Option<&str>, watts: Option<(f64, bool)>) {
        match (status, watts) {
            (Some("Discharging"), Some((w, e))) if w.is_finite() && w >= 0. => {
                self.seen = true;
                self.total += w;
                self.estimated |= e;
            }
            (Some("Full" | "Not charging" | "Charging"), _) => {}
            _ => self.unknown = true,
        }
    }
    pub(crate) fn value(&self) -> Option<(f64, bool)> {
        (self.seen && !self.unknown).then_some((self.total, self.estimated))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_members_and_hotplug_are_not_zero_or_a_partial_total() {
        let mut r = Rates::default();
        assert_eq!(r.value(), None);
        r.push(Some(10.), Some(0.));
        r.push(Some(2.), Some(4.));
        assert_eq!(r.value(), Some((12, 4)));
        r.push(None, Some(0.));
        assert_eq!(r.value(), None);
        let mut r = Rates::default();
        r.push(Some(0.), Some(0.));
        assert_eq!(r.value(), Some((0, 0)));
    }
    #[test]
    fn discharge_is_not_wall_or_per_process_power_and_all_packs_must_be_accounted() {
        let mut b = Battery::default();
        b.push(Some("Full"), None);
        assert_eq!(b.value(), None);
        b.push(Some("Discharging"), Some((2., false)));
        b.push(Some("Discharging"), Some((3., true)));
        assert_eq!(b.value(), Some((5., true)));
        b.push(Some("Discharging"), None);
        assert_eq!(b.value(), None);
    }
    #[test]
    fn signed_current_times_voltage_is_estimated_but_sensor_power_takes_priority() {
        assert_eq!(
            watts(Some(1_500_000), Some(-2_000_000), Some(8_000_000)),
            Some((1.5, false))
        );
        assert_eq!(
            watts(None, Some(-2_000_000), Some(8_000_000)),
            Some((16., true))
        );
        assert_eq!(watts(None, None, Some(8_000_000)), None);
    }
}
