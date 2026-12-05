#![cfg(feature = "desktop")]

use mosaic_shell_tools::desktop_layout::{Cell, Grid, Layout};

#[test]
fn places_a_group_without_overwriting_other_icons() {
    let source = ["a", "b", "c"];
    let mut layout = Layout::default();
    let grid = Grid::new(8, 6);
    let initial = layout.project(&source, grid);
    assert!(!layout.relocate(&initial, &["a", "b"], "a", Cell::new(1, 0), grid));
    assert!(layout.relocate(&initial, &["a", "b"], "a", Cell::new(4, 2), grid));
    let placed = layout.project(&source, grid);
    assert_eq!(placed[&"a"], Cell::new(4, 2));
    assert_eq!(placed[&"b"], Cell::new(5, 2));
    assert_eq!(placed[&"c"], initial[&"c"]);
}

#[test]
fn restores_saved_cells_after_the_screen_shrinks() {
    let source = ["a", "b"];
    let large = Grid::new(8, 6);
    let small = Grid::new(4, 3);
    let mut layout = Layout::default();
    assert!(layout.relocate(
        &layout.project(&source, large),
        &["a"],
        "a",
        Cell::new(6, 4),
        large,
    ));
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("grid/layout.toml");
    layout.save(&path).unwrap();
    let mut restored = Layout::load(&path).unwrap();
    let reduced = restored.project(&source, small);
    assert_ne!(reduced[&"a"], reduced[&"b"]);
    assert!(reduced.values().all(|cell| cell.column < 4 && cell.row < 3));
    assert_eq!(restored.project(&source, large)[&"a"], Cell::new(6, 4));
    assert!(restored.rename("a", "renamed"));
    assert_eq!(
        restored.project(&["renamed", "b"], large)[&"renamed"],
        Cell::new(6, 4)
    );
}

#[test]
fn keeps_extra_files_in_scrollable_rows() {
    let shown = Layout::default().project(&["a", "b", "c"], Grid::new(2, 1));
    assert_eq!(shown[&"c"], Cell::new(0, 1));
}
