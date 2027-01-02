use super::*;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

#[test]
fn unknown_fails_before_io() {
    assert!(check(
        Path::new("/nonexistent"),
        "release",
        "unknown",
        &AtomicBool::new(false)
    )
    .unwrap_err()
    .starts_with("unavailable:"));
}
#[test]
fn cancelled_before_io() {
    assert_eq!(
        check(
            Path::new("/nonexistent"),
            "shell",
            "vibeshell",
            &AtomicBool::new(true)
        )
        .unwrap_err(),
        "cancelled"
    );
}
fn executable(path: &Path, text: &str) {
    let shell = std::env::var("MOSAIC_TEST_RELEASE_SH").unwrap();
    fs::write(path, text.replacen("#!/bin/sh", &format!("#!{shell}"), 1)).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}
fn lock(rev: &str, t: u64) -> V {
    json!({"root":"root","version":7,"nodes":{"root":{"inputs":{"channel":"n"}},"n":{"original":{"owner":"demo","repo":"nixpkgs","ref":"branch","type":"github"},"locked":{"owner":"demo","repo":"nixpkgs","rev":rev,"type":"github","lastModified":t,"narHash":format!("sha256-{}=","A".repeat(43))}}}})
}
#[test]
fn private_source_comparison_and_safe_release_queue() {
    // Re-exec with a hermetic PATH: do not race other tests using environment variables.
    if std::env::var_os("MOSAIC_TEST_RELEASE_CHILD").is_none() {
        let bin = tempfile::tempdir().unwrap();
        let shell = command::program("sh").expect("test shell");
        let out = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "runtime_io::release::tests::private_source_comparison_and_safe_release_queue",
                "--nocapture",
            ])
            .env("MOSAIC_TEST_RELEASE_CHILD", "1")
            .env("MOSAIC_TEST_RELEASE_SH", shell)
            .env("PATH", bin.path())
            .env("HTTPS_PROXY", "proxy-secret-fixture")
            .env("UNRELATED_SECRET", "discard-me")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(String::from_utf8_lossy(&out.stdout).contains("1 passed"));
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bin = std::env::var_os("PATH").unwrap();
    let bin = Path::new(&bin);
    let doc = json!({"formatVersion":2,"applications":{"alpha":{"type":"package","group":"apps","source":"channel"},"proton-ge-bin":{"type":"tarball","expectedVersion":"GE-Proton10-1","archiveHash":"a".repeat(64),"toolNameTemplate":"{version}-x86_64","urlTemplate":"https://github.com/GloriousEggroll/proton-ge-custom/releases/download/{version}/{toolName}.tar.gz","title":"unchanged"}}});
    let raw = serde_json::to_vec_pretty(&doc).unwrap();
    fs::create_dir(root.join("settings")).unwrap();
    fs::write(root.join(MANIFEST), &raw).unwrap();
    fs::write(root.join("flake.nix"), "{}").unwrap();
    let a = "1".repeat(40);
    let b = "2".repeat(40);
    let orig = lock(&a, 7);
    let cand = lock(&b, 8);
    let source = serde_json::to_vec_pretty(&orig).unwrap();
    fs::write(root.join("flake.lock"), &source).unwrap();
    let api_release = json!({"tag_name":"GE-Proton10-2","assets":[{"name":"GE-Proton10-2-x86_64.tar.gz","browser_download_url":"https://github.com/GloriousEggroll/proton-ge-custom/releases/download/GE-Proton10-2/GE-Proton10-2-x86_64.tar.gz","digest":format!("sha256:{}","b".repeat(64))}]});
    let curl = format!(
        r#"#!/bin/sh
set -eu
[ "$HTTPS_PROXY" = proxy-secret-fixture ] && [ -z "$UNRELATED_SECRET" ] || exit 11
case "$*" in *proxy-secret-fixture*) exit 12;; esac
for last do :; done
case "$last" in
  https://api.github.com/repos/demo/nixpkgs/git/ref/heads/branch) body='{head}';;
  https://api.github.com/repos/demo/nixpkgs/compare/*) body='{ahead}';;
  https://api.github.com/repos/GloriousEggroll/proton-ge-custom/releases/latest) body='{api_release}';;
  *) exit 13;;
esac
printf '%s\n200\t42\t%s' "$body" "$last"
"#,
        head = json!({"ref":"refs/heads/branch","object":{"type":"commit","sha":b}}),
        ahead = json!({"status":"ahead","base_commit":{"sha":a},"merge_base_commit":{"sha":a},"ahead_by":1})
    );
    // 'set -u' is retained so unexpected env propagation can never pass the test.
    let curl = curl.replace("\"$UNRELATED_SECRET\"", "\"${UNRELATED_SECRET-}\"");
    executable(&bin.join("curl"), &curl);
    let nix=format!(r#"#!/bin/sh
set -eu
[ "$PWD" != '{root}' ] && [ -z "$HTTPS_PROXY" ] || exit 10
case "$*" in
   *'flake update --refresh --flake path:. --output-lock-file '*)
       for last do if [ "$last" = channel ]; then break; fi; output="$last"; done
       [ "$output" != "$PWD/flake.lock" ] && [ "$output" != '{root}/flake.lock' ] || exit 15
       printf '%s' '{cand}' > "$output";;
   *'eval --json --no-write-lock-file --no-update-lock-file '*)
       case "$*" in
         *'app: app.channels') printf '%s' '{{"stable":{{"input":"channel"}}}}';;
         *mosaicApplications*) printf '%s' '{{"packages":{{}}}}';;
         *'environment.systemPackages'*) case "$*" in
           *--reference-lock-file*) printf '%s' '[{{"name":"direct","storePath":"/nix/store/b","version":"2"}}]';;
           *) printf '%s' '[{{"name":"direct","storePath":"/nix/store/a","version":"1"}}]';; esac;;
         *) exit 16;; esac;;
   *) exit 17;;
