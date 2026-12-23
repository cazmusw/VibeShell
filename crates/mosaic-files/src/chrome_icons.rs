//! Small, single-stroke command symbols. The native button still owns its
//! accessible name, state, shortcut and focus; drawing uses its current color.
use gtk::{cairo, prelude::*};

pub(crate) fn mark(name: &str) -> gtk::Widget {
    let name = match name {
        "go-previous-symbolic" => "back",
        "go-next-symbolic" => "forward",
        "go-up-symbolic" => "up",
        "view-refresh-symbolic" => "reload",
        "edit-cut-symbolic" => "cut",
        "edit-copy-symbolic" => "copy",
        "edit-paste-symbolic" => "paste",
        "document-edit-symbolic" => "rename",
        "send-to-symbolic" => "share",
        "user-trash-symbolic" => "trash",
        "view-sort-ascending-symbolic" => "sort",
        "view-list-symbolic" => "view",
        "view-filter-symbolic" => "filter",
        "list-add-symbolic" => "new",
        "tab-add" => "plus",
        "window-close-symbolic" => "close",
        "pan-down-symbolic" => "down",
        "sidebar-show-right-symbolic" => "details",
        "system-search-symbolic" => "search",
        other => return gtk::Image::from_icon_name(other).upcast(),
    };
    let side = match name {
        "down" => 10,
        "close" => 13,
        _ => 16,
    };
    let area = gtk::DrawingArea::builder()
        .content_width(side)
        .content_height(side)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .can_target(false)
        .build();
    area.set_draw_func(move |area, c, w, h| {
        let color = area.color();
        c.set_source_rgba(
            color.red().into(),
            color.green().into(),
            color.blue().into(),
            color.alpha().into(),
        );
        c.scale(f64::from(w) / 16., f64::from(h) / 16.);
        c.set_line_width(1.25);
        c.set_line_cap(cairo::LineCap::Round);
        c.set_line_join(cairo::LineJoin::Round);
        let line = |pts: &[(f64, f64)]| {
            c.new_sub_path();
            c.move_to(pts[0].0, pts[0].1);
            for (x, y) in &pts[1..] {
                c.line_to(*x, *y);
            }
        };
        let circle = |x, y, r| {
            c.new_sub_path();
            c.arc(x, y, r, 0., std::f64::consts::TAU);
        };
        match name {
            "back" => {
                line(&[(13.5, 8.), (2.5, 8.), (7.5, 3.)]);
                line(&[(2.5, 8.), (7.5, 13.)]);
            }
            "forward" => {
                line(&[(2.5, 8.), (13.5, 8.), (8.5, 3.)]);
                line(&[(13.5, 8.), (8.5, 13.)]);
            }
            "up" => {
                line(&[(8., 14.), (8., 2.), (2.8, 7.2)]);
                line(&[(8., 2.), (13.2, 7.2)]);
            }
            "reload" => {
                c.arc(8., 8.5, 5.6, -0.5, 4.0);
                line(&[(8., 2.5), (13.7, 2.5), (13.7, 7.5)]);
            }
            "cut" => {
                circle(4.5, 12., 2.1);
                circle(11.5, 12., 2.1);
                line(&[(5.6, 10.3), (12.3, 1.8)]);
                line(&[(10.4, 10.3), (3.7, 1.8)]);
            }
            "copy" => {
                c.rectangle(6., 1.5, 7.5, 9.3);
                line(&[(4., 4.7), (2.5, 4.7), (2.5, 14.), (10., 14.), (10., 12.8)]);
            }
            "paste" => {
                line(&[
                    (5.5, 3.),
                    (2.8, 3.),
                    (2.8, 14.),
                    (12.8, 14.),
                    (12.8, 3.),
                    (10.3, 3.),
                ]);
                c.rectangle(5.5, 1.5, 4.7, 3.);
            }
            "rename" => {
                line(&[(5., 2.3), (7., 3.2), (9., 2.3)]);
                line(&[(7., 3.2), (7., 12.8)]);
                line(&[(5., 13.7), (7., 12.8), (9., 13.7)]);
                line(&[(5., 5.), (1.5, 5.), (1.5, 11.), (5., 11.)]);
                line(&[(9., 5.), (14.5, 5.), (14.5, 11.), (9., 11.)]);
            }
            "share" => {
                line(&[(4.8, 6.), (2., 6.), (2., 13.5), (13., 13.5), (13., 10.)]);
                c.move_to(5., 9.2);
                c.curve_to(6.5, 5., 9.4, 4.4, 13.4, 4.4);
                line(&[(10.4, 1.5), (13.5, 4.4), (10.4, 7.5)]);
            }
            "trash" => {
                line(&[(1.7, 4.), (14.3, 4.)]);
                line(&[(5.5, 3.7), (6.1, 1.8), (9.9, 1.8), (10.5, 3.7)]);
                line(&[(3.7, 5.6), (4.5, 14.), (11.5, 14.), (12.3, 5.6)]);
                line(&[(6.5, 6.5), (6.8, 11.8)]);
                line(&[(9.5, 6.5), (9.2, 11.8)]);
            }
            "sort" => {
                line(&[(4.5, 13.8), (4.5, 2.), (1.6, 5.)]);
                line(&[(4.5, 2.), (7.4, 5.)]);
                line(&[(11.5, 2.2), (11.5, 14.), (8.6, 11.)]);
                line(&[(11.5, 14.), (14.4, 11.)]);
            }
            "view" => {
                for y in [4., 11.] {
                    circle(3., y, 1.65);
                    line(&[(7., y), (14., y)]);
                }
            }
            "filter" => {
                line(&[
                    (1.3, 2.2),
                    (14.7, 2.2),
                    (9.2, 8.5),
                    (9.2, 13.8),
                    (6.5, 12.4),
                    (6.5, 8.5),
                    (1.3, 2.2),
                ]);
            }
            "new" => {
                circle(8., 8., 6.3);
                line(&[(5., 8.), (11., 8.)]);
                line(&[(8., 5.), (8., 11.)]);
            }
            "plus" => {
                line(&[(2., 8.), (14., 8.)]);
                line(&[(8., 2.), (8., 14.)]);
            }
            "close" => {
                line(&[(3., 3.), (13., 13.)]);
                line(&[(13., 3.), (3., 13.)]);
            }
            "down" => {
                line(&[(2.5, 5.), (8., 10.5), (13.5, 5.)]);
            }
            "details" => {
                c.rectangle(1.4, 2.5, 13.2, 11.);
                line(&[(10.3, 2.5), (10.3, 13.5)]);
            }
            "search" => {
                circle(6.5, 6.5, 4.6);
                line(&[(10., 10.), (14., 14.)]);
            }
            _ => unreachable!(),
        }
        let _ = c.stroke();
    });
    area.upcast()
}
