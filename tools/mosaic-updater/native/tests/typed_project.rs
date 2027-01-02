use mosaic_updater_core::project::{Edit, Project};
use serde_json::{json, Value};

const DATA: &[u8] = br#"{"formatVersion":2,"applications":{"a":{"type":"package","group":"apps","source":"stable","future":1.0000000000000000000001},"b":{"type":"sourceOverride","expectedVersion":"1","release":{"version":"1","src":{"url":"https://x.example/a","hash":"h","keep":"opaque"},"unknown":6}},"mosaic-shell-tools":{"type":"shell","package":"p"}}}"#;
fn model() -> Project {
    Project::parse(DATA).unwrap()
}
fn release(k: &str, v: Value) -> Edit {
    Edit::SetRelease {
        key: k.into(),
        values: v,
    }
}
fn replay(p: &Project) {
    let mut back = model();
    assert!(back
        .restore_draft(
            "/tmp/reviewed-project",
            &p.draft("/tmp/reviewed-project").unwrap()
        )
        .unwrap());
    assert_eq!(p.document(), back.document());
    let mut reversed = Project::parse(&p.content().unwrap()).unwrap();
    reversed.review_reverse(DATA).unwrap();
}
#[test]
fn compound_release_preserves_finer_unknowns_and_syncs_paired_pin() {
    let mut p = model();
    assert!(p.apply(release("b", json!({"version":"2"}))).is_err());
    p.apply(release(
        "b",
        json!({"version":"2","src":{"url":"https://x.example/b","hash":"i"}}),
    ))
    .unwrap();
    let b = &p.document()["applications"]["b"];
    assert_eq!(b["release"]["src"]["keep"], "opaque");
    assert_eq!(b["release"]["unknown"], 6);
    assert_eq!(b["expectedVersion"], "2");
    assert!(p
        .apply(release(
            "b",
            json!({"version":"3","src":{"url":"https://x.example/c","hash":"j","keep":null}})
        ))
        .is_err());
    assert!(p
        .apply(release(
            "mosaic-shell-tools",
            json!({"ref":"foreign","rev":"a","narHash":"b"})
        ))
        .is_err());
    replay(&p);
}
#[test]
fn recipe_edit_and_advanced_conversion_replay_without_erasing_extensions() {
    let mut p = model();
    p.apply(Edit::AddTyped{key:"z".into(),kind:"github".into(),fields:json!({"group":"apps","source":"stable","repo":"example/repo","release":{"version":"2","hash":"i"}})}).unwrap();
    p.apply(Edit::ChangeType {
        key: "a".into(),
        kind: "archive".into(),
        fields: json!({"release":{"version":"3","url":"https://example.org/a","hash":"j"}}),
    })
    .unwrap();
    p.apply(Edit::EditFields {
        key: "z".into(),
        fields: json!({"title":"Friendly"}),
    })
    .unwrap();
    assert!(p
        .apply(Edit::EditFields {
            key: "z".into(),
            fields: json!({"source":"unstable"})
        })
        .is_err());
    assert!(p
        .apply(Edit::ChangeType {
            key: "a".into(),
            kind: "archive".into(),
            fields: json!({"release":{"unknown":1}})
        })
        .is_err());
    assert!(p
        .apply(Edit::AddTyped {
            key: "bad".into(),
            kind: "nixpkgs".into(),
            fields: json!({"invented":1})
        })
        .is_err());
    assert!(String::from_utf8(p.content().unwrap())
        .unwrap()
        .contains("1.0000000000000000000001"));
    let mut copy = model();
    copy.restore_draft("id", &p.draft("id").unwrap()).unwrap();
    assert_eq!(copy.document(), p.document());
}
#[test]
fn unprintable_labels_include_private_and_unassigned_unicode() {
    let mut p = model();
    for g in ["a\u{e000}b", "a\u{378}b", "a\u{1680}b"] {
        assert!(p
            .apply(Edit::RenameGroup {
                old: "apps".into(),
                new: g.into()
            })
            .is_err());
    }
}
#[test]
fn reverse_conversion_removes_only_known_added_fields_not_opaque_extensions() {
    let mut p = model();
    p.apply(Edit::ChangeType {
        key: "a".into(),
        kind: "archive".into(),
        fields: json!({"release":{"version":"1","hash":"h"}}),
    })
    .unwrap();
    let mut published = Project::parse(&p.content().unwrap()).unwrap();
    published.review_reverse(DATA).unwrap();
    assert_eq!(published.document(), model().document());
    let mut other = Project::parse(&p.content().unwrap()).unwrap();
    let forged = std::str::from_utf8(DATA)
        .unwrap()
        .replace("1.0000000000000000000001", "9");
    assert!(other.review_reverse(forged.as_bytes()).is_err());
}
#[test]
fn selection_promotion_can_be_reversed_without_discarding_private_fields() {
    let raw = br#"{"formatVersion":2,"applications":{"a":{"type":"selection","source":"stable"}}}"#;
    let mut p = Project::parse(raw).unwrap();
    p.apply(Edit::PromoteChoice {
        key: "a".into(),
        group: "apps".into(),
    })
    .unwrap();
    let mut published = Project::parse(&p.content().unwrap()).unwrap();
    published.review_reverse(raw).unwrap();
    assert_eq!(
        published.document(),
        Project::parse(raw).unwrap().document()
    );
}
#[test]
fn eight_recipe_shapes_persist_undo_restore_and_remain_distinct_from_standalone_appimage() {
    let source = br#"{"formatVersion":2,"applications":{}}"#;
    let mut p = Project::parse(source).unwrap();
    let mut h = json!({});
    h["version"] = "1".into();
    h["hash"] = "h".into();
    for (n,(kind,fields)) in [
        ("nixpkgs",json!({"source":"stable","group":"apps"})),
        ("appimage",json!({"release":h})),("archive",json!({"release":h})),
        ("github",json!({"repo":"owner/name","release":h})),
        ("fetchzip",json!({"expectedVersion":"1","archiveHash":"h","urlTemplate":"https://example.net/{version}"})),
        ("tarball",json!({"expectedVersion":"1","archiveHash":"h","toolNameTemplate":"{version}-x86_64"})),
        ("sourceOverride",json!({"recipe":"pkgs/by-name/ch/chatgpt/package.nix","arguments":{"codex":null},"release":{"version":"1","src":{"url":"https://example.net/a","hash":"h"}}})),
        ("binaryRecipe",json!({"recipe":"pkgs/by-name/lm/lmstudio/linux.nix","release":h}))
    ].into_iter().enumerate(){
        p.apply(Edit::AddTyped{key:format!("p{n}"),kind:kind.into(),fields}).unwrap();
    }
    assert_eq!(
        p.document()["applications"]["p1"]["type"],
        "appimageOverride"
    );
    p.apply(Edit::ChangeType {
        key: "p4".into(),
        kind: "fetchzip".into(),
        fields: json!({"urlTemplate":"https://other.example.net/{version}"}),
    })
    .unwrap();
    let mut published = Project::parse(&p.content().unwrap()).unwrap();
    published.review_reverse(source).unwrap();
    let mut c = Project::parse(source).unwrap();
    c.restore_draft("/a", &p.draft("/a").unwrap()).unwrap();
    assert_eq!(p.document(), c.document());
    let published = p.content().unwrap();
    let mut p = Project::parse(&published).unwrap();
    p.apply(Edit::ChangeType {
        key: "p4".into(),
        kind: "fetchzip".into(),
        fields: json!({"urlTemplate":"https://third.example.net/{version}"}),
    })
    .unwrap();
    let mut c = Project::parse(&published).unwrap();
    c.restore_draft("/a", &p.draft("/a").unwrap()).unwrap();
    assert_eq!(c.document(), p.document());
}
#[test]
fn standalone_appimage_editor_runtime_release_have_companions_shell_cannot_pin() {
    let raw=br#"{"formatVersion":2,"applications":{"image":{"type":"appimage","title":"A","sha256":"a","version":"1"},"idea":{"type":"editor","version":"1","sha256":"a","buildNumber":"5","extra":3},"proton-wineland":{"type":"runtime","sha256":"a","version":"1"},"mosaic-shell-tools":{"type":"shell","package":"p"}}}"#;
    let mut p = Project::parse(raw).unwrap();
    for k in ["image", "idea", "proton-wineland"] {
        assert!(p.apply(release(k, json!({"version":"2"}))).is_err());
    }
    p.apply(release(
        "image",
        json!({"version":"2","sha256":"b","title":"B"}),
    ))
    .unwrap();
    p.apply(release(
        "idea",
        json!({"version":"2","sha256":"b","buildNumber":"6"}),
    ))
    .unwrap();
    p.apply(release(
        "proton-wineland",
        json!({"version":"2","sha256":"b"}),
    ))
    .unwrap();
    p.apply(release("mosaic-shell-tools", json!({"package":"q"})))
        .unwrap();
    assert_eq!(p.document()["applications"]["idea"]["extra"], 3);
    let mut c = Project::parse(raw).unwrap();
    c.restore_draft("/a", &p.draft("/a").unwrap()).unwrap();
    let mut c = Project::parse(&p.content().unwrap()).unwrap();
    c.review_reverse(raw).unwrap();
    assert_eq!(c.document(), Project::parse(raw).unwrap().document());
}
