"""Independent, bounded pages from immutable query sessions."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SERVICE = Path(__file__).resolve().parents[1] / "crates/mosaic-search/service.py"

@unittest.skipIf(os.geteuid() == 0, "production service rejects root")
class Sessions(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        base = Path(self.temp.name)
        self.tree = base / "tree"
        self.tree.mkdir()
        self.session = base / "session"
        self.session.mkdir(mode=0o700)
        self.env = dict(os.environ, XDG_CACHE_HOME=str(base/"cache"), PYTHONDONTWRITEBYTECODE="1")
    def run_service(self,*args,ok=True):
        result = subprocess.run([sys.executable,"-B",str(SERVICE),*map(str,args)],
             env=self.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=30)
        if ok: self.assertEqual(result.returncode,0,result.stderr)
        return [json.loads(l) for l in result.stdout.splitlines()]
    def test_paged_counts_progress_and_revalidation(self):
        for i in range(517):
            (self.tree / f"Hit-{i:04d}").write_bytes(b"xy")
        reports = self.run_service("scan",self.session,"recursive",self.tree,"hit")
        self.assertEqual(reports[-1]["found"],517)
        self.assertEqual(reports[-1]["checked"],517)
        self.assertTrue(any(r["found"] for r in reports[:-1]))
        page = self.run_service("page",self.session,2,"name")[0]
        self.assertEqual(len(page["rows"]),117)
        self.assertEqual(bytes.fromhex(page["rows"][0]["path"]),os.fsencode(self.tree/"Hit-0400"))
        (self.tree/"Hit-0400").unlink()
        self.assertFalse(any(bytes.fromhex(r["path"]).endswith(b"Hit-0400")
                     for r in self.run_service("page",self.session,2,"name")[0]["rows"]))
    def test_stale_preview_and_access_through_exec_only_ancestor(self):
        middle=self.tree/"outer"
        inner=middle/"inner";inner.mkdir(parents=True)
        target=inner/"needle";target.touch()
        reports=self.run_service("scan",self.session,"recursive",self.tree,"needle")
        self.assertNotIn("first",reports[-1],"progress must never expose an unvalidated path")
        before=self.run_service("preview",self.session)[0]["rows"]
        self.assertEqual(len(before),1)
        middle.chmod(0o111)
        try:
            self.assertEqual(self.run_service("preview",self.session)[0]["rows"],[])
            self.assertEqual(self.run_service("verify",self.session,before[0]["path"])[0]["rows"],[])
            self.assertEqual(self.run_service("page",self.session,0,"name")[0]["rows"],[])
        finally: middle.chmod(0o700)
        target.unlink()
        self.assertEqual(self.run_service("preview",self.session)[0]["rows"],[])
    def test_observe_then_renamed_file_updates_without_manual_reindex(self):
        import select, time
        target=self.tree/"before.txt"
        target.touch()
        observer=subprocess.Popen([sys.executable,"-B",str(SERVICE),"observe","recursive",str(self.tree)],
                                  env=self.env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,bufsize=0)
        try:
            self.assertTrue(select.select([observer.stdout],[],[],3)[0])
            self.assertTrue(json.loads(observer.stdout.readline())["ready"])
            target.rename(self.tree/"after.txt")
            self.assertTrue(select.select([observer.stdout],[],[],3)[0])
            self.assertTrue(json.loads(observer.stdout.readline())["changed"])
            self.assertEqual(self.run_service("scan",self.session,"recursive",self.tree,"after.txt")[-1]["found"],1)
        finally:
            observer.terminate();observer.communicate(timeout=3)
    def test_parallel_tabs_and_hidden_scope(self):
        nested = self.tree / "A"
        nested.mkdir()
        (nested / "Deep.txt").touch()
        (self.tree / ".secret").touch()
        second = self.session.parent / "other"
        second.mkdir(mode=0o700)
        def start(s,scope,q):
            return subprocess.Popen([sys.executable,"-B",str(SERVICE),"scan",str(s),scope,str(self.tree),q],
                                     env=self.env,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
        a,b=start(self.session,"folder","deep"),start(second,"recursive","DEEP")
        for p,c in ((a,0),(b,1)):
            out,err = p.communicate(timeout=30)
            self.assertEqual(p.returncode,0,err)
            self.assertEqual(json.loads(out.splitlines()[-1])["found"],c)
        self.assertEqual(self.run_service("scan",self.session,"recursive",self.tree,"secret")[-1]["found"],0)
        self.assertEqual(self.run_service("scan",self.session,"recursive",self.tree,"secret","--hidden")[-1]["found"],1)

if __name__ == "__main__": unittest.main()
