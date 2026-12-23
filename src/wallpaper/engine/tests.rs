use super::{
    library::{Index, inspect, scan},
    workshop::{self, Details},
};
use std::{fs, os::unix::fs::symlink};
#[test]
fn library_preserves_files_and_rejects_bad_state() {
    let temp = tempfile::tempdir().unwrap();
    let cfg = temp.path().join("settings/index.json");
    let file = temp.path().join("static.png");
    fs::write(&file, b"local-fixture").unwrap();
    assert!(inspect(&file, None).unwrap().project.is_ok());
    Index::update(&cfg, |s| {
        s.imports.insert(file.clone());
        s.favorites.insert(file.clone());
        s.record_selection(file.clone());
        Ok(())
    })
    .unwrap();
    let s = Index::load(&cfg).unwrap();
    assert!(s.favorites.contains(&file));
    assert_eq!(s.recent.as_slice(), std::slice::from_ref(&file));
    Index::update(&cfg, |s| {
        s.imports.remove(&file);
        Ok(())
    })
    .unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"local-fixture");
    fs::write(&cfg, b"invalid json").unwrap();
    assert!(Index::update(&cfg, |_| Ok(())).is_err());
    assert_eq!(fs::read(&cfg).unwrap(), b"invalid json");
    let link = temp.path().join("alias.png");
    symlink(&file, &link).unwrap();
    assert!(inspect(&link, None).is_err());
}
#[test]
fn workshop_manifest_is_not_ownership_or_safe_executable() {
    let d = tempfile::tempdir().unwrap();
    let lib = d.path().join("steamapps");
    let p = lib.join("workshop/content/431960/4001");
    fs::create_dir_all(&p).unwrap();
    fs::write(
        p.join("project.json"),
        r#"{"title":"Unsupported","type":"application","file":"x.exe","tags":["landscape"]}"#,
    )
    .unwrap();
    let (entries, observed) = scan(std::slice::from_ref(&lib), &Index::default());
    assert_eq!(observed.libraries, 1);
    assert!(!observed.installation);
    assert!(observed.installed.contains(&4001));
    assert_eq!(entries.len(), 1);
    assert!(entries[0].project.is_err());
    assert_eq!(entries[0].tags, ["landscape"]);
}
#[test]
fn public_workshop_filters_real_identifier_and_app() {
    assert_eq!(
        workshop::item_id(" https://steamcommunity.com/sharedfiles/filedetails/?id=73&x=a "),
        Some(73)
    );
    assert_eq!(
        workshop::item_id("https://example.org/sharedfiles/filedetails/?id=73"),
        None
    );
    assert_eq!(workshop::item_id("0"), None);
    assert!(workshop::browse_url("a & β", true).ends_with("a%20%26%20%CE%B2"));
    let answer = |consumer, id, title| {
        serde_json::to_vec(&serde_json::json!({"response":{"publishedfiledetails":[{"result":1,"publishedfileid":id,"consumer_app_id":consumer,"title":title,"file_size":"456","subscriptions":19,"tags":[{"tag":"Video"}]}]}})).unwrap()
    };
    let item = Details::from_response(73, &answer(431960, "73", "Sky")).unwrap();
    assert_eq!(item.bytes, Some(456));
    assert_eq!(item.tags, ["Video"]);
    assert_eq!(item.subscriptions, Some(19));
    assert!(Details::from_response(73, &answer(12, "73", "Sky")).is_err());
    assert!(Details::from_response(73, &answer(431960, "74", "Sky")).is_err());
}
#[test]
fn collection_filters_duplicates_and_rejects_different_response() {
    let json=br#"{"response":{"collectiondetails":[{"result":1,"publishedfileid":"451","children":[{"publishedfileid":"8"},{"publishedfileid":"8"},{"publishedfileid":"9"},{"publishedfileid":"0"}]}]}}"#;
    assert_eq!(workshop::collection_ids(451, json).unwrap(), [8, 9]);
    assert!(workshop::collection_ids(9, json).is_err());
}

