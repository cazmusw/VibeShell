//! GTK semantic colors. An arbitrary user accent never determines text contrast.
pub(super) fn rgb(s: &str) -> Option<[u8; 3]> {
    let v = s.strip_prefix('#')?;
    if v.len() != 6 || !v.is_ascii() {
        return None;
    }
    Some([
        u8::from_str_radix(&v[0..2], 16).ok()?,
        u8::from_str_radix(&v[2..4], 16).ok()?,
        u8::from_str_radix(&v[4..6], 16).ok()?,
    ])
}
fn luminance(rgb: [u8; 3]) -> f64 {
    let [r, g, b] = rgb.map(|c| {
        let n = f64::from(c) / 255.;
        if n <= 0.04045 {
            n / 12.92
        } else {
            ((n + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}
fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let a = luminance(a);
    let b = luminance(b);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}
fn readable_tone(source: [u8; 3], against: [u8; 3], toward: u8) -> [u8; 3] {
    for i in 0..=255u32 {
        let c =
            source.map(|v| ((u32::from(v) * (255 - i) + u32::from(toward) * i + 127) / 255) as u8);
        if contrast(c, against) >= 7.0 {
            return c;
        }
    }
    [toward; 3]
}
fn hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}
const KEYS: [&str; 18] = [
    "canvas",
    "sidebar",
    "title",
    "surface",
    "card",
    "hover",
    "selected",
    "line",
    "text",
    "secondary",
    "success",
    "warning",
    "error",
    "focus",
    "disabled",
    "teal",
    "lilac",
    "folder",
];
const DARK: [&str; 18] = [
    "#1C1F28", "#191C24", "#171A21", "#232630", "#282B33", "#30343E", "#353A46", "#2D303A",
    "#F0F1F4", "#CCD1DB", "#6BCB91", "#E5B567", "#E57373", "#D5E4FF", "#A5A9B4", "#82CFBC",
    "#C6ABEF", "#E8BF73",
];
const LIGHT: [&str; 18] = [
    "#F5F7FB", "#EDF0F5", "#E8EDF4", "#F0F3F8", "#FFFFFF", "#E1E7EF", "#D4DFEF", "#CAD2DE",
    "#17202F", "#384557", "#16603A", "#724C09", "#872C2E", "#0047A5", "#536072", "#13584C",
    "#59416E", "#81551A",
];
pub(super) fn css(light: bool, accent: &str) -> String {
    let mut css = String::from(":root {\n");
    let values = if light { LIGHT } else { DARK };
    for (key, value) in KEYS.iter().zip(values) {
        css.push_str(&format!("--mosaic-{key}: {value};\n"));
    }
    let accent = if rgb(accent).is_some() {
        accent
    } else if light {
        "#285CA6"
    } else {
        "#91B5FF"
    };
    let on = if luminance(rgb(accent).unwrap()) > 0.179 {
        "#000000"
    } else {
        "#FFFFFF"
    };
    let raw = rgb(accent).unwrap();
    let ink = hex(readable_tone(
        raw,
        rgb(values[6]).unwrap(),
        if light { 0 } else { 255 },
    ));
    let fill = hex(readable_tone(
        raw,
        rgb(on).unwrap(),
        if on == "#000000" { 255 } else { 0 },
    ));
    css.push_str(&format!(
        "--mosaic-accent-ink: {ink}; --mosaic-action-fill: {fill};\n"
    ));
    css.push_str(&format!(
        "--mosaic-accent: {accent}; --mosaic-on-accent: {on};\n}}\n"
    ));
    css
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn arbitrary_accent_cannot_inject_css() {
        assert!(!css(false, "red; } * {").contains("* {"));
        assert!(css(false, "#010203").contains("--mosaic-on-accent: #FFFFFF"));
        assert!(css(true, "#FAF4FF").contains("--mosaic-on-accent: #000000"));
    }
    #[test]
    fn midtone_actions_retain_text_contrast_in_both_modes() {
        for raw in [[119, 119, 119], [0, 255, 90], [102, 121, 172], [50, 15, 12]] {
            let on = if luminance(raw) > 0.179 {
                [0; 3]
            } else {
                [255; 3]
            };
            assert!(contrast(readable_tone(raw, on, 255 - on[0]), on) >= 7.);
            for (palette, toward) in [(DARK, 255), (LIGHT, 0)] {
                let bg = rgb(palette[6]).unwrap();
                assert!(contrast(readable_tone(raw, bg, toward), bg) >= 7.);
            }
        }
    }
    #[test]
    fn readable_ink_on_selection() {
        for v in [DARK, LIGHT] {
            let (a, b) = (luminance(rgb(v[9]).unwrap()), luminance(rgb(v[6]).unwrap()));
            assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 7.0);
        }
    }
}
