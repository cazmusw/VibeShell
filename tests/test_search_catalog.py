"""Metadata-only search on an isolated local volume, never the host's data."""
import os
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "crates/mosaic-search"))
from catalog import Catalog
from policy import Mounts
from query import Query, fold


class SearchTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name) / "volume"
        self.root.mkdir()
        self.catalog = Catalog(Path(self.temp.name) / "cache")
        self.addCleanup(self.catalog.close)
        self.mounts = Mounts(b"1 0 0:1 / / rw - ext4 /dev/mock rw\n")
    def index(self):
        return list(self.catalog.reconcile(os.fsencode(self.root), self.mounts))
    def query(self, text):
        return [os.fsdecode(row[0]) for row in self.catalog.find(os.fsencode(self.root), Query(text), self.mounts)]
    def test_all_pages_normalization_and_nested_query(self):
        child = self.root / "Java" / "Server" / "src"
        child.mkdir(parents=True)
        for i in range(517):
            (child / ("ПЛАН-%04d.java" % i)).touch()
        (child / "Cafe\u0301.txt").touch()
        self.index()
        self.assertEqual(len(self.query("план ext:java")), 517)
        self.assertEqual(self.query("café"), [str(child / "Cafe\u0301.txt")])
        self.assertEqual(self.query("ext:java size:>500MB"), [])
    def test_live_disappearance_and_reconcile(self):
        former = self.root / "parent"
        former.mkdir()
        (former / "before").write_text("one")
        self.index()
        self.assertEqual(self.query("before"), [str(former / "before")])
        former.rename(self.root / "new")
        self.assertEqual(self.query("before"), [])
        self.index()
        self.assertEqual(self.query("before"), [str(self.root / "new" / "before")])
        (self.root / "new" / "before").unlink()
        self.assertEqual(self.query("before"), [])
    def test_mount_precedence(self):
        policy = Mounts(b"1 0 8:1 / / rw - ext4 /dev/a rw\n"
                        b"2 1 0:1 / /mnt/auto rw - autofs systemd rw\n"
                        b"3 1 0:2 / /mnt/net rw - nfs4 host:/path rw\n"
                        b"4 1 0:3 / /mnt/on rw - autofs systemd rw\n"
                        b"5 4 8:2 / /mnt/on rw - ext4 /dev/b rw\n")
        self.assertFalse(policy.allowed(b"/mnt/auto/x"))
        self.assertFalse(policy.allowed(b"/mnt/net/x"))
        self.assertTrue(policy.allowed(b"/mnt/on/x"))
        self.assertFalse(policy.allowed(b"/proc/self"))
    def test_symlinks_never_traversed(self):
        outside = self.root.parent / "outside"
        outside.mkdir()
        (outside / "not-in-scope.txt").touch()
        (self.root / "link").symlink_to(outside, target_is_directory=True)
        self.index()
        self.assertEqual(self.query("not-in-scope.txt"), [])
    def test_opt_in_content_and_zip_member_names_never_follow_links(self):
        import zipfile
        note=self.root/"notes.txt";note.write_text("Строка Cafe\u0301, план.")
        (self.root/"binary.txt").write_bytes(b"abc\0private")
        (self.root/"link.txt").symlink_to(note)
        bundle=self.root/"archive.zip"
        with zipfile.ZipFile(bundle,"w") as archive:archive.writestr("Документы/План.TXT","no extraction")
        self.index()
        self.assertEqual(self.query('content:"café"'),[str(note)])
        self.assertEqual(self.query("content:private"),[])
        self.assertEqual(self.query("archive:план"),[str(bundle)])
        self.assertEqual(self.query("план"),[])
    def test_permission_loss_remount_and_one_disk_scope(self):
        import stat
        if os.geteuid()==0:self.skipTest("root bypasses Unix permissions")
        private=self.root/"private";private.mkdir()
        (private/"unlisted").touch();self.index()
        private.chmod(0o111)
        try:self.assertEqual(self.query("unlisted"),[])
        finally:private.chmod(0o700)
        sibling=self.root/"mount";sibling.mkdir()
        (sibling/"other-disk").touch()
        raw=b"1 0 8:1 / / rw - ext4 /dev/a rw\n2 1 8:2 / "+os.fsencode(sibling)+b" rw - ext4 /dev/b rw\n"
        policy=Mounts(raw)
        found=list(self.catalog.reconcile(os.fsencode(self.root),policy,one_mount=True))
        self.assertNotIn(os.fsencode(sibling/"other-disk"),[x[0] for x in found])
        found=list(self.catalog.reconcile(os.fsencode(self.root),policy))
        self.assertIn(os.fsencode(sibling/"other-disk"),[x[0] for x in found])
        unplugged=Mounts(raw.replace(b"ext4 /dev/b",b"autofs systemd"))
        self.assertEqual(list(self.catalog.find(os.fsencode(self.root),Query("other-disk"),unplugged)),[])
    def test_invalid_queries_are_not_broadened(self):
        for text in ("size:>wat", "modified:hello", "type:made-up", "ext:"):
            with self.subTest(text=text), self.assertRaises(ValueError):
                Query(text)


if __name__ == "__main__":
    unittest.main()