#[test]
fn remote_thumbnail_requests_are_strictly_limited_to_valve_image_hosts() {
    assert!(workshop::is_poster_url(
        "https://images.steamusercontent.com/ugc/123/object/"
    ));
    for u in [
        "https://images.steamusercontent.com.example/ugc/1",
        "https://images.steamusercontent.com@127.0.0.1/ugc/1",
        "http://images.steamusercontent.com/ugc/1",
        "file:///home/wallpaper.png",
    ] {
        assert!(!workshop::is_poster_url(u));
    }
}
#[test]
#[ignore = "opt-in public Valve network smoke; neither credentials nor wallpaper downloads"]
fn public_example_and_collection() {
    let d = workshop::lookup(900945540).unwrap();
    assert_eq!(d.title, "Waterfall");
    assert_eq!(d.id, 900945540);
    assert!(d.bytes.is_some());
    assert!(d.preview.is_some());
    if let Some(selected) = std::env::var("MOSAIC_TEST_SELECTED_PUBLIC_ID")
        .ok()
        .and_then(|s| workshop::item_id(&s))
    {
        let picked = workshop::lookup(selected).unwrap();
        assert_eq!(picked.id, selected);
        println!(
            "Returned item is a verified Wallpaper Engine publication: {} / {}",
            picked.id, picked.title
        );
    }
    let (items, total) = workshop::collection(1753112025, 0).unwrap();
    assert!(total > workshop::PAGE_SIZE);
    assert!(!items.is_empty() && items.len() <= workshop::PAGE_SIZE);
    println!(
        "Verified {} ({} bytes), {} public collection members, {} readable app 431960 items on page one",
        d.title,
        d.bytes.unwrap(),
        total,
        items.len()
    );
}
#[test]
fn original_clock_preserves_labels_order_bool_color_and_combo_values() {
    use super::properties as p;
    let m = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/minimalist-clock/project.json");
    let s = p::schema(&m, "en-us").unwrap();
    let mut values = s.defaults();
    assert_eq!(values["hourformat"], "24");
    assert_eq!(s.fields[0].key, "schemecolor");
    values.insert("hourformat".into(), "12".into());
    let got = s.checked(&m, &values).unwrap();
    assert_eq!(
        p::preset_values(&p::preset_text(&got).unwrap(), &s, &m).unwrap(),
        got
    );
    values.insert("hourformat".into(), "48".into());
    assert!(s.checked(&m, &values).is_err());
}
#[test]
fn only_safe_types_and_paths_reach_scene_and_preset() {
    use super::properties as p;
    use serde_json::json;
    let temp = tempfile::tempdir().unwrap();
    let m = temp.path().join("project.json");
    let conf = temp.path().join("settings/props");
    let json = json!({"general":{"properties":{"enabled":{"type":"bool","value":true,"text":"user_en","order":1},"amount":{"type":"slider","value":1,"min":0,"max":3,"step":0.5,"order":2,"condition":"enabled.value == true"},"img":{"type":"file","value":""},"cmd":{"type":"usershortcut","value":"ignored"}},"localization":{"ru-ru":{"user_en":"Показывать"}}}});
    fs::write(&m, json.to_string()).unwrap();
    let schema = p::schema(&m, "ru-RU").unwrap();
    assert_eq!(schema.fields[0].label, "Показывать");
    let mut values = schema.defaults();
    assert!(!values.contains_key("cmd"));
    assert_eq!(
        p::visible("enabled.value && amount.value >= 1", &values),
        Some(true)
    );
    assert_eq!(p::visible("window.anything()", &values), None);
    values.insert("amount".into(), json!(1.5));
    p::save(&conf, &m, &values).unwrap();
    let stored = fs::read_to_string(&conf).unwrap();
    assert!(stored.contains("1.5"));
    assert!(!stored.contains("Показывать"));
    values.insert("amount".into(), json!(1.25));
    assert!(p::save(&conf, &m, &values).is_err());
    assert_eq!(stored, fs::read_to_string(&conf).unwrap());
    values.insert("amount".into(), json!(1.0));
    values.insert("img".into(), json!("../private.png"));
    assert!(schema.checked(&m, &values).is_err());
    values.insert("img".into(), json!("media.png"));
    fs::write(temp.path().join("media.png"), b"fixture").unwrap();
    assert!(schema.checked(&m, &values).is_ok());
}
#[test]
fn inventories_report_steam_revisions_not_transfer_or_entitlement() {
    let raw = r#""AppWorkshop"
{
    "appid" "431960"
    "WorkshopItemsInstalled"
    {
        "78"
        {
            "manifest" "13"
            "size" "1024"
        }
    }
    "WorkshopItemDetails"
    {
        "78"
        {
            "manifest" "14"
        }
    }
}"#;
    let map = super::inventory::parse(raw).unwrap();
    assert_eq!(map[&78].installed_bytes, Some(1024));
    assert!(map[&78].update_known());
    assert!(super::inventory::parse(&raw.replace("431960", "1234")).is_none());
    assert!(super::inventory::parse(raw.trim_end_matches('}')).is_none());
}
#[test]
fn managed_transfers_use_real_bytes_and_never_delete_an_import_source() {
    use super::transfers::{Progress, copy_local, remove_copy};
    use std::sync::atomic::Ordering;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("managed");
    let index = temp.path().join("cfg/index.json");
    let src = temp.path().join("original.png");
    let content = vec![42u8; 800_123];
    fs::write(&src, &content).unwrap();
    let p = Progress::default();
    let dest = copy_local(&src, &root, &index, &p).unwrap();
    assert_eq!(p.bytes.load(Ordering::Relaxed), 800_123);
    assert_eq!(fs::read(&dest).unwrap(), content);
    let list = Index::load(&index).unwrap();
    assert!(list.imports.contains(&dest) && list.managed.contains(&dest));
    assert!(remove_copy(&root, &index, &src).is_err());
    remove_copy(&root, &index, &dest).unwrap();
    assert!(!dest.exists());
    assert_eq!(fs::read(&src).unwrap(), content);
    let p = Progress::default();
    p.cancel();
    assert_eq!(
        copy_local(&src, &root, &index, &p).unwrap_err().kind(),
        std::io::ErrorKind::Interrupted
    );
    assert!(Index::load(&index).unwrap().managed.is_empty());
}
