//! Compact the line for drawing only. Statistics, inspection and CSV use the raw measurements.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Point {
    pub ms: u64,
    pub value: f64,
    pub start: bool,
}

// Keep original points, including the first, both extrema and the last of every pixel column.
pub(crate) fn path(
    samples: impl Iterator<Item = (u64, Option<f64>)>,
    span: u64,
    columns: u32,
) -> Vec<Point> {
    let step = (span as f64 / columns.max(1) as f64).max(1.);
    let mut dst = Vec::new();
    let mut bucket: Option<(u64, [Point; 4])> = None;
    let flush = |bucket: &mut Option<(u64, [Point; 4])>, out: &mut Vec<Point>| {
        if let Some((_, mut points)) = bucket.take() {
            points.sort_by_key(|p| p.ms);
            let mut last = None;
            for p in points {
                if last != Some(p.ms) {
                    out.push(p);
                    last = Some(p.ms);
                }
            }
        }
    };
    let mut previous: Option<u64> = None;
    for (ms, v) in samples {
        let Some(value) = v.filter(|v| v.is_finite()) else {
            flush(&mut bucket, &mut dst);
            previous = None;
            continue;
        };
        let start = previous.is_none_or(|t| ms.saturating_sub(t) > 12_000);
        let x = (ms as f64 / step) as u64;
        if start || bucket.as_ref().is_some_and(|(b, _)| *b != x) {
            flush(&mut bucket, &mut dst);
        }
        let p = Point { ms, value, start };
        if let Some((_, b)) = &mut bucket {
            if value < b[1].value {
                b[1] = p;
            }
            if value > b[2].value {
                b[2] = p;
            }
            b[3] = p;
        } else {
            bucket = Some((x, [p; 4]));
        }
        previous = Some(ms);
    }
    flush(&mut bucket, &mut dst);
    dst
}
// x fraction is relative to the displayed frame, not the most recently collected sample.
pub(crate) fn nearest_visible(
    samples: impl Iterator<Item = (u64, Option<f64>)>,
    end: f64,
    span: u64,
    fraction: f64,
) -> Option<(u64, Option<f64>)> {
    if !end.is_finite() || !(0. ..=1.).contains(&fraction) || span == 0 {
        return None;
    }
    let left = end - span as f64;
    let target = end - (1. - fraction) * span as f64;
    if target < 0. {
        return None;
    }
    samples
        .filter(|(ms, _)| (left..=end).contains(&(*ms as f64)))
        .min_by(|a, b| {
            ((a.0 as f64) - target)
                .abs()
                .total_cmp(&((b.0 as f64) - target).abs())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_peak_and_trough_in_temporal_order_without_drawing_across_missing_values() {
        let v = [
            (1, Some(3.)),
            (2, Some(8.)),
            (3, Some(5.)),
            (4, Some(1.)),
            (5, Some(2.)),
            (6, None),
            (7, Some(5.)),
            (13_000, Some(6.)),
        ];
        let got = path(v.into_iter(), 100, 1);
        assert_eq!(
            got.iter().map(|p| (p.ms, p.start)).collect::<Vec<_>>(),
            vec![
                (1, true),
                (2, false),
                (4, false),
                (5, false),
                (7, true),
                (13_000, true)
            ]
        );
    }
    #[test]
    fn raw_elephant_trace_is_bounded_by_width_with_no_loss_of_extrema() {
        let x = (0..14_401).map(|i| (i * 250, Some(if i == 8777 { 100. } else { 2. })));
        let v = path(x, 3_600_000, 200);
        assert!(
            v.len() < 810 && v.iter().any(|p| p.value == 100.) && v.last().unwrap().ms == 3_600_000
        );
    }
}
/// Backends remain free to add counters. Devices are still grouped on their source, not a label.
pub(crate) fn family(id: &str) -> &str {
    let section = id.split(':').next().unwrap_or(id);
    if matches!(section, "network" | "storage" | "gpu") {
        id.rsplit_once(':').map_or(id, |p| p.0)
    } else {
        section
    }
}
// Generation is opaque. Encode it into a non-display key without colon characters
// so normal grouping and companion lookup continue to work.
pub(crate) fn identity_sensitive(id: &str) -> bool {
    matches!(
        id.split(':').next(),
        Some("network" | "storage" | "gpu" | "power")
    )
}
pub(crate) fn history_key(id: &str, generation: Option<&str>) -> String {
    use std::fmt::Write;
    if !identity_sensitive(id) {
        return id.to_owned();
    }
    let Some((source, metric)) = id.rsplit_once(':') else {
        return id.to_owned();
    };
    let mut key = format!("{source}@gen=");
    for b in generation.unwrap_or("").bytes() {
        let _ = write!(key, "{b:02x}");
    }
    key.push(':');
    key.push_str(metric);
    key
}
pub(crate) fn source_label(family: &str) -> &str {
    family.rsplit_once("@gen=").map_or(family, |p| {
        if p.1.bytes().all(|b| b.is_ascii_hexdigit()) {
            p.0
        } else {
            family
        }
    })
}
pub(crate) fn human_source(family: &str) -> &str {
    let f = source_label(family);
    if f.starts_with("gpu:GPU-") { "gpu" } else { f }
}
pub(crate) fn series_key(id: &str, generation: Option<&str>, label: &str) -> String {
    // Do not mix estimated electrical draw with a measured power signal. Both have W
    // units, but the labels carry different source semantics.
    if id.starts_with("power:") && id.ends_with(":draw") {
        let kind = if label.contains("(estimated:") {
            "estimated"
        } else {
            "direct"
        };
        if let Some(g) = generation {
            history_key(id, Some(&format!("{g}::{kind}")))
        } else {
            history_key(id, None)
        }
    } else {
        history_key(id, generation)
    }
}
#[cfg(test)]
mod groups {
    use super::*;
    #[test]
    fn opaque_gpu_uuid_and_power_measurement_kind_are_not_interchangeable() {
        let k = history_key(
            "gpu:GPU-710b52df-0000-0000-0000-ec1dd0000000:busy",
            Some("uuid"),
        );
        assert_eq!(human_source(family(&k)), "gpu");
        let direct = series_key("power:BAT0:draw", Some("source-a"), "BAT0 power");
        let estimate = series_key(
            "power:BAT0:draw",
            Some("source-a"),
            "BAT0 power (estimated: current × voltage)",
        );
        assert_ne!(direct, estimate);
        assert!(direct.ends_with(":draw") && estimate.ends_with(":draw"));
    }
    #[test]
    fn generations_match_related_metrics_without_leaking_identity() {
        let a = history_key("network:eth0:rx", Some("ifindex:17"));
        let tx = history_key("network:eth0:tx", Some("ifindex:17"));
        let b = history_key("network:eth0:rx", Some("ifindex:22"));
        assert_ne!(a, b);
        assert_eq!(family(&a), family(&tx));
        assert_ne!(family(&a), family(&b));
        assert_eq!(source_label(family(&a)), "network:eth0");
        assert_eq!(history_key("cpu:cpu", None), "cpu:cpu");
        assert_ne!(history_key("network:eth0:rx", None), a);
    }
    #[test]
    fn distinct_devices_do_not_share_histories_or_picker_shortcuts() {
        for (id, group) in [
            ("cpu:cpu7", "cpu"),
            ("memory:swap", "memory"),
            ("network:eth0:rx", "network:eth0"),
            ("network:eth1:tx", "network:eth1"),
            ("storage:nvme0n1:busy", "storage:nvme0n1"),
            ("gpu:card0:frequency", "gpu:card0"),
            ("gpu:amdgpu:hwmon3:temp1_input", "gpu:amdgpu:hwmon3"),
            ("power:rapl:intel-rapl:0", "power"),
            ("io:psi:full", "io"),
        ] {
            assert_eq!(family(id), group);
        }
    }
}

#[cfg(test)]
mod visible {
    use super::*;
    #[test]
    fn hover_inspects_only_visible_real_samples_in_moving_frame() {
        let samples = [
            (5000, Some(3.)),
            (25_000, Some(21.)),
            (30_000, Some(24.)),
            (35_000, Some(99.)),
        ];
        assert_eq!(
            nearest_visible(samples.into_iter(), 30_500., 30_000, 1.),
            Some((30_000, Some(24.)))
        );
        assert_eq!(
            nearest_visible(samples.into_iter(), 30_500., 30_000, 0.),
            Some((5000, Some(3.)))
        );
        assert_eq!(
            nearest_visible(samples.into_iter(), 35_000., 30_000, 1.),
            Some((35_000, Some(99.)))
        );
        assert_eq!(
            nearest_visible(samples.into_iter(), 46_000., 5_000, 1.),
            None
        );
        assert_eq!(
            nearest_visible(samples.into_iter(), 4_000., 30_000, 0.),
            None
        );
        let missing = [(24_000, Some(15.)), (30_000, None), (35_000, Some(99.))];
        assert_eq!(
            nearest_visible(missing.into_iter(), 30_000., 30_000, 1.),
            Some((30_000, None))
        );
    }
}
