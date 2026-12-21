"""Measure the notification palette without a compositor or GTK."""
from pathlib import Path
import re
import unittest

CSS = (Path(__file__).resolve().parents[2] / "assets/style.css").read_text()


def ratio(first, second):
    def luminance(rgb):
        srgb = [int(rgb[i:i + 2], 16) / 255 for i in (0, 2, 4)]
        linear = [v / 12.92 if v <= .04045 else ((v + .055) / 1.055) ** 2.4 for v in srgb]
        return sum(a * b for a, b in zip(linear, (.2126, .7152, .0722)))
    dark, light = sorted((luminance(first), luminance(second)))
    return (light + .05) / (dark + .05)


class NoticeVisualTest(unittest.TestCase):
    def test_primary_secondary_and_link_colors_have_seven_to_one_contrast(self):
        for selector in (r"\.mosaic-notifications,\s*\.mosaic-notification-center",
                         r"\.light \.mosaic-notification-center"):
            with self.subTest(selector=selector):
                block = re.search(selector + r"\s*\{([^}]+)\}", CSS).group(1)
                colors = dict(re.findall(r"--notice-([a-z]+): #([0-9a-f]{6});", block))
                for name in ("text", "meta", "link", "urgent"):
                    self.assertGreaterEqual(ratio(colors[name], colors["bg"]), 7, name)
                for name in ("bg", "hover", "press"):
                    self.assertGreaterEqual(ratio(colors["focus"], colors[name]), 3, name)

    def test_keyboard_focus_is_not_only_a_tint_and_cards_do_not_glow(self):
        block = CSS[CSS.index(".mosaic-notifications {"):CSS.index("window.mosaic-desktop")]
        self.assertIn("outline: 3px solid var(--notice-focus);", block)
        self.assertIn("button:focus-visible", block)
        self.assertNotIn("gradient(", block)
        for shadow in re.findall(r"(?:box|text)-shadow:\s*([^;]+);", block):
            self.assertEqual(shadow.strip(), "none")

if __name__ == "__main__":
    unittest.main()
