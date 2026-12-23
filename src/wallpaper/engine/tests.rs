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
