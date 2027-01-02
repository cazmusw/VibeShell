//! Pure form contracts. File-backed transaction and Nix effects are not part of this boundary.
#[path = "../src/forms.rs"]
mod forms;
use serde_json::{json, Value};

fn run(op: &str, req: Value) -> Value {
    forms::evaluate(op, &req).expect("well-formed form request")
}
fn ok(value: Value) -> Value {
    json!({"ok":true,"value":value})
}
#[test]
fn eight_recipe_schemas_produce_only_selected_data_fields() {
    let cases = [
        (
            "nixpkgs",
            json!({"source":" stable ", "group":" "}),
            json!({"source":"stable"}),
        ),
        (
            "appimage",
            json!({"release.version":"2","release.url":" u "}),
            json!({"release":{"version":"2","url":"u"}}),
        ),
        (
            "archive",
            json!({"release.buildNumber":"0032"}),
            json!({"release":{"buildNumber":"0032"}}),
        ),
        (
            "github",
            json!({"patch-version":" v2 ","patch-files":"a, b,,","repo":"owner/r"}),
            json!({"patches":{"v2":["a","b"]},"repo":"owner/r"}),
        ),
        (
            "fetchzip",
            json!({"archiveHash":"a","changelogTemplate":"url"}),
            json!({"archiveHash":"a","changelogTemplate":"url"}),
        ),
        (
            "tarball",
            json!({"replace.to":" new ","replace.from":" old "}),
            json!({"replace":{"to":"new","from":"old"}}),
        ),
        (
            "sourceOverride",
            json!({"release.src.hash":"h","arguments":"codex = null","release.src.url":"u"}),
            json!({"release":{"src":{"hash":"h","url":"u"}},"arguments":{"codex":null}}),
        ),
        (
            "binaryRecipe",
            json!({"builderSource":"stable","recipe":"rec","release.hash":"h"}),
            json!({"builderSource":"stable","recipe":"rec","release":{"hash":"h"}}),
        ),
    ];
    for (kind, raw, result) in cases {
        assert_eq!(
            run("typed_values", json!({"recipe_kind":kind,"raw":raw})),
            ok(result),
            "{kind}"
        );
    }
}
#[test]
fn integers_are_exact_and_lists_trimmed_without_changing_unicode_names() {
    let huge = "12345678901234567890123456789012345678901234567890123";
    let r = run(
        "typed_values",
        json!({"recipe_kind":"nixpkgs","raw":{"order":format!("+00{huge}"),"priority":" -0_1 ","requires":" а,  β ,, ","mimeTypes":"x/y,z/b"}}),
    );
    assert_eq!(r["value"]["order"].to_string(), huge);
    assert_eq!(r["value"]["priority"], -1);
    assert_eq!(r["value"]["requires"], json!(["а", "β"]));
    assert_eq!(r["value"]["mimeTypes"], json!(["x/y", "z/b"]));
}
#[test]
fn malformed_numbers_and_unsupported_fields_return_coded_validation_errors() {
    for s in ["1.0", "nan", "7e12", "", "+_3", "1__2", "3_", "--1"] {
        if s.is_empty() {
            continue;
        } // empty UI entry is deliberately omitted
        assert_eq!(
            run(
                "typed_values",
                json!({"recipe_kind":"archive","raw":{"order":s}})
            ),
            json!({"ok":false,"code":"integer","field":"order"})
        );
    }
    for (kind, raw, code) in [
        ("made-up", json!({}), "schema"),
        ("archive", json!({"recipe":"r"}), "schema"),
        ("github", json!({"patch-files":"a"}), "patch_pair"),
        ("github", json!({"patch-version":"v"}), "patch_pair"),
        (
            "sourceOverride",
            json!({"arguments":"codex = 3"}),
            "arguments",
        ),
    ] {
        assert_eq!(
            run("typed_values", json!({"recipe_kind":kind,"raw":raw})),
            json!({"ok":false,"code":code})
        );
    }
}
#[test]
fn field_values_cover_paths_lists_patches_arguments_and_missing_values() {
    let rec = json!({"release":{"src":{"url":"ü"}},"group":"graphics","order":12,"requires":["ab","в"],"arguments":{"codex":null},"patches":{"v1":["a","b"]}});
    for (path, want) in [
        ("release.src.url", "ü"),
        ("order", "12"),
        ("requires", "ab, в"),
        ("arguments", "codex = null"),
        ("patch-version", "v1"),
        ("patch-files", "a, b"),
        ("group.x", ""),
        ("unknown", ""),
    ] {
        assert_eq!(
            run("field_value", json!({"record":rec,"path":path})),
            ok(json!(want))
        );
    }
    assert_eq!(
        run(
            "field_value",
            json!({"record":{"patches":{"v":[],"u":[]}},"path":"patch-files"})
        ),
        ok(json!(""))
    );
    assert_eq!(
        run(
            "field_value",
            json!({"record":{"requires":["a",3]},"path":"requires"})
        ),
        json!({"ok":false,"code":"list_values"})
    );
}
#[test]
fn paired_release_requests_only_existing_companion_keys_and_never_opaque_values() {
    let test = |section: &str, before: Value, changes: Value, want: Value| {
        assert_eq!(
            run(
                "paired_release",
                json!({"section":section,"before_keys":before,"change_keys":changes})
            ),
            ok(want)
        )
    };
    test(
        "appImages",
        json!(["unknown", "name", "version", "hash", "src"]),
        json!(["version"]),
        json!(["hash", "src"]),
    );
    test(
        "appImages",
        json!(["hash", "url", "name"]),
        json!(["name"]),
        json!([]),
    );
    test(
        "shell",
        json!(["repo", "ref", "rev", "narHash", "private"]),
        json!(["ref"]),
        json!(["rev", "narHash"]),
    );
    test(
        "shell",
        json!(["rev", "narHash"]),
        json!(["rev"]),
        json!(["narHash"]),
    );
    test(
        "shell",
        json!(["rev", "narHash"]),
        json!(["attribute"]),
        json!([]),
    );
}
#[test]
fn malformed_protocol_is_not_a_valid_gui_response() {
    assert!(forms::evaluate("whatever", &json!({})).is_err());
    assert!(forms::evaluate("field_value", &json!({"path":3,"record":{}})).is_err());
    assert!(forms::evaluate(
        "typed_values",
        &json!({"recipe_kind":"github","raw":{"repo":4}})
    )
    .is_err());
    assert!(forms::evaluate(
        "paired_release",
        &json!({"section":"shell","before_keys":[1],"change_keys":[]})
    )
    .is_err());
}

