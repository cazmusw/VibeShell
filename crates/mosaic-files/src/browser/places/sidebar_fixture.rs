//! Run only under the dedicated unprivileged graphical seat, with synthetic XDG locations.
use super::*;
use std::time::{Duration, Instant};

fn tree(widget: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut result = vec![widget.clone()];
    let mut child = widget.first_child();
    while let Some(w) = child {
        result.extend(tree(&w));
        child = w.next_sibling();
    }
    result
}
fn spin(ms: u64) {
    let until = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < until {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn row(root: &gtk::Widget, name: &str) -> (gtk::Label, gtk::Image, gtk::Button, gtk::Box) {
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        for node in tree(root) {
            let Ok(label) = node.downcast::<gtk::Label>() else {
                continue;
            };
            if !label.is_mapped() || label.text() != name {
                continue;
            }
            let Some(button) = label
                .ancestor(gtk::Button::static_type())
                .and_downcast::<gtk::Button>()
            else {
                continue;
            };
            if !button.has_css_class("files-place-button") {
                continue;
            }
            let row = button.parent().and_downcast::<gtk::Box>().unwrap();
            let image = label.prev_sibling().and_downcast::<gtk::Image>().unwrap();
            return (label, image, button, row);
        }
        assert!(Instant::now() < until, "missing location {name}");
        spin(25);
    }
}
fn shot(label: &str) -> std::path::PathBuf {
    let dir = std::env::var("MOSAIC_SIDEBAR_OUTPUT").unwrap();
    let path = std::path::Path::new(&dir).join(format!("{label}.png"));
    let result = std::process::Command::new("grim")
        .env_remove("WAYLAND_DEBUG")
        .args(["-o", "HEADLESS-1"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(result.success());
    path
}

type PhysicalRect = (u32, u32, u32, u32);
fn wide_roi(img: &image::RgbaImage) -> PhysicalRect {
    (
        0,
        img.height() * 3 / 4,
        (img.width() as f64 * 266. / 1280.).floor() as u32,
        img.height(),
    )
}
fn physical_row(
    img: &image::RgbaImage,
    bounds: &gtk::graphene::Rect,
    dx: f64,
    dy: f64,
) -> PhysicalRect {
    let sx = img.width() as f64 / 1280.;
    let sy = img.height() as f64 / 800.;
    // Same exact ROI and two-physical-pixel outer-boundary inset as before.
    (
        ((f64::from(bounds.x()) - dx) * sx).ceil() as u32 + 2,
        ((f64::from(bounds.y()) - dy) * sy).ceil() as u32 + 2,
        ((f64::from(bounds.x() + bounds.width()) - dx) * sx).floor() as u32 - 2,
        ((f64::from(bounds.y() + bounds.height()) - dy) * sy).floor() as u32 - 2,
    )
}
fn roi_equal(a: &image::RgbaImage, b: &image::RgbaImage, rect: PhysicalRect) -> bool {
    assert_eq!(a.dimensions(), b.dimensions());
    let (x0, y0, x1, y1) = rect;
    assert!(x0 < x1 && y0 < y1 && x1 <= a.width() && y1 <= a.height());
    (y0..y1).all(|y| (x0..x1).all(|x| a.get_pixel(x, y) == b.get_pixel(x, y)))
}
// No animation is disabled or cropped out. Keep sampling the ORIGINAL exact
// ROI, including its stock overlay scrollbar, until natural paint is stable.
// A deadline or persistent instability fails rather than relaxes the test.
fn stable_capture(
    label: &str,
    roi: impl Fn(&image::RgbaImage) -> PhysicalRect,
) -> std::path::PathBuf {
    let start = Instant::now();
    let mut previous = image::open(shot(label)).unwrap().to_rgba8();
    let mut streak = 0;
    let mut attempts = 1;
    loop {
        spin(250);
        let path = shot(label);
        let frame = image::open(&path).unwrap().to_rgba8();
        attempts += 1;
        if roi_equal(&previous, &frame, roi(&frame)) {
            streak += 1;
        } else {
            streak = 0;
        }
        if streak >= 3 && start.elapsed() >= Duration::from_secs(1) {
            println!(
                "GTK sidebar stable phase={label} attempts={attempts} elapsed-ms={} exact-roi={:?}",
                start.elapsed().as_millis(),
                roi(&frame)
            );
            return path;
        }
        assert!(
            start.elapsed() < Duration::from_secs(6),
            "native paint did not stabilize: {label}, attempts={attempts}"
        );
        previous = frame;
    }
}

fn lower_edge_hover_and_click(
    b: &Rc<Browser>,
    tab: &Rc<Tab>,
    window: &gtk::ApplicationWindow,
    sidebar: &gtk::ScrolledWindow,
    paned: &gtk::Paned,
    home: &std::path::Path,
    expected: i32,
) {
    use std::{
        io::{BufRead, BufReader, Write},
        process::{Command, Stdio},
    };
    // Genuine compositor coordinates: fullscreen makes the GTK native
    // surface cover the sole logical output; synthetic pins force the lower
    // location and its next child against the scrolling boundary.
    let mut pins = Vec::new();
    for i in 0..18 {
        let path = home.join(format!("Fixture pin {i:02}"));
        std::fs::create_dir_all(&path).unwrap();
        pins.push(path);
    }
    b.edit_bookmarks(|store| store.pin_all(&pins)).unwrap();
    window.fullscreen();
    spin(650);
    assert!(window.is_fullscreen());
    assert!(
        sidebar.is_overlay_scrolling(),
        "fixture must retain the native overlay scrollbar"
    );
    let surface = window.surface().unwrap();
    assert_eq!((surface.width(), surface.height()), (1280, 800));
    let locate = || {
        let (label, _, button, entry) = row(sidebar.upcast_ref(), tr("Этот компьютер"));
        let adjustment = sidebar.vadjustment();
        let sidebar_bounds = sidebar
            .compute_bounds(window.upcast_ref::<gtk::Widget>())
            .unwrap();
        let row_bounds = entry
            .compute_bounds(window.upcast_ref::<gtk::Widget>())
            .unwrap();
        let bottom = sidebar_bounds.y() + sidebar_bounds.height();
        let wanted = f64::from(row_bounds.y() + 2.0 * row_bounds.height() + 5.0 - bottom);
        adjustment.set_value((adjustment.value() + wanted).clamp(
            adjustment.lower(),
            (adjustment.upper() - adjustment.page_size()).max(adjustment.lower()),
        ));
        spin(250);
        let bounds = entry
            .compute_bounds(window.upcast_ref::<gtk::Widget>())
            .unwrap();
        assert!(
            bounds.y() + bounds.height() <= bottom + 1.0
                && bottom - (bounds.y() + bounds.height()) < 100.0,
            "This PC must actually be at the lower edge: row={bounds:?} sidebar={sidebar_bounds:?}"
        );
        let target = button
            .compute_bounds(window.upcast_ref::<gtk::Widget>())
            .unwrap();
        let (dx, dy) = window.surface_transform();
        let x = f64::from(target.x() + target.width() / 2.0) - dx;
        let y = f64::from(target.y() + target.height() / 2.0) - dy;
        (label, button, bounds, dx, dy, x, y)
    };
    let mut pointer = Command::new("mosaic-pointer-fixture")
        .env_remove("WAYLAND_DEBUG")
        .args(["1280", "800"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut writer = pointer.stdin.take().unwrap();
    let mut reader = BufReader::new(pointer.stdout.take().unwrap());
    let mut send = |command: &str| {
        writeln!(writer, "{command}").unwrap();
        writer.flush().unwrap();
        let mut reply = String::new();
        reader.read_line(&mut reply).unwrap();
        assert_eq!(reply.trim(), "ok");
    };
    let mut hover = |x: f64, y: f64, button: &gtk::Button| {
        let entered = Rc::new(Cell::new(false));
        let observed = entered.clone();
        let motion = gtk::EventControllerMotion::new();
        motion.connect_enter(move |_, _, _| observed.set(true));
        button.add_controller(motion);
        send("move 800 100");
        spin(150);
        send(&format!("move {} {}", x.round() as i32, y.round() as i32));
        spin(200);
        assert!(
            entered.get(),
            "virtual pointer did not actually enter This PC"
        );
    };

    paned.set_position(266);
    spin(200);
    let (label, button, _, _, _, x, y) = locate();
    assert!(!label.layout().is_ellipsized());
    // Separate scrollbar settling from native tooltip timing, without changing
    // geometry or the query callback. The real pointer never leaves the target
    // between stable captures. Native popup lifetimes are checked separately.
    assert!(button.has_tooltip());
    button.set_has_tooltip(false);
    eprintln!("MOSAIC_SIDEBAR_PHASE WIDE_BASELINE_BEGIN");
    hover(x, y, &button);
    let wide_before = stable_capture("edge-wide-hover-short", wide_roi);
    eprintln!("MOSAIC_SIDEBAR_PHASE WIDE_BASELINE_END");
    eprintln!("MOSAIC_SIDEBAR_PHASE WIDE_TOOLTIP_BEGIN");
    button.set_has_tooltip(true);
    button.trigger_tooltip_query();
    spin(750);
    let wide_after = stable_capture("edge-wide-hover", wide_roi);
    eprintln!("MOSAIC_SIDEBAR_PHASE WIDE_TOOLTIP_END");
    let wide_changed = if expected == 22 {
        let before = image::open(wide_before).unwrap().to_rgba8();
        let after = image::open(wide_after).unwrap().to_rgba8();
        // Keep the whole original lower-quarter ROI, including the scrollbar.
        // Delay the unchanged assertion until after narrow/click/negative
        // evidence is collected, even if a future wide case fails.
        let diff = pixel_difference(&before, &after, wide_roi(&before));
        println!("GTK sidebar diagnostic wide complete ROI diff={diff:?}");
        diff.row_count
    } else {
        0
    };
    paned.set_position(128);
    spin(200);
    let (label, button, bounds, dx, dy, x, y) = locate();
    if expected == 22 {
        assert!(label.layout().is_ellipsized());
    }
    assert!(button.has_tooltip());
    button.set_has_tooltip(false);
    eprintln!("MOSAIC_SIDEBAR_PHASE NARROW_BASELINE_BEGIN");
    hover(x, y, &button);
    let record_row = |phase: &str| {
        let row = button.parent().unwrap();
        let geometry = row
            .compute_bounds(window.upcast_ref::<gtk::Widget>())
            .unwrap();
        let (tx, ty) = window.surface_transform();
        let sidebar_req = sidebar.measure(gtk::Orientation::Horizontal, -1);
        println!(
            "GTK sidebar diagnostic phase={phase} sidebar={:p} allocation={} sidebar-min={} sidebar-natural={} paned-position={} row-width={}",
            sidebar.as_ptr(),
            sidebar.width(),
            sidebar_req.0,
            sidebar_req.1,
            paned.position(),
            row.width()
        );
        println!(
            "GTK sidebar diagnostic phase={phase} scale={} bounds={geometry:?} transform=({tx},{ty}) row-state={:?} button-state={:?} focus={} clipped={}",
            window.surface().unwrap().scale(),
            row.state_flags(),
            button.state_flags(),
            button.has_focus(),
            label.layout().is_ellipsized()
        );
    };
    let row_roi = |img: &image::RgbaImage| physical_row(img, &bounds, dx, dy);
    let before = stable_capture("edge-hover-short", row_roi);
    record_row("short");
    eprintln!("MOSAIC_SIDEBAR_PHASE NARROW_BASELINE_END");
    eprintln!("MOSAIC_SIDEBAR_PHASE NARROW_TOOLTIP_BEGIN");
    button.set_has_tooltip(true);
    button.trigger_tooltip_query();
    spin(750);
    let after = stable_capture("edge-hover-tooltip", row_roi);
    record_row("tooltip");
    spin(200);
    record_row("tooltip-stable");
    let stable = shot("edge-hover-stable");
    let mut row_changed = 0;
    let mut tooltip_visible = true;
    if expected == 22 {
        let before = image::open(before).unwrap().to_rgba8();
        let after = image::open(after).unwrap().to_rgba8();
        assert_eq!(before.dimensions(), after.dimensions());
        let row = row_roi(&before);
        let (x0, y0, x1, y1) = row;
        let stable = image::open(stable).unwrap().to_rgba8();
        let short_tooltip = pixel_difference(&before, &after, row);
        let tooltip_stable = pixel_difference(&after, &stable, row);
        println!(
            "GTK sidebar diagnostic pointer=({x},{y}) checked-physical-row={row:?} image={:?} short-to-tooltip={short_tooltip:?} tooltip-to-stable={tooltip_stable:?}",
            before.dimensions()
        );
        row_changed = short_tooltip.row_count;
        tooltip_visible = short_tooltip.count > 0;
        let mut mask = image::RgbaImage::new(before.width(), before.height());
        for (xx, yy, rgba) in mask.enumerate_pixels_mut() {
            if before.get_pixel(xx, yy) != after.get_pixel(xx, yy) {
                *rgba = if x0 <= xx && xx < x1 && y0 <= yy && yy < y1 {
                    image::Rgba([255, 30, 30, 255])
                } else {
                    image::Rgba([50, 155, 255, 255])
                };
            }
        }
        let dir = std::env::var("MOSAIC_SIDEBAR_OUTPUT").unwrap();
        mask.save(std::path::Path::new(&dir).join("edge-hover-diff-mask.png"))
            .unwrap();
    }
    // The active tooltip cannot intercept the real mouse click.
    eprintln!("MOSAIC_SIDEBAR_PHASE NARROW_TOOLTIP_END");
    send("button 272 1");
    spin(30);
    send("button 272 0");
    spin(250);
    let opened = matches!(tab.virtual_page(), Some(Page::Computer));
    if expected == 22 {
        assert!(opened, "lower-edge tooltip intercepted click");
    }
    println!("GTK sidebar edge hover: real pointer at {x},{y}, clicked This PC, opened={opened}");
    if expected == 22 {
        // Negative control: a REAL GTK popup intentionally anchored to a point
        // inside this exact row. Same native scrollbar, same physical ROI, no
        // color threshold and no synthetic injection of pixels.
        button.set_has_tooltip(false);
        send("move 800 100");
        spin(200);
        let (_, negative_button, negative_bounds, ndx, ndy, _, _) = locate();
        negative_button.set_has_tooltip(false);
        let negative_roi = |img: &image::RgbaImage| physical_row(img, &negative_bounds, ndx, ndy);
        eprintln!("MOSAIC_SIDEBAR_PHASE OVERLAP_BASELINE_BEGIN");
        let blank = image::open(stable_capture("edge-overlap-before", negative_roi))
            .unwrap()
            .to_rgba8();
        eprintln!("MOSAIC_SIDEBAR_PHASE OVERLAP_BASELINE_END");
        let popup = gtk::Popover::new();
        popup.set_parent(&negative_button);
        popup.set_has_arrow(false);
        popup.set_autohide(false);
        popup.set_position(gtk::PositionType::Bottom);
        popup.set_pointing_to(Some(&gdk::Rectangle::new(
            negative_button.width() / 2,
            negative_button.height() / 2,
            1,
            1,
        )));
        popup.set_child(Some(&gtk::Label::new(Some("Intentional overlap"))));
        eprintln!("MOSAIC_SIDEBAR_PHASE OVERLAP_POPUP_BEGIN");
        popup.popup();
        spin(350);
        let covered = image::open(stable_capture("edge-overlap-popup", negative_roi))
            .unwrap()
            .to_rgba8();
        let popup_surface = popup.surface().unwrap();
        let popup_rect = popup_surface.clone().downcast::<gdk::Popup>().unwrap();
        assert_eq!(popup_rect.parent().unwrap(), window.surface().unwrap());
        let px = f64::from(popup_rect.position_x());
        let py = f64::from(popup_rect.position_y());
        let pw = f64::from(popup_surface.width());
        let ph = f64::from(popup_surface.height());
        let scx = covered.width() as f64 / 1280.;
        let scy = covered.height() as f64 / 800.;
        let (nx0, ny0, nx1, ny1) = negative_roi(&blank);
        let overlap = (
            nx0.max((px * scx).ceil() as u32),
            ny0.max((py * scy).ceil() as u32),
            nx1.min(((px + pw) * scx).floor() as u32),
            ny1.min(((py + ph) * scy).floor() as u32),
        );
        assert!(
            overlap.0 < overlap.2 && overlap.1 < overlap.3,
            "negative popup must actually intersect checked row: {overlap:?}"
        );
        let negative = pixel_difference(&blank, &covered, negative_roi(&blank));
        let changed_in_popup = pixel_difference(&blank, &covered, overlap).row_count;
        println!(
            "GTK sidebar negative control native-popup=({px},{py},{pw},{ph}) overlap={overlap:?} changed-in-intersection={changed_in_popup} row-diff={negative:?}"
        );
        assert!(
            negative.row_count > 0 && changed_in_popup > 0,
            "original detector must catch native overlap"
        );
        eprintln!("MOSAIC_SIDEBAR_PHASE OVERLAP_POPUP_END");
        popup.popdown();
        popup.unparent();
        negative_button.set_has_tooltip(true);
        button.set_has_tooltip(true);
    }
    writeln!(writer, "quit").unwrap();
    writer.flush().unwrap();
    drop(writer);
    assert!(pointer.wait().unwrap().success());
    // Do not turn diagnostics into a pass: the strict original zero-changed
    // pixel test still gates success, after collecting click-through evidence.
    if expected == 22 {
        assert_eq!(
            wide_changed, 0,
            "redundant lower-edge tooltip changed {wide_changed} pixels"
        );
        assert_eq!(
            row_changed, 0,
            "tooltip covers or changes {row_changed} pixels of its target row"
        );
        assert!(tooltip_visible, "no native tooltip frame change detected");
    }
}

#[derive(Default, Debug)]
struct PixelDifference {
    count: usize,
    bbox: Option<(u32, u32, u32, u32)>,
    row_count: usize,
    row_bbox: Option<(u32, u32, u32, u32)>,
    row_scanlines: Vec<(u32, usize)>,
    row_examples: Vec<(u32, u32, [u8; 4], [u8; 4])>,
}
fn include_pixel(bounds: &mut Option<(u32, u32, u32, u32)>, x: u32, y: u32) {
    *bounds = Some(if let Some((x0, y0, x1, y1)) = *bounds {
        (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1))
    } else {
        (x, y, x + 1, y + 1)
    });
}
fn pixel_difference(
    before: &image::RgbaImage,
    after: &image::RgbaImage,
    row: (u32, u32, u32, u32),
) -> PixelDifference {
    assert_eq!(before.dimensions(), after.dimensions());
    let mut diff = PixelDifference::default();
    let (x0, y0, x1, y1) = row;
    for yy in 0..before.height() {
        let mut line = 0;
        for xx in 0..before.width() {
            let a = before.get_pixel(xx, yy).0;
            let b = after.get_pixel(xx, yy).0;
            if a == b {
                continue;
            }
            diff.count += 1;
            include_pixel(&mut diff.bbox, xx, yy);
            if x0 <= xx && xx < x1 && y0 <= yy && yy < y1 {
                line += 1;
                diff.row_count += 1;
                include_pixel(&mut diff.row_bbox, xx, yy);
                if diff.row_examples.len() < 12 {
                    diff.row_examples.push((xx, yy, a, b));
                }
            }
        }
        if line > 0 {
            diff.row_scanlines.push((yy, line));
        }
    }
    diff
}

#[test]
fn tooltip_pixel_diagnostic_identifies_thin_edge_without_tolerance() {
    // At 150%, a physical pixel can cover only a fraction of a logical pixel;
    // the diagnostic retains exact changed pixels rather than forgiving them.
    let before = image::RgbaImage::from_pixel(120, 51, image::Rgba([100, 100, 100, 255]));
    let mut after = before.clone();
    for x in 20..66 {
        after.put_pixel(x, 2, image::Rgba([99, 99, 99, 255]));
    }
    after.put_pixel(5, 1, image::Rgba([0, 0, 0, 255]));
    let d = pixel_difference(&before, &after, (10, 2, 100, 49));
    assert_eq!(d.count, 47);
    assert_eq!(d.row_count, 46);
    assert_eq!(d.row_bbox, Some((20, 2, 66, 3)));
    assert_eq!(d.row_scanlines, vec![(2, 46)]);
    assert_eq!(d.row_examples.len(), 12);
    assert_eq!(pixel_difference(&after, &after, (10, 2, 100, 49)).count, 0);
}

#[test]
#[ignore = "dedicated Labwc seat: real compositor scale, private synthetic Files window and PNGs"]
fn files_sidebar_native_geometry() {
    let home = std::path::PathBuf::from(std::env::var_os("HOME").unwrap());
    assert!(home.join(".sidebar-synthetic").is_file());
    let expected = std::env::var("MOSAIC_SIDEBAR_EXPECTED_ICON")
        .unwrap()
        .parse::<i32>()
        .unwrap();
    let scale = std::env::var("MOSAIC_SIDEBAR_SCALE")
        .unwrap()
        .parse::<f64>()
        .unwrap();
    gtk::init().unwrap();
    let app = gtk::Application::builder()
        .application_id("org.mosaic.Files.SidebarFixture")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.register(None::<&gio::Cancellable>).unwrap();
    crate::locale::initialize(&crate::locale::preference_path());
    let display = gdk::Display::default().unwrap();
    crate::explorer_icons::install(&display);
    mosaic_design::install(&app);
    let css = gtk::CssProvider::new();
    css.load_from_string(concat!(
        include_str!("../../explorer-light.css"),
        "\n",
        include_str!("../../style.css"),
        "\n",
        include_str!("../../explorer-sidebar.css"),
        "\n",
        include_str!("../../explorer-content.css")
    ));
    gtk::style_context_add_provider_for_display(
        &display,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    let (b, window) = Browser::new(&app);
    let tab = b.add_tab(gio::File::for_path(home.join("Pictures")));
    tab.command(tab::Command::Refresh);
    window.set_default_size(1100, 680);
    window.present();
    spin(550);
    let root = window.upcast_ref::<gtk::Widget>();
    let sc = tree(root)
        .into_iter()
        .find(|w| w.has_css_class("files-sidebar") && w.is_mapped())
        .and_downcast::<gtk::ScrolledWindow>()
        .expect("mapped sidebar");
    let paned = sc
        .ancestor(gtk::Paned::static_type())
        .and_downcast::<gtk::Paned>()
        .unwrap();
    paned.set_position(266);
    spin(200);
    let measured = window.surface().unwrap().scale();
    assert!(
        (scale - measured).abs() < 0.01,
        "requested {scale}, actual GDK {measured}; this compositor scale is not validated"
    );
    let mut left = None;
    for name in [
        "Изображения",
        "Загрузки",
        "Корзина",
        "Этот компьютер",
        "Файловая система",
    ] {
        let (label, image, button, entry) = row(sc.upcast_ref(), tr(name));
        let ib = image
            .compute_bounds(sc.upcast_ref::<gtk::Widget>())
            .unwrap();
        let lb = label
            .compute_bounds(sc.upcast_ref::<gtk::Widget>())
            .unwrap();
        assert_eq!(image.pixel_size(), expected);
        assert_eq!(ib.width().round() as i32, expected, "{name}");
        if expected == 22 {
            assert_eq!(ib.height().round() as i32, 22);
            assert!(entry.height() >= 34, "{name} height={}", entry.height());
            assert!(
                (lb.x() - ib.x() - ib.width() - 8.0).abs() < 1.1,
                "{name}: spacing"
            );
            let x = left.get_or_insert(lb.x());
            let indent = if name == "Файловая система" {
                8.0
            } else {
                0.0
            };
            assert!(
                (lb.x() - *x - indent).abs() < 1.1,
                "{name} icon/text alignment {lb:?} {x}"
            );
            if name == "Этот компьютер" {
                assert!(!label.layout().is_ellipsized());
                assert!(
                    button.tooltip_text().is_none(),
                    "fitting name must not carry unconditional tooltip markup"
                );
                let arrow = entry
                    .first_child()
                    .and_downcast::<gtk::ToggleButton>()
                    .unwrap();
                assert!(arrow.is_active());
                assert!((16..=20).contains(&arrow.width()));
            }
        }
        println!(
            "GTK sidebar {name}: row={} icon={}x{} label-x={} scale={}",
            entry.height(),
            ib.width(),
            ib.height(),
            lb.x(),
            measured
        );
    }
    shot("wide");
    paned.set_position(128);
    spin(200);
    assert!(
        sc.width() >= 110 && sc.width() < 180,
        "narrow sidebar {}",
        sc.width()
    );
    let long = tree(sc.upcast_ref())
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Label>().ok())
        .find(|l| {
            l.is_mapped()
                && l.layout().is_ellipsized()
                && l.ancestor(gtk::Button::static_type())
                    .is_some_and(|b| b.has_css_class("files-place-button"))
        })
        .expect("clipped name");
    let button = long
        .ancestor(gtk::Button::static_type())
        .and_downcast::<gtk::Button>()
        .unwrap();
    assert!(button.has_tooltip());
    assert!(button.grab_focus());
    assert!(
        sc.hadjustment().upper() - sc.hadjustment().page_size() < 1.0,
        "horizontal scrolling"
    );
    spin(100);
    shot("narrow");
    lower_edge_hover_and_click(&b, &tab, &window, &sc, &paned, &home, expected);
    window.close();
    spin(50);
}
