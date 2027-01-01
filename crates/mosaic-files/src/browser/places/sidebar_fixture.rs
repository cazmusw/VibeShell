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
        .args(["-o", "HEADLESS-1"])
        .arg(&path)
        .status()
        .unwrap();
    assert!(result.success());
    path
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
    hover(x, y, &button);
    let wide_before = shot("edge-wide-hover-short");
    spin(750);
    let wide_after = shot("edge-wide-hover");
    if expected == 22 {
        let before = image::open(wide_before).unwrap().to_rgba8();
        let after = image::open(wide_after).unwrap().to_rgba8();
        // A fitting This PC label needs no overlay anywhere on its lower-edge
        // area. Compare just the sidebar's lower quarter, not changing content.
        let x1 = (before.width() as f64 * 266. / 1280.).floor() as u32;
        let y0 = before.height() * 3 / 4;
        for yy in y0..before.height() {
            for xx in 0..x1 {
                assert_eq!(
                    before.get_pixel(xx, yy),
                    after.get_pixel(xx, yy),
                    "redundant lower-edge tooltip at {xx},{yy}"
                );
            }
        }
    }
    paned.set_position(128);
    spin(200);
    let (label, button, bounds, dx, dy, x, y) = locate();
    if expected == 22 {
        assert!(label.layout().is_ellipsized());
    }
    hover(x, y, &button);
    let before = shot("edge-hover-short");
    spin(750);
    let after = shot("edge-hover-tooltip");
    if expected == 22 {
        let before = image::open(before).unwrap().to_rgba8();
        let after = image::open(after).unwrap().to_rgba8();
        assert_eq!(before.dimensions(), after.dimensions());
        let sx = before.width() as f64 / 1280.;
        let sy = before.height() as f64 / 800.;
        // The entire location row must remain unobscured, even with an active
        // tooltip next to it. Ignore two physical pixels at outer boundaries.
        let x0 = ((f64::from(bounds.x()) - dx) * sx).ceil() as u32 + 2;
        let y0 = ((f64::from(bounds.y()) - dy) * sy).ceil() as u32 + 2;
        let x1 = ((f64::from(bounds.x() + bounds.width()) - dx) * sx).floor() as u32 - 2;
        let y1 = ((f64::from(bounds.y() + bounds.height()) - dy) * sy).floor() as u32 - 2;
        let mut row_changed = 0;
        for yy in y0..y1 {
            for xx in x0..x1 {
                if before.get_pixel(xx, yy) != after.get_pixel(xx, yy) {
                    row_changed += 1
                }
            }
        }
        assert!(
            row_changed == 0,
            "tooltip covers or changes {row_changed} pixels of its target row"
        );
        assert!(
            before.pixels().zip(after.pixels()).any(|(a, b)| a != b),
            "no native tooltip frame change detected"
        );
    }
    // The active tooltip cannot intercept the real mouse click.
    send("button 272 1");
    spin(30);
    send("button 272 0");
    spin(250);
    let opened = matches!(tab.virtual_page(), Some(Page::Computer));
    if expected == 22 {
        assert!(opened, "lower-edge tooltip intercepted click");
    }
    println!("GTK sidebar edge hover: real pointer at {x},{y}, clicked This PC, opened={opened}");
    writeln!(writer, "quit").unwrap();
    writer.flush().unwrap();
    drop(writer);
    assert!(pointer.wait().unwrap().success());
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
