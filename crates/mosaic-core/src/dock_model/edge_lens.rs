use super::LensSlot;

/// Fit the hovered icon in the current viewport without overlapping a neighbour.
/// Prefer local movement: use the gap, then shift the minimum contiguous chain
/// of neighbours needed to preserve its gap. Return any remaining correction
/// as a signed content displacement (the caller may move its adjustment).
pub fn fit_viewport_lens(
    centers: &[f64],
    lens: &mut [LensSlot],
    target: usize,
    visual: f64,
    viewport: (f64, f64),
    local_limit: f64,
) -> f64 {
    let (begin, end) = viewport;
    if target >= lens.len() || lens.len() != centers.len() || end <= begin {
        return 0.;
    }
    let half = |i: usize, slots: &[LensSlot]| visual * slots[i].scale / 2.;
    let center = |i: usize, slots: &[LensSlot]| centers[i] + slots[i].offset;
    let left = center(target, lens) - half(target, lens);
    let right = center(target, lens) + half(target, lens);
    // Nothing useful can be achieved by scrolling an icon larger than the seat.
    if right - left > end - begin {
        return 0.;
    }
    let needed = if left < begin {
        begin - left
    } else if right > end {
        end - right
    } else {
        return 0.;
    };
    let direction = needed.signum();
    let mut capacity = local_limit.max(0.);
    let mut gap = 0.;
    // Compute how much the selected icon can move before the contiguous chain
    // would exceed its local displacement budget or hide a fully visible peer.
    let neighbors: Box<dyn Iterator<Item = usize>> = if direction > 0. {
        Box::new(target + 1..lens.len())
    } else {
        Box::new((0..target).rev())
    };
    let mut prev = target;
    for i in neighbors {
        let c = center(i, lens);
        let h = half(i, lens);
        gap += ((c - center(prev, lens)).abs() - h - half(prev, lens) - 2.).max(0.);
        let available = if c - h >= begin && c + h <= end {
            if direction > 0. {
                end - c - h
            } else {
                c - h - begin
            }
        } else {
            local_limit
        };
        capacity = capacity.min(gap + available.min(local_limit).max(0.));
        if gap >= capacity {
            break;
        }
        prev = i;
    }
    let local = needed.abs().min(capacity);
    lens[target].offset += direction * local;
    // Translate only neighbours whose old gap is insufficient. Work outwards
    // from the selected slot; unchanged peers never lose their normal scale.
    let neighbors: Box<dyn Iterator<Item = usize>> = if direction > 0. {
        Box::new(target + 1..lens.len())
    } else {
        Box::new((0..target).rev())
    };
    let mut prev = target;
    for i in neighbors {
        let distance = direction * (center(i, lens) - center(prev, lens));
        let shift = (half(i, lens) + half(prev, lens) + 2. - distance).max(0.);
        if shift <= 0.0001 {
            break;
        }
        lens[i].offset += direction * shift;
        prev = i;
    }
    needed - direction * local
}

#[cfg(test)]
mod tests {
    use super::*;
    fn slot(scale: f64) -> LensSlot {
        LensSlot { scale, offset: 0. }
    }

    #[test]
    fn both_edges_use_local_gap_and_keep_peers_separate() {
        let centers = [22., 81., 140., 199.];
        let mut lens = [slot(1.9), slot(1.1), slot(1.), slot(1.)];
        assert_eq!(
            fit_viewport_lens(&centers, &mut lens, 0, 32., (0., 221.), 32.),
            0.
        );
        assert!((centers[0] + lens[0].offset - 30.4).abs() < 1e-8);
        assert!(
            centers[0] + lens[0].offset + 30.4 + 2. <= centers[1] + lens[1].offset - 17.6 + 1e-8
        );

        let mut lens = [slot(1.), slot(1.), slot(1.1), slot(1.9)];
        assert_eq!(
            fit_viewport_lens(&centers, &mut lens, 3, 32., (0., 221.), 32.),
            0.
        );
        assert!((centers[3] + lens[3].offset + 30.4 - 221.).abs() < 1e-8);
        assert!(
            centers[2] + lens[2].offset + 17.6 + 2. <= centers[3] + lens[3].offset - 30.4 + 1e-8
        );
    }

    #[test]
    fn chain_moves_only_as_far_as_needed() {
        let mut lens = [slot(1.), slot(1.75), slot(2.)];
        let centers = [20., 80., 142.];
        let correction = fit_viewport_lens(&centers, &mut lens, 2, 32., (0., 161.), 32.);
        assert_eq!(correction, 0.);
        assert_eq!(lens[2].offset, -13.);
        assert_eq!(lens[1].offset, -13.);
        assert_eq!(lens[0].offset, -0.); // remaining gap absorbs the shift
    }

    #[test]
    fn reports_only_unavailable_local_motion_for_scroll_fallback() {
        let mut lens = [slot(1.), slot(2.)];
        let correction = fit_viewport_lens(&[20., 80.], &mut lens, 1, 32., (0., 100.), 5.);
        assert_eq!(lens[1].offset, -5.);
        assert_eq!(correction, -7.);
    }
}
