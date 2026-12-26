"""Guard the opted-in workbench surface and demo/router integration contracts."""
import pathlib
import unittest

ROOT=pathlib.Path(__file__).resolve().parents[2]
class Contract(unittest.TestCase):
    def test_scoped_semantic_roles_and_native_controls(self):
        css=(ROOT/'crates/mosaic-design/src/surfaces.css').read_text()
        for role in ['mosaic-toolbar','mosaic-nav','mosaic-card','mosaic-selected','.preview-frame']:
            self.assertIn('.mosaic-workbench '+('.' if not role.startswith('.') else '')+role,css)

    def test_actual_easing_single_source(self):
        src=(ROOT/'src/bin/settings_app/preview_model.rs').read_text()
        self.assertIn('mosaic_core::dock_model::ease(',src)
        self.assertNotIn('.powi(3)',src)

    def test_home_scene_uses_settings_snapshot(self):
        src=(ROOT/'src/bin/settings_app/field_preview.rs').read_text()
        self.assertIn('fn appearance_card(',src)
        self.assertIn('mosaic-preview-home',src)

if __name__=='__main__': unittest.main()
