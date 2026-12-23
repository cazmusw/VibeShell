use super::*;
#[test]
fn rejects_options_paths_templates_and_non_service_units() {
    for name in [
        "-bad.service",
        "../bad.service",
        "x/y.service",
        "a.service\n",
        "x.timer",
        "foo@.service",
    ] {
        assert!(!valid_service(name), "{name:?}");
    }
    assert!(valid_service("dbus-broker.service"));
    assert!(valid_service("worker@42.service"));
}
#[test]
fn desktop_override_changes_only_main_group() {
    let source = "[Desktop Entry]\nName=Demo\nExec=demo\nHidden=false\n[Desktop Action Open]\nHidden=false\n";
    let out = desktop_override(source, false).unwrap();
    assert!(out.contains("Exec=demo\nHidden=true\n[Desktop Action Open]\nHidden=false"));
    assert!(desktop_override("[Other]\nName=no\n", true).is_err());
}
#[test]
fn parses_linux_service_state_without_truncating_description() {
    let s = parse_services("x.service loaded active running Multi word description\n")
        .pop()
        .unwrap();
    assert_eq!(
        (
            s.unit.as_str(),
            s.active.as_str(),
            s.sub.as_str(),
            s.description.as_str()
        ),
        ("x.service", "active", "running", "Multi word description")
    );
}
#[test]
fn masked_system_entry_remains_visible_and_can_be_reenabled_without_editing_system_file() {
    use std::fs;
    let root = std::env::temp_dir().join(format!("mosaic-xdg-catalog-{}", std::process::id()));
    let user = root.join("user");
    let system = root.join("system");
    fs::create_dir_all(&user).unwrap();
    fs::create_dir_all(&system).unwrap();
    let id = "demo.desktop";
    let original = "[Desktop Entry]\nType=Application\nName=Demo\nExec=demo\n";
    fs::write(system.join(id), original).unwrap();
    let dirs = vec![user.clone(), system.clone()];
    set_in(&dirs, id, false).unwrap();
    let e = desktops(&dirs).unwrap();
    assert_eq!(e.len(), 1);
    assert!(!e[0].enabled);
    assert_eq!(e[0].command, "demo");
    assert_eq!(fs::read_to_string(system.join(id)).unwrap(), original);
    set_in(&dirs, id, true).unwrap();
    assert!(desktops(&dirs).unwrap()[0].enabled);
    assert!(!user.join(id).exists());
    fs::write(user.join(id), "[Desktop Entry]\nHidden=true\n").unwrap();
    set_in(&dirs, id, true).unwrap();
    let e = desktops(&dirs).unwrap();
    assert_eq!(e[0].command, "demo");
    assert!(e[0].enabled);
    assert_eq!(fs::read_to_string(system.join(id)).unwrap(), original);
    for p in [user, system] {
        for f in fs::read_dir(&p).unwrap().flatten() {
            fs::remove_file(f.path()).unwrap()
        }
        fs::remove_dir(&p).unwrap()
    }
    fs::remove_dir(&root).unwrap();
}
