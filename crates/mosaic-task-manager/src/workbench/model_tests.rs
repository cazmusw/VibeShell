use super::*;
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
