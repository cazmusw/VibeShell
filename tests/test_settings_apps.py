"""Synthetic only; never run nix, activate a generation, or touch a host checkout."""
from pathlib import Path
import json
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts/settings_apps"))
import apps
from fs_test_context import needs_host_metadata


class AppLogic(unittest.TestCase):
    def row(self, **kw):
        return dict(stable="1.0", unstable="2.0", preferred="unstable",
                    protected=False, grouped=False, **kw)

    def test_select_latest_and_do_not_mutate_original(self):
        original = {"keep": "stable"}
        result = apps.selection(original, "ripgrep", self.row(), "install", "", migrated=False)
        self.assertEqual(result, {"keep": "stable", "ripgrep": "unstable"})
        self.assertEqual(original, {"keep": "stable"})
        self.assertEqual(apps.selection(result, "ripgrep", self.row(), "remove", "1.0", False), original)

    def test_default_app_removal_is_not_just_removing_override(self):
        info = self.row()
        info["grouped"] = True
        for choices in [{}, {"firefox": "unstable"}]:
            self.assertEqual(apps.selection(choices, "firefox", info, "remove", "1.0", True),
                             {"firefox": "excluded"})
            with self.assertRaisesRegex(ValueError, "migration"):
                apps.selection(choices, "firefox", info, "remove", "1.0", False)

    def test_protected_group_can_remove_but_not_override_pin(self):
        row = dict(self.row(), grouped=True, protected=True)
        self.assertEqual(apps.selection({}, "pinned", row, "remove", "pinned", True), {"pinned":"excluded"})
        self.assertEqual(apps.selection({"pinned":"excluded"}, "pinned", row, "install", "pinned", True), {})
        with self.assertRaises(ValueError):
            apps.selection({}, "pinned", row, "install", "pinned", True)
        with self.assertRaises(ValueError):
            apps.selection({}, "daemon", dict(row, grouped=False), "remove", "2.0", True)

    def test_nix_names_are_data_not_expressions(self):
        for bad in ['${bad}', '', '--impure', 'a/b', '.x', 'a\n', 'x " x']:
            with self.assertRaises(ValueError, msg=bad):
                apps.name(bad)
        self.assertEqual(apps.name("python3Packages.requests"),"python3Packages.requests")

    def test_unrelated_versions_preserved(self):
        current = {"xpipe": {"archiveHash":"keep", "expectedVersion":"2"}}
        updated = apps.update_pin(current, "labwc", {"version":"3.1","hash":"abc"})
        self.assertEqual(updated["xpipe"], current["xpipe"])
        self.assertNotIn("labwc", current)
        with self.assertRaises(ValueError):
            apps.update_pin(current, "../labwc", {"x":1})

    def test_snapshot_with_unavailable_xattr_listing_requires_named_acl_proof(self):
        import errno
        with tempfile.TemporaryDirectory() as t:
            root=Path(t)/"fixture"; root.mkdir()
            for f in ("flake.nix","flake.lock","private-untracked"):
                (root/f).write_text("{}")
            subprocess.run(["git","init","-q"],cwd=root,check=True)
            subprocess.run(["git","add","flake.nix","flake.lock"],cwd=root,check=True)
            subprocess.run(["git","-c","user.name=Fixture","-c","user.email=fixture@example.invalid","commit","-qm","fixture"],cwd=root,check=True)
            guard=apps.source_guard(apps.GUARD)
            with patch.object(guard["os"],"listxattr",side_effect=OSError(errno.EOPNOTSUPP,"listing unavailable")):
                staged=Path(t)/"allowed"
                with patch.object(guard["os"],"getxattr",side_effect=OSError(errno.ENODATA,"ACL absent")):
                    apps.copy_sources(root,staged)
                    self.assertEqual((staged/"flake.nix").read_bytes(),b"{}")
                    self.assertFalse((staged/"private-untracked").exists())
                for error in (errno.EOPNOTSUPP,errno.EIO,errno.EPERM):
                    rejected=Path(t)/f"rejected-{error}"
                    with patch.object(guard["os"],"getxattr",side_effect=OSError(error,"ACL unknown")), \
                            self.assertRaises((ValueError,OSError)):
                        apps.copy_sources(root,rejected)
                    self.assertFalse(rejected.exists())

    @needs_host_metadata
    def test_snapshot_rejects_symlink_and_never_copies_untracked(self):
        with tempfile.TemporaryDirectory() as t:
            root = Path(t)/"fixture"; root.mkdir()
            staged = Path(t)/"staged"; staged.mkdir()
            for f in ["flake.nix","flake.lock","private-untracked"]:
                (root/f).write_text("{}")
            subprocess.run(["git","init","-q"], cwd=root, check=True)
            subprocess.run(["git","add","flake.nix","flake.lock"], cwd=root, check=True)
            subprocess.run(["git","-c","user.name=Fixture","-c","user.email=fixture@example.invalid","commit","-qm","fixture"],cwd=root,check=True)
            apps.copy_sources(root, staged)
            self.assertFalse((staged/"private-untracked").exists())
            (root/"settings").mkdir()
            (root/"settings/linked.nix").symlink_to(root/"private-untracked")
            subprocess.run(["git","add","settings/linked.nix"], cwd=root, check=True)
            with self.assertRaises(ValueError):
                apps.copy_sources(root, Path(t)/"new")

    def test_apply_only_acknowledges_original_verified_editor_plan(self):
        with patch.object(apps, "editor", return_value={"saved":True}) as mock:
            with self.assertRaises(ValueError):
                apps.handle({"op":"apply","confirmed":False,"plan":{}})
            mock.assert_not_called()
            pending = dict(root="/tmp/fixture",host="nixos",path=apps.SOURCES,
                           revision="base",text='{"demo":"stable"}',token="token")
            apps.handle({"op":"apply","confirmed":True,"plan":pending})
            self.assertEqual(mock.call_args.args[0],dict(pending,op="apply",confirmed=True))
            for bad in ["../../etc/shadow", "flake.nix"]:
                with self.assertRaises(ValueError):
                    apps.handle({"op":"apply","confirmed":True,"plan":dict(pending,path=bad)})

    def test_upstream_pin_preview_never_changes_the_original(self):
        import releases
        root_text = '{"keep":{"version":"1"}}\n'
        with tempfile.TemporaryDirectory() as t:
            root=Path(t)/"root"; stage=Path(t)/"stage"
            for d in (root,stage):
                (d/"versions").mkdir(parents=True)
                (d/"settings").mkdir()
                (d/apps.PINS).write_text(root_text)
                (d/apps.SOURCES).write_text("{}")
            release=releases.Release("2.0","https://github.com/labwc/labwc/archive/refs/tags/2.0.tar.gz")
            with patch.object(releases,"upstream",return_value=release), \
                 patch.object(apps,"nix",return_value='{"hash":"synthetic-hash"}') as fetch, \
                 patch.object(apps,"catalog",return_value={"labwc":{"version":"2.0"}}), \
                 patch.object(apps,"editor_preview",return_value={"diff":"review","plan":{}}):
                result=apps.prepare(stage,root,"nixos","update","labwc",{"labwc":{"version":"1","source":"upstream"}},None)
            self.assertEqual(root_text,(root/apps.PINS).read_text())
            self.assertEqual(json.loads((stage/apps.PINS).read_text()),{"keep":{"version":"1"},"labwc":{"version":"2.0","hash":"synthetic-hash"}})
            self.assertIn("labwc",result["effect"])
            self.assertIn("--unpack",fetch.call_args.args)

    def test_mismatch_and_retained_direct_module_block_preview(self):
        with tempfile.TemporaryDirectory() as t:
            stage=Path(t);(stage/"settings").mkdir()
            (stage/apps.SOURCES).write_text("{}")
            row=dict(self.row(),grouped=True)
            with patch.object(apps,"catalog",return_value={}), \
                 patch.object(apps,"migrate_version",return_value=True), \
                 patch.object(apps,"package_info",return_value={"firefox":row}), \
                 patch.object(apps,"direct_membership",side_effect=[{"path":"before"},{"declared":False,"retained":True}]), \
                 patch.object(apps,"editor_preview") as preview:
                with self.assertRaisesRegex(ValueError,"retains"):
                    apps.prepare(stage,Path("/no-write"),"nixos","remove","firefox",{"firefox":{"version":"1"}},None)
            preview.assert_not_called()
