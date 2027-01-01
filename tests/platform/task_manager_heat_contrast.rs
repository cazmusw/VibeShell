//! Validate real CSS stops against the shared dark/light palette, without a display.
#![allow(dead_code)] // Only this fixture imports the private palette source directly.
#[path = "../../crates/mosaic-design/src/palette.rs"]
mod palette;
fn ratio(a: [u8; 3], b: [u8; 3]) -> f64 {
    let lum = |c: [u8; 3]| {
        let [r, g, b] = c.map(|x| {
            let v = f64::from(x) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        r * 0.2126 + g * 0.7152 + b * 0.0722
    };
    let x = lum(a);
    let y = lum(b);
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}
fn main() {
    let css = include_str!("../../crates/mosaic-task-manager/src/style.css");
    let mut lowest = 21.0_f64;
    let mut n = 0;
    for light in [false, true] {
        for a in [
            "#0067C0", "#000000", "#FFFFFF", "#ff0000", "#00ff00", "#ff00ff", "#ffaa00",
        ] {
            for tint in [
                None,
                Some([255; 3]),
                Some([0; 3]),
                Some([0, 200, 30]),
                Some([220, 200, 10]),
            ] {
                for op in [88, 100] {
                    let p = palette::resolve(light, a, tint, op);
                    let a = palette::rgb(a).unwrap();
                    let cv = p.scene[0];
                    let ink = p.scene[3];
                    for line in css
                        .lines()
                        .filter(|l| l.contains(": color-mix(in srgb,var(--mosaic-accent)"))
                    {
                        let percent = line
                            .split("var(--mosaic-accent) ")
                            .nth(1)
                            .unwrap()
                            .split('%')
                            .next()
                            .unwrap()
                            .parse::<f64>()
                            .unwrap()
                            / 100.;
                        let bg = std::array::from_fn(|i| {
                            (f64::from(a[i]) * percent + f64::from(cv[i]) * (1. - percent)).round()
                                as u8
                        });
                        lowest = lowest.min(ratio(ink, bg));
                        n += 1;
                    }
                }
            }
        }
    }
    assert_eq!(n, 700);
    assert!(lowest >= 7.0);
    println!(
        "{} computed combinations, minimum text to cell {:.3}:1, no screenshot/Orca claim",
        n, lowest
    );
}
