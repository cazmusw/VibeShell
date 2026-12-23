//! Choose one local representative color without retaining or exporting image data.
/// Count coarse hue buckets, then average the winning opaque samples.
/// At most 512 pixels are read. Transparent and nearly black pixels are ignored.
pub(crate) fn representative(rgba: &[u8]) -> Option<[u8; 3]> {
    let count = rgba.len() / 4;
    if count == 0 {
        return None;
    }
    let mut bins = [[0u64; 4]; 12];
    let mut neutral = [0u64; 4];
    for index in (0..count).step_by(count.div_ceil(512)) {
        let c = &rgba[index * 4..index * 4 + 4];
        if c[3] < 160 {
            continue;
        }
        let (r, g, b) = (i32::from(c[0]), i32::from(c[1]), i32::from(c[2]));
        let mx = r.max(g).max(b);
        let mn = r.min(g).min(b);
        let chroma = mx - mn;
        if mx < 26 {
            continue;
        }
        let group = if chroma < 28 {
            &mut neutral
        } else {
            let hue = if mx == r {
                60 * (g - b) / chroma
            } else if mx == g {
                120 + 60 * (b - r) / chroma
            } else {
                240 + 60 * (r - g) / chroma
            };
            &mut bins[(hue.rem_euclid(360) / 30) as usize]
        };
        group[0] += 1;
        for i in 0..3 {
            group[i + 1] += u64::from(c[i]);
        }
    }
    let top = bins.iter().max_by_key(|v| v[0])?;
    let best = if top[0] > 0 && top[0] * 12 >= neutral[0] {
        top
    } else {
        &neutral
    };
    (best[0] != 0).then(|| [1, 2, 3].map(|i| (best[i] / best[0]) as u8))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transparent_pixels_do_not_bias_and_missing_is_not_a_fake_accent() {
        assert_eq!(
            representative(&[12, 192, 60, 255, 255, 15, 12, 0]),
            Some([12, 192, 60])
        );
        assert_eq!(representative(&[20, 10, 5, 0]), None);
    }
}
