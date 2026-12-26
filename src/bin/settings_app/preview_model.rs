//! A small explanatory scene, not a second compositor. Testable without a display.
pub(super) fn progress(ms: f64, start: f64, duration: f64) -> f64 {
    if ms < start {
        0.0
    } else if duration <= 0.0 {
        1.0
    } else {
        ((ms - start) / duration).clamp(0.0, 1.0)
    }
}
pub(super) fn easing(which: &str, v: f64) -> f64 {
    use mosaic_core::settings::HoverEasing;
    mosaic_core::dock_model::ease(
        match which {
            "ease_out" => HoverEasing::EaseOut,
            "ease_in_out" => HoverEasing::EaseInOut,
            _ => HoverEasing::Linear,
        },
        v,
    )
}
pub(super) fn span(key: &str, n: f64) -> f64 {
    match key {
        "dock.show_delay_ms"
        | "dock.hide_delay_ms"
        | "dock.hover.cards_show_delay_ms"
        | "dock.hover.cards_hide_delay_ms"
        | "dock.hover.grow_ms"
        | "dock.hover.shrink_ms" => n + 400.,
        "theme.animation_percent" => 120. * 100. / n.max(1.) + 160.,
        _ => 700.,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delay_and_zero_duration_use_requested_units() {
        assert_eq!(progress(999., 1000., 0.), 0.);
        assert_eq!(progress(1000., 1000., 0.), 1.);
        assert_eq!(progress(300., 100., 400.), 0.5);
        assert!(span("dock.hide_delay_ms", 5000.) > 5000.);
    }
    #[test]
    fn movement_is_bounded_and_interpolation_changes_midpoint() {
        assert_eq!(progress(50., 100., 400.), 0.);
        assert_eq!(progress(900., 100., 400.), 1.);
        assert!(easing("ease_out", 0.5) > easing("linear", 0.5));
    }
}
