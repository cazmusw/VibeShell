"""Diagnostic-only contracts; no synthetic drag is counted as a GUI pass."""
from pathlib import Path
import tempfile
import unittest

from files_dnd_evidence import protocol_report, target_chain


class DndDiagnostics(unittest.TestCase):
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
