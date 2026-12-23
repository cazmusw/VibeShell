use super::*;
#[test]
fn resolves_nearest_unit_not_parent_user_manager_or_foreign_session() {
    let own = "/user.slice/user-1000.slice/user@1000.service/app.slice/editor.service/worker";
    assert_eq!(
        parse_service(own, 1000),
        Some(ServiceRef {
            system: false,
            unit: "editor.service".into()
        })
    );
    assert_eq!(parse_service(own, 1001), None);
    assert_eq!(
        parse_service("/user.slice/user-1000.slice/session-3.scope", 1000),
        None
    );
    assert_eq!(
        parse_service(
            "/user.slice/user-1000.slice/user@1000.service/app.slice/app-x.scope",
            1000
        ),
        None
    );
    assert_eq!(
        parse_service("/system.slice/dbus.service", 1000),
        Some(ServiceRef {
            system: true,
            unit: "dbus.service".into()
        })
    );
    assert_eq!(
        parse_service("/system.slice/container.scope/dbus.service", 1000),
        None
    );
    assert_eq!(
        parse_service("/system.slice/foo.service/worker.scope", 1000),
        None
    );
}
#[test]
fn match_is_a_component_not_a_prefix() {
    assert!(contains_group("/a/b.service", "/a/b.service/sub"));
    assert!(!contains_group("/a/b.service", "/a/b.service.old/sub"));
    assert!(!contains_group("/", "/wild"));
    assert!(!contains_group("", "/wild"));
}