esac
"#,root=root.display()).replace("\"$HTTPS_PROXY\"","\"${HTTPS_PROXY-}\"");
    executable(&bin.join("nix"), &nix);
    let flag = AtomicBool::new(false);
    let mut invalid = doc.clone();
    invalid["applications"]["alpha"]["source"] = json!("not-in-lock");
    let invalid = serde_json::to_vec(&invalid).unwrap();
    assert!(Project::parse(&invalid).is_ok());
    fs::write(root.join(MANIFEST), invalid).unwrap();
    executable(
        &bin.join("curl"),
        "#!/bin/sh\n: > \"${0%/*}/unexpected-provider\"; exit 31\n",
    );
    assert!(check(root, "release", "proton-ge-bin", &flag).is_err());
    assert!(
        !bin.join("unexpected-provider").exists(),
        "invalid saved document reached provider"
    );
    fs::write(root.join(MANIFEST), &raw).unwrap();
    executable(&bin.join("curl"), &curl);
    let result = check(root, "channel", "stable", &flag).unwrap();
    assert_eq!(
        result["changes"],
        json!([{"file":"flake.lock","path":[],"before":orig,"after":cand,"baseline_sha256":digest_bytes(&source)}])
    );
    assert_eq!(result["affected"][0]["key"], "system:direct");
    assert_eq!(
        result["affected"][0]["after"]["desiredVersion"],
        json!(["2"])
    );
    let r = check(root, "release", "proton-ge-bin", &flag).unwrap();
    assert_eq!(r["status"], "update");
    let p = &r["changes"][0];
    assert_eq!(p["baseline_sha256"], digest_bytes(&raw));
    assert_eq!(p["before"], doc["applications"]["proton-ge-bin"]);
    assert_eq!(p["path"], json!(["packages", "proton-ge-bin"]));
    assert_eq!(p["after"]["archiveHash"], "b".repeat(64));
    let mut m = Project::parse(&raw).unwrap();
    assert!(stage_release(&mut m, p).unwrap());
    assert_eq!(
        m.document()["applications"]["proton-ge-bin"]["expectedVersion"],
        "GE-Proton10-2"
    );
    assert!(stage_release(&mut m, p).is_err());
    for (field, val) in [
        ("archiveHash", json!(false)),
        ("url", json!("http://example.test/")),
        ("title", json!("other")),
    ] {
        let mut bad = p.clone();
        bad["after"][field] = val;
        assert!(stage_release(&mut Project::parse(&raw).unwrap(), &bad).is_err());
    }
    let mut bad = p.clone();
    bad["after"].as_object_mut().unwrap().remove("title");
    assert!(stage_release(&mut Project::parse(&raw).unwrap(), &bad).is_err());
    let mut bad = p.clone();
    bad["baseline_sha256"] = json!("0".repeat(64));
    assert!(stage_release(&mut Project::parse(&raw).unwrap(), &bad).is_err());
    let state = check(root, "channel", "unlisted", &flag).unwrap_err();
    assert!(state.starts_with("unavailable:"));
    executable(
        &bin.join("curl"),
        "#!/bin/sh\necho \"$HTTPS_PROXY\" >&2; exit 31\n",
    );
    let err = check(root, "release", "proton-ge-bin", &flag).unwrap_err();
    assert_eq!(err, "curl: exit 31");
    assert!(!err.contains("secret"));
    executable(
        &bin.join("curl"),
        "#!/bin/sh\nprintf 'redirect\\n302\\t1\\thttp://example.invalid/blocked'\n",
    );
    assert_eq!(
        check(root, "release", "proton-ge-bin", &flag).unwrap_err(),
        "unapproved provider redirect"
    );
    let wrong_asset = curl.replace(
        "releases/download/GE-Proton10-2/",
        "releases/download/not-the-release/",
    );
    executable(&bin.join("curl"), &wrong_asset);
    assert!(check(root, "release", "proton-ge-bin", &flag)
        .unwrap_err()
        .contains("artifact"));
    let marked = curl.replacen(
        "for last do",
        &format!("printf ' ' >> '{}/flake.nix'\nfor last do", root.display()),
        1,
    );
    executable(&bin.join("curl"), &marked);
    assert!(check(root, "release", "proton-ge-bin", &flag)
        .unwrap_err()
        .contains("project changed"));
    fs::write(root.join("flake.nix"), "{}").unwrap();
    // Cancellation after a provider has begun must preempt even a silent child.
    executable(
        &bin.join("curl"),
        "#!/bin/sh\n: > \"${0%/*}/begun\"\nwhile :; do :; done\n",
    );
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| check(root, "release", "proton-ge-bin", &flag));
        let start = std::time::Instant::now();
        while !bin.join("begun").exists() && start.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(5))
        }
        flag.store(true, Ordering::Release);
        assert!(bin.join("begun").exists());
        assert_eq!(worker.join().unwrap().unwrap_err(), "cancelled");
    });
    assert_eq!(fs::read(root.join("flake.lock")).unwrap(), source);
    assert_eq!(fs::read(root.join(MANIFEST)).unwrap(), raw);
}
