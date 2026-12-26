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
/// A neutral Fluent blue only when no desktop, wallpaper or manual accent was
/// provided. Preserve the existing fallback of applications not opting in.
pub(super) fn workbench_accent(raw: &str) -> &str {
    if rgb(raw).is_some() { raw } else { "#0067C0" }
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
    tone_for_ratio(source, against, toward, 7.0)
}
fn tone_for_ratio(source: [u8; 3], against: [u8; 3], toward: u8, ratio: f64) -> [u8; 3] {
    for i in 0..=255u32 {
        let c =
            source.map(|v| ((u32::from(v) * (255 - i) + u32::from(toward) * i + 127) / 255) as u8);
        if contrast(c, against) >= ratio {
            return c;
        }
    }
    [toward; 3]
}
fn hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}
const KEYS: [&str; 20] = [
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
    "divider",
    "control-line",
];
// Keep work surfaces neutral. Dividers organize content; control-line is
// separately contrast-corrected where the edge identifies an input.
const DARK: [&str; 20] = [
    "#101114", "#151619", "#191A1E", "#1C1D21", "#202126", "#26272D", "#36383E", "#3B3D45",
    "#EEEFF1", "#CCCED4", "#75CC9C", "#E5B567", "#F28F93", "#D5DFEF", "#92959F", "#8BCFC5",
    "#C7B6DC", "#D8BC89", "#2B2D33", "#878A95",
];
const LIGHT: [&str; 20] = [
    "#FFFFFF", "#F7F8FA", "#FAFAFB", "#F1F2F4", "#FAFAFB", "#EBEDF0", "#DDE0E5", "#CBCDD4",
    "#17181C", "#40434D", "#165E3D", "#6F4A08", "#922833", "#314763", "#666873", "#17564E",
    "#58446C", "#695023", "#E3E4E8", "#767984",
];
fn blend(a: [u8; 3], b: [u8; 3], percent_b: u32) -> [u8; 3] {
    std::array::from_fn(|i| {
        ((u32::from(a[i]) * (100 - percent_b) + u32::from(b[i]) * percent_b + 50) / 100) as u8
    })
}
/// Only backgrounds are translucent. Foreground colors stay fully opaque and meet
/// the text contrast target on both an all-white and an all-black desktop backdrop.
pub(super) struct Palette {
    pub css: String,
    pub scene: [[u8; 3]; 6],
    pub accent: String,
    pub panel: String,
    pub dock: String,
}
pub(super) fn resolve(light: bool, accent: &str, tint: Option<[u8; 3]>, opacity: u32) -> Palette {
    let mut css = String::from(":root {\n");
    let values = if light { LIGHT } else { DARK };
    let mut resolved = values.map(|hex| rgb(hex).expect("constant palette"));
    if let Some(tint) = tint {
        for color in &mut resolved[..=4] {
            *color = blend(*color, tint, 8);
        }
    }
    let accent = rgb(accent).unwrap_or([94, 90, 180]);
    // Neutral foundations preserve the chosen mode. All applications use the same
    // accent-tinted selection, hover, outlines and actionable foreground.
    resolved[5] = blend(resolved[5], accent, 4);
    resolved[6] = blend(resolved[6], accent, 12);
    resolved[13] = blend(resolved[13], accent, 18);
    // A very bright accent on a dark selection (or the reverse) can make a
    // 7:1 foreground mathematically impossible. Adjust only that background
    // before resolving its ink; manual accents retain their raw brand value.
    for background in &mut resolved[5..=6] {
        let lightest_ink = if light { 0 } else { 255 };
        *background = readable_tone(*background, [lightest_ink; 3], 255 - lightest_ink);
    }
    let opacity = opacity.clamp(88, 100);
    let backdrop_extreme = [if light { 0 } else { 255 }; 3];
    let canvas_extreme = blend(resolved[0], backdrop_extreme, 100 - opacity);
    let mut worst = canvas_extreme;
    for background in &resolved[1..=6] {
        if if light {
            luminance(*background) < luminance(worst)
        } else {
            luminance(*background) > luminance(worst)
        } {
            worst = *background;
        }
    }
    for i in [8, 9, 10, 11, 12, 13, 15, 16, 17] {
        resolved[i] = readable_tone(resolved[i], worst, if light { 0 } else { 255 });
    }
    resolved[19] = tone_for_ratio(resolved[19], worst, if light { 0 } else { 255 }, 3.0);
    for (key, value) in KEYS.iter().zip(resolved) {
        css.push_str(&format!("--mosaic-{key}: {};\n", hex(value)));
    }
    let [r, g, b] = resolved[0];
    css.push_str(&format!(
        "--mosaic-window-material: rgba({r},{g},{b},{:.2});\n",
        f64::from(opacity) / 100.0
    ));
    let raw = accent;
    let accent = hex(raw);
    let on = if luminance(raw) > 0.179 {
        "#000000"
    } else {
        "#FFFFFF"
    };
    let ink = hex(readable_tone(raw, worst, if light { 0 } else { 255 }));
    let fill = hex(readable_tone(
        raw,
        rgb(on).unwrap(),
        if on == "#000000" { 255 } else { 0 },
    ));
    css.push_str(&format!(
        "--mosaic-accent-ink: {ink}; --mosaic-action-fill: {fill};\n"
    ));
    css.push_str(&format!(
        "--mosaic-accent: {accent}; --mosaic-on-accent: {on};\n\
         --accent-color: var(--mosaic-accent-ink); --accent-bg-color: var(--mosaic-action-fill); \
         --accent-fg-color: var(--mosaic-on-accent);\n}}\n"
    ));
    Palette {
        scene: [
            resolved[0],
            resolved[2],
            resolved[4],
            resolved[8],
            resolved[9],
            rgb(&ink).unwrap(),
        ],
        css,
        accent,
        panel: hex(resolved[2]),
        dock: hex(resolved[3]),
    }
}
#[cfg(test)]
fn css(light: bool, accent: &str, tint: Option<[u8; 3]>, opacity: u32) -> String {
    resolve(light, accent, tint, opacity).css
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workbench_default_never_overrides_an_explicit_accent() {
        assert_eq!(workbench_accent(""), "#0067C0");
        for chosen in ["#F000A0", "#000000", "#1177A3"] {
            assert_eq!(workbench_accent(chosen), chosen);
        }
    }
    #[test]
    fn arbitrary_accent_cannot_inject_css() {
        assert!(!css(false, "red; } * {", None, 100).contains("* {"));
        assert!(css(false, "#010203", None, 100).contains("--mosaic-on-accent: #FFFFFF"));
        assert!(css(true, "#FAF4FF", None, 100).contains("--mosaic-on-accent: #000000"));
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
    fn material_preserves_text_with_adversarial_backdrops() {
        for light in [false, true] {
            for tint in [[255, 255, 255], [0, 0, 0], [1, 35, 255]] {
                for opacity in [88, 100] {
                    let colors = css(light, "#577A8B", Some(tint), opacity);
                    let get = |key: &str| {
                        let prefix = format!("--mosaic-{key}: ");
                        rgb(colors
                            .lines()
                            .find(|line| line.starts_with(&prefix))
                            .unwrap()
                            .trim_start_matches(&prefix)
                            .trim_end_matches(';'))
                        .unwrap()
                    };
                    for backdrop in [[255; 3], [0; 3]] {
                        let canvas = blend(get("canvas"), backdrop, 100 - opacity);
                        for ink in ["text", "secondary", "success", "error", "focus"] {
                            assert!(contrast(get(ink), canvas) >= 7.);
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn notification_and_selection_roles_remain_readable_after_live_accent_changes() {
        for light in [false, true] {
            for accent in ["#F93B11", "#007F84", "#000000", "#FFFFFF"] {
                let out = css(light, accent, None, 100);
                let read = |key: &str| {
                    rgb(out
                        .split_once(&format!("--mosaic-{key}: "))
                        .unwrap()
                        .1
                        .split(';')
                        .next()
                        .unwrap())
                    .unwrap()
                };
                for bg in ["card", "hover", "selected"] {
                    for fg in ["text", "secondary", "warning", "focus", "accent-ink"] {
                        assert!(contrast(read(bg), read(fg)) >= 7.0, "{accent} {fg}/{bg}");
                    }
                }
            }
            assert_ne!(
                css(light, "#AA0022", None, 100),
                css(light, "#22AA00", None, 100)
            );
        }
    }
    #[test]
    fn essential_control_boundaries_are_not_dividers() {
        for light in [false, true] {
            for accent in ["#FFFFFF", "#000000", "#FF00FF", "#17C280"] {
                let out = css(light, accent, None, 100);
                let read = |key| {
                    rgb(out
                        .split_once(&format!("--mosaic-{key}: "))
                        .unwrap()
                        .1
                        .split(';')
                        .next()
                        .unwrap())
                    .unwrap()
                };
                for bg in ["canvas", "surface", "card", "selected", "hover"] {
                    assert!(
                        contrast(read("control-line"), read(bg)) >= 3.0,
                        "{light} {accent} {bg}"
                    );
                }
                assert_ne!(read("control-line"), read("divider"));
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
