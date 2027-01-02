use mosaic_updater_core::evaluate;
use serde_json::{json, Value};

#[test]
fn compares_versions_in_nix_order_without_fixed_width_integers() {
    let enormous = "9".repeat(180);
    let req = json!({"op":"legacy_versions","paths":[
        "no-version","hash-колонки-1.09-dev","hash-колонки-1.9","hash-колонки-1.10-out",
        "hash-ge-proton-GE-Proton10-98-steamcompattool","hash-ge-proton-GE-Proton10-102-steamcompattool",
        "hash-Z-00042-bin","hash-Z-42",format!("hash-long-{}-dev",enormous), "hash-long-123456789012345678901234567890"]});
    assert_eq!(
        evaluate(req).unwrap(),
        json!([
            ["колонки", "1.10"],
            ["ge-proton", "GE-Proton10-102"],
            ["Z", "00042"],
            ["long", enormous]
        ])
    );
}

fn item(
    name: &str,
    title: &str,
    installed: &str,
    configured: &str,
    source: &str,
    details: &str,
) -> Value {
    json!({"name":name,"title":title,"installed":installed,"configured":configured,"latest":"",
           "source":source,"update":false,"details":details,"check_error":""})
}

#[test]
fn maps_desktop_aliases_against_original_rows_in_order() {
    let req = json!({"op":"legacy_items","configured":[["z","Z","1","stable"],["foo","F","2","upstream"]],
        "installed":[["foo","9"],["xz","3"]],
        "desktops":[["idA","Плеер, A","foo","xz","ignored"],["idB","B","","foo","10"],
                    ["ext","Внешний","","missing","1.2"],["z","Без версии","","",""] ]});
    assert_eq!(
        evaluate(req).unwrap(),
        json!([
            ["z", item("z", "Без версии", "", "1", "stable", "")],
            ["foo", item("foo", "F", "9", "2", "upstream", "")],
            ["xz", item("xz", "xz", "3", "", "", "")],
            [
                "desktop:idA",
                item("foo", "Плеер, A", "9", "2", "upstream", "")
            ],
            ["desktop:idB", item("foo", "B", "9", "2", "upstream", "")],
            [
                "ext",
                item("ext", "Внешний", "1.2", "", "", "Внешний ярлык")
            ]
        ])
    );
}

#[test]
fn collisions_replace_in_place_and_never_resolve_an_earlier_external_entry() {
    let req = json!({"op":"legacy_items","configured":[["desktop:a","Existing","v","stable"],["foo","Foo","1","source"]],
        "installed":[],"desktops":[["a","First","foo","","1"],["a","Second","foo","","2"],
                                   ["new","External","","","x"],["other","No synthetic alias","new","","y"]]});
    let result = evaluate(req).unwrap();
    assert_eq!(
        result
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p[0].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["desktop:a", "foo", "new", "other"]
    );
    assert_eq!(result[0][1], item("foo", "Second", "2", "1", "source", ""));
    assert_eq!(result[3][1]["name"], "other");
}

#[test]
fn refuses_malformed_rows_and_extraneous_key() {
    for req in [
        json!({"op":"legacy_versions","paths":[false]}),
        json!({"op":"legacy_versions","paths":[],"shell":"unknown"}),
        json!({"op":"legacy_items","configured":[],"installed":[],"desktops":[["short"]]}),
        json!({"op":"legacy_items","configured":[["a","t",42,"s"]],"installed":[],"desktops":[]}),
    ] {
        assert!(evaluate(req).is_err());
    }
}

#[test]
fn rejects_amplifying_one_long_record_across_many_desktops() {
    // Small input, but copying its configured version into every output would exceed 32 MiB.
    let desktops: Vec<_> = (0..257)
        .map(|i| json!([format!("app-{i}"), "Title", "pkg", "", ""]))
        .collect();
    let req = json!({"op":"legacy_items","installed":[],"desktops":desktops,
                   "configured":[["pkg","Package","x".repeat(131_072),"stable"]]});
    assert_eq!(evaluate(req).unwrap_err(), "inventory result exceeds limit");
}
