"""Check Rust source-file references without Cargo, GTK or a compositor."""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[1]
EXPLICIT_PATH = re.compile(r'#\s*\[\s*path\s*=\s*"([^"]+)"\s*\]')
LITERAL_INCLUDE = re.compile(r'\binclude(?:_str|_bytes)?!\s*\(\s*"([^"]+)"\s*\)')


MODULE_DECLARATION = re.compile(
    r"(?m)^(?P<attrs>(?:#\[[^\n]*\]\n)*)"
    r"(?:pub(?:\([^)]*\))? )?mod (?P<name>[a-zA-Z_]\w*);$"
)


def children(source, crate_root):
    text = source.read_text(encoding="utf-8")
    directory = (
        source.parent if crate_root or source.name == "mod.rs" else source.with_suffix("")
    )
    for declaration in MODULE_DECLARATION.finditer(text):
        explicit = EXPLICIT_PATH.findall(declaration["attrs"])
        if explicit:
            yield (source.parent / explicit[0]).resolve()
        else:
            name = declaration["name"]
            options = (directory / (name + ".rs"), directory / name / "mod.rs")
            yield next((path for path in options if path.is_file()), options[0])


class ModulePathsTest(unittest.TestCase):
    def test_explicit_module_paths_and_literal_includes_exist(self):
        for directory in ("src", "crates", "probes", "examples", "tests"):
            for source in sorted((ROOT / directory).rglob("*.rs")):
                text = source.read_text(encoding="utf-8")
                filenames = [*EXPLICIT_PATH.findall(text), *LITERAL_INCLUDE.findall(text)]
                for filename in filenames:
                    with self.subTest(source=source.relative_to(ROOT), filename=filename):
                        self.assertTrue((source.parent / filename).is_file())

    def test_every_production_rust_file_is_reachable_from_a_crate_root(self):
        crate_roots = {
            ROOT / "src" / "lib.rs",
            ROOT / "src" / "main.rs",
            *(ROOT / "src" / "bin").glob("*.rs"),
            *(ROOT / "crates").glob("*/src/lib.rs"),
            *(ROOT / "crates").glob("*/src/main.rs"),
        }
        seen = set()
        queue = list(crate_roots)
        while queue:
            source = queue.pop()
            if source in seen:
                continue
            with self.subTest(source=source.relative_to(ROOT)):
                self.assertTrue(source.is_file())
                if source.is_file():
                    queue.extend(children(source, source in crate_roots))
            seen.add(source)

        production = {
            *(ROOT / "src").rglob("*.rs"),
            *(ROOT / "crates").rglob("*.rs"),
        }
        self.assertEqual(
            sorted(str(path.relative_to(ROOT)) for path in production - seen), [],
        )

    def test_toplevel_probe_uses_the_canonical_platform_wire_reader(self):
        probe = ROOT / "probes" / "toplevel.rs"
        (reader,) = EXPLICIT_PATH.findall(probe.read_text(encoding="utf-8"))
        self.assertEqual(
            (probe.parent / reader).resolve(),
            ROOT / "crates" / "mosaic-platform" / "src" / "wayland.rs",
        )


if __name__ == "__main__":
    unittest.main()
