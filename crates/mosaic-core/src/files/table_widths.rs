//! Fit a user-resizable table within its viewport.

pub fn bounded_table_widths(
    requested: &[i32],
    minimum: &[i32],
    available: i32,
    preferred: Option<usize>,
) -> Vec<i32> {
    let minimum_total: i32 = minimum.iter().sum();
    if available < minimum_total {
        // On very narrow windows GTK ellipsizes the headers to fit these widths.
        let mut used = 0;
        let mut weight = 0;
        return minimum
            .iter()
            .map(|width| {
                weight += width;
                let next = weight * available / minimum_total;
                let column = next - used;
                used = next;
                column
            })
            .collect();
    }

    let mut budget = available - minimum_total;
    let mut widths = minimum.to_vec();
    for index in preferred
        .into_iter()
        .chain((0..minimum.len()).filter(|index| Some(*index) != preferred))
    {
        let extra = (requested[index].max(minimum[index]) - minimum[index]).min(budget);
        widths[index] += extra;
        budget -= extra;
    }
    widths
}

#[cfg(test)]
mod table_width_tests {
    use super::bounded_table_widths;

    #[test]
    fn resizing_reserves_space_for_other_headers() {
        let requested = [400, 180, 90, 1000];
        let minimum = [70, 100, 90, 70];
        assert_eq!(
            bounded_table_widths(&requested, &minimum, 500, Some(3)),
            [70, 100, 90, 240]
        );
    }

    #[test]
    fn narrow_viewport_shrinks_headers_without_overflow() {
        let requested = [400, 180, 90, 95];
        let minimum = [70, 100, 90, 70];
        let widths = bounded_table_widths(&requested, &minimum, 160, None);
        assert_eq!(widths.iter().sum::<i32>(), 160);
        assert!(widths.iter().zip(minimum).all(|(&width, min)| width < min));
    }
}
