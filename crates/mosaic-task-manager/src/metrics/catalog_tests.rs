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
    fs::remove_dir_all(&root).unwrap();
}
#[test]
fn xdg_roundtrip_restores_declarative_links_and_user_files_without_copying_over_them() {
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };
    let root = std::env::temp_dir().join(format!("mosaic-xdg-restore-{}", std::process::id()));
    let user = root.join("user");
    let vendor = root.join("vendor");
    fs::create_dir_all(&user).unwrap();
    fs::create_dir_all(&vendor).unwrap();
    let source = "[Desktop Entry]\r\n# original formatting\r\nType=Application\r\nName=Kept name\r\nExec=task --flag\r\n";
    fs::write(vendor.join("declared"), source).unwrap();
    symlink("../vendor/declared", user.join("sym.desktop")).unwrap();
    fs::write(user.join("local.desktop"), source).unwrap();
    fs::set_permissions(
        user.join("local.desktop"),
        fs::Permissions::from_mode(0o640),
    )
    .unwrap();
    let dirs = vec![user.clone(), vendor.clone()];
    let result = (|| -> io::Result<()> {
        for id in ["sym.desktop", "local.desktop"] {
            set_in(&dirs, id, false)?;
            let rows = desktops(&dirs)?;
            let hidden = rows.iter().find(|r| r.id == id).unwrap();
            if hidden.enabled || hidden.name != "Kept name" {
                return Err(io::Error::other("Masked metadata lost"));
            }
            set_in(&dirs, id, true)?;
        }
        if fs::read_link(user.join("sym.desktop"))? != Path::new("../vendor/declared")
            || fs::read_to_string(user.join("local.desktop"))? != source
            || fs::metadata(user.join("local.desktop"))?
                .permissions()
                .mode()
                & 0o777
                != 0o640
            || fs::read_to_string(vendor.join("declared"))? != source
        {
            return Err(io::Error::other("Original identity, bytes or mode lost"));
        }
        Ok(())
    })();
    fs::remove_dir_all(&root).unwrap();
    result.unwrap();
}
#[test]
fn service_actions_route_only_to_the_chosen_manager_and_propagate_normal_auth_failures() {
    for (system, manager) in [(false, "--user"), (true, "--system")] {
        for (op, verb) in [
            (ServiceAction::Start, "start"),
            (ServiceAction::Stop, "stop"),
            (ServiceAction::Restart, "restart"),
            (ServiceAction::Enable, "enable"),
            (ServiceAction::Disable, "disable"),
        ] {
            let err = service_action_using(
                system,
                "mosaic-fixture.service",
                op,
                |bin, args, timeout| {
                    assert_eq!(bin, "systemctl");
                    assert_eq!(
                        args,
                        [manager, "--no-pager", verb, "--", "mosaic-fixture.service"]
                    );
                    assert!(timeout <= Duration::from_secs(60));
                    Err(io::Error::from(io::ErrorKind::PermissionDenied))
                },
            )
            .unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        }
        assert!(
            service_action_using(system, "--edit", ServiceAction::Stop, |_, _, _| panic!(
                "invalid unit dispatched"
            ))
            .is_err()
        );
    }
}
#[test]
fn read_only_declarative_hidden_entry_is_not_rewritten() {
    use std::{fs, os::unix::fs::symlink};
    let root =
        std::env::temp_dir().join(format!("mosaic-hidden-declarative-{}", std::process::id()));
    let user = root.join("user");
    fs::create_dir_all(&user).unwrap();
    let target = root.join("disabled");
    let original = "[Desktop Entry]\nHidden=true\nExec=fixture\n";
    fs::write(&target, original).unwrap();
    symlink("../disabled", user.join("hidden.desktop")).unwrap();
    let err = set_in(std::slice::from_ref(&user), "hidden.desktop", true).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    assert_eq!(
        fs::read_link(user.join("hidden.desktop")).unwrap(),
        Path::new("../disabled")
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), original);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn interrupted_user_mask_stage_recovers_without_overwriting_an_original() {
    let root = std::env::temp_dir().join(format!("mosaic-xdg-mask-stage-{}", std::process::id()));
    let user = root.join("user");
    let saved = user.join(".mosaic-originals");
    use std::os::unix::fs::DirBuilderExt;
    fs::create_dir_all(&user).unwrap();
    fs::DirBuilder::new().mode(0o700).create(&saved).unwrap();
    let id = "owned.desktop";
    let plain = "[Desktop Entry]\nName=Kept\nExec=fixture\n";
    fs::write(user.join(id), plain).unwrap();
    fs::write(saved.join(id), startup_restore::MASK).unwrap();
    let dirs = std::slice::from_ref(&user);
    let result = (|| -> io::Result<()> {
        set_in(dirs, id, false)?;
        assert_eq!(fs::read_to_string(saved.join(id))?, plain);
        set_in(dirs, id, true)?;
        assert_eq!(fs::read_to_string(user.join(id))?, plain);
        fs::write(saved.join(id), "unrelated recovery")?;
        assert!(set_in(dirs, id, false).is_err());
        assert_eq!(fs::read_to_string(saved.join(id))?, "unrelated recovery");
        Ok(())
    })();
    fs::remove_dir_all(&root).unwrap();
    result.unwrap();
}

