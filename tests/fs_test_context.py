"""Partition metadata-dependent integrations, never infer a pass from missing FS features."""
from pathlib import Path
import sys
import unittest


def needs_host_metadata(obj):
    obj.needs_host_metadata = True
    return obj


def cases(suite):
    for case in suite:
        if isinstance(case, unittest.TestSuite):
            yield from cases(case)
        else:
            yield case


def main(mode):
    if mode not in {"builder", "native"}:
        raise ValueError("use builder or native")
    root = Path(__file__).resolve().parent
    selected = unittest.TestSuite()
    native_only = 0
    seen_modules = set()
    for pattern in ("test_nixos_editor.py", "test_settings_apps*.py"):
        suite = unittest.defaultTestLoader.discover(str(root), pattern)
        for test in cases(suite):
            seen_modules.add(test.__class__.__module__)
            requires = getattr(test, "needs_host_metadata", False) or getattr(
                getattr(test, test._testMethodName), "needs_host_metadata", False)
            native_only += bool(requires)
            if mode == "native" or not requires:
                selected.addTest(test)
    required = {"test_nixos_editor", "test_settings_apps", "test_settings_apps_protocol"}
    if not required <= seen_modules or not native_only or not selected.countTestCases():
        raise RuntimeError("empty filesystem test inventory")
    print(f"{mode}: running {selected.countTestCases()} editor/settings tests; "
          f"{native_only} need real metadata", flush=True)
    result = unittest.TextTestRunner(verbosity=2).run(selected)
    return 0 if result.wasSuccessful() and not result.skipped else 1


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
