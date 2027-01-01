"""Geometry-only Wayland diagnostic log boundary (no compositor needed)."""
import unittest

from files_sidebar_seat import geometry_protocol


class GeometryProtocolTests(unittest.TestCase):
    def test_numeric_timestamp_and_known_protocol_objects(self):
        raw = """[   99202.585]  -> xdg_positioner@61.set_anchor_rect(26, 704, 102, 34)
[99203.0] {Default Queue} xdg_popup#63.configure(-14, 668, 160, 35)
[99204.1] xdg_surface@62.get_popup(new id xdg_popup@63, xdg_surface@11, xdg_positioner@61)
[99204.3] wp_fractional_scale_v1@65.preferred_scale(180)
[99204.4] xdg_wm_base@3.get_xdg_surface(new id xdg_surface@62, wl_surface@12)
[99204.5] wl_surface@12.attach(wl_buffer@93, 0, 0)
[99204.6] wl_surface@12.attach(nil, 0, 0)
[99204.7] wl_pointer@19.motion(44221, -1.125000, 716.500000)
"""
        result = geometry_protocol(raw)
        for part in (
            "99202.585 xdg_positioner@61.set_anchor_rect(26, 704, 102, 34)",
            "99203.0 xdg_popup#63.configure(-14, 668, 160, 35)",
            "get_popup(new id xdg_popup@63, xdg_surface@11, xdg_positioner@61)",
            "preferred_scale(180)",
            "get_xdg_surface(new id xdg_surface@62, wl_surface@12)",
            "attach(wl_buffer@93, 0, 0)",
            "attach(nil, 0, 0)",
            "motion(44221, -1.125000, 716.500000)",
        ):
            self.assertIn(part, result)
        self.assertNotIn("Default Queue", result)

    def test_rejects_non_numeric_prefixes_and_non_geometry_values(self):
        malicious = (
            "[private-prefix] -> wl_surface@1.set_size(1, 2)",
            "[1.2] -> wl_surface@1.set_size(/private/path)",
            "[1.2] -> wl_surface@1.set_size(justletters)",
            "[1.2] -> xdg_surface@2.get_popup(new id account_name@3, xdg_surface@11)",
            "[1.2] -> xdg_popup@3.configure(1, 2, 3, 4) hidden-tail",
            "message [1.2] -> xdg_popup@5.configure(1, 2, 3, 4)",
            "[1.2] -> xdg_popup@5.configure(1, 2, 3, 4," + "1" * 800 + ")",
            "[1.2] -> wl_data_offer@8.offer(\"private-mime\")",
            "[1.2] -> wl_surface@1.set_size(1, , 2)",
            "[1.2] -> xdg_popup@5.configure(1foo, 2, 3, 4)",
        )
        self.assertEqual(geometry_protocol("\n".join(malicious)).strip(), "")

    def test_event_count_and_line_length_are_bounded(self):
        lines = [f"[{i}.123] xdg_popup@3.configure(1, 2, 3, 4)" for i in range(4050)]
        result = geometry_protocol("\n".join(lines)).splitlines()
        self.assertEqual(len(result), 4000)
        self.assertTrue(result[0].startswith("50.123 "))
        self.assertTrue(result[-1].startswith("4049.123 "))
        self.assertTrue(all(len(line) <= 512 for line in result))


if __name__ == "__main__":
    unittest.main()
