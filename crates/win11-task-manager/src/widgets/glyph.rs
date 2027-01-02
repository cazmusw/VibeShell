//! Fluent-style monochrome vector glyphs, rendered locally without an icon theme.

use gtk::prelude::*;

pub fn glyph(key: &'static str, size: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .content_width(size)
        .content_height(size)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .build();
    area.add_css_class("nav-icon");
    area.set_draw_func(move |w, c, width, height| {
        let color = w.color();
        c.set_source_rgba(
            color.red() as f64,
            color.green() as f64,
            color.blue() as f64,
            color.alpha() as f64,
        );
        c.scale(f64::from(width) / 24.0, f64::from(height) / 24.0);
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
        let rect = |x: f64, y: f64, w: f64, h: f64| {
            c.rectangle(x, y, w, h);
            let _ = c.stroke();
        };
        let circle = |x: f64, y: f64, r: f64| {
            c.new_sub_path();
            c.arc(x, y, r, 0.0, std::f64::consts::TAU);
            let _ = c.stroke();
        };
        let dot = |x: f64, y: f64, r: f64| {
            c.new_sub_path();
            c.arc(x, y, r, 0.0, std::f64::consts::TAU);
            let _ = c.fill();
        };
        const TAU: f64 = std::f64::consts::TAU;
        match key {
            "menu" => {
                line(&[(4.0, 6.5), (20.0, 6.5)]);
                line(&[(4.0, 12.0), (20.0, 12.0)]);
                line(&[(4.0, 17.5), (20.0, 17.5)]);
            }
            // Processes: split window (left column + two right panes).
            "processes" => {
                rect(3.0, 4.0, 18.0, 16.0);
                line(&[(9.5, 4.0), (9.5, 20.0)]);
                line(&[(9.5, 12.0), (21.0, 12.0)]);
            }
            // Performance: rounded window with a pulse line.
            "performance" => {
                c.new_sub_path();
                let (x, y, w, h, r) = (3.0, 4.0, 18.0, 16.0, 2.5);
                c.arc(x + w - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.0);
                c.arc(x + w - r, y + h - r, r, 0.0, std::f64::consts::FRAC_PI_2);
                c.arc(x + r, y + h - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
                c.arc(x + r, y + r, r, std::f64::consts::PI, 1.5 * std::f64::consts::PI);
                c.close_path();
                let _ = c.stroke();
                line(&[(5.5, 14.0), (8.3, 14.0), (10.2, 8.8), (13.0, 15.6), (15.0, 11.2), (18.5, 11.2)]);
            }
            // App history: clock with a counter-clockwise arrow.
            "history" => {
                c.new_sub_path();
                c.arc(12.0, 12.5, 7.6, -1.95, 3.55);
                let _ = c.stroke();
                // Arrow head at the start (upper-left).
                let (ax, ay) = (12.0 + 7.6 * (-1.95f64).cos(), 12.5 + 7.6 * (-1.95f64).sin());
                line(&[(ax - 0.4, ay - 4.2), (ax, ay), (ax + 4.0, ay - 1.3)]);
                line(&[(12.0, 7.6), (12.0, 12.5), (15.6, 14.6)]);
            }
            // Startup apps: speedometer.
            "startup" => {
                c.new_sub_path();
                c.arc(12.0, 14.5, 8.0, std::f64::consts::PI, TAU);
                let _ = c.stroke();
                line(&[(12.0, 14.5), (16.6, 9.0)]);
                line(&[(4.5, 18.5), (19.5, 18.5)]);
                line(&[(5.4, 11.6), (6.4, 12.5)]);
                line(&[(18.6, 11.6), (17.6, 12.5)]);
                line(&[(12.0, 6.5), (12.0, 7.8)]);
                dot(12.0, 14.5, 1.3);
            }
            "users" => {
                circle(9.2, 8.2, 3.2);
                c.new_sub_path();
                c.move_to(3.0, 19.8);
                c.curve_to(3.0, 16.2, 5.4, 14.2, 9.2, 14.2);
                c.curve_to(13.0, 14.2, 15.4, 16.2, 15.4, 19.8);
                let _ = c.stroke();
                circle(16.9, 9.2, 2.3);
                c.new_sub_path();
                c.move_to(16.6, 14.0);
                c.curve_to(19.0, 14.2, 20.8, 15.8, 21.0, 18.4);
                let _ = c.stroke();
            }
            "details" => {
                for y in [6.5, 12.0, 17.5] {
                    dot(5.0, y, 1.35);
                    line(&[(9.0, y), (20.0, y)]);
                }
            }
            // Services: gear with eight lobes and a center ring.
            "services" | "settings" => {
                let r_in = if key == "settings" { 3.3 } else { 2.6 };
                circle(12.0, 12.0, r_in);
                let r1 = if key == "settings" { 6.0 } else { 5.6 };
                let r2 = if key == "settings" { 8.6 } else { 8.1 };
                c.set_line_width(if key == "settings" { 2.2 } else { 1.9 });
                for k in 0..8 {
                    let t = k as f64 * TAU / 8.0;
                    let (ct, st) = (t.cos(), t.sin());
                    // Short tooth bars (square caps give the Fluent cog silhouette).
                    let (px, py) = (-st, ct);
                    let w = 0.95;
                    let a = (12.0 + ct * r1 - px * w, 12.0 + st * r1 - py * w);
                    let b = (12.0 + ct * r2 - px * w, 12.0 + st * r2 - py * w);
                    let d = (12.0 + ct * r2 + px * w, 12.0 + st * r2 + py * w);
                    let e = (12.0 + ct * r1 + px * w, 12.0 + st * r1 + py * w);
                    c.move_to(a.0, a.1);
                    c.line_to(b.0, b.1);
                    c.line_to(d.0, d.1);
                    c.line_to(e.0, e.1);
                    c.close_path();
                    let _ = c.fill();
                }
            }
            // Run new task: window with a plus.
            "run" => {
                rect(3.0, 4.5, 18.0, 15.0);
                line(&[(12.0, 8.4), (12.0, 15.6)]);
                line(&[(8.4, 12.0), (15.6, 12.0)]);
            }
            // End task: circle with slash.
            "stop" | "end" => {
                circle(12.0, 12.0, 8.0);
                line(&[(6.4, 17.6), (17.6, 6.4)]);
            }
            "start" => {
                line(&[(7.5, 4.8), (19.0, 12.0), (7.5, 19.2), (7.5, 4.8)]);
            }
            "restart" => {
                c.new_sub_path();
                c.arc(12.0, 12.0, 7.4, 0.65, 5.45);
                let _ = c.stroke();
                let (ax, ay) = (12.0 + 7.4 * 5.45f64.cos(), 12.0 + 7.4 * 5.45f64.sin());
                line(&[(ax - 4.2, ay - 0.4), (ax, ay), (ax + 0.6, ay + 4.2)]);
            }
            "square_stop" => {
                rect(5.0, 5.0, 14.0, 14.0);
            }
            "leaf" => {
                c.move_to(19.0, 4.5);
                c.curve_to(10.0, 4.5, 5.0, 9.5, 6.0, 18.5);
                c.curve_to(15.0, 19.5, 19.5, 13.5, 19.0, 4.5);
                c.close_path();
                let _ = c.stroke();
                line(&[(6.8, 17.6), (15.5, 8.5)]);
            }
            // Efficiency mode: two overlapping leaves.
            "efficiency" => {
                c.move_to(20.0, 3.5);
                c.curve_to(12.5, 3.5, 8.5, 7.5, 9.2, 14.5);
                c.curve_to(16.5, 15.5, 20.5, 10.5, 20.0, 3.5);
                c.close_path();
                let _ = c.stroke();
                line(&[(9.8, 13.8), (16.5, 6.8)]);
                c.move_to(9.5, 20.5);
                c.curve_to(5.0, 20.5, 2.5, 17.5, 3.0, 12.5);
                c.curve_to(7.5, 12.0, 10.0, 14.5, 9.8, 19.0);
                let _ = c.stroke();
            }
            "properties" => {
                rect(3.5, 3.5, 17.0, 17.0);
                line(&[(7.5, 8.5), (16.5, 8.5)]);
                line(&[(7.5, 12.5), (16.5, 12.5)]);
                line(&[(7.5, 16.5), (13.0, 16.5)]);
            }
            "open_services" => {
                rect(3.0, 4.0, 18.0, 16.0);
                line(&[(3.0, 8.5), (21.0, 8.5)]);
                line(&[(7.0, 8.5), (7.0, 20.0)]);
                line(&[(11.0, 12.5), (17.5, 12.5)]);
                line(&[(11.0, 16.0), (15.5, 16.0)]);
            }
            "location" => {
                line(&[(3.0, 7.0), (3.0, 18.5), (21.0, 18.5), (21.0, 9.5), (11.5, 9.5), (9.5, 6.5), (3.0, 6.5), (3.0, 7.0)]);
                line(&[(3.5, 7.0), (10.0, 7.0)]);
            }
            "delete" => {
                line(&[(4.5, 7.0), (19.5, 7.0)]);
                line(&[(9.0, 7.0), (9.5, 4.5), (14.5, 4.5), (15.0, 7.0)]);
                line(&[(6.2, 7.0), (7.2, 20.0), (16.8, 20.0), (17.8, 7.0)]);
                line(&[(10.0, 10.5), (10.3, 16.5)]);
                line(&[(14.0, 10.5), (13.7, 16.5)]);
            }
            "disconnect" => {
                circle(9.5, 8.0, 3.2);
                c.new_sub_path();
                c.move_to(3.2, 19.6);
                c.curve_to(3.2, 16.0, 5.5, 14.0, 9.5, 14.0);
                c.curve_to(10.6, 14.0, 11.6, 14.15, 12.5, 14.5);
                let _ = c.stroke();
                line(&[(15.0, 11.5), (20.5, 17.0)]);
                line(&[(20.5, 11.5), (15.0, 17.0)]);
            }
            "manage_users" => {
                circle(9.0, 7.2, 3.0);
                c.new_sub_path();
                c.move_to(3.0, 19.0);
                c.curve_to(3.0, 15.6, 5.3, 13.6, 9.0, 13.6);
                c.curve_to(10.6, 13.6, 11.9, 14.0, 13.0, 14.7);
                let _ = c.stroke();
                circle(17.2, 16.6, 3.3);
                line(&[(17.2, 11.6), (17.2, 12.6)]);
                line(&[(17.2, 20.6), (17.2, 21.6)]);
                line(&[(12.2, 16.6), (13.2, 16.6)]);
                line(&[(21.2, 16.6), (22.2, 16.6)]);
            }
            "more" => {
                dot(5.6, 12.0, 1.55);
                dot(12.0, 12.0, 1.55);
                dot(18.4, 12.0, 1.55);
            }
            "chevron_down" => line(&[(6.5, 9.5), (12.0, 15.0), (17.5, 9.5)]),
            "chevron_up" => line(&[(6.5, 14.5), (12.0, 9.0), (17.5, 14.5)]),
            "chevron_right" => line(&[(9.5, 6.0), (15.5, 12.0), (9.5, 18.0)]),
            "search" => {
                circle(10.5, 10.5, 6.0);
                line(&[(15.2, 15.2), (20.0, 20.0)]);
            }
            "switch" => {
                line(&[(4.0, 12.0), (19.0, 12.0)]);
                line(&[(14.0, 7.0), (19.0, 12.0), (14.0, 17.0)]);
            }
            "cpu" => {
                rect(5.0, 5.0, 14.0, 14.0);
                rect(9.0, 9.0, 6.0, 6.0);
                for v in [8.0, 12.0, 16.0] {
                    line(&[(v, 2.0), (v, 5.0)]);
                    line(&[(v, 19.0), (v, 22.0)]);
                    line(&[(2.0, v), (5.0, v)]);
                    line(&[(19.0, v), (22.0, v)]);
                }
            }
            "memory" => {
                rect(3.0, 7.0, 18.0, 10.0);
                for x in [7.0, 10.0, 13.0, 16.0] {
                    line(&[(x, 7.0), (x, 17.0)]);
                }
                line(&[(6.0, 17.0), (6.0, 20.0)]);
                line(&[(18.0, 17.0), (18.0, 20.0)]);
            }
            "disk" => {
                rect(3.0, 5.0, 18.0, 14.0);
                line(&[(4.0, 13.0), (20.0, 13.0)]);
                circle(17.0, 16.0, 0.9);
            }
            "network" => {
                rect(8.0, 3.0, 8.0, 6.0);
                line(&[(12.0, 9.0), (12.0, 13.0)]);
                line(&[(5.0, 16.0), (5.0, 13.0), (19.0, 13.0), (19.0, 16.0)]);
                rect(2.0, 16.0, 6.0, 4.0);
                rect(16.0, 16.0, 6.0, 4.0);
            }
            "gpu" => {
                rect(2.0, 6.0, 20.0, 12.0);
                circle(9.0, 12.0, 3.0);
                circle(17.0, 12.0, 2.0);
                line(&[(5.0, 18.0), (5.0, 20.0), (14.0, 20.0), (14.0, 18.0)]);
            }
            _ => rect(3.0, 3.0, 18.0, 18.0),
        }
    });
    area
}