#[test]
fn existing_hidden_entry_retains_mode_and_windows_line_endings_when_enabled() {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!("mosaic-hidden-format-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let target = root.join("test.desktop");
    let old = "[Desktop Entry]\r\n# Keep me\r\nName=Fixture\r\nExec=fixture\r\nHidden=true\r\n[Desktop Action Open]\r\nHidden=false\r\n";
    fs::write(&target, old).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    let actual = set_in(std::slice::from_ref(&root), "test.desktop", true).map(|_| {
        (
            fs::read_to_string(&target).unwrap(),
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
        )
    });
    fs::remove_dir_all(&root).unwrap();
    let (actual, mode) = actual.unwrap();
    assert_eq!(mode, 0o640);
    assert_eq!(actual, old.replace("Hidden=true", "Hidden=false"));
}
#[test]
fn concurrent_new_entry_is_not_lost_by_enabling_either_kind_of_mask() {
    let root = std::env::temp_dir().join(format!("mosaic-xdg-race-{}", std::process::id()));
    let user = root.join("user");
    let vendor = root.join("vendor");
    fs::create_dir_all(&user).unwrap();
    fs::create_dir_all(&vendor).unwrap();
    let id = "test.desktop";
    let target = user.join(id);
    fs::write(vendor.join(id), "[Desktop Entry]\nExec=fixture\n").unwrap();
    let dirs = [user.clone(), vendor];
    let edited = "[Desktop Entry]\r\nName=External update\r\nExec=other\r\nHidden=true\r\n";
    for (n, old) in [
        MANAGED_MASK,
        "[Desktop Entry]\nExec=fixture\nHidden=true\n",
        "[Desktop Entry]\nExec=fixture\n",
    ]
    .into_iter()
    .enumerate()
    {
        fs::write(&target, old).unwrap();
        let external = root.join(format!("external-{n}"));
        fs::write(&external, edited).unwrap();
        let res = set_in_with(&dirs, id, n < 2, || {
            fs::rename(&external, &target).unwrap();
        });
        assert!(res.is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), edited);
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn concurrent_restore_retains_the_exact_saved_original_and_external_visible_entry() {
    let root = std::env::temp_dir().join(format!("mosaic-xdg-restore-race-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let target = root.join("test.desktop");
    let original = "[Desktop Entry]\nExec=original\n";
    let foreign = "[Desktop Entry]\nExec=external\nHidden=true\n";
    fs::write(&target, original).unwrap();
    let paths = std::slice::from_ref(&root);
    set_in(paths, "test.desktop", false).unwrap();
    let edit = root.join("foreign");
    fs::write(&edit, foreign).unwrap();
    let error = set_in_with(paths, "test.desktop", true, || {
        fs::rename(&edit, &target).unwrap()
    })
    .unwrap_err();
    let visible = fs::read_to_string(&target).unwrap();
    let saved = fs::read_to_string(root.join(".mosaic-originals/test.desktop"));
    fs::remove_dir_all(&root).unwrap();
    assert_eq!(visible, foreign, "{error}");
    assert_eq!(saved.unwrap(), original);
}
#[test]
fn an_interrupted_prepublication_temp_never_becomes_a_false_original_slot() {
    let root = std::env::temp_dir().join(format!("mosaic-xdg-short-write-{}", std::process::id()));
    let private = root.join(".mosaic-originals");
    use std::os::unix::fs::DirBuilderExt;
    fs::create_dir_all(&root).unwrap();
    fs::DirBuilder::new().mode(0o700).create(&private).unwrap();
    let id = "test.desktop";
    let text = "[Desktop Entry]\nExec=fixture\n";
    fs::write(root.join(id), text).unwrap();
    let old_temp = private.join(".entry-interrupted");
    fs::write(&old_temp, "[Desktop").unwrap();
    let paths = std::slice::from_ref(&root);
    set_in(paths, id, false).unwrap();
    assert_eq!(fs::read_to_string(private.join(id)).unwrap(), text);
    set_in(paths, id, true).unwrap();
    assert_eq!(fs::read_to_string(root.join(id)).unwrap(), text);
    assert_eq!(fs::read_to_string(old_temp).unwrap(), "[Desktop");
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn a_replacement_with_identical_bytes_or_mode_only_edit_is_still_a_conflict() {
    use std::os::unix::fs::PermissionsExt;
    let root =
        std::env::temp_dir().join(format!("mosaic-xdg-identity-race-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    let target = root.join("test.desktop");
    let paths = std::slice::from_ref(&root);
    let old = "[Desktop Entry]\nExec=fixture\nHidden=true\n";
    fs::write(&target, old).unwrap();
    let other = root.join("replaced");
    fs::write(&other, old).unwrap();
    use std::os::unix::fs::MetadataExt;
    let inode = fs::metadata(&other).unwrap().ino();
    let res = set_in_with(paths, "test.desktop", true, || {
        fs::rename(&other, &target).unwrap()
    });
    assert!(res.is_err());
    assert_eq!(fs::metadata(&target).unwrap().ino(), inode);
    assert_eq!(fs::read_to_string(&target).unwrap(), old);
    fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
    let res = set_in_with(paths, "test.desktop", true, || {
        fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap()
    });
    assert!(res.is_err());
    assert_eq!(fs::metadata(&target).unwrap().mode() & 0o777, 0o640);
    assert_eq!(fs::read_to_string(&target).unwrap(), old);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn enabling_an_old_minimal_mask_keeps_local_annotations_and_metadata() {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!("mosaic-xdg-oldmask-{}", std::process::id()));
    let user = root.join("user");
    let vendor = root.join("vendor");
    fs::create_dir_all(&user).unwrap();
    fs::create_dir_all(&vendor).unwrap();
    let id = "test.desktop";
    let target = user.join(id);
    let local = "[Desktop Entry]\r\n# User note\r\nName=Local name\r\nHidden=true\r\n";
    fs::write(&target, local).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    fs::write(
        vendor.join(id),
        "[Desktop Entry]\nType=Application\nName=Vendor\nExec=fixture\nTryExec=fixture\n",
    )
    .unwrap();
    set_in(&[user, vendor], id, true).unwrap();
    let result = fs::read_to_string(&target).unwrap();
    let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
    fs::remove_dir_all(root).unwrap();
    assert_eq!(mode, 0o640);
    assert!(result.starts_with(&local.replace("Hidden=true", "Hidden=false")));
    assert!(result.contains("Exec=fixture\r\nTryExec=fixture\r\n"));
    assert!(!result.contains("Name=Vendor"));
}
#[test]
fn service_columns_join_only_explicit_same_manager_ids_and_preserve_absence() {
    let list = "x.service loaded active running Multi word description\ny.service loaded inactive dead Dormant\na.service loaded active running Independent";
    let files = "x.service enabled enabled\ny.service static -\nz.service disabled -\n--bad.service enabled enabled";
    let props = "MainPID=321\nId=x.service\n\nId=y.service\nMainPID=0\n\nId=other.service\nMainPID=44\n\nId=z.service\nMainPID=23\n";
    let rows = service_rows(list, Some(files), Some(props));
    let get = |id: &str| rows.iter().find(|r| r.unit == id).unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(
        (
            get("x.service").main_pid,
            get("x.service").file_state.as_deref()
        ),
        (Some(321), Some("enabled"))
    );
    assert_eq!(
        (get("z.service").main_pid, get("z.service").sub.as_str()),
        (None, "")
    );
    assert_eq!(
        (
            get("y.service").main_pid,
            get("y.service").file_state.as_deref()
        ),
        (None, Some("static"))
    );
    assert_eq!(get("a.service").file_state, None);
    assert!(
        service_rows(list, None, None)
            .iter()
            .all(|r| r.main_pid.is_none() && r.file_state.is_none())
    );
}
