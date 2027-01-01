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

    def test_phase_popup_proof_distinguishes_hidden_visible_and_destroyed(self):
        from files_sidebar_seat import phase_popup_report, require_popup_proof
        markers=("WIDE_BASELINE","WIDE_TOOLTIP","NARROW_BASELINE","NARROW_TOOLTIP",
                 "OVERLAP_BASELINE","OVERLAP_POPUP")
        segments={name:["MOSAIC_SIDEBAR_PHASE "+name+"_BEGIN",
                        "MOSAIC_SIDEBAR_PHASE "+name+"_END"] for name in markers}
        segments["NARROW_TOOLTIP"][1:1]=[
            "[1.1] xdg_surface#39.set_window_geometry(0, 0, 1280, 800)",
            "[1.2] xdg_wm_base#36.get_xdg_surface(new id xdg_surface#55, wl_surface#42)",
            "[1.3] xdg_surface#55.get_popup(new id xdg_popup#56, xdg_surface#39, xdg_positioner#54)",
            "[1.4] xdg_popup#56.configure(6, 743, 138, 30)",
            "[1.41] wl_surface#42.attach(wl_buffer#57, 0, 0)",
            "[1.42] wl_surface#42.commit()",
        ]
        segments["OVERLAP_BASELINE"][1:1]=[
            "[1.5] wl_surface#42.attach(nil, 0, 0)",
            "[1.51] wl_surface#42.commit()",
            "[1.52] xdg_popup#56.destroy()",
        ]
        segments["OVERLAP_POPUP"][1:1]=[
            "[1.6] xdg_wm_base#36.get_xdg_surface(new id xdg_surface#55, wl_surface#42)",
            "[1.61] xdg_surface#55.get_popup(new id xdg_popup#56, xdg_surface#39, xdg_positioner#54)",
            "[1.62] xdg_popup#56.configure(20, 720, 140, 30)",
            "[1.63] wl_surface#42.attach(wl_buffer#58, 0, 0)",
            "[1.64] wl_surface#42.commit()",
        ]
        def log():
            return "\n".join(line for name in markers for line in segments[name])
        row=(3.,707.,125.,739.)
        proof=phase_popup_report(log())
        require_popup_proof(proof,row)
        self.assertEqual(proof["NARROW_TOOLTIP"]["live_end"],{"xdg_popup#56":[6,743,138,30]})
        old_baseline=segments["OVERLAP_BASELINE"][:]
        old_popup=segments["OVERLAP_POPUP"][:]
        # Destroy without a visible nil attach (e.g. truncated trace), then
        # reuse the same wl_surface ID. A new configure alone is not mapping.
        segments["OVERLAP_BASELINE"]=[line for line in old_baseline if ".attach(" not in line and ".commit(" not in line]
        segments["OVERLAP_POPUP"]=[line for line in old_popup if ".attach(" not in line and ".commit(" not in line]
        with self.assertRaises(AssertionError):
            require_popup_proof(phase_popup_report(log()),row)
        segments["OVERLAP_BASELINE"]=old_baseline
        segments["OVERLAP_POPUP"]=old_popup
        segments["NARROW_TOOLTIP"].insert(-1,"[1.43] xdg_popup#56.destroy()")
        with self.assertRaises(AssertionError):
            require_popup_proof(phase_popup_report(log()),row)
        segments["NARROW_TOOLTIP"].pop(-2)
        segments["NARROW_TOOLTIP"][4]="[1.4] xdg_popup#56.configure(6, 720, 138, 30)"
        with self.assertRaises(AssertionError):
            require_popup_proof(phase_popup_report(log()),row)
        segments["NARROW_TOOLTIP"][4]="[1.4] xdg_popup#56.configure(6, 743, 138, 30)"
        segments["NARROW_TOOLTIP"][-1:-1]=[
            "[1.43] wl_surface#42.attach(nil, 0, 0)",
            "[1.44] wl_surface#42.commit()",
        ]
        with self.assertRaises(AssertionError):
            require_popup_proof(phase_popup_report(log()),row)

    def test_event_count_and_line_length_are_bounded(self):
        lines = [f"[{i}.123] xdg_popup@3.configure(1, 2, 3, 4)" for i in range(4050)]
        result = geometry_protocol("\n".join(lines)).splitlines()
        self.assertEqual(len(result), 4000)
        self.assertTrue(result[0].startswith("50.123 "))
        self.assertTrue(result[-1].startswith("4049.123 "))
        self.assertTrue(all(len(line) <= 512 for line in result))


if __name__ == "__main__":
    unittest.main()
