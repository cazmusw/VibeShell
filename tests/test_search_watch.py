import os
import sys
import tempfile
import unittest
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[1]/"crates/mosaic-search"))
from watcher import Watch
from catalog import Catalog
from policy import Mounts
from query import Query

class WatchTests(unittest.TestCase):
    def test_real_inotify_and_bounded_overflow_fallback(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)/"tree"; root.mkdir()
            child=root/"A"; child.mkdir()
            policy=Mounts()
            with Watch(limit=1) as watch:
                fd=policy.readable_dir(os.fsencode(root))
                try: watch.add(fd,os.fsencode(root))
                finally: os.close(fd)
                (root/"changed.txt").touch()
                dirty,overflow=watch.wait(.5)
                self.assertIn(os.fsencode(root),dirty);self.assertFalse(overflow)
                fd=policy.readable_dir(os.fsencode(child))
                try: watch.add(fd,os.fsencode(child))
                finally: os.close(fd)
                self.assertTrue(watch.partial)
                self.assertTrue(watch.decode(bytes.fromhex("ffffffff004000000000000000000000"))[1])
    def test_corrupt_catalog_rebuilt_and_original_preserved(self):
        with tempfile.TemporaryDirectory() as tmp:
            cache=Path(tmp)/"cache";cache.mkdir(mode=0o700)
            original=cache/"index.sqlite";original.write_bytes(b"not sqlite");original.chmod(0o600)
            c=Catalog(cache)
            try:self.assertEqual(c.db.execute("PRAGMA quick_check").fetchone()[0],"ok")
            finally:c.close()
            backups=list(cache.glob("index.sqlite.corrupt-*"))
            self.assertEqual(len(backups),1)
            self.assertEqual(backups[0].read_bytes(),b"not sqlite")

if __name__=="__main__":unittest.main()
