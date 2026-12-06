#![cfg(feature = "desktop")]

use mosaic_shell_tools::wallpaper::engine::{ProjectKind, discover, load_project};
use std::{fs, os::unix::fs::symlink, path::Path};

fn project(root: &Path, title: &str, kind: &str, file: &str) {
    fs::create_dir_all(root).unwrap();
    fs::write(
        root.join("project.json"),
        serde_json::json!({"title": title, "type": kind, "file": file}).to_string(),
    )
    .unwrap();
}

#[test]
fn finds_video_projects_in_primary_and_secondary_steam_libraries() {
    let dir = tempfile::tempdir().unwrap();
    let primary = dir.path().join("Steam/steamapps");
    let secondary = dir.path().join("Steam games");
    let workshop = secondary.join("steamapps/workshop/content/431960/1234");
    let local = primary.join("common/wallpaper_engine/projects/myprojects/Local");
    let scene = primary.join("workshop/content/431960/5678");
    project(&workshop, "Alien Sky", "video", r"Media\nights.webm");
    project(&local, "Waterfront", "video", "clip.mp4");
    project(&scene, "Web project", "web", "clip.mp4");
    fs::create_dir(workshop.join("Media")).unwrap();
    fs::write(workshop.join("Media/nights.webm"), b"fixture").unwrap();
    fs::write(local.join("clip.mp4"), b"fixture").unwrap();
    fs::write(scene.join("clip.mp4"), b"fixture").unwrap();
    fs::write(
        primary.join("libraryfolders.vdf"),
        format!(
            "\"libraryfolders\"\n{{\n\"1\"\n{{\n\"path\" \"{}\"\n}}\n}}\n",
            secondary.display(),
        ),
    )
    .unwrap();
    let found = discover(&[primary.clone(), secondary.join("steamapps")]);
    assert_eq!(
        found
            .iter()
            .map(|item| item.title.as_str())
            .collect::<Vec<_>>(),
        ["Alien Sky", "Waterfront"]
    );
    assert_eq!(found[0].source, workshop.join("Media/nights.webm"));
    assert_eq!(found[0].kind, ProjectKind::Video);
}

#[test]
fn rejects_projects_that_reference_video_outside_their_directory() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    let outside = dir.path().join("outside.mp4");
    fs::write(&outside, b"fixture").unwrap();
    for file in [
        "../outside.mp4",
        r"C:\outside.mp4",
        outside.to_str().unwrap(),
        "https://example.com/movie.mp4",
    ] {
        project(&root, "Outside", "video", file);
        assert!(load_project(&root.join("project.json")).is_err());
    }
    symlink(&outside, root.join("link.mp4")).unwrap();
    project(&root, "Outside link", "video", "link.mp4");
    assert!(load_project(&root.join("project.json")).is_err());
}

#[test]
fn finds_videos_in_wallpaper_engine_workshop_backups_after_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let steamapps = dir.path().join("steamapps");
    let backup = steamapps.join("common/wallpaper_engine/projects/backup/1234");
    fs::create_dir_all(&steamapps).unwrap();
    assert!(discover(std::slice::from_ref(&steamapps)).is_empty());

    project(&backup, "Offline video", "video", "clip.mp4");
    let video = backup.join("clip.mp4");
    fs::write(&video, b"fixture").unwrap();

    let projects = discover(&[steamapps]);
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0].source, video);
}

#[test]
fn imports_only_local_preview_images_from_scenes_and_web_projects() {
    let dir = tempfile::tempdir().unwrap();
    let steamapps = dir.path().join("steamapps");
    let workshop = steamapps.join("workshop/content/431960");
    let outside = dir.path().join("outside.png");
    fs::write(&outside, b"fixture").unwrap();
    for (id, kind, preview) in [
        ("scene", "scene", r"art\cover.jpg"),
        ("web", "web", "cover.gif"),
        ("app", "application", "cover.webp"),
        ("external", "scene", "escape.png"),
        ("traversal", "web", "../../../../outside.png"),
        ("missing", "web", "missing.png"),
    ] {
        let project = workshop.join(id);
        fs::create_dir_all(project.join("art")).unwrap();
        fs::write(project.join("art/cover.jpg"), b"fixture").unwrap();
        fs::write(project.join("cover.webp"), b"fixture").unwrap();
        fs::write(project.join("cover.gif"), b"fixture").unwrap();
        symlink(&outside, project.join("escape.png")).unwrap();
        fs::write(
            project.join("project.json"),
            serde_json::json!({"title":id,"type":kind,"file":"not-used.html","preview":preview})
                .to_string(),
        )
        .unwrap();
    }
    let projects = discover(&[steamapps]);
    assert_eq!(
        projects
            .iter()
            .map(|project| project.title.as_str())
            .collect::<Vec<_>>(),
        ["scene", "web"]
    );
    let scene = load_project(&workshop.join("scene/project.json")).unwrap();
    assert_eq!(scene.kind, ProjectKind::ScenePreview);
    assert_eq!(scene.source, workshop.join("scene/art/cover.jpg"));
    assert_eq!(projects[1].kind, ProjectKind::WebPreview);
    assert_eq!(projects[1].source, workshop.join("web/cover.gif"));
}
