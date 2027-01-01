"""Diagnostic-only contracts; no synthetic drag is counted as a GUI pass."""
from pathlib import Path
import tempfile
import unittest

from files_dnd_evidence import CaseResults, DndMatrixFailure, keyboard_report, protocol_report, target_chain


class DndDiagnostics(unittest.TestCase):
    def test_post_release_failures_do_not_hide_later_cases_or_late_changes(self):
        results, errors, observed = CaseResults(), [], []
        def check(name, fail):
            observed.append(name)
            if fail:
                raise AssertionError("inventory changed")
        for name, fail in (("ctrl", True), ("cancel", True), ("invalid", False),
                           ("current", False), ("unselected", False), ("invalid late", True)):
            self.assertEqual(results.verify(name, lambda: check(name, fail), errors.append), not fail)
        self.assertEqual(observed, ["ctrl", "cancel", "invalid", "current", "unselected", "invalid late"])
        self.assertEqual(len(errors), 3)
        with self.assertRaisesRegex(DndMatrixFailure, "ctrl.*cancel.*invalid late"):
            results.finish()
        with self.assertRaises(OSError):
            results.verify("disconnected", lambda: (_ for _ in ()).throw(OSError()), errors.append)
        self.assertIsNone(CaseResults().finish())

    def test_keyboard_probe_scopes_masks_and_key_state_without_keycodes(self):
        with tempfile.TemporaryDirectory() as root:
            trace = Path(root) / "trace"
            old = b"wl_keyboard#2.modifiers(5, 0, 0, 0, 0)\n"
            trace.write_bytes(old + b"[ 50.1] wl_keyboard#2.modifiers(10, 4, 0, 0, 0)\n"
                              + b"wl_keyboard#2.key(10, 55, 777, 1)\n"
                              + b"wl_data_device#31.drop()\n"
                              + b"zwp_virtual_keyboard_v1@5.modifiers(4, 0, 0, 0)\n"
                              + b"zwp_virtual_keyboard_v1@5.key(9876, 4444, 0)\n"
                              + b"wl_keyboard#2.keymap(IGNORE)\n")
            seen = keyboard_report(trace, len(old))
            self.assertEqual(seen, [("wl_keyboard.modifiers", [4, 0, 0, 0]),
                                    ("wl_keyboard.key", [1]), ("wl_data_device.drop", []),
                                    ("zwp_virtual_keyboard_v1.modifiers", [4, 0, 0, 0]),
                                    ("zwp_virtual_keyboard_v1.key", [0])])

    def test_isolates_case_and_bounds_trace_without_losing_first_drag(self):
        with tempfile.TemporaryDirectory() as root:
            trace = Path(root) / "trace"
            old = b"wl_pointer#7.button(OLD)\n"
            trace.write_bytes(old + b"wl_keyboard#2.key(1)\n"
                              + b"wl_data_device@6.start_drag(1)\n"
                              + b"wl_data_device#6.motion(1, 200, 300)\n" * 140
                              + b"MOSAIC_FILES_DND accept=true\n")
            data = protocol_report(trace, len(old))
            self.assertEqual(data["counts"], {"wl_data_device.start_drag": 1,
                                             "wl_data_device.motion": 140, "product": 1})
            self.assertLessEqual(len(data["events"]), 64)
            self.assertIn("start_drag", data["events"][0])
            self.assertIn("accept=true", data["events"][-1])

    def test_reports_paths_through_named_target_and_handles_recycled_cycle(self):
        # Same shape as the actual AT-SPI cache. Missing rectangles/stale nodes
        # must not drop the surrounding root-cause evidence.
        def entry(parent, role):
            return [None, None, ("bus", parent), 0, 0, [], "fixture", role, "", [4, 0]]
        tree = {"label": entry("cell", 29), "cell": entry("row", 55), "row": entry("row", 90)}
        nodes = target_chain(tree, "label")
        self.assertEqual([x["object"] for x in nodes], ["label", "cell", "row"])
        self.assertEqual(nodes[0]["states"], [4, 0])
        self.assertEqual(target_chain(tree, "stale"), [])


if __name__ == "__main__":
    unittest.main()