#[test]
fn one_field_values_call_returns_the_same_text_as_the_individual_renderers() {
    let projections = json!({
        "group": {"group":"Видео"},
        "order": {"order":11},
        "requires": {"requires":["a","b"]},
        "release.src.url": {"release":{"src":{"url":"https://example.test/a"}}},
        "patch-files": {"patches":{"v":["a","b"]}},
        "arguments": {"arguments":{"codex":null}}
    });
    let expected: serde_json::Map<String, Value> = projections
        .as_object()
        .unwrap()
        .iter()
        .map(|(path, record)| {
            (
                path.clone(),
                run("field_value", json!({"path":path,"record":record}))["value"].clone(),
            )
        })
        .collect();
    assert_eq!(
        run("field_values", json!({"fields":projections})),
        ok(json!(expected))
    );
    assert_eq!(
        run(
            "field_values",
            json!({"fields":{"requires":{"requires":[4]}}})
        ),
        json!({"ok":false,"code":"list_values"})
    );
    assert!(forms::evaluate("field_values", &json!({"fields":{"requires":3}})).is_err());
}

#[test]
fn queued_update_selects_only_changed_and_required_companion_keys() {
    let req = json!({"path":["packages","labwc","release"],"baseline_matches":true,"record_matches":true,
        "before_keys":["opaque","version","src"],"after_keys":["opaque","version","src"],"changed_keys":["version"]});
    assert_eq!(
        run("validate_manifest_update", req.clone()),
        ok(json!(["version", "src"]))
    );
    let mut no_op = req;
    no_op["changed_keys"] = json!([]);
    assert_eq!(run("validate_manifest_update", no_op), ok(json!([])));
}
#[test]
fn queued_update_rejects_stale_records_invalid_tail_and_lost_keys() {
    let req = json!({"path":["shell"],"baseline_matches":true,"record_matches":true,
        "before_keys":["repo","rev","narHash","unknown"],"after_keys":["repo","rev","narHash","unknown"],"changed_keys":["repo"]});
    assert_eq!(
        run("validate_manifest_update", req.clone()),
        ok(json!(["repo", "rev", "narHash"]))
    );
    for (field, val, code) in [
        ("baseline_matches", json!(false), "stale_snapshot"),
        ("record_matches", json!(false), "changed_record"),
        (
            "path",
            json!(["packages", "a", "unexpected"]),
            "update_path",
        ),
        ("path", json!(["editor", "x"]), "update_path"),
        ("path", json!(["appImages", "a", "extra"]), "update_path"),
        ("path", json!([]), "update_path"),
        (
            "after_keys",
            json!(["repo", "rev", "narHash"]),
            "removed_field",
        ),
    ] {
        let mut r = req.clone();
        r[field] = val;
        assert_eq!(
            run("validate_manifest_update", r),
            json!({"ok":false,"code":code})
        );
    }
    let mut bad = req;
    bad["changed_keys"] = json!(["nonexistent"]);
    assert!(forms::evaluate("validate_manifest_update", &bad).is_err());
}
