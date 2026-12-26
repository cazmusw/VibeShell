use super::*;
#[test]
fn signed_temperatures_and_saturation_do_not_flatten_the_axis() {
    let (a, b) = limits(-18., -3., "°C", None);
    assert!(a < -18. && b >= 0.);
    assert_eq!(limits(2., 97., "%", None), (0., 100.));
    assert_eq!(limits(0., 250., "B/s", Some(80.)), (0., 80.));
    assert!(limits(0., 0., "B", None).1 > 0.);
}
#[test]
fn gap_is_not_zero_and_old_points_expire() {
    let mut h = SeriesHistory::default();
    for (t, v) in [
        (0, Some(12.)),
        (800, None),
        (1800, Some(32.)),
        (3_602_000, Some(0.)),
    ] {
        h.push(t, v);
    }
    assert_eq!(
        h.recent(3_602_000, 3_600_000).collect::<Vec<_>>(),
        vec![(3_602_000, Some(0.))]
    );
    assert_eq!(h.recent(3_602_000, 30_000).count(), 1);
}
#[test]
fn stats_ignore_missing_without_inventing_values() {
    let mut h = SeriesHistory::default();
    h.push(0, None);
    assert_eq!(h.stats(0, 30_000), None);
    h.push(1000, Some(2.));
    h.push(2000, Some(4.));
    assert_eq!(h.stats(2000, 30_000), Some((2., 4., 3.)));
}
#[test]
fn manual_and_fast_refresh_are_distinct() {
    assert_eq!(interval(0), Some(250));
    assert_eq!(interval(5), None);
    assert_eq!(interval(99), None);
    assert_eq!(interval(4), Some(5000));
}
#[test]
fn past_viewport_excludes_unrevealed_samples() {
    let mut h = SeriesHistory::default();
    for ms in [100, 200, 300] {
        h.push(ms, Some(ms as f64));
    }
    assert_eq!(
        h.recent(250, 200).map(|p| p.0).collect::<Vec<_>>(),
        vec![100, 200]
    );
}

#[test]
fn neighboring_peaks_share_the_same_readable_scale() {
    let a = limits(0., 106., "B/s", None);
    let b = limits(0., 111., "B/s", None);
    assert_eq!(a, b);
    assert!(a.1 >= 111.);
}
#[test]
fn raw_90_minute_fixture_has_a_bounded_two_word_sample_store() {
    let mut channels: Vec<_> = (0..64).map(|_| SeriesHistory::default()).collect();
    let start = std::time::Instant::now();
    for frame in 0..21_600u64 {
        for (i, c) in channels.iter_mut().enumerate() {
            c.push(
                frame * 250,
                if i == 3 && frame % 5 == 0 {
                    None
                } else {
                    Some((frame % 100) as f64)
                },
            );
        }
    }
    let bytes = channels
        .iter()
        .map(|h| h.0.capacity() * std::mem::size_of_val(h.0.front().unwrap()))
        .sum::<usize>();
    assert_eq!(channels[0].recent(21_599 * 250, 3_600_000).count(), 14_401);
    assert!(
        channels[3]
            .recent(21_599 * 250, 3_600_000)
            .any(|p| p.1.is_none())
    );
    assert!(
        bytes <= 64 * 16 * 16_384,
        "raw rings allocated {bytes} bytes"
    );
    println!(
        "64 channels × 21,600 raw timestamps (90 min simulated), ring capacity {bytes} bytes, ingest {:?}",
        start.elapsed()
    );
}
