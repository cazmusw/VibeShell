//! Original scalable outline symbols. The packaged app remains legible on a minimal icon theme.
use gtk::{cairo, prelude::*};
fn line(c: &cairo::Context, p: &[(f64, f64)]) {
    if let Some((x, y)) = p.first() {
        c.move_to(*x, *y);
        for &(x, y) in &p[1..] {
            c.line_to(x, y);
        }
        let _ = c.stroke();
    }
}
fn ring(c: &cairo::Context, x: f64, y: f64, r: f64) {
    c.arc(x, y, r, 0., std::f64::consts::TAU);
    let _ = c.stroke();
}
fn rect(c: &cairo::Context, x: f64, y: f64, w: f64, h: f64) {
    c.rectangle(x, y, w, h);
    let _ = c.stroke();
}
pub fn icon(id: &str, size: i32) -> gtk::DrawingArea {
    let a = gtk::DrawingArea::builder()
        .content_width(size)
        .content_height(size)
        .halign(gtk::Align::Center)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    let key = id.to_owned();
    a.set_draw_func(move |w, c, width, height| {
        let scale = width.min(height) as f64 / 24.;
        if scale <= 0. {
            return;
        }
        c.translate(
            (width as f64 - 24. * scale) / 2.,
            (height as f64 - 24. * scale) / 2.,
        );
        c.scale(scale, scale);
        c.set_line_width(1.7);
        c.set_line_cap(cairo::LineCap::Round);
        c.set_line_join(cairo::LineJoin::Round);
        let color = w.color();
        c.set_source_rgba(
            color.red().into(),
            color.green().into(),
            color.blue().into(),
            color.alpha().into(),
        );
        let l = |points: &[(f64, f64)]| line(c, points);
        match key.as_str() {
            "add" | "create" => {
                l(&[(3., 10.), (3., 5.), (19., 5.), (19., 10.)]);
                rect(c, 2., 9., 12., 11.);
                l(&[(16., 16.), (22., 16.)]);
                l(&[(19., 13.), (19., 19.)]);
            }
            "extract" => {
                l(&[(2., 11.), (2., 6.), (8., 6.), (10., 9.), (13., 9.)]);
                l(&[(2., 11.), (2., 20.), (22., 20.), (22., 12.)]);
                l(&[(17., 3.), (17., 15.)]);
                l(&[(13., 11.), (17., 15.), (21., 11.)]);
            }
            "test" => {
                l(&[
                    (12., 2.),
                    (20., 6.),
                    (19., 14.),
                    (15., 19.),
                    (12., 21.),
                    (7., 18.),
                    (4., 13.),
                    (4., 6.),
                    (12., 2.),
                ]);
                l(&[(8., 11.), (11., 14.), (16., 8.)]);
            }
            "preview" => {
                l(&[(15., 3.), (4., 3.), (4., 21.), (12., 21.)]);
                ring(c, 15., 12., 4.5);
                l(&[(18., 15.), (22., 20.)]);
            }
            "remove" => {
                l(&[(4., 7.), (20., 7.)]);
                l(&[(9., 4.), (15., 4.)]);
                l(&[(6., 7.), (7., 20.), (17., 20.), (18., 7.)]);
                l(&[(10., 10.), (10., 16.)]);
                l(&[(14., 10.), (14., 16.)]);
            }
            "find" | "filter" | "advanced" => {
                ring(c, 10., 10., 6.);
                l(&[(15., 15.), (21., 21.)]);
                if key == "advanced" {
                    l(&[(7., 10.), (13., 10.)]);
                }
            }
            "wizard" => {
                l(&[(4., 20.), (16., 8.), (18., 10.), (6., 22.), (4., 20.)]);
                l(&[(6., 3.), (6., 9.)]);
                l(&[(3., 6.), (9., 6.)]);
                l(&[(19., 2.), (19., 6.)]);
                l(&[(17., 4.), (21., 4.)]);
            }
            "info" => {
                ring(c, 12., 12., 9.);
                l(&[(12., 11.), (12., 17.)]);
                ring(c, 12., 7., 0.65);
            }
            "convert" => {
                l(&[(3., 7.), (19., 7.), (15., 3.)]);
                l(&[(19., 7.), (15., 11.)]);
                l(&[(21., 17.), (5., 17.), (9., 13.)]);
                l(&[(5., 17.), (9., 21.)]);
            }
            "repair" => {
                l(&[
                    (4., 20.),
                    (11., 13.),
                    (10., 8.),
                    (13., 4.),
                    (16., 3.),
                    (14., 8.),
                    (17., 10.),
                    (21., 6.),
                    (21., 10.),
                    (17., 14.),
                    (13., 15.),
                    (7., 21.),
                    (4., 20.),
                ]);
            }
            "open" => {
                l(&[(2., 18.), (2., 5.), (9., 5.), (11., 8.), (20., 8.)]);
                l(&[(2., 19.), (5., 10.), (22., 10.), (19., 19.), (2., 19.)]);
            }
            "jobs" => {
                for y in [6., 12., 18.] {
                    ring(c, 5., y, 0.8);
                    l(&[(9., y), (20., y)]);
                }
            }
            "back" => l(&[(15., 4.), (7., 12.), (15., 20.)]),
            "forward" => l(&[(9., 4.), (17., 12.), (9., 20.)]),
            "up" => l(&[(4., 15.), (12., 7.), (20., 15.)]),
            "refresh" => {
                c.arc(12., 12., 8., 0.4, 5.7);
                let _ = c.stroke();
                l(&[(19., 3.), (19., 9.), (13., 9.)]);
            }
            "new-tab" => {
                l(&[(3., 18.), (3., 5.), (17., 5.), (17., 8.)]);
                l(&[(3., 18.), (10., 18.)]);
                l(&[(12., 15.), (22., 15.)]);
                l(&[(17., 10.), (17., 20.)]);
            }
            "address" => {
                l(&[(3., 16.), (7., 12.), (3., 8.)]);
                l(&[(9., 16.), (20., 16.)]);
            }
            "checksum" => {
                l(&[(9., 3.), (6., 21.)]);
                l(&[(17., 3.), (14., 21.)]);
                l(&[(4., 9.), (21., 9.)]);
                l(&[(3., 15.), (20., 15.)]);
            }
            _ => {
                rect(c, 4., 4., 16., 16.);
            }
        }
    });
    a
}

