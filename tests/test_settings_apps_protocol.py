"""Exercise the actual JSONL package helper in a temporary Git checkout.
Subprocesses replace only Nix and the editor transport. No rebuild or host writes.
"""
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import textwrap
import unittest

HERE=Path(__file__).resolve().parents[1]
MODULE=HERE/"scripts/settings_apps"

FAKE_NIX = r'''
import json,sys,re
from pathlib import Path
a=sys.argv[1:]
def f(p): return json.loads(Path(p).read_text())
s=f("settings/package-sources.json")
lock=f("flake.lock"); rev=int(lock["nodes"]["stable"]["locked"]["rev"]=="b"*40)
info={"demo":("1.0","2.0"),"firefox":("1.0","2.0"),"service":("1.0","2.0")}
if "profile" in a: data={"elements":{}}
elif "flake" in a and "update" in a:
    assert "path:." in a and a[-1] in ("nixpkgs","nixpkgs-unstable")
    lock["nodes"]["stable"]["locked"]["rev"]="b"*40
    Path("flake.lock").write_text(json.dumps(lock)+"\n");sys.exit()
elif "path:.#mosaicPackageSearch" in a:
    expr=a[a.index("--apply")+1]
    if "prefix =" in expr: data=list(info)
    else:
        keys=re.findall(r'"([A-Za-z0-9_+.-]+)"',expr)
        data={k:dict(stable=info[k][0],unstable=info[k][1],preferred="unstable",
                     grouped=k=="firefox",protected=k=="service") for k in keys}
elif "path:.#mosaicUpdaterCatalog" in a:
    data={"firefox":{"version":"1."+str(rev),"source":"nixpkgs","title":"Firefox"},
          "service":{"version":"1.0","source":"nixpkgs","title":"Service"}}
    for k,v in s.items():
        if v!="excluded":data[k]=dict(version=info[k][int(v=="unstable")],source="nixpkgs-unstable",title=k)
elif "path:.#mosaicSettingsAppDirect" in a:
    expr=a[a.index("--apply")+1]
    k=re.search(r'name = "([^"]+)"',expr)[1]
    present=(k=="firefox" and s.get(k)!="excluded") or s.get(k) in ("stable","unstable")
    data=dict(declared=present,inProfile=present,retained=present,
              path="/nix/store/"+"a"*32+"-"+k if present else "",pname=k if present else "")
elif "path:.#mosaicSettingsAppsVersion" in a:data=1
else:raise SystemExit("unexpected nix arguments "+str(a))
print(json.dumps(data))
'''

FAKE_EDITOR = r'''
import json,sys,difflib,hashlib
from pathlib import Path
q=json.load(sys.stdin);root=Path(q["root"]); path=root/q["path"];old=path.read_text()
rev=hashlib.sha256(old.encode()).hexdigest()
def end(**value):print(json.dumps(value))
if q["op"]=="read":end(ok=True,result={"text":old,"revision":rev})
else:
    import runpy,shutil,os
    guard=runpy.run_path(GUARD)
    if q["revision"]!=rev:end(ok=False,error="stale source");sys.exit(1)
    if q["op"]=="preview" and (root/"force-drift").exists():
        (root/"settings/layout.json").write_text('{"language":"ru"}')
    repo=guard["Checkout"](str(root),guard["Runtime"](git=shutil.which("git")))
    try:
        tree=repo.capture();base,changes=repo.changes(tree)
        profile="/nix/store/"+"a"*32+"-fixture-gen"
        plan,_=guard["preview"](tree,q,str(root),base,changes,profile,profile)
    finally:os.close(repo.fd)
    if q["op"]=="preview":
        print(json.dumps({"stage":"Validating synthetic source"}))
        end(ok=True,result=plan)
    elif q["op"]=="apply":
        if q["confirmed"] is not True or q["token"]!=plan["token"]:end(ok=False,error="stale token");sys.exit(1)
        path.write_text(q["text"]);(root/"mock-rebuild-count").write_text("1")
        end(ok=True,result={"message":"Mock generation activated"})
    else: raise SystemExit("unexpected editor operation")
'''

from fs_test_context import needs_host_metadata


