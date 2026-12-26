//! Exercise the real Cairo painter (not a mock or screenshot of a label).
use super::*;
use mosaic_core::settings::Settings;
use std::hash::{DefaultHasher, Hash, Hasher};

fn scene(cfg: Settings) -> scene::Scene {
    let colors = mosaic_design::scene_colors(&cfg.theme, true);
    scene::Scene {
        cfg,
        colors,
        generation: mosaic_design::scene_version(),
    }
}
fn signature(key: &str, v: &V, sc: &scene::Scene, time: f64) -> u64 {
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 320, 140).unwrap();
    {
        let c = cairo::Context::new(&surface).unwrap();
        draw(&c, (320, 140), key, v, time, true, sc);
        c.status().unwrap();
    }
    let bytes = surface.data().unwrap();
    assert!(bytes.iter().any(|b| *b != 0), "{key}");
    let mut hash = DefaultHasher::new();
    bytes.hash(&mut hash);
    hash.finish()
}
#[test]
fn every_native_field_has_a_painted_frame_at_start_middle_and_rest() {
    let base = Settings::default();
    let original = V::try_from(&base).unwrap();
    let mut count = 0;
    let start = std::time::Instant::now();
    for f in fields::FIELDS {
        let v = fields::value(&original, f.key).unwrap();
        let other = alternative(f, v, v);
        let cfg = mosaic_core::settings::patched(&base, &format!("{}={}", f.key, other)).unwrap();
        let (a, b) = (scene(base.clone()), scene(cfg));
        for t in [0., 100., 250., f64::INFINITY] {
            let _ = signature(f.key, v, &a, t);
            let _ = signature(f.key, &other, &b, t);
            count += 2;
        }
    }
    eprintln!(
        "painted {count} isolated CPU frames (includes allocation and pixel hashing) in {:?}",
        start.elapsed()
    );
    assert_eq!(count, fields::FIELDS.len() * 8);
}
#[test]
fn drawing_itself_changes_for_actual_parameter_values() {
    for (key, before, after, t) in [
        ("theme.radius", "0", "20", f64::INFINITY),
        (
            "theme.density",
            "\"compact\"",
            "\"spacious\"",
            f64::INFINITY,
        ),
        ("theme.mode", "\"dark\"", "\"light\"", f64::INFINITY),
        ("theme.accent", "\"#138787\"", "\"#CE7610\"", f64::INFINITY),
        ("theme.surface_opacity", "88", "100", f64::INFINITY),
        ("panel.height", "24", "40", f64::INFINITY),
        (
            "panel.clock_format",
            "\"time24\"",
            "\"time12\"",
            f64::INFINITY,
        ),
        ("panel.edge", "\"top\"", "\"bottom\"", f64::INFINITY),
        ("dock.edge", "\"bottom\"", "\"left\"", f64::INFINITY),
        ("dock.icon_size", "32", "64", f64::INFINITY),
        (
            "dock.show_running_indicators",
            "true",
            "false",
            f64::INFINITY,
        ),
        ("dock.show_pins", "true", "false", f64::INFINITY),
        ("dock.hover.easing", "\"linear\"", "\"ease_out\"", 115.),
        ("dock.minimize_on_click", "false", "true", 170.),
        ("general.do_not_disturb", "false", "true", f64::INFINITY),
        ("general.reduced_motion", "false", "true", 100.),
        ("general.language", "\"en\"", "\"ru\"", f64::INFINITY),
    ] {
        let run = |value: &str| {
            let cfg =
                mosaic_core::settings::patched(&Settings::default(), &format!("{key}={value}"))
                    .unwrap();
            let raw = V::try_from(&cfg).unwrap();
            signature(key, fields::value(&raw, key).unwrap(), &scene(cfg), t)
        };
        assert_ne!(run(before), run(after), "{key}");
    }
}
