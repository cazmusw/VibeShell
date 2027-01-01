//! Presentation calculations for the whole archive, independent of selection.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum SizeChange {
    Saved { bytes: u64, percent_tenths: u128 },
    Grew { bytes: u64, factor_tenths: u128 },
    Equal,
    NoData { container: u64, empty: bool },
    Unknown,
}

pub(super) fn size_change(payload: Option<u64>, container: Option<u64>, empty: bool) -> SizeChange {
    let (Some(n), Some(a)) = (payload, container) else {
        return SizeChange::Unknown;
    };
    if n == 0 {
        return SizeChange::NoData {
            container: a,
            empty,
        };
    }
    // Rounded tenths, without precision loss on large byte counts or u64 overflow.
    let tenths = |v: u64, scale: u128| (u128::from(v) * scale + u128::from(n) / 2) / u128::from(n);
    match a.cmp(&n) {
        std::cmp::Ordering::Less => SizeChange::Saved {
            bytes: n - a,
            percent_tenths: tenths(n - a, 1000),
        },
        std::cmp::Ordering::Greater => SizeChange::Grew {
            bytes: a - n,
            factor_tenths: tenths(a, 10),
        },
        std::cmp::Ordering::Equal => SizeChange::Equal,
    }
}

/// Each width includes the button and, where applicable, its leading group separator.
/// Reserve "More" only if the complete toolbar would exceed the available width.
pub(super) fn visible_prefix(widths: &[i32], gap: i32, more: i32, budget: i32) -> usize {
    let full = widths.iter().sum::<i32>() + gap * widths.len().saturating_sub(1) as i32;
    if full <= budget {
        return widths.len();
    }
    let mut used = more;
    widths
        .iter()
        .take_while(|&&width| {
            used += gap + width;
            used <= budget
        })
        .count()
}

pub(super) fn times_ru(tenths: u128) -> &'static str {
    if !tenths.is_multiple_of(10) {
        return "раза";
    }
    let n = tenths / 10;
    if !(11..=14).contains(&(n % 100)) && (2..=4).contains(&(n % 10)) {
        "раза"
    } else {
        "раз"
    }
}

/// A format capability alone is never permission to rewrite the opened source.
pub(super) fn source_can_change(
    capable: bool,
    file_writable: bool,
    temporary: bool,
    busy: bool,
) -> bool {
    capable && file_writable && !temporary && !busy
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn russian_multipliers_have_natural_forms() {
        for (x, word) in [
            (12, "раза"),
            (20, "раза"),
            (50, "раз"),
            (110, "раз"),
            (210, "раз"),
            (220, "раза"),
            (750, "раз"),
        ] {
            assert_eq!(times_ru(x), word);
        }
    }
    #[test]
    fn classic_labels_and_selected_or_disabled_commands_meet_seven_to_one() {
        let color = |css: &str, key: &str| {
            let code = css
                .split(&format!("--archive-{key}: #"))
                .nth(1)
                .unwrap()
                .get(..6)
                .unwrap();
            let y = [0.2126, 0.7152, 0.0722]
                .into_iter()
                .enumerate()
                .map(|(i, f)| {
                    let v = u8::from_str_radix(&code[2 * i..2 * i + 2], 16).unwrap() as f64 / 255.;
                    f * if v <= 0.04045 {
                        v / 12.92
                    } else {
                        ((v + 0.055) / 1.055).powf(2.4)
                    }
                })
                .sum::<f64>();
            y + 0.05
        };
        for css in [
            include_str!("classic-light.css"),
            include_str!("classic-dark.css"),
        ] {
            for (fg, bg) in [
                ("text", "bg"),
                ("secondary", "bg"),
                ("disabled", "bg"),
                ("on-select", "select"),
            ] {
                let a = color(css, fg);
                let b = color(css, bg);
                assert!(a.max(b) / a.min(b) >= 7., "{fg}/{bg}");
            }
        }
    }
    #[test]
    fn protected_and_busy_sources_never_offer_archive_writes() {
        assert!(source_can_change(true, true, false, false));
        for state in [
            (false, true, false, false),
            (true, false, false, false),
            (true, true, true, false),
            (true, true, false, true),
        ] {
            assert!(!source_can_change(state.0, state.1, state.2, state.3));
        }
    }
    #[test]
    fn report_whole_container_savings_growth_and_unknown_without_division_by_zero() {
        assert_eq!(
            size_change(Some(1000), Some(600), false),
            SizeChange::Saved {
                bytes: 400,
                percent_tenths: 400
            }
        );
        assert_eq!(
            size_change(Some(5), Some(375), false),
            SizeChange::Grew {
                bytes: 370,
                factor_tenths: 750
            }
        );
        assert_eq!(size_change(Some(85), Some(85), false), SizeChange::Equal);
        assert_eq!(
            size_change(Some(0), Some(22), true),
            SizeChange::NoData {
                container: 22,
                empty: true
            }
        );
        assert_eq!(
            size_change(Some(0), Some(50), false),
            SizeChange::NoData {
                container: 50,
                empty: false
            }
        );
        assert_eq!(size_change(None, Some(99), false), SizeChange::Unknown);
        assert_eq!(size_change(Some(90), None, false), SizeChange::Unknown);
        assert_eq!(
            size_change(Some(1), Some(u64::MAX), false),
            SizeChange::Grew {
                bytes: u64::MAX - 1,
                factor_tenths: u128::from(u64::MAX) * 10
            }
        );
    }
    #[test]
    fn exactly_fitting_full_labels_need_no_overflow_button() {
        assert_eq!(visible_prefix(&[78, 124, 69], 3, 34, 277), 3);
        assert_eq!(visible_prefix(&[78, 124, 69], 3, 34, 276), 2);
        assert_eq!(visible_prefix(&[78, 124, 69], 3, 34, 206), 1);
        assert_eq!(visible_prefix(&[78, 124], 3, 34, 50), 0);
        assert_eq!(visible_prefix(&[], 3, 34, 500), 0);
    }
}
