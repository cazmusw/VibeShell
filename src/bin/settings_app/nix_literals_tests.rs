use super::*;
fn paths(src: &str) -> Vec<String> {
    fields(src).into_iter().map(|f| f.path).collect()
}

#[test]
fn edits_one_leaf_with_exact_trivia_and_unicode_preserved() {
    let source = "{ lib, ... }: {\r\n  # Пример; enabled = false;\r\n  group = { enabled /* note */ = true; n = -7; };\r\n  other.text = \"Русский\";\r\n}\r\n";
    let fs = fields(source);
    assert_eq!(paths(source), ["group.enabled", "group.n", "other.text"]);
    assert_eq!(fs[1].value, LiteralValue::Integer(-7));
    assert_eq!(
        replace(source, &fs[0], &LiteralValue::Bool(false)).unwrap(),
        source.replacen("*/ = true", "*/ = false", 1)
    );
    assert_eq!(
        replace(source, &fs[1], &LiteralValue::Integer(85)).unwrap(),
        source.replace("= -7;", "= 85;")
    );
}
#[test]
fn quoted_keys_are_distinct_and_normalized_for_duplicates() {
    let s = r#"{ "a.b" = "value"; a.b = false; }"#;
    assert_eq!(paths(s), [r#""a.b""#, "a.b"]);
    assert!(fields(r#"{ "name" = true; name = false; }"#).is_empty());
}
#[test]
fn edits_do_not_turn_user_text_into_code() {
    let s = r#"{ text = "plain"; extra = false; }"#;
    let fs = fields(s);
    let next = LiteralValue::Text("quote\" slash\\\n\t\rexpression ${inert} ☀".into());
    let t = replace(s, &fs[0], &next).unwrap();
    assert!(t.contains(r#"\${inert}"#));
    let out = fields(&t);
    assert_eq!(out[0].value, next);
    assert_eq!(out[1].value, LiteralValue::Bool(false));
    assert!(replace(s, &fs[0], &LiteralValue::Text("bad\0byte".into())).is_err());
}
#[test]
fn wrong_type_or_stale_buffer_never_overwrites() {
    let s = "{ enabled = true; }";
    let f = fields(s).remove(0);
    assert!(replace(s, &f, &LiteralValue::Text("true".into())).is_err());
    assert!(replace(&format!("# edited\n{s}"), &f, &LiteralValue::Bool(false)).is_err());
}
#[test]
fn only_simple_value_in_final_attrset_is_exposed() {
    let s = "{lib,...}: { boot.timeout = lib.mkDefault 5; n = 1 + 2; v = if true then { fake = true; } else { fake = false; }; list = [ { ghost = true; } ]; real = 12; }";
    assert_eq!(paths(s), ["real"]);
    for bad in [
        "let dead = { no = true; }; in { yes = false; }",
        "if false then { x = true; } else { x = false; }",
        "{ a=true; } // { a=false; }",
        "{ a=false; a=true; }",
        "{ a=true; a.x=1; }",
        "{ a.x=1; a=false; }",
        "{ a = { b = true; }; a.b = false; }",
        "{ a = true;",
        "{ a= true; } trailing",
    ] {
        assert!(fields(bad).is_empty(), "{bad}");
    }
}
#[test]
fn synthetic_code_and_sensitive_appearance_never_yield_fields() {
    for s in [
        r#"{ script = '' bogus = true; ''; }"#,
        r#"{ message = "ignored; fabricated = true; ${if true then "x" else "y"}"; }"#,
        r#"{ text = "fake = true;"; myApiToken = "test-only"; credentials.password = "fixture"; }"#,
        "{ x = let fake = true; in false; }",
        "{ x = with { fake=true; }; true; }",
    ] {
        assert!(paths(s).iter().all(|p| p == "text"), "{s}");
    }
}
#[test]
fn no_crash_or_unbounded_nesting_and_edges() {
    let bomb = format!("{}x = 0;{}", "{ a = ".repeat(110), "; }".repeat(110));
    assert!(fields(&bomb).is_empty());
    assert!(fields(&" ".repeat(300_000)).is_empty());
    assert_eq!(paths("{ fake = 1.0; y = -2; }"), ["y"]);
}

#[test]
fn representative_module_shapes_keep_wrappers_and_report_direct_fields() {
    // Synthetic: mirrors structure, not the contents of anyone's system.
    let src = r#"{ lib, ... }: {
        boot.loader = { timeout = lib.mkDefault 5; systemd-boot = { enable = true; configurationLimit = 12; }; };
        zramSwap = { memoryPercent = 25; };
        time.timeZone = "UTC";
        services.fstrim.enable = false;
    }"#;
    let fs = fields(src);
    assert_eq!(
        paths(src),
        [
            "boot.loader.systemd-boot.enable",
            "boot.loader.systemd-boot.configurationLimit",
            "zramSwap.memoryPercent",
            "time.timeZone",
            "services.fstrim.enable"
        ]
    );
    let next = replace(src, &fs[2], &LiteralValue::Integer(33)).unwrap();
    assert!(next.contains("timeout = lib.mkDefault 5;"));
    assert_eq!(
        next,
        src.replace("memoryPercent = 25", "memoryPercent = 33")
    );
}
#[test]
fn encoded_strings_roundtrip_across_adjacent_escape_boundaries() {
    let source = r#"{ value = ""; after = 17; }"#;
    let field = &fields(source)[0];
    let parts = [
        "", "$", "{", "}", "\\", "\"", "\n", "☀", "${raw}", "\\${raw}", "''",
    ];
    for a in parts {
        for b in parts {
            let v = LiteralValue::Text(format!("{a}{b}"));
            let changed = replace(source, field, &v).unwrap();
            let actual = fields(&changed);
            assert_eq!(actual[0].value, v);
            assert_eq!(actual[1].value, LiteralValue::Integer(17));
        }
    }
}
#[test]
fn credential_aliases_never_become_typed_controls() {
    let v = fields(
        r#"{ wifi.psk = "fixture"; wifi.saePassword = "fixture"; wireguard.presharedKey = "fixture"; auth.passphrase = "fixture"; web.apiKey = "fixture"; test.label = "ordinary"; }"#,
    );
    let paths = v.iter().map(|f| f.path.as_str()).collect::<Vec<_>>();
    assert_eq!(paths, ["test.label"]);
}