@needs_host_metadata
class Protocol(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        tmp=Path(self.temp.name)
        self.root=tmp/"config with spaces # and $"; self.root.mkdir()
        (self.root/"settings").mkdir()
        (self.root/"versions").mkdir()
        locked={"type":"github","owner":"Fixture","repo":"demo","rev":"a"*40,"narHash":"sha256-"+"A"*43+"="}
        self.lock={"version":7,"root":"root","nodes":{"root":{"inputs":{"nixpkgs":"stable"}},
                   "stable":{"locked":locked,"original":{"type":"github","owner":"Fixture","repo":"demo"}}}}
        for file,data in {"flake.nix":"{ mosaicSettingsAppsVersion=1; }", "flake.lock":json.dumps(self.lock)+"\n","settings/layout.json":"{}",
                          "settings/package-sources.json":"{}\n","versions/updates.json":"{}\n"}.items():
            (self.root/file).write_text(data)
        subprocess.run(["git","init","-q"],cwd=self.root,check=True)
        subprocess.run(["git","add","."],cwd=self.root,check=True)
        self.commit()
        def exe(key,source):
            p=tmp/key;p.write_text("#!"+sys.executable+"\n"+textwrap.dedent(source));p.chmod(0o700);return p
        fake=exe("fake-nix",FAKE_NIX)
        store=exe("fake-store",'print("/nix/store/mock-firefox-1.0")')
        editor=exe("fake-editor",f"GUARD={str(HERE/'scripts/mosaic-nixos-editor')!r}\n"+FAKE_EDITOR)
        self.helper=exe("apps",f'import sys;sys.path.insert(0,{str(MODULE)!r});import apps;apps.NIX={str(fake)!r};apps.NIX_STORE={str(store)!r};apps.EDITOR={str(editor)!r};sys.exit(apps.main())')
        self.sources=self.root/"settings/package-sources.json"
        self.count=self.root/"mock-rebuild-count"

    def commit(self):
        subprocess.run(["git","-c","user.name=Fixture","-c","user.email=fixture@example.invalid","commit","-qam","fixture"],cwd=self.root,check=True)

    def ask(self,op,ok=True,**args):
        data=dict(op=op,root=str(self.root),host="nixos",**args)
        r=subprocess.run([self.helper],input=json.dumps(data).encode(),capture_output=True,timeout=10)
        frames=[json.loads(line) for line in r.stdout.splitlines()]
        self.assertTrue(frames,(r.stdout,r.stderr))
        self.assertEqual(frames[-1]["ok"],ok,frames)
        self.assertEqual(r.returncode==0,ok)
        return frames[-1]["result" if ok else "error"]

    def test_inventory_and_search_readonly(self):
        inventory=self.ask("inventory",query="firefox")
        self.assertEqual(inventory["rows"][0]["installed"],"1.0")
        found=self.ask("search",query="dem")
        self.assertEqual(found["rows"][0]["unstable"],"2.0")
        self.assertFalse(self.count.exists())
        self.assertEqual(self.sources.read_text(),"{}\n")

    def test_install_then_remove_only_after_confirmation(self):
        for action,wanted in [("install",{"demo":"unstable"}),("remove",{})]:
            original=self.sources.read_bytes()
            prepared=self.ask("prepare",action=action,name="demo")
            self.assertEqual(self.sources.read_bytes(),original)
            self.assertIn("demo",prepared["diff"])
            self.ask("apply",ok=False,confirmed=False,plan=prepared["plan"])
            self.assertEqual(self.sources.read_bytes(),original)
            self.ask("apply",confirmed=True,plan=prepared["plan"])
            self.assertEqual(json.loads(self.sources.read_text()),wanted)
            self.assertTrue(self.count.is_file())
            self.ask("apply",ok=False,confirmed=True,plan=prepared["plan"])
            self.commit()

    def test_stale_preview_and_denied_module(self):
        pending=self.ask("prepare",action="install",name="demo")["plan"]
        self.sources.write_text('{"demo":"stable"}\n')
        self.assertIn("stale",self.ask("apply",ok=False,confirmed=True,plan=pending))
        self.commit()
        self.assertIn("module",self.ask("prepare",ok=False,action="remove",name="service"))
        self.assertFalse(self.count.exists())

    def test_group_exclusion_and_channel_update_staging(self):
        p=self.ask("prepare",action="remove",name="firefox")
        self.assertEqual(json.loads(p["plan"]["text"]),{"firefox":"excluded"})
        p=self.ask("prepare",action="update",name="firefox")
        self.assertIn("All packages",p["effect"])
        self.assertEqual(p["plan"]["input"],"nixpkgs")
        self.assertEqual(json.loads((self.root/"flake.lock").read_text()),self.lock)
        self.assertFalse(self.count.exists())
        self.ask("apply",confirmed=True,plan=p["plan"])
        self.assertEqual(json.loads((self.root/"flake.lock").read_text())["nodes"]["stable"]["locked"]["rev"],"b"*40)

    def test_update_check_is_not_apply(self):
        report=self.ask("check",query="firefox")
        self.assertEqual((report["updates"],report["failed"]),(1,0))
        self.assertEqual(report["rows"][0]["latest"],"1.1")
        self.assertFalse(self.count.exists())
        self.assertEqual(json.loads((self.root/"flake.lock").read_text()),self.lock)

    def test_dirty_source_diff_requires_consent_before_any_nix(self):
        self.sources.write_text('{"local-tool":"stable"}\n')
        review=self.ask("search",query="dem")
        self.assertIn("local-tool",review["diff"])
        self.assertIn("sourceReview",review)
        self.sources.write_text('{"new-tool":"stable"}\n')
        changed=self.ask("search",query="dem",sourceConsent=review["sourceReview"])
        self.assertNotEqual(review["sourceReview"],changed["sourceReview"])
        self.sources.write_text('{"demo":"unstable"}\n')
        latest=self.ask("search",query="dem")
        result=self.ask("search",query="dem",sourceConsent=latest["sourceReview"])
        self.assertEqual(result["rows"][0]["configured"],"2.0")
        self.assertFalse(self.count.exists())

    def test_sibling_drift_between_effect_check_and_preview_rejects_plan(self):
        (self.root/"force-drift").touch()
        self.assertIn("changed during package validation",self.ask("prepare",ok=False,action="install",name="demo"))
        self.assertEqual(self.sources.read_text(),"{}\n")
        self.assertFalse(self.count.exists())

    def test_dirty_source_diff_marks_missing_final_newline(self):
        (self.root/"settings/layout.json").write_text("{}\n")
        review=self.ask("search",query="dem")
        self.assertIn("\\ No newline at end of file",review["diff"])
