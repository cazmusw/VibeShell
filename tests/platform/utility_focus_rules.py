"""Noninteractive workbench containers must never acquire keyboard rings.

GTK may propagate focus-visible to ancestors as focus moves inside composites.
This guard complements the two real Wayland smoke tests: a window-wide
descendant rule can otherwise reintroduce a frame around an entire workspace.
"""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[2]


class UtilityFocus(unittest.TestCase):
    def test_focus_selectors_are_local(self):
        for relative in (
            "crates/mosaic-archive/src/ui/style.css",
            "crates/mosaic-task-manager/src/style.css",
        ):
            css = (ROOT / relative).read_text()
            rules = re.findall(r"([^{}]+)\{([^{}]+)\}", re.sub(r"/\*.*?\*/", "", css, flags=re.S))
            for selectors, style in rules:
                if not re.search(r"outline:\s*[1-9]|(?:box-shadow|border(?:-color)?):[^;]*mosaic-focus", style):
                    continue
                for selector in selectors.split(","):
                    with self.subTest(path=relative, selector=selector):
                        self.assertRegex(selector.strip(), r"(button|entry|searchentry|checkbutton|tab|row|child|textview|slider|switch|expander|spinbutton|drawingarea|label):focus:focus-visible$")
                        self.assertNotIn(":focus-within", selector)


if __name__ == "__main__":
    unittest.main()
