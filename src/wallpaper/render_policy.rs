//! Render budgets are independent from advertised display capabilities.
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Quality {
    Preview,
    Standard,
    High,
    Native,
}

pub(crate) const MAX_PIXELS: u64 = 8192 * 4320;
pub(crate) const MAX_EDGE: u32 = 16384;
pub(crate) fn frame_dimensions(w: u32, h: u32, quality: Quality) -> Option<(u32, u32)> {
    if w == 0 || h == 0 || w > MAX_EDGE || h > MAX_EDGE || u64::from(w) * u64::from(h) > MAX_PIXELS
    {
        return None;
    }
    let (mw, mh) = match quality {
        Quality::Native => return Some((w, h)),
        Quality::Preview => (640., 360.),
        Quality::Standard => (960., 540.),
        Quality::High => (1920., 1080.),
    };
    let scale = (mw / f64::from(w)).min(mh / f64::from(h)).min(1.0);
    Some((
        (f64::from(w) * scale).round().max(1.0) as u32,
        (f64::from(h) * scale).round().max(1.0) as u32,
    ))
}

pub(crate) fn power_pause(
    pause_battery: bool,
    pause_saver: bool,
    on_battery: Option<bool>,
    saver: bool,
) -> bool {
    (pause_battery && on_battery == Some(true)) || (pause_saver && saver)
}

/// A cap, not an instruction to manufacture 120 frames from a 24 FPS source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rate {
    pub numerator: u32,
    pub denominator: u32,
}
impl Rate {
    pub fn capped(max: u32, probe: Option<&str>) -> Self {
        let cap = max.clamp(1, 240);
        let source = probe
            .and_then(|s| s.split_once('/'))
            .and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?)));
        if let Some((a, b)) = source
            && a > 0
            && b > 0
            && a <= 1_000_000
            && b <= 1_000_000
            && u64::from(a) <= u64::from(cap) * u64::from(b)
        {
            Self {
                numerator: a,
                denominator: b,
            }
        } else {
            Self {
                numerator: cap,
                denominator: 1,
            }
        }
    }
    pub fn display_cap(target: u32, follow: bool, millihertz: i32) -> u32 {
        if follow && millihertz > 0 {
            (millihertz as u32).div_ceil(1000).clamp(1, 240)
        } else {
            target.clamp(1, 240)
        }
    }
}

/// Measures texture deliveries to one GTK picture, *not* scanout or GPU time.
#[derive(Default)]
pub(crate) struct FrameClock {
    recent: VecDeque<Instant>,
}
impl FrameClock {
    pub(crate) fn record(&mut self, now: Instant) {
        let span = Duration::from_secs(2);
        while self
            .recent
            .front()
            .is_some_and(|t| now.duration_since(*t) > span)
            || self.recent.len() >= 256
        {
            self.recent.pop_front();
        }
        self.recent.push_back(now);
    }
    pub(crate) fn measure(&self, now: Instant) -> Option<(f64, f64)> {
        let last = *self.recent.back()?;
        if self.recent.len() < 2 || now.duration_since(last) > Duration::from_secs(2) {
            return None;
        }
        let seconds = last.duration_since(*self.recent.front()?).as_secs_f64();
        if seconds <= 0. {
            return None;
        }
        let fps = (self.recent.len() - 1) as f64 / seconds;
        Some((fps, 1000. / fps))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frame_cap_preserves_fractional_film_and_handles_missing_rate() {
        assert_eq!(
            Rate::capped(120, Some("24000/1001")),
            Rate {
                numerator: 24000,
                denominator: 1001
            }
        );
        assert_eq!(
            Rate::capped(24, Some("30000/1001")),
            Rate {
                numerator: 24,
                denominator: 1
            }
        );
        assert_eq!(
            Rate::capped(60, Some("0/0")),
            Rate {
                numerator: 60,
                denominator: 1
            }
        );
        assert_eq!(Rate::display_cap(15, true, 143_990), 144);
        assert_eq!(Rate::display_cap(15, true, 0), 15);
    }
    #[test]
    fn native_keeps_8k_and_ultrawide_without_upscaling() {
        assert_eq!(
            frame_dimensions(7680, 4320, Quality::Native),
            Some((7680, 4320))
        );
        assert_eq!(
            frame_dimensions(5120, 1440, Quality::Native),
            Some((5120, 1440))
        );
        assert_eq!(frame_dimensions(320, 180, Quality::High), Some((320, 180)));
        assert_eq!(
            frame_dimensions(3840, 2160, Quality::High),
            Some((1920, 1080))
        );
        assert_eq!(frame_dimensions(16384, 16384, Quality::Native), None);
        assert_eq!(frame_dimensions(0, 480, Quality::Standard), None);
    }
    #[test]
    fn power_pause_is_explicit_and_unknown_is_not_battery() {
        assert!(!power_pause(true, true, None, false));
        assert!(power_pause(true, false, Some(true), false));
        assert!(power_pause(false, true, None, true));
        assert!(!power_pause(false, false, Some(true), true));
    }
    #[test]
    fn rolling_delivery_rate_is_measured_and_pauses_reset_it() {
        let start = std::time::Instant::now();
        let mut clock = FrameClock::default();
        for i in 0..=50 {
            clock.record(start + std::time::Duration::from_millis(i * 20));
        }
        let (fps, ms) = clock
            .measure(start + std::time::Duration::from_secs(1))
            .unwrap();
        assert!((fps - 50.0).abs() < 0.01 && (ms - 20.0).abs() < 0.01);
        assert!(
            clock
                .measure(start + std::time::Duration::from_secs(4))
                .is_none()
        );
        clock.record(start + std::time::Duration::from_secs(4));
        assert!(
            clock
                .measure(start + std::time::Duration::from_secs(4))
                .is_none()
        );
    }
}
