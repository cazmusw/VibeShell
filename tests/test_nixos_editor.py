"""Synthetic checkout only. Never invoke a real switch, Nix or authentication."""
import contextlib
import hashlib
import importlib.machinery
import importlib.util
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
import unittest

from fs_test_context import needs_host_metadata

SCRIPT = Path(__file__).resolve().parents[1] / "scripts/mosaic-nixos-editor"
GIT = shutil.which("git")


def load_editor():
    loader = importlib.machinery.SourceFileLoader("editor", str(SCRIPT))
    spec = importlib.util.spec_from_loader(loader.name, loader)
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


class Editor(unittest.TestCase):
    def setUp(self):
        self.assertTrue(SCRIPT.is_file(), "missing source transaction backend")
        self.m = load_editor()
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name) / "config"
        self.root.mkdir(mode=0o700)
        self.git("init", "-q")
        self.git("config", "core.whitespace", "cr-at-eol")
        self.path = "modules/test.nix"
        self.old = "# preserved café\r\n{ enable = false; }\r\n"
        self.new = self.old.replace("false", "true")
        (self.root / "modules").mkdir()
        self.write(self.path, self.old)
        self.write("flake.nix", "{ outputs = _: {}; }\n")
        self.write("flake.lock", json.dumps(self.lock()))
        self.git("add", "modules", "flake.nix", "flake.lock")
        self.git("-c","user.name=Fixture","-c","user.email=test@invalid","commit","-qm","trusted fixture")
        self.stage = []
        self.runner = self.m.Runtime(git=GIT, report=self.stage.append)
        self.runner.prepare = self.prepare
        self.runner.activate = self.activate
        self.runner.ensure_activation = lambda: None
        self.switches = 0
        self.active = '/nix/store/' + 'c'*32 + '-previous'
        self.built = '/nix/store/' + 'b'*32 + '-nixos-system-fixture'
        self.profile=self.active
        self.runner.active_system = lambda: self.active
        self.runner.boot_profile = lambda: self.profile
        self.boot="00000000-0000-4000-8000-000000000001"
        self.runner.boot_id = lambda: self.boot

    def preferences(self):
        self.path = self.m.HOST_FILE
        (self.root/"hosts/nixos").mkdir(parents=True)
        self.old = "{ ... }: {\n  imports = [\n    ./other.nix\n  ];\n}\n"
        self.write(self.path, self.old)
        self.git("add", self.path)
        self.git("-c","user.name=Fixture","-c","user.email=test@invalid","commit","-qm","host")
        profile = {"system":{"services.printing.enable":False,"i18n.defaultLocale":"ru_RU.UTF-8"},
                   "shell":{"general":{},"dock":{},"panel":{},"theme":{},"pins":["example.desktop"]}}
        self.new = self.old.replace(self.m.MARK, self.m.MARK+self.m.profile_block(profile))
        return {"op":"profile-preview", "profile":profile, "root":str(self.root),
                "revision":self.m.digest(self.old.encode())}

    @needs_host_metadata
    def test_profile_catalog_rejects_bad_types_and_values(self):
        req=self.preferences()
        for key, value in [("services.printing.enable",1),("boot.loader.timeout",False),
                           ("time.timeZone","unknown"),("zramSwap.memoryPercent",101)]:
            req["profile"]["system"]={key:value}
            with self.assertRaisesRegex(ValueError,"Invalid system option"):
                self.m.profile_request(req,self.runner)
        req["profile"]["system"]={"boot.loader.timeout":3,"time.timeZone":"Europe/Amsterdam"}
        req["profile"]["shell"]["desktop"]={"font-name":"'Example 11'"}
        plan=self.m.profile_request(req,self.runner)
        self.assertIn("Europe/Amsterdam",plan["diff"])
        req["profile"]["shell"]["desktop"]["org.gnome.system.proxy"]="bad"
        with self.assertRaisesRegex(ValueError,"Unsupported desktop"):
            self.m.profile_request(req,self.runner)

    def test_system_profile_failure_restores_host_after_mock_switch(self):
        from unittest.mock import patch
        req=self.preferences()
        old,new=self.old.encode(),self.new.encode()
        tree={self.path:(old,0o644)}
        token=self.m.system_token(tree,new,self.runner)
        def build(*args,**kw):
            source=Path(args[-1].split("#")[0].removeprefix("path:"))
            self.assertEqual((source/self.path).read_bytes(),new)
            self.assertEqual(self.read(self.path),self.old)
            return self.built.encode()
        def denied(argv,**kw):
            self.assertEqual(argv,[self.m.REBUILD,"switch","--store-path",self.built])
            self.assertEqual(self.read(self.path),self.new)
            raise ValueError("fixture refused")
        self.runner.nix=build
        self.runner.run=denied
        self.m.SYSTEM_ROOT=str(self.root)
        self.m.official_source=lambda:self.read(self.path).encode()
        self.m.official_tree=lambda:tree
        with patch.object(self.m,"INSTALL_LOCK",str(self.root/"fixture.lock")), \
                patch.object(self.m.os,"getuid",return_value=0), \
                patch.object(self.m.os,"geteuid",return_value=0), \
                patch.dict(os.environ,{"PKEXEC_UID":"1000"}):
            with self.assertRaisesRegex(ValueError,"fixture refused"):
                self.m.install_official(old,new,token,self.runner)
        self.assertEqual(self.read(self.path),self.old)

    def test_system_package_preview_install_and_rollback(self):
        from unittest.mock import patch
        self.preferences()
        self.m.SYSTEM_ROOT = str(self.root)
        filename = self.m.PACKAGE_FILE
        (self.root/"settings").mkdir()
        old = b"{}\n"
        new = '{\n  "demo": "stable"\n}\n'
        path = self.root/filename
        path.write_bytes(old)
        self.m.official_tree = lambda: {filename:(path.read_bytes(),0o644)}
        self.m.official_source = lambda target: (self.root/target).read_bytes()
        req = dict(op="package-preview",root=str(self.root),host="nixos",path=filename,
                   text=new,revision=self.m.digest(old))
        call = lambda q: self.m.package_request(q,self.runner,False)
        preview = call(req)
        self.assertIn("demo", preview["diff"])
        self.assertEqual(path.read_bytes(),old)
        for changes in (dict(path=self.path),dict(host="wrong"),dict(text='{"demo":"url"}'),
                        dict(text='{"demo":"stable","extra":"stable"}'),dict(op="package-write")):
            with self.assertRaises(ValueError):
                call(dict(req,**changes))
        req.update(op="package-write",confirmed=True,token=preview["token"])
        def build(*args,**kwargs):
            source=Path(args[-1].split("#")[0].removeprefix("path:"))
            self.assertEqual((source/filename).read_text(),new)
            self.assertEqual(path.read_bytes(),old)
            return self.built.encode()
        def switch(argv,**kwargs):
            self.assertEqual(path.read_text(),new)
            if deny:
                raise ValueError("fixture refused")
            self.active=self.profile=self.built
        self.runner.nix=build
        self.runner.run=switch
        with patch.object(self.m,"INSTALL_LOCK",str(self.root/"fixture.lock")), \
                patch.object(self.m.os,"getuid",return_value=0), \
                patch.object(self.m.os,"geteuid",return_value=0), \
                patch.dict(os.environ,{"PKEXEC_UID":"1000"}):
            deny=True
            with self.assertRaisesRegex(ValueError,"fixture refused"):
                self.m.package_request(req,self.runner,True)
            self.assertEqual(path.read_bytes(),old)
            deny=False
            self.assertTrue(self.m.package_request(req,self.runner,True)["activated"])
            self.assertEqual(path.read_text(),new)
            with self.assertRaises(ValueError):
                self.m.package_request(req,self.runner,True)
        self.assertEqual(self.read(self.path),self.old)

    @needs_host_metadata
    def test_profile_transaction(self):
        req = self.preferences()
        call = lambda op: self.m.profile_request(dict(req,op=op),self.runner)
        self.assertEqual(call("profile-read")["system"], {})
        plan = call("profile-preview")
        self.assertIn("services.printing.enable",plan["diff"])
        self.assertEqual(self.read(self.path), self.old)
        req.update(confirmed=True, token=plan["token"])
        self.assertTrue(call("profile-write")["saved"])
        self.assertEqual(self.switches,1)
        self.assertIn('i18n.defaultLocale = lib.mkForce (prefs.system."i18n.defaultLocale");', self.read(self.path))
        self.assertIn('"i18n.defaultLocale": "ru_RU.UTF-8"', self.read(self.path))
        self.assertEqual(call("profile-read")["system"],req["profile"]["system"])
        self.assertEqual(self.m.split_profile(self.read(self.path).encode())[0],self.old)
        with self.assertRaisesRegex(ValueError,"changed"):
            call("profile-write")

    def test_profile_rejects_nonlocal_devices_and_unreviewed_settings(self):
        req = self.preferences()
        profile = req["profile"]
        for key in ["wifi","bluetooth","password","psk"]:
            with self.assertRaises(ValueError):
                self.m.profile_block(dict(profile,shell={**profile["shell"],"dock":{key:True}}))
        with self.assertRaises(ValueError):
            self.m.profile_block(dict(profile,system={"hardware.bluetooth.enable":False}))
        with self.assertRaises(ValueError):
            self.m.profile_request(dict(req,op="profile-write"),self.runner,True)
        profile["shell"]["pins"]=["a${foo}''z.desktop"]
        block=self.m.profile_block(profile)
        self.assertNotIn("$",block)
        raw=self.old.replace(self.m.MARK,self.m.MARK+block).encode()
        self.assertEqual(self.m.split_profile(raw),(self.old,profile))

    def test_profile_privileged_install_is_bound_to_preview(self):
        req=self.preferences()
        self.m.SYSTEM_ROOT=str(self.root)
        self.m.official_source=lambda:self.read(self.path).encode()
        self.m.official_tree=lambda:{self.path:(self.read(self.path).encode(),0o644)}
        self.m.install_official=lambda old,new,token,runtime: (old,new)
        plan=self.m.profile_request(req,self.runner)
        req.update(op="profile-write",confirmed=True,token=plan["token"])
        self.assertEqual(self.m.profile_request(req,self.runner,True),
                         (self.old.encode(),self.new.encode()))
        req["profile"]["system"].clear()
        with self.assertRaisesRegex(ValueError,"confirm"):
            self.m.profile_request(req,self.runner,True)

    @staticmethod
    def lock():
        def item(name):
            return {"original":{"type":"github","owner":"Fixture","repo":name},
                    "locked":{"type":"github","owner":"Fixture","repo":name,
                              "rev":"a"*40,"narHash":"sha256-"+"A"*43+"="}}
        return {"version":7,"root":"root","nodes":{
            "root":{"inputs":{"nixpkgs":"stable","vibeshell":"shell"}},
            "stable":item("stable"),"shell":item("shell")}}

    def prepare(self, directory, source, host):
        self.assertEqual(self.read(self.path), self.old)
        self.assertEqual(host, "nixos")
        self.assertEqual((directory / self.path).read_bytes(), self.new.encode())
        self.assertFalse((directory / ".git").exists())
        self.assertFalse((directory / "secret.env").exists())
        return "/nix/store/" + "a"*32 + "-source", self.built

    def activate(self, prepared):
        self.assertEqual(prepared, self.built)
        self.profile = self.built
        self.active = self.built
        self.assertEqual(self.read(self.path), self.new)
        self.switches += 1

    def git(self, *args):
        subprocess.run([GIT, *args], cwd=self.root, check=True, capture_output=True)

    def write(self, name, text):
        (self.root / name).write_bytes(text.encode())

    def read(self, name):
        return (self.root / name).read_bytes().decode()

    def call(self, op, **kw):
        return self.m.handle({"op":op,"root":str(self.root),**kw}, self.runner)

    def draft(self):
        return {"path":self.path,"revision":self.call("read",path=self.path)["revision"],
                "text":self.new,"host":"nixos"}

    def confirmed(self):
        d = self.draft()
        return {**d,"token":self.call("preview", **d)["token"],"confirmed":True}

    @needs_host_metadata
    def test_listing_and_lossless_text_no_untracked_content(self):
        self.write("secret.env","never read this")
        self.assertIn(self.path,self.call("list")["files"])
        self.assertNotIn("secret.env",self.call("list")["files"])
        self.assertEqual(self.call("read",path=self.path)["text"],self.old)
        for path in ["../flake.nix",".git/config","secret.env","/etc/passwd"]:
            with self.subTest(path=path), self.assertRaises(ValueError):
                self.call("read",path=path)

    @needs_host_metadata
    def test_preview_no_write_apply_exact_bytes_and_mode(self):
        self.write("secret.env","do not include untracked data")
        os.chmod(self.root / self.path,0o744)
        d = self.draft()
        p = self.call("preview",**d)
        self.assertIn("enable = true;",p["diff"])
        self.assertEqual(self.switches,0)
        self.assertEqual(self.read(self.path),self.old)
        self.assertEqual(self.call("apply",**d,token=p["token"],confirmed=True)["activated"],True)
        self.assertEqual(self.switches,1)
        self.assertEqual(self.read(self.path),self.new)
        self.assertEqual(stat.S_IMODE((self.root/self.path).stat().st_mode),0o744)
        self.assertEqual(self.git("diff","--check"),None)

    @needs_host_metadata
    def test_confirm_revision_and_other_sources_cannot_drift(self):
        p = self.confirmed()
        for change in [{"confirmed":False},{"token":"0"*64},{"text":"different"}]:
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.call("apply",**(p | change))
        self.write("flake.nix","{ outputs = _: { changed = true; }; }\n")
        with self.assertRaises(ValueError):
            self.call("apply",**p)
        self.write(self.path,"other writer")
        with self.assertRaises(ValueError):
            self.call("preview",**self.draft() | {"revision":p["revision"]})
        self.assertEqual(self.switches,0)

    @needs_host_metadata
    def test_validation_failure_never_commits_or_activates(self):
        p = self.confirmed()
        def invalid(*_): raise ValueError("invalid")
        self.runner.prepare = invalid
        with self.assertRaisesRegex(ValueError,"invalid"):
            self.call("apply",**p)
        self.assertEqual(self.read(self.path),self.old)
        self.assertEqual(self.switches,0)

    @needs_host_metadata
    def test_failure_after_save_restores_source_without_clobbering_other_writer(self):
        p = self.confirmed()
        def denied(*_): raise ValueError("denied")
        self.runner.activate = denied
        with self.assertRaisesRegex(ValueError,"restored"):
            self.call("apply",**p)
        self.assertEqual(self.read(self.path),self.old)
        def external(*_):
            self.write(self.path,"other writer")
            raise ValueError("failed")
        self.runner.activate = external
        with self.assertRaisesRegex(ValueError,"concurrent|changed"):
            self.call("apply",**p)
        self.assertEqual(self.read(self.path),"other writer")

    @needs_host_metadata
    def test_changed_sibling_during_build_does_not_activate(self):
        p = self.confirmed()
        def race(*_):
            self.write("flake.nix","changed")
            return "/nix/store/"+"a"*32+"-source", self.built
        self.runner.prepare = race
        with self.assertRaises(ValueError):
            self.call("apply",**p)
        self.assertEqual(self.read(self.path),self.old)
        self.assertEqual(self.switches,0)

    @needs_host_metadata
    def test_symlink_hardlink_secret_and_wrong_host_refused(self):
        p = self.confirmed()
        with self.assertRaises(ValueError):
            self.call("preview",**(p|{"host":"nixos#x;echo nope"}))
        f = self.root/self.path
        outside = Path(self.tmp.name)/"outside"
        outside.write_text("separate")
        f.unlink()
        f.symlink_to(outside)
        with self.assertRaises((ValueError,OSError)):
            self.call("read",path=self.path)
        f.unlink()
        os.link(outside,f)
        with self.assertRaises((ValueError,OSError)):
            self.call("read",path=self.path)
        self.assertEqual(outside.read_text(),"separate")
        f.unlink()
        self.write(self.path,'{ password = "do not reveal"; }')
        with self.assertRaisesRegex(ValueError,"sensitive"):
            self.call("read",path=self.path)

    @needs_host_metadata
    def test_generated_lock_is_scoped_to_single_input(self):
        original = self.lock()
        path = "flake.lock"
        rev = self.call("read",path=path)["revision"]
        nextlock = self.lock()
        nextlock["nodes"]["stable"]["locked"]["rev"] = "b"*40
        d = {"path":path,"revision":rev,"host":"nixos","text":json.dumps(nextlock)}
        with self.assertRaises(ValueError):
            self.call("preview",**d)
        self.assertIn("token",self.call("preview",input="nixpkgs",**d))
        nextlock["nodes"]["shell"]["locked"]["rev"] = "c"*40
        with self.assertRaises(ValueError):
            self.call("preview",input="nixpkgs",**(d|{"text":json.dumps(nextlock)}))
        original["nodes"]["stable"]["locked"]["owner"]="other"
        with self.assertRaises(ValueError):
            self.call("preview",input="nixpkgs",**(d|{"text":json.dumps(original)}))

    @needs_host_metadata
    def test_crash_recovery_does_not_guess_at_system_state(self):
        class PowerCut(BaseException): pass
        p = self.confirmed()
        def interrupted(*_): raise PowerCut()
        self.runner.activate = interrupted
        with self.assertRaises(PowerCut):
            self.call("apply",**p)
        self.assertEqual(self.read(self.path), self.new)
        pending = self.call("list")["pending"]
        self.assertEqual(pending["path"], self.path)
        with self.assertRaises(ValueError):
            self.call("recover", token=pending["token"], confirmed=False)
        with self.assertRaisesRegex(ValueError,"activation.*running|reboot"):
            self.call("recover", token=pending["token"], confirmed=True)
        self.assertEqual(self.read(self.path),self.new)
        self.boot="00000000-0000-4000-8000-000000000002"
        self.active = "/nix/store/"+"d"*32+"-independent-generation"
        with self.assertRaisesRegex(ValueError,"generation"):
            self.call("recover", token=pending["token"], confirmed=True)
        self.assertEqual(self.read(self.path),self.new)
        self.active = "/nix/store/"+"c"*32+"-previous"
        self.assertEqual(self.call("recover", token=pending["token"], confirmed=True)["state"],"restored")
        self.assertEqual(self.read(self.path),self.old)
        self.assertNotIn("pending",self.call("list"))

    @needs_host_metadata
    def test_successful_exit_but_wrong_active_generation_is_not_success(self):
        p = self.confirmed()
        self.runner.activate = lambda *_: None
        with self.assertRaisesRegex(ValueError,"generation"):
            self.call("apply",**p)
        self.assertEqual(self.read(self.path),self.old)

    @needs_host_metadata
    def test_cancel_during_preparation_has_no_source_side_effects(self):
        p=self.confirmed()
        def stopped(*_):
            self.runner.cancelled=True
            return "/nix/store/"+"a"*32+"-source",self.built
        self.runner.prepare=stopped
        with self.assertRaisesRegex(ValueError,"Cancelled"):
            self.call("apply",**p)
        self.runner.cancelled=False
        self.assertNotIn("pending",self.call("list"))
        self.assertEqual(self.read(self.path),self.old)

    @needs_host_metadata
    def test_tracked_secret_does_not_disable_reading_safe_components(self):
        name="modules/private-key.nix"
        self.write(name,"do not read contents")
        self.git("add",name)
        self.assertNotIn(name,self.call("list")["files"])
        self.assertEqual(self.call("read",path=self.path)["text"],self.old)
        with self.assertRaisesRegex(ValueError,"private"):
            self.call("preview",**self.draft())

    @needs_host_metadata
    def test_real_json_protocol_cli_rejects_missing_nix_without_edit(self):
        # Package paths are installed constants, not environment/request overrides.
        cli=Path(self.tmp.name)/"editor"
        cli.write_text(SCRIPT.read_text().replace("@git@", GIT).replace(
            "@nix_instantiate@",str(Path(self.tmp.name)/"unavailable-nix-instantiate")))
        def invoke(op,**kw):
            req={"op":op,"root":str(self.root),**kw}
            proc=subprocess.run([sys.executable,"-I",str(cli)],
                input=json.dumps(req),text=True,capture_output=True,timeout=10)
            messages=[json.loads(line) for line in proc.stdout.splitlines()]
            self.assertEqual(proc.stderr,"")
            return proc.returncode,messages
        code,rows=invoke("list")
        self.assertEqual(code,0)
        self.assertIn(self.path,rows[-1]["result"]["files"])
        code,rows=invoke("read",path=self.path)
        self.assertEqual(rows[-1]["result"]["text"],self.old)
        d={"path":self.path,"revision":rows[-1]["result"]["revision"],
           "text":self.new,"host":"nixos"}
        code,rows=invoke("preview",**d)
        self.assertEqual(code,0)
        self.assertIn("+{ enable = true; }",rows[-1]["result"]["diff"])
        code,rows=invoke("apply",**d,token=rows[-1]["result"]["token"],confirmed=True)
        self.assertEqual(code,1)
        self.assertIn({"stage":"prepare"},rows)
        self.assertFalse(rows[-1]["ok"])
        self.assertNotIn(self.old,rows[-1]["error"])
        self.assertEqual(self.read(self.path),self.old)

    def test_symlink_ancestor_cannot_redirect_selected_root(self):
        other=Path(self.tmp.name)/"linked"
        other.symlink_to(self.root.parent,target_is_directory=True)
        with self.assertRaises((ValueError,OSError)):
            self.m.handle({"op":"list","root":str(other/self.root.name)},self.runner)

    def test_private_folder_name_does_not_expose_source(self):
        private=self.root/"modules"/"secrets"
        private.mkdir()
        (private/"data.nix").write_text("never open this value")
        self.git("add","modules/secrets/data.nix")
        self.assertNotIn("modules/secrets/data.nix",self.call("list")["files"])

    def test_unsafe_ancestor_prevents_writes_outside_selected_checkout(self):
        parent=self.root.parent
        parent.chmod(0o777)
        try:
            with self.assertRaisesRegex(ValueError,"ancestor"):
                self.call("list")
        finally: parent.chmod(0o700)

    def test_read_only_acl_fallback_when_named_attribute_is_absent(self):
        import errno
        from unittest.mock import patch
        with patch.object(self.m.os, "listxattr", side_effect=OSError(errno.EOPNOTSUPP, "fixture listing unavailable")), \
                patch.object(self.m.os, "getxattr", side_effect=OSError(errno.ENODATA,"fixture ACL absent")) as acl:
            self.assertEqual(self.call("read",path=self.path)["text"],self.old)
            checkout=self.m.Checkout(str(self.root),self.runner)
            try:
                self.assertEqual(checkout.capture()[self.path][0],self.old.encode())
            finally:
                os.close(checkout.fd)
            self.assertTrue(acl.call_args_list)
            for args,_ in acl.call_args_list:
                self.assertIsInstance(args[0],int)
                self.assertEqual(args[1],"system.posix_acl_access")

    def test_acl_fallback_never_ignores_present_or_unknown_acl(self):
        import errno
        from unittest.mock import patch
        for error in (None, errno.EOPNOTSUPP, errno.EACCES, errno.EIO, errno.EPERM, errno.ENOSYS):
            kwargs={"return_value":b"fixture ACL"} if error is None else {"side_effect":OSError(error,"fixture unknown ACL")}
            with self.subTest(error=error), patch.object(self.m.os,"listxattr",side_effect=OSError(errno.EOPNOTSUPP,"fixture unavailable")), \
                    patch.object(self.m.os,"getxattr",**kwargs):
                with self.assertRaises((ValueError,OSError)):
                    self.call("read",path=self.path)
        with patch.object(self.m.os,"listxattr",side_effect=OSError(errno.EIO,"listing I/O failure")), \
                patch.object(self.m.os,"getxattr",side_effect=OSError(errno.ENODATA,"ACL absent")) as acl:
            with self.assertRaises(OSError):
                self.call("read",path=self.path)
            acl.assert_not_called()
        self.assertEqual(self.read(self.path),self.old)

    @needs_host_metadata
    def test_unavailable_xattr_listing_does_not_authorize_replacement(self):
        import errno
        from unittest.mock import patch
        plan=self.confirmed()
        with patch.object(self.m.os,"listxattr",side_effect=OSError(errno.EOPNOTSUPP,"fixture listing unavailable")), \
                patch.object(self.m.os,"getxattr",side_effect=OSError(errno.ENODATA,"ACL absent")):
            with self.assertRaises((ValueError,OSError)):
                self.call("apply",**plan)
            self.assertEqual(self.read(self.path),self.old)
            self.assertEqual(self.switches,0)

    @needs_host_metadata
    def test_source_metadata_not_silently_discarded(self):
        f=self.root/self.path
        try: os.setxattr(f,"user.mosaic-fixture",b"preserve")
        except OSError: self.skipTest("fixture filesystem lacks user xattrs")
        with self.assertRaisesRegex(ValueError,"attribute"):
            self.call("apply",**self.confirmed())
        self.assertEqual(os.getxattr(f,"user.mosaic-fixture"),b"preserve")
        self.assertEqual(self.read(self.path),self.old)

    def test_readonly_file_is_respected(self):
        f=self.root/self.path
        f.chmod(0o400)
        with self.assertRaisesRegex(ValueError,"read-only|private"):
            self.call("apply",**self.confirmed())
        self.assertEqual(self.read(self.path),self.old)

    def test_cli_size_limits_and_invalid_request_are_not_tracebacks(self):
        proc=subprocess.run([sys.executable,"-I",str(SCRIPT)],input=b"x"*2200000,
                            capture_output=True,timeout=10)
        self.assertEqual(proc.returncode,1)
        self.assertEqual(proc.stderr,b"")
        self.assertEqual(json.loads(proc.stdout)["ok"],False)

    @needs_host_metadata
    def test_full_effective_diff_includes_prior_unstaged_edits(self):
        self.write("flake.nix","{ outputs = _: { pending = 235; }; }\n")
        d=self.draft()
        reviewed=self.call("preview",**d)
        self.assertIn("flake.nix",reviewed["included_changes"])
        self.assertIn("pending = 235",reviewed["diff"])
        self.assertIn("enable = true",reviewed["diff"])
        self.assertIn("Nix store",reviewed["store_warning"])
        self.assertEqual(self.read(self.path),self.old)

    @needs_host_metadata
    def test_staged_changes_rejected_even_if_worktree_matches_head(self):
        self.write("flake.nix","{ outputs = _: { staged = true; }; }\n")
        self.git("add","flake.nix")
        self.write("flake.nix","{ outputs = _: {}; }\n")
        with self.assertRaisesRegex(ValueError,"staged.*flake.nix"):
            self.call("preview",**self.draft())
        self.assertEqual(self.read(self.path),self.old)

    @needs_host_metadata
    def test_privately_permissioned_file_is_not_exported_or_printed(self):
        d=self.draft()
        f=self.root/"flake.nix"
        f.chmod(0o600)
        with self.assertRaisesRegex(ValueError,"private"):
            self.call("preview",**d)
        with self.assertRaisesRegex(ValueError,"private"):
            self.call("read",path="flake.nix")
        self.assertEqual(self.read(self.path),self.old)

    @needs_host_metadata
    def test_split_profile_on_failure_keeps_journal_not_guessed_rollback(self):
        p=self.confirmed()
        def partly_activated(*_):
            self.profile=self.built
            raise ValueError("fixture failure")
        self.runner.activate=partly_activated
        with self.assertRaisesRegex(ValueError,"generation"):
            self.call("apply",**p)
        self.assertEqual(self.read(self.path),self.new)
        pending=self.call("list")["pending"]
        with self.assertRaisesRegex(ValueError,"generation"):
            self.call("recover",token=pending["token"],confirmed=True)
        self.assertEqual(self.read(self.path),self.new)
        self.active=self.built
        self.assertEqual(self.call("recover",token=pending["token"],confirmed=True)["state"],"kept")

    def test_old_rebuild_without_store_path_fails_before_privilege(self):
        r=self.m.Runtime(git=GIT)
        history=[]
        def run(argv,**kwargs):
            history.append(tuple(argv))
            return b"older release, --flake only"
        r.run=run
        with self.assertRaisesRegex(ValueError,"store-path"):
            r.ensure_activation()
        self.assertTrue(history)
        self.assertTrue(all(c[0]!="/run/wrappers/bin/pkexec" for c in history))

    @needs_host_metadata
    def test_ignored_known_local_override_is_not_read_or_silently_discarded(self):
        (self.root/"settings").mkdir()
        private=self.root/"settings/easyeffects-local.nix"
        private.write_text("must not be read")
        private.chmod(0)
        with self.assertRaisesRegex(ValueError,"local override"):
            self.call("preview",**self.draft())
        self.assertEqual(self.read(self.path),self.old)

    @needs_host_metadata
    def test_unrelated_generation_drift_stops_apply_before_saving(self):
        p=self.confirmed()
        self.active="/nix/store/"+"d"*32+"-elsewhere"
        with self.assertRaises(ValueError):
            self.call("apply",**p)
        self.assertEqual(self.read(self.path),self.old)
        self.assertEqual(self.switches,0)

    @needs_host_metadata
    def test_identical_current_and_boot_outputs_save_text_without_claiming_switch(self):
        self.built=self.active
        p=self.confirmed()
        result=self.call("apply",**p)
        self.assertFalse(result["activated"])
        self.assertTrue(result["already_active"])
        self.assertEqual(self.read(self.path),self.new)
        self.assertEqual(self.switches,0)

    @needs_host_metadata
    def test_literal_passphrases_are_blocked_without_echoing_values(self):
        for text in ['{ wireless.psk = "private fixture"; }',
                     '{"preSharedKey":"private fixture"}',
                     'passphrase = "private fixture"']:
            self.write(self.path,text)
            with self.subTest(text=text), self.assertRaisesRegex(ValueError,"sensitive") as e:
                self.call("read",path=self.path)
            self.assertNotIn("private fixture",str(e.exception))

    @needs_host_metadata
    def test_git_baseline_reads_disable_replacement_refs(self):
        actual=self.runner.run
        invocations=[]
        def record(argv,**kw):
            invocations.append(tuple(argv))
            return actual(argv,**kw)
        self.runner.run=record
        self.write("flake.nix","{ outputs = _: { val = 123; }; }\n")
        self.call("preview",**self.draft())
        for op in ("ls-files","rev-parse","ls-tree","cat-file"):
            self.assertTrue(any(op in cmd for cmd in invocations))
            self.assertTrue(all("--no-replace-objects" in cmd for cmd in invocations if op in cmd))

    def test_runtime_never_elevates_mutable_checkout(self):
        r=self.m.Runtime(git=GIT)
        sources=Path(self.tmp.name)/"source"
        sources.mkdir()
        (sources/"flake.nix").write_text("{}")
        (sources/"flake.lock").write_text("{}")
        immutable="/nix/store/"+"a"*32+"-source"
        built="/nix/store/"+"b"*32+"-nixos-system-fixture"
        drv="/nix/store/"+"c"*32+"-nixos-system-fixture.drv"
        commands=[]
        def run(argv,**kwargs):
            commands.append(tuple(argv))
            if "--help" in argv: return b"--store-path STORE_PATH"
            if "add-path" in argv: return immutable.encode()+b"\n"
            if "eval" in argv: return drv.encode()
            if "build" in argv: return json.dumps([{"drvPath":drv,"outputs":{"out":built}}]).encode()
            return b""
        r.run=run
        prep,actual_out=r.prepare(sources,"flake.nix","nixos")
        self.assertEqual(actual_out,built)
        r.activate(actual_out)
        self.assertTrue(any("--parse" in c for c in commands))
        self.assertTrue(any("eval" in c and any(immutable in a for a in c) for c in commands))
        self.assertTrue(any("build" in c and any(immutable in a for a in c) for c in commands))
        self.assertEqual(commands[-1][0],"/run/wrappers/bin/pkexec")
        self.assertEqual(commands[-1][1],"/run/current-system/sw/bin/nixos-rebuild")
        self.assertNotIn(str(sources), " ".join(commands[-1]))
        self.assertEqual(commands[-1][2:],("switch","--store-path",built))
        self.assertNotIn("--flake",commands[-1])


if __name__=="__main__":
    unittest.main()
