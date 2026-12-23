"""Protect desktop ownership boundaries without initializing GTK."""
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]


class DesktopBoundaryTest(unittest.TestCase):
    def test_file_browser_navigation_and_width_policy_live_outside_gtk(self):
        for relative in (
            "crates/mosaic-core/src/files/navigation.rs",
            "crates/mosaic-core/src/files/table_widths.rs",
            "crates/mosaic-core/src/process_list.rs",
        ):
            path = ROOT / relative
            with self.subTest(path=relative):
                self.assertTrue(path.is_file())
                self.assertNotIn("gtk::", path.read_text())

    def test_file_browser_and_task_manager_entry_points_only_launch(self):
        for relative in (
            "crates/mosaic-files/src/main.rs",
            "crates/mosaic-task-manager/src/main.rs",
            "src/bin/mosaic-services.rs",
        ):
            with self.subTest(path=relative):
                source = (ROOT / relative).read_text()
                self.assertNotIn("connect_", source)
                self.assertNotIn("serve_at(", source)
                self.assertLessEqual(len(source.splitlines()), 70)

    def test_file_browser_composes_gui_components_without_owning_their_widgets(self):
        files = ROOT / "crates/mosaic-files/src"
        for owner, component, declaration in (
            ("tab/compose.rs", "tab/compose/navigation_bar.rs", "files-toolbar"),
            ("tab/compose.rs", "tab/compose/action_bar.rs", "files-actions"),
            ("tab/compose.rs", "tab/compose/file_view.rs", "files-grid"),
            ("browser/window.rs", "browser/window/chrome.rs", "files-titlebar"),
        ):
            with self.subTest(component=component):
                self.assertIn(declaration, (files / component).read_text())
                self.assertNotIn(declaration, (files / owner).read_text())

    def test_task_manager_window_and_table_delegate_widget_construction(self):
        task = ROOT / "crates/mosaic-task-manager/src"
        for owner, component, declaration in (
            ("window.rs", "window/header.rs", "gtk::SearchEntry::builder"),
            ("window.rs", "window/toolbar.rs", "Приостановить измерения"),
            ("workbench.rs", "workbench/performance.rs", "canvas.set_draw_func"),
            ("table.rs", "table/columns.rs", "ColumnViewColumn::new"),
        ):
            with self.subTest(component=component):
                self.assertIn(declaration, (task / component).read_text())
                self.assertNotIn(declaration, (task / owner).read_text())
        self.assertNotIn("gtk::", (task / "display_values.rs").read_text())


if __name__ == "__main__":
    unittest.main()
