"""Check Rust source-file references without Cargo, GTK or a compositor."""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]
EXPLICIT_PATH = re.compile(r'#\s*\[\s*path\s*=\s*"([^"]+)"\s*\]')
LITERAL_INCLUDE = re.compile(r'\binclude(?:_str|_bytes)?!\s*\(\s*"([^"]+)"\s*\)')


class ModulePathsTest(unittest.TestCase):
    def test_explicit_module_paths_and_literal_includes_exist(self):
        for directory in ("src", "crates", "probes", "examples", "tests"):
            for source in sorted((ROOT / directory).rglob("*.rs")):
                text = source.read_text(encoding="utf-8")
                filenames = [*EXPLICIT_PATH.findall(text), *LITERAL_INCLUDE.findall(text)]
                for filename in filenames:
                    with self.subTest(source=source.relative_to(ROOT), filename=filename):
                        self.assertTrue((source.parent / filename).is_file())

    def test_toplevel_probe_uses_the_canonical_platform_wire_reader(self):
        probe = ROOT / "probes" / "toplevel.rs"
        (reader,) = EXPLICIT_PATH.findall(probe.read_text(encoding="utf-8"))
        self.assertEqual(
            (probe.parent / reader).resolve(),
            ROOT / "crates" / "mosaic-platform" / "src" / "wayland.rs",
        )


if __name__ == "__main__":
    unittest.main()
