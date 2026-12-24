"""Check the crate dependency direction without starting a compositor."""
import json
from pathlib import Path
import subprocess
import unittest

ROOT = Path(__file__).resolve().parents[1]
metadata = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--offline", "--no-deps", "--format-version=1"], cwd=ROOT,
))
PACKAGES = {pkg["name"]: pkg for pkg in metadata["packages"]}


class WorkspaceBoundaryTest(unittest.TestCase):
    def test_domain_and_platform_do_not_depend_on_the_desktop(self):
        for name, allowed in [
            ("mosaic-core", {"serde", "toml"}),
            ("mosaic-platform", {"mosaic-core", "serde", "toml"}),
            ("mosaic-ipc", {"mosaic-core", "async-channel", "rustix", "serde", "toml", "zbus"}),
        ]:
            with self.subTest(package=name):
                self.assertIn(name, sorted(PACKAGES))
                package = PACKAGES[name]
                self.assertEqual({dep["name"] for dep in package["dependencies"]}, allowed)
                self.assertFalse(package["features"], "no GTK or bus feature in headless libraries")

    def test_linux_device_service_is_rust_only_by_default(self):
        self.assertIn("mosaic-devices", sorted(PACKAGES))
        device = PACKAGES["mosaic-devices"]
        required = {d["name"] for d in device["dependencies"] if not d["optional"]}
        self.assertEqual(required, {
            "async-channel", "async-io", "futures-lite", "mosaic-core", "mosaic-ipc",
            "mosaic-platform", "serde", "serde_json", "toml", "zbus",
        })
        self.assertEqual(device["features"], {"glib-user": ["dep:glib"]})
        self.assertEqual(PACKAGES["mosaic-shell-tools"]["features"].get("devices"),
                         ["control", "dep:mosaic-devices", "dep:zbus"])

    def test_remote_control_requires_neither_gtk_nor_display_features(self):
        features = PACKAGES["mosaic-shell-tools"]["features"]
        self.assertEqual(features.get("control"), ["dep:mosaic-ipc"])
        self.assertIn("control", features["devices"])
        self.assertIn("devices", features["desktop"])

    def test_host_composes_both_libraries_and_preserves_binary_contract(self):
        host = PACKAGES["mosaic-shell-tools"]
        self.assertTrue({"mosaic-core", "mosaic-platform"} <= {
            dep["name"] for dep in host["dependencies"] if not dep["optional"]
        })
        bins = {t["name"]: t.get("required-features", [])
                for t in host["targets"] if "bin" in t["kind"]}
        self.assertEqual(bins.pop("shellctl"), [])
        self.assertEqual(bins, {n: ["desktop"] for n in (
            "mosaic-shell", "mosaic-services",
            "mosaic-share-picker", "mosaic-settings",
        )})

    def test_file_manager_builds_without_the_shell_or_device_services(self):
        files = PACKAGES["mosaic-files"]
        self.assertIn(files["id"], metadata["workspace_default_members"])
        self.assertEqual({t["name"]: t["required-features"] for t in files["targets"]
                          if "bin" in t["kind"]}, {
            "mosaic-files": ["desktop"],
            "mosaic-folder-index": ["indexer"],
        })
        self.assertEqual(files["features"]["default"], [])
        self.assertIn("file-ui", files["features"]["desktop"])
        self.assertIn("indexer", files["features"]["desktop"])
        # The independent session daemon must remain buildable headlessly.
        # Constrain its complete feature dependency set; no GTK, Wayland,
        # device service, or shell UI is allowed through the indexer feature.
        self.assertEqual(set(files["features"]["indexer"]), {
            "dep:rustix", "dep:serde", "dep:serde_json", "dep:rusqlite",
            "dep:async-channel", "dep:tempfile",
        })
        self.assertEqual(set(files["features"]["file-ui"]), {
            "dep:futures-lite", "dep:gtk", "dep:mosaic-platform", "dep:rustix", "dep:tempfile",
        })
        self.assertTrue(all(dep["optional"] for dep in files["dependencies"]))
        dependencies = {dep["name"] for dep in files["dependencies"]}
        self.assertTrue(dependencies.isdisjoint({
            "mosaic-shell-tools", "mosaic-devices", "mosaic-ipc", "gtk4-layer-shell",
            "wayland-client", "zbus",
        }))
        host = PACKAGES["mosaic-shell-tools"]
        dependency = next(dep for dep in host["dependencies"] if dep["name"] == "mosaic-files")
        self.assertTrue(dependency["optional"])
        self.assertEqual(dependency["features"], ["file-ui"])

    def test_task_manager_owns_its_desktop_binary_and_hardware_dependency(self):
        manager = PACKAGES["mosaic-task-manager"]
        self.assertIn(manager["id"], metadata["workspace_default_members"])
        self.assertEqual({t["name"]: t["required-features"] for t in manager["targets"]
                          if "bin" in t["kind"]}, {"mosaic-task-manager": ["desktop"]})
        self.assertEqual(manager["features"]["default"], [])
        self.assertEqual(set(manager["features"]["desktop"]), {
            "dep:async-channel", "dep:futures-lite", "dep:gtk", "dep:mosaic-core",
            "dep:nvml-wrapper", "dep:rustix", "dep:mosaic-design", "dep:serde_json",
        })
        self.assertTrue(all(dep["optional"] for dep in manager["dependencies"]))
        self.assertEqual({dep["name"] for dep in manager["dependencies"]}, {
            "async-channel", "futures-lite", "gtk4", "mosaic-core", "nvml-wrapper", "rustix", "mosaic-design", "serde_json",
        })
        self.assertTrue({"mosaic-task-manager", "nvml-wrapper"}.isdisjoint({
            dep["name"] for dep in PACKAGES["mosaic-shell-tools"]["dependencies"]
        }))


if __name__ == "__main__":
    unittest.main()
