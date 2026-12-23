//! Opt-in smoke test. Never run against a user's desktop or library.
use super::*;
use std::time::{Duration, Instant};
fn wait(check: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(8);
    loop {
        let c = glib::MainContext::default();
        for _ in 0..50 {
            if !c.iteration(false) {
                break;
            }
        }
        if check() {
            return;
        }
        assert!(Instant::now() < end, "GTK state did not settle");
        std::thread::sleep(Duration::from_millis(12));
    }
}
fn child<W: glib::object::IsA<gtk::Widget> + glib::types::StaticType + Clone>(
    root: &gtk::Widget,
    ok: &impl Fn(&W) -> bool,
) -> Option<W> {
    if let Some(obj) = root.downcast_ref::<W>()
        && ok(obj)
    {
        return Some(obj.clone());
    }
    let mut node = root.first_child();
    while let Some(n) = node {
        if let Some(hit) = child(&n, ok) {
            return Some(hit);
        }
        node = n.next_sibling();
    }
    None
}
#[test]
#[ignore = "requires an explicitly isolated synthetic Wayland/XDG/D-Bus environment"]
fn actual_editor_selector_discovers_filters_and_selects() {
    let root = std::env::var_os("MOSAIC_TEST_LIBRARY_ROOT")
        .map(PathBuf::from)
        .expect("private fixture directory required")
        .canonicalize()
        .unwrap();
    assert!(root.starts_with("/tmp"));
    for key in [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_RUNTIME_DIR",
    ] {
        assert!(
            PathBuf::from(std::env::var_os(key).unwrap())
                .canonicalize()
                .unwrap()
                .starts_with(&root),
            "private {key} required"
        );
    }
    assert!(
        std::env::var("DBUS_SESSION_BUS_ADDRESS")
            .unwrap()
            .contains(root.to_str().unwrap())
    );
    gtk::init().unwrap();
    let data = glib::user_data_dir().join("Steam/steamapps/workshop/content/431960/81001");
    std::fs::create_dir_all(&data).unwrap();
    let preview = data.join("sample.png");
    image::RgbaImage::from_pixel(100, 50, image::Rgba([22, 97, 128, 255]))
        .save(&preview)
        .unwrap();
    std::fs::write(
        data.join("project.json"),
        r#"{"title":"Synthetic Sky","type":"scene","preview":"sample.png","tags":["sky"]}"#,
    )
    .unwrap();
    let chosen = Rc::new(RefCell::new(None));
    let selected = chosen.clone();
    let parent = gtk::Window::builder().title("Synthetic editor").build();
    let layout = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let monitor = gtk::DropDown::from_strings(&["Synthetic output"]);
    let status = note("");
    let opener = button(&monitor, &status, move |p| {
        selected.replace(Some(p));
    });
    layout.append(&monitor);
    layout.append(&opener);
    layout.append(&status);
    parent.set_child(Some(&layout));
    parent.present();
    wait(|| parent.is_mapped());
    opener.emit_clicked();
    let mut found = None;
    for win in gtk::Window::list_toplevels() {
        if let Ok(w) = win.downcast::<gtk::Window>()
            && w != parent
        {
            found = Some(w);
            break;
        }
    }
    let lib = found.expect("selector opens from the real settings button");
    let w = lib.clone().upcast::<gtk::Widget>();
    let grid = child::<gtk::GridView>(&w, &|_| true).unwrap();
    let sel = grid.model().unwrap();
    wait(|| sel.n_items() == 1);
    let search = child::<gtk::SearchEntry>(&w, &|e| {
        e.placeholder_text().is_some_and(|s| s.contains("Workshop"))
    })
    .unwrap();
    search.set_text("not a match");
    wait(|| sel.n_items() == 0);
    search.set_text("sky");
    wait(|| sel.n_items() == 1);
    sel.select_item(0, true);
    let fav = child::<gtk::Button>(&w, &|b| {
        b.label().as_deref() == Some(t("В избранное", "Add to favorites"))
    })
    .unwrap();
    fav.emit_clicked();
    let index = glib::user_config_dir().join("mosaic-shell/wallpaper-library.json");
    wait(|| Index::load(&index).is_ok_and(|s| s.favorites.contains(&data.join("project.json"))));
    if std::env::var_os("MOSAIC_TEST_CAPTURE").is_some() {
        std::fs::write(root.join("gui-ready"), b"ready").unwrap();
        wait(|| root.join("captured").is_file());
    }
    if option_env!("MOSAIC_WALLPAPER_LIVE").is_some() {
        // Real selector -> live-project metadata -> GTK controls -> persistent per-output values.
        let web = data.parent().unwrap().join("81002");
        std::fs::create_dir_all(&web).unwrap();
        let m = web.join("project.json");
        std::fs::write(&m,r#"{"title":"Local Clock","type":"web","file":"clock.html","general":{"properties":{"enabled":{"type":"bool","text":"Display seconds","value":false}}}}"#).unwrap();
        std::fs::write(web.join("clock.html"), "<html><body>Fixture</body></html>").unwrap();
        let refresh = child::<gtk::Button>(&w, &|b| {
            b.label().as_deref() == Some(t("Обновить", "Refresh"))
        })
        .unwrap();
        refresh.emit_clicked();
        search.set_text("Local Clock");
        wait(|| {
            sel.n_items() == 1
                && sel
                    .item(0)
                    .and_downcast::<glib::BoxedAnyObject>()
                    .is_some_and(|o| o.borrow::<Entry>().title == "Local Clock")
        });
        sel.select_item(0, true);
        let props = child::<gtk::Button>(&w, &|b| {
            b.label().as_deref() == Some(t("Свойства проекта…", "Project properties…"))
        })
        .unwrap();
        assert!(props.is_sensitive());
        props.emit_clicked();
        let form = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|obj| obj.downcast::<gtk::Window>().ok())
            .find(|win| win.title().as_deref() == Some(t("Свойства проекта", "Project properties")))
            .expect("properties opens from actual selector");
        let fw = form.clone().upcast::<gtk::Widget>();
        let enabled =
            child::<gtk::CheckButton>(&fw, &|b| b.label().as_deref() == Some("Display seconds"))
                .unwrap();
        assert!(!enabled.is_active());
        enabled.set_active(true);
        let apply = child::<gtk::Button>(&fw, &|b| {
            b.label().as_deref() == Some(t("Применить свойства", "Apply properties"))
        })
        .unwrap();
        apply.emit_clicked();
        assert_eq!(
            super::super::engine::properties::effective_for(&m, Some("Synthetic output")).unwrap()
                ["enabled"],
            true
        );
        assert_eq!(
            super::super::engine::properties::effective(&m).unwrap()["enabled"],
            false
        );
        assert!(
            !super::super::live::web_trusted(&m),
            "inspecting/editing metadata must not grant script execution"
        );
        let copy = child::<gtk::Button>(&fw, &|b| {
            b.label().as_deref() == Some(t("Скопировать значения в", "Copy values to"))
        })
        .unwrap();
        copy.emit_clicked();
        assert_eq!(
            super::super::engine::properties::effective(&m).unwrap()["enabled"],
            true
        );
        form.close();
        search.set_text("sky");
        wait(|| {
            sel.n_items() == 1
                && sel
                    .item(0)
                    .and_downcast::<glib::BoxedAnyObject>()
                    .is_some_and(|o| o.borrow::<Entry>().title == "Synthetic Sky")
        });
        sel.select_item(0, true);
    }
    let choose = child::<gtk::Button>(&w, &|b| {
        b.label().as_deref() == Some(t("Выбрать только эскиз", "Select still preview only"))
    })
    .expect("scene action explicitly labeled as preview only");
    choose.emit_clicked();
    wait(|| chosen.borrow().is_some());
    assert_eq!(chosen.borrow().as_ref().unwrap().source, preview);
    assert_eq!(
        Index::load(&index).unwrap().recent,
        [data.join("project.json")]
    );
    parent.destroy();
}
