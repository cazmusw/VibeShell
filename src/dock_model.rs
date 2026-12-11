use std::collections::{HashMap, HashSet};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Enter,
    Leave,
    EdgeEnter,
    EdgeLeave,
    Menu(bool),
    Drag(bool),
    Keyboard(bool),
    Fullscreen(bool),
    Show,
    Timer,
}
#[derive(Clone, Debug)]
pub struct AutoHide {
    pub visible: bool,
    pub enabled: bool,
    pub fullscreen: bool,
    pub deadline: Option<u64>,
    inside: bool,
    edge: bool,
    menu: bool,
    drag: bool,
    keyboard: bool,
    show_delay: u64,
    hide_delay: u64,
    pending: Option<bool>,
}
impl AutoHide {
    pub fn new(enabled: bool, show: u64, hide: u64, now: u64) -> Self {
        let mut state = Self {
            visible: true,
            enabled,
            fullscreen: false,
            deadline: None,
            inside: false,
            edge: false,
            menu: false,
            drag: false,
            keyboard: false,
            show_delay: show,
            hide_delay: hide,
            pending: None,
        };
        state.reconcile(now);
        state
    }
    fn held(&self) -> bool {
        self.menu || self.drag || self.keyboard
    }
    pub(crate) fn dragging(&self) -> bool {
        self.drag
    }
    fn clear(&mut self) {
        self.deadline = None;
        self.pending = None;
    }
    fn arm(&mut self, show: bool, now: u64) {
        if self.pending != Some(show) {
            self.pending = Some(show);
            self.deadline = Some(now.saturating_add(if show {
                self.show_delay
            } else {
                self.hide_delay
            }));
        }
    }
    fn reconcile(&mut self, now: u64) {
        if self.fullscreen {
            self.visible = false;
            self.clear();
            return;
        }
        if self.held() || !self.enabled {
            self.visible = true;
            self.clear();
            return;
        }
        if self.inside || self.edge {
            if self.visible || self.inside {
                self.visible = true;
                self.clear();
            } else {
                self.arm(true, now);
            }
        } else if self.visible {
            self.arm(false, now);
        } else {
            self.clear();
        }
    }
    pub fn event(&mut self, event: Event, now: u64) {
        match event {
            Event::Enter => self.inside = true,
            Event::Leave => self.inside = false,
            Event::EdgeEnter => self.edge = !self.fullscreen,
            Event::EdgeLeave => self.edge = false,
            Event::Menu(value) => self.menu = value,
            Event::Drag(value) => self.drag = value,
            Event::Keyboard(value) => self.keyboard = value,
            Event::Fullscreen(value) => {
                self.fullscreen = value;
                if value {
                    self.edge = false;
                    self.inside = false;
                }
            }
            Event::Show => {
                self.visible = true;
                self.clear();
            }
            Event::Timer => {
                if self.deadline.is_some_and(|deadline| now >= deadline) {
                    let show = self.pending.unwrap_or(false);
                    self.clear();
                    self.visible = show;
                }
            }
        }
        self.reconcile(now);
    }
    pub fn configure(&mut self, enabled: bool, show: u64, hide: u64, now: u64) {
        self.enabled = enabled;
        self.show_delay = show;
        self.hide_delay = hide;
        self.clear();
        self.reconcile(now);
    }
}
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
    let desired: Vec<_> = centers
        .iter()
        .map(|&center| {
            let distance = center - cursor;
            let spread = (distance / (slot_size * 0.7)).tanh();
            LensSlot {
                scale: 1. + (zoom_with(distance, slot_size, true, false, hover) - 1.) * amount,
                offset: slot_size * spread * strength * 0.46,
            }
        })
        .collect();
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

pub fn divider_index(pinned: impl IntoIterator<Item = bool>) -> Option<usize> {
    pinned
        .into_iter()
        .position(|pinned| !pinned)
        .filter(|index| *index != 0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowIndicator {
    Empty,
    Pending,
    Dots { count: u8, overflow: bool },
}

impl WindowIndicator {
    pub fn new(windows: usize, pending: bool) -> Self {
        match windows {
            0 if pending => Self::Pending,
            0 => Self::Empty,
            _ => Self::Dots {
                count: windows.min(3) as u8,
                overflow: windows > 3,
            },
        }
    }
}
pub fn fitting_icon_size(requested: u32, count: usize, width: u32) -> u32 {
    let requested = requested.clamp(32, 80);
    if count == 0 {
        return requested;
    }
    (32..=requested)
        .rev()
        .find(|size| {
            let slot = u64::from(size + 14_u32.max(size / 4 + 2));
            (count as u64).saturating_mul(slot).saturating_add(140) <= u64::from(width)
        })
        .unwrap_or(32)
}

pub fn visual_icon_size(slot: u32, percent: u32) -> u32 {
    (slot * percent + 50) / 100
}
pub fn pin_before_at<'a>(
    slots: impl IntoIterator<Item = (&'a str, f64)>,
    position: f64,
) -> &'a str {
    slots
        .into_iter()
        .find(|(_, midpoint)| position <= *midpoint)
        .map_or("", |(id, _)| id)
}

pub fn reorder(pins: &[String], source: &str, before: &str) -> Result<Vec<String>, String> {
    let mut result = crate::desktop::dock_order(pins, &[]);
    if !result.iter().any(|p| p == source)
        || !before.is_empty() && !result.iter().any(|p| p == before)
    {
        return Err("Закрепление не найдено".into());
    }
    if source == before {
        return Ok(result);
    }
    result.retain(|p| p != source);
    let at = result
        .iter()
        .position(|p| p == before)
        .unwrap_or(result.len());
    result.insert(at, source.to_owned());
    Ok(result)
}
#[derive(Default)]
pub struct Launches {
    next: u64,
    pending: HashMap<String, u64>,
}
impl Launches {
    pub fn start(&mut self, id: &str) -> u64 {
        self.next = self.next.wrapping_add(1);
        if self.next == 0 {
            self.pending.clear();
            self.next = 1;
        }
        self.pending.insert(id.to_owned(), self.next);
        self.next
    }
    pub fn expire(&mut self, id: &str, token: u64) -> bool {
        if self.pending.get(id) == Some(&token) {
            self.pending.remove(id);
            true
        } else {
            false
        }
    }
    pub fn contains(&self, id: &str) -> bool {
        self.pending.contains_key(id)
    }
    pub fn acknowledge(&mut self, opened: &HashSet<String>) {
        self.pending.retain(|id, _| !opened.contains(id));
    }
}
