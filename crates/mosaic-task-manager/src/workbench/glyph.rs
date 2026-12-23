use gtk::prelude::*;
/// Native monochrome glyphs remain available in a minimal Wayland session without an icon theme.
pub fn glyph(key: &'static str, size: i32) -> gtk::DrawingArea {
    let a = gtk::DrawingArea::builder()
        .content_width(size)
        .content_height(size)
        .valign(gtk::Align::Center)
        .build();
    a.set_draw_func(move |w, c, width, height| {
        let color = w.color();
        c.set_source_rgba(
            color.red() as f64,
            color.green() as f64,
            color.blue() as f64,
            color.alpha() as f64,
        );
        c.scale(f64::from(width) / 24., f64::from(height) / 24.);
        c.set_line_width(1.7);
        c.set_line_cap(gtk::cairo::LineCap::Round);
        c.set_line_join(gtk::cairo::LineJoin::Round);
        let line = |pts: &[(f64, f64)]| {
            for (i, &(x, y)) in pts.iter().enumerate() {
                if i == 0 {
                    c.move_to(x, y);
                } else {
                    c.line_to(x, y);
                }
            }
            let _ = c.stroke();
        };
        let rect = |x, y, w, h| {
            c.rectangle(x, y, w, h);
            let _ = c.stroke();
        };
        let circle = |x, y, r| {
            c.arc(x, y, r, 0., std::f64::consts::TAU);
            let _ = c.stroke();
        };
        match key {
            "processes" => {
                for y in [6., 12., 18.] {
                    circle(4., y, 0.8);
                    line(&[(8., y), (20., y)]);
                }
            }
            "performance" => {
                rect(2., 3., 20., 17.);
                line(&[
                    (4., 13.),
                    (8., 13.),
                    (10., 7.),
                    (14., 16.),
                    (16., 11.),
                    (20., 11.),
                ]);
            }
            "history" => {
                circle(12., 12., 8.5);
                line(&[(12., 6.), (12., 12.), (16., 14.)]);
            }
            "startup" => {
                line(&[(7., 4.), (20., 12.), (7., 20.), (7., 4.)]);
            }
            "users" => {
                circle(9., 8., 3.3);
                line(&[
                    (2., 20.),
                    (3., 16.),
                    (6., 14.),
                    (12., 14.),
                    (15., 16.),
                    (16., 20.),
                ]);
                circle(17., 8., 2.2);
                line(&[(17., 14.), (20., 16.), (21., 19.)]);
            }
            "details" => {
                rect(3., 3., 18., 18.);
                line(&[(7., 8.), (17., 8.)]);
                line(&[(7., 12.), (17., 12.)]);
                line(&[(7., 16.), (13., 16.)]);
            }
            "services" => {
                for (x, y, r) in [(8., 14., 4.), (16., 7., 3.)] {
                    circle(x, y, r);
                    circle(x, y, 1.);
                    for k in 0..6 {
                        let t = k as f64 * std::f64::consts::PI / 3.;
                        line(&[
                            (x + t.cos() * r, y + t.sin() * r),
                            (x + t.cos() * (r + 1.6), y + t.sin() * (r + 1.6)),
                        ]);
                    }
                }
            }
            "network" => {
                rect(8., 3., 8., 6.);
                line(&[(12., 9.), (12., 13.)]);
                line(&[(5., 16.), (5., 13.), (19., 13.), (19., 16.)]);
                rect(2., 16., 6., 4.);
                rect(16., 16., 6., 4.);
            }
            "storage" => {
                rect(3., 5., 18., 14.);
                line(&[(4., 14.), (20., 14.)]);
                circle(17., 16.5, 0.6);
            }
            "gpu" => {
                rect(2., 6., 20., 12.);
                circle(9., 12., 3.);
                circle(17., 12., 2.);
                line(&[(5., 18.), (5., 20.), (14., 20.), (14., 18.)]);
            }
            "power" => {
                rect(2., 7., 17., 10.);
                line(&[(21., 10.), (21., 14.)]);
                line(&[(12., 8.), (8., 13.), (13., 12.), (10., 16.)]);
            }
            "system" => {
                rect(2., 4., 20., 13.);
                line(&[(12., 17.), (12., 20.)]);
                line(&[(7., 20.), (17., 20.)]);
            }
            "settings" => {
                for (y, x) in [(6., 9.), (12., 15.), (18., 7.)] {
                    line(&[(3., y), (x - 2., y)]);
                    circle(x, y, 2.);
                    line(&[(x + 2., y), (21., y)]);
                }
            }
            _ => {
                rect(3., 4., 18., 16.);
                line(&[(9., 4.), (9., 20.)]);
            }
        }
    });
    a
}
