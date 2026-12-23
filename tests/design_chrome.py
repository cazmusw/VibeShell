#!/usr/bin/env python3
"""Guard shared GTK chrome against accidental reintroduction of focus-on-ancestors."""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]


def selectors_with_ring(source):
    css = re.sub(r'/\*.*?\*/', '', source, flags=re.S)
    for selectors, declarations in re.findall(r'([^{}]+)\{([^{}]*)\}', css):
        if re.search(r'(?:^|;)\s*outline(?:-width)?\s*:\s*(?:[1-9]|var\()', declarations):
            yield from (s.strip() for s in selectors.split(','))


class Chrome(unittest.TestCase):
    def test_rings_require_a_keyboard_target(self):
        for path in [*ROOT.glob('crates/**/*.css'), *ROOT.glob('src/**/*.css'), ROOT/'assets/style.css']:
            for selector in selectors_with_ring(path.read_text()):
                if 'focus' not in selector:
                    continue
                with self.subTest(path=path.relative_to(ROOT), selector=selector):
                    # GTK propagates FOCUS_VISIBLE into ancestry. Pure :focus-visible
                    # selectors paint chrome, non-focusable children and nested nodes.
                    self.assertNotRegex(selector, r'(?:^|[\s>])(?:\*|window|box|viewport|scrolledwindow|listview|columnview|gridview)?:focus')
                    self.assertNotRegex(selector, r':focus-within\s*$')


if __name__ == '__main__':
    unittest.main()
