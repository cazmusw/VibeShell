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
        for binary in ("mosaic-files", "mosaic-task-manager", "mosaic-services"):
            with self.subTest(binary=binary):
                source = (ROOT / "src/bin" / f"{binary}.rs").read_text()
                self.assertNotIn("connect_", source)
                self.assertNotIn("serve_at(", source)
                self.assertLessEqual(len(source.splitlines()), 70)


if __name__ == "__main__":
    unittest.main()