/// Load the original artwork at the actual monitor scale. A themed fallback is
/// used for the extra commands users may add to the default toolbar.
pub fn toolbar_icon(id: &str, fallback: &str, size: i32) -> gtk::Widget {
    let size = match size {
        n if n <= 24 => 24,
        n if n <= 32 => 32,
        n if n >= 48 => 48,
        n if n >= 40 => 40,
        _ => 36,
    };
    if !matches!(
        id,
        "add"
            | "extract"
            | "test"
            | "preview"
            | "remove"
            | "find"
            | "wizard"
            | "info"
            | "repair"
            | "comment"
            | "sfx"
    ) {
        let image = gtk::Image::from_icon_name(fallback);
        image.set_pixel_size(size);
        image.set_size_request(size, size);
        return image.upcast();
    }
    // GtkImage's default CSS icon allocation is 16px even for a larger
    // paintable. GtkPicture keeps the exact logical size of the resource.
    let picture = gtk::Picture::builder()
        .can_shrink(false)
        .content_fit(gtk::ContentFit::Contain)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    picture.set_size_request(size, size);
    picture.set_halign(gtk::Align::Center);
    picture.set_valign(gtk::Align::Center);
    let id = id.to_owned();
    let update = move |picture: &gtk::Picture| {
        let scale = picture.scale_factor().max(1);
        let resource_scale = scale.min(2);
        let suffix = if resource_scale > 1 { "@2" } else { "" };
        // The bundled 48px artwork supplies 24px at HiDPI exactly. At 1x GTK
        // downsamples it; IconPaintable still has the requested logical size.
        let (asset, asset_suffix) = if size == 24 { (48, "") } else { (size, suffix) };
        let uri = format!(
            "resource:///org/mosaic/Archive/artwork/{asset}x{asset}{asset_suffix}/actions/mosaic-archive-{id}.png"
        );
        let file = gtk::gio::File::for_uri(&uri);
        let icon = gtk::IconPaintable::for_file(&file, size, resource_scale);
        picture.set_paintable(Some(&icon));
    };
    update(&picture);
    picture.connect_scale_factor_notify(update);
    picture.upcast()
}

#[cfg(test)]
mod tests {
    #[test]
    fn original_toolbar_assets_cover_each_physical_size() {
        let bytes = gtk::glib::Bytes::from_static(include_bytes!("icons/artwork.gresource"));
        let resource = gtk::gio::Resource::from_data(&bytes).unwrap();
        for id in [
            "add", "extract", "test", "preview", "remove", "find", "wizard", "info", "repair",
            "comment", "sfx",
        ] {
            for size in [32, 36, 40, 48] {
                for (scale, suffix) in [(1, ""), (2, "@2")] {
                    let path = format!(
                        "/org/mosaic/Archive/artwork/{size}x{size}{suffix}/actions/mosaic-archive-{id}.png"
                    );
                    let data = resource
                        .lookup_data(&path, gtk::gio::ResourceLookupFlags::NONE)
                        .unwrap();
                    let p = data.as_ref();
                    assert_eq!(&p[..8], b"\x89PNG\r\n\x1a\n");
                    assert_eq!(
                        u32::from_be_bytes(p[16..20].try_into().unwrap()),
                        size * scale
                    );
                    assert_eq!(
                        u32::from_be_bytes(p[20..24].try_into().unwrap()),
                        size * scale
                    );
                }
            }
        }
    }
}
