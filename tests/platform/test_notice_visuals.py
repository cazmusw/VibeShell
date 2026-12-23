"""Measure the notification palette without a compositor or GTK."""

from pathlib import Path
import re
import unittest

CSS = (Path(__file__).resolve().parents[2] / "assets/style.css").read_text()


class NoticeVisualTest(unittest.TestCase):
    def test_roles_use_the_contrast_tested_shared_palette(self):
        block = re.search(
            r"\.mosaic-notifications,\s*\.mosaic-notification-center\s*\{([^}]+)\}", CSS
        )[1]
        roles = dict(
            re.findall(r"--notice-([a-z]+): var\(--mosaic-([a-z-]+)\);", block)
        )
        self.assertEqual(
            roles,
            {
                "bg": "card",
                "text": "text",
                "meta": "secondary",
                "link": "accent-ink",
                "separator": "line",
                "hover": "hover",
                "press": "selected",
                "focus": "focus",
                "urgent": "warning",
            },
        )
        # The resolved colors, not just the two default swatches, are measured in
        # mosaic-design's notification_and_selection_roles contrast regression.
        self.assertNotRegex(CSS, r"--notice-[a-z]+:\s*(?:#|rgba?\()")

    def test_keyboard_focus_is_not_only_a_tint_and_cards_do_not_glow(self):
        block = CSS[
            CSS.index(".mosaic-notifications {") : CSS.index("window.mosaic-desktop")
        ]
        self.assertIn("outline: 3px solid var(--notice-focus);", block)
        self.assertIn("button:focus-visible", block)
        self.assertNotIn("gradient(", block)
        for shadow in re.findall(r"(?:box|text)-shadow:\s*([^;]+);", block):
            self.assertEqual(shadow.strip(), "none")


if __name__ == "__main__":
    unittest.main()
