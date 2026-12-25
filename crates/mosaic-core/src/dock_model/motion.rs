pub fn zoom(distance: f64, size: f64, enabled: bool, reduced: bool) -> f64 {
    zoom_with(
        distance,
        size,
        enabled,
        reduced,
        &crate::settings::DockHover::default(),
    )
}

pub fn zoom_with(
    distance: f64,
    size: f64,
    enabled: bool,
    reduced: bool,
    hover: &crate::settings::DockHover,
) -> f64 {
    if !enabled || reduced || !distance.is_finite() || !size.is_finite() || size <= 0. {
        return 1.;
    }
    let strength = f64::from(hover.zoom_percent) / 100.;
    let radius = f64::from(hover.radius_percent.clamp(25, 200)) / 100.;
    1. + strength * (-0.5 * (distance / (size * radius)).powi(2)).exp()
}

#[derive(Clone, Copy)]
pub struct LensSlot {
    pub scale: f64,
    pub offset: f64,
}

/// Positions are measured along the Dock in screen order. Only the extra
/// magnification is reduced when two neighbouring icons would touch.
pub fn dock_lens(
    centers: &[f64],
    cursor: f64,
    slot_size: f64,
    visual_size: f64,
    amount: f64,
    hover: &crate::settings::DockHover,
) -> Vec<LensSlot> {
    let strength = f64::from(hover.zoom_percent) / 100. * amount;
    let mut desired: Vec<_> = centers
        .iter()
        .map(|&center| {
            let distance = center - cursor;
            let spread = (distance / (slot_size * 0.7)).tanh();
            // Spread nearest neighbours, not every icon on the same side of
            // the cursor. The compact envelope reaches zero smoothly.
            let radius = f64::from(hover.radius_percent.clamp(25, 200)) / 100.;
            let t = ((distance.abs() / slot_size - radius - 0.75) / 3.0).clamp(0., 1.);
            let taper = 1. - t * t * (3. - 2. * t);
            LensSlot {
                scale: 1.
                    + (zoom_with(distance, slot_size, true, false, hover) - 1.) * amount * taper,
                offset: slot_size * spread * strength * 0.46 * taper,
            }
        })
        .collect();
    // Respect the available gap even where the envelope falls back to
    // zero; compressed docks must not push an unscaled neighbour aside.
    for i in 1..desired.len() {
        let gap = (centers[i] - centers[i - 1] - visual_size - 2.).max(0.);
        if desired[i].offset < 0. {
            desired[i].offset = desired[i].offset.max(desired[i - 1].offset - gap);
        }
    }
    for i in (1..desired.len()).rev() {
        let gap = (centers[i] - centers[i - 1] - visual_size - 2.).max(0.);
        if desired[i - 1].offset > 0. {
            desired[i - 1].offset = desired[i - 1].offset.min(desired[i].offset + gap);
        }
    }
    let mut frame = desired.clone();
    for (index, (positions, pair)) in centers.windows(2).zip(desired.windows(2)).enumerate() {
        let distance = (positions[1] + pair[1].offset) - (positions[0] + pair[0].offset);
        let extra = (pair[0].scale + pair[1].scale - 2.) * visual_size / 2.;
        let available = (distance - visual_size - 2.).max(0.);
        if extra > available {
            let ratio = available / extra;
            for (slot, target) in frame[index..=index + 1].iter_mut().zip(pair) {
                slot.scale = slot.scale.min(1. + (target.scale - 1.) * ratio);
            }
        }
    }
    frame
}

pub fn ease(curve: crate::settings::HoverEasing, progress: f64) -> f64 {
    use crate::settings::HoverEasing;
    let progress = progress.clamp(0., 1.);
    match curve {
        HoverEasing::Linear => progress,
        HoverEasing::EaseOut => 1. - (1. - progress).powi(3),
        HoverEasing::EaseInOut => progress * progress * (3. - 2. * progress),
    }
}

#[derive(Default)]
pub struct HoverMotion {
    axis: Option<f64>,
    last_frame: Option<i64>,
    inside: bool,
    amount: f64,
    transition: Option<HoverTransition>,
}

struct HoverTransition {
    start: i64,
    duration: i64,
    from: f64,
    easing: crate::settings::HoverEasing,
}

pub struct HoverFrame {
    pub axis: Option<f64>,
    pub amount: f64,
    pub active: bool,
}

impl HoverMotion {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn frame(
        &mut self,
        time: i64,
        cursor: Option<f64>,
        hover: &crate::settings::DockHover,
    ) -> HoverFrame {
        // Cursor motion and the enter/leave tween are independent. Moving along
        // the Dock cannot restart the tween, even if motion arrives every frame.
        if let Some(transition) = &self.transition {
            let progress = (time - transition.start) as f64 / transition.duration as f64;
            let target = f64::from(u8::from(self.inside));
            self.amount =
                transition.from + (target - transition.from) * ease(transition.easing, progress);
            if progress >= 1. {
                self.transition = None;
            }
        }
        if self.inside != cursor.is_some() {
            self.inside = cursor.is_some();
            let duration = if self.inside {
                hover.grow_ms
            } else {
                hover.shrink_ms
            };
            let target = f64::from(u8::from(self.inside));
            self.transition = (duration > 0 && self.amount != target).then_some(HoverTransition {
                start: time,
                duration: i64::from(duration) * 1000,
                from: self.amount,
                easing: hover.easing,
            });
            if self.transition.is_none() {
                self.amount = target;
            }
        }

        let elapsed = self
            .last_frame
            .replace(time)
            .map_or(0, |last| (time - last).clamp(0, 33_333));
        let mut following = false;
        if let Some(cursor) = cursor {
            let axis = self.axis.unwrap_or(cursor);
            let remaining = cursor - axis;
            self.axis = Some(if hover.grow_ms == 0 || remaining.abs() <= 0.15 {
                cursor
            } else {
                // Exponential tracking has the same response at different refresh rates.
                let response_us = f64::from((hover.grow_ms / 5).clamp(12, 80)) * 1000.;
                following = true;
                axis - remaining * (-(elapsed as f64) / response_us).exp_m1()
            });
        } else if self.transition.is_none() {
            self.axis = None;
        }
        HoverFrame {
            axis: self.axis,
            amount: self.amount,
            active: self.transition.is_some() || following,
        }
    }
}
