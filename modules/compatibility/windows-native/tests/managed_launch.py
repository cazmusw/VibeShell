"""Managed entry point: only disposable fake user-scope/runner fixtures run.
PE samples are synthetic and never opened by Wine.
"""
import json, os, sys, tempfile, subprocess, unittest, fcntl, time
from pathlib import Path
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
from windows.catalog import Catalog
from fixtures import pe
BIN=Path(sys.argv.pop(1)).absolute()
class Managed(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory();self.addCleanup(tmp.cleanup);self.p=Path(tmp.name)
        self.data=self.p/'data';self.data.mkdir(mode=0o700)
        self.db=Catalog(self.data);self.addCleanup(self.db.close)
        self.env={'HOME':str(self.p),'XDG_DATA_HOME':str(self.data),'PATH':'/no-programs','TEST':str(self.p)}
        for path in ('GE','wineland'):
            d=self.p/path;d.mkdir();(d/'proton').touch()
        self.script('systemctl','''if sys.argv[2]=="show":
    print("LoadState=not-found\\nActiveState=inactive")
    sys.exit(0)
sys.exit(3)''')
        self.script('systemd-run','''i=sys.argv.index("--"); cmd=sys.argv[i+1:]; os.execv(cmd[0],cmd)''')
        self.script('priv','''assert sys.argv[1:3]==["--no-new-privs","--"]; os.execv(sys.argv[3],sys.argv[3:])''')
        for n in ('umu','wine','staging','claude'):
            self.script(n,'''p=Path(os.environ["TEST"])
with (p/"calls").open("a") as out:
    out.write(json.dumps({"tool":Path(sys.argv[0]).name,"args":sys.argv[1:],"cwd":os.getcwd(),"prefix":os.environ["WINEPREFIX"],"proton":os.getenv("PROTONPATH"),"wine_debug":os.getenv("WINEDEBUG"),"java":os.getenv("JAVA_TOOL_OPTIONS")})+"\\n")
sys.exit(int(os.environ.get("TEST_STATUS","0")))''')
    def script(self,n,body):
        f=self.p/n;f.write_text(f'#!{sys.executable}\nimport os,sys,json,time,signal\nfrom pathlib import Path\n{body}\n');f.chmod(0o700)
    def create(self,n,payload=b'',selected=None):
        p=self.p/n;p.write_bytes(pe(payload=payload,section=b'.rsrc'));i=self.db.identity(p,selected=selected);return p,i
    def argv(self,*args):
        base=[BIN,'--managed','--wineland',self.p/'wineland','--wine-staging',self.p/'staging','--wine',self.p/'wine','--claude-installer',self.p/'claude',self.p/'priv',self.p/'umu',self.p/'GE',self.p/'systemd-run',self.p/'systemctl']
        return base+list(args)
    def cmd(self,*args,**kw):
        return subprocess.run(self.argv(*args),env=self.env|kw,capture_output=True,text=True,timeout=12)
    def call(self,*args,code=0,**kw):
        r=self.cmd(*args,**kw);self.assertEqual(r.returncode,code,(r.stdout,r.stderr,r.args));return r
    def reject(self,*args):
        r=self.cmd(*args);self.assertNotEqual(r.returncode,0,r);return r
    def calls(self):
        p=self.p/'calls';return [json.loads(x) for x in p.read_text().splitlines()] if p.exists() else []
    def test_registered_source_and_saved_runner(self):
        exe,app=self.create('Установленная ; app.exe')
        row=self.db.row(app);self.db.configure(app,{'runner':'wine-staging','arguments':['hello ; Ω','$(false)'],'logging':'quiet'})
        self.reject('--launch-id',app);self.assertEqual(self.calls(),[])
        self.call('--confirm','--launch-id',app)
        self.assertEqual(self.calls()[0],{'tool':'staging','args':[str(exe),'hello ; Ω','$(false)'],'cwd':str(self.p),'prefix':row['prefix_path'],'proton':None,'wine_debug':'-all','java':None})
        self.assertEqual(self.db.family(row['prefix']),'wine-staging')
        self.assertEqual(self.db.row(app)['id'],app);self.assertGreater(self.db.row(app)['last_launch'],0)
        self.call('--launch-id',app) # previously confirmed exact registered GUI.
        self.assertEqual(len(self.calls()),2)
        exe.write_bytes(pe()+b'substitution');self.reject('--confirm','--launch-id',app);self.assertEqual(len(self.calls()),2)
    def test_exclusive_launch_checks_orphan_sibling_scope(self):
        normal,sibling=self.create('other-app.exe')
        row=self.db.row(sibling)
        exe,app=self.create('Setup.exe',b'Inno Setup Setup Data',selected=row['prefix'])
        sibling_unit='mosaic-windows-'+sibling+'.scope'
        for state in ('active','activating','unknown','failed'):
            self.script('systemctl',f"""if sys.argv[2]=="show":
    print("LoadState=loaded")
    print("ActiveState="+({state!r} if sys.argv[-1]=={sibling_unit!r} else "inactive"))
    sys.exit(0)
sys.exit(3)""")
            self.reject('--confirm','--install','--launch-id',app)
            self.assertEqual(self.calls(),[])
        self.script('systemctl',"""if sys.argv[2]=="show":
    print("LoadState=not-found")
    print("ActiveState=inactive")
    sys.exit(0)
sys.exit(3)""")
        self.call('--confirm','--install','--launch-id',app)
        self.assertEqual(len(self.calls()),1)
    def test_exclusive_legacy_launch_checks_hash_sibling_and_alternate_uuid(self):
        exe=self.p/'LoliLand.exe';exe.write_bytes(pe())
        key=__import__('hashlib').sha256(os.fsencode(exe)).hexdigest()
        legacy=self.data/'mosaic-shell/windows-wine'/key;legacy.mkdir(parents=True,mode=0o700)
        proton=legacy.parent.parent/'windows-proton';proton.mkdir(mode=0o700)
        sibling=self.db.identity(exe,wine=True)
        setup,app=self.create('Setup.exe',b'Inno Setup Setup Data',selected=self.db.row(sibling)['prefix'])
        for unit in ('mosaic-windows-'+key+'.scope','mosaic-windows-'+app+'.scope'):
            self.script('systemctl',f"""if sys.argv[2]=="show":
    print("LoadState=loaded")
    print("ActiveState="+("active" if sys.argv[-1]=={unit!r} else "inactive"))
    sys.exit(0)
sys.exit(3)""")
            self.reject('--confirm','--install','--launch-id',app);self.assertEqual(self.calls(),[])
    def test_scope_unknown_timeout_and_source_change_during_sibling_check(self):
        normal,sibling=self.create('other.exe');row=self.db.row(sibling)
        exe,app=self.create('Setup.exe',b'Inno Setup Setup Data',selected=row['prefix'])
        for body in ('print("LoadState=loaded")','print("LoadState=loaded\\nActiveState=inactive") ; sys.exit(4)','time.sleep(30)'):
            self.script('systemctl',f"""if sys.argv[2]=="show":
    {body}
    sys.exit(0)
sys.exit(3)""")
            self.reject('--confirm','--install','--launch-id',app);self.assertEqual(self.calls(),[])
        self.script('systemctl',f"""if sys.argv[2]=="show":
    Path({str(exe)!r}).write_bytes(b"replaced")
    print("LoadState=loaded")
    print("ActiveState=inactive")
    sys.exit(0)
sys.exit(3)""")
        self.reject('--confirm','--install','--launch-id',app)
        self.assertEqual(self.calls(),[])
    def test_unknown_and_in_progress_catalog_states_cannot_launch(self):
        exe,app=self.create('state.exe')
        for state in ('running','installing','unrecognized-data','retired','removed'):
            self.db.db.execute('UPDATE applications SET status=? WHERE id=?',(state,app))
            self.reject('--confirm','--launch-id',app)
            self.assertEqual(self.calls(),[])
    def test_explicit_runner_choice_is_remembered_on_success(self):
        exe,app=self.create('choose.exe')
        self.call('--confirm','--runner','wine-staging','--launch-id',app)
        self.assertEqual(json.loads(self.db.row(app)['config'])['runner'],'wine-staging')
        self.call('--launch-id',app)
        self.assertEqual([x['tool'] for x in self.calls()],['staging','staging'])
        row=self.db.row(app);locks=self.data/'mosaic/windows/.locks'
        with (locks/('env-'+row['prefix'])).open('rb') as guard:
            fcntl.flock(guard,fcntl.LOCK_SH|fcntl.LOCK_NB)
            self.reject('--confirm','--runner','ge-proton','--launch-id',app)
        self.assertEqual(len(self.calls()),2)
    def test_installer_and_failure_never_replay(self):
        exe,app=self.create('Setup.exe',b'Inno Setup Setup Data')
        self.db.configure(app,{'runner':'ge-proton','arguments':['saved-not-for-install']})
        self.reject('--confirm','--launch-id',app);self.reject('--install','--launch-id',app);self.assertEqual(self.calls(),[])
        self.call('--confirm','--install','--launch-id',app,code=19,TEST_STATUS='19')
        self.assertEqual(len(self.calls()),1);self.assertEqual(self.calls()[0]['tool'],'umu');self.assertEqual(self.calls()[0]['args'],[str(exe)])
        self.assertEqual(self.db.row(app)['status'],'failed')
        self.assertEqual(json.loads(self.db.row(app)['config']),{})
        self.assertEqual(self.db.family(self.db.row(app)['prefix']),'ge-proton')
        self.call('--confirm','--install','--launch-id',app)
        self.assertEqual(self.db.row(app)['status'],'needs-discovery')
        self.assertEqual(len(self.calls()),2);self.assertEqual(self.db.row(app)['runner_version'],str(self.p/'GE'))
    def test_path_ambiguity_unregistered_and_unowned(self):
        exe,app=self.create('app.exe');other=self.db.identity(self.create('other.exe')[0]);prefix=self.db.row(other)['prefix']
        second=self.db.identity(exe,selected=prefix)
        self.assertNotEqual(app,second)
        self.reject('--confirm','--',str(exe))
        unknown=self.p/'unreviewed.exe';unknown.write_bytes(pe());self.reject('--confirm','--',str(unknown))
        self.assertEqual(self.calls(),[]);self.assertEqual(len(self.db.rows()),3)
        self.call('--confirm','--environment',prefix,'--',str(exe))
        self.assertEqual(self.calls()[0]['prefix'],self.db.row(second)['prefix_path'])
        target=self.p/'symlink.exe';target.symlink_to(exe);self.reject('--confirm','--',str(target));self.assertEqual(len(self.calls()),1)
    def test_active_environment_lock_and_duplicate_scope(self):
        exe,app=self.create('busy.exe');row=self.db.row(app)
        locks=self.data/'mosaic/windows/.locks';locks.mkdir(mode=0o700)
        with (locks/('env-'+row['prefix'])).open('wb') as lock:
            os.fchmod(lock.fileno(),0o600);fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
            self.reject('--confirm','--launch-id',app)
        self.assertFalse(self.calls())
        self.script('systemctl','sys.exit(0)')
        self.call('--confirm','--launch-id',app,code=75)
        self.assertFalse(self.calls())
    def test_path_formats_and_link_safety(self):
        reg=self.p/'settings Ω.reg';reg.write_text('Windows Registry Editor Version 5.00\n')
        app=self.db.identity(reg);self.reject('--launch-id',app)
        self.call('--confirm','--launch-id',app)
        self.assertEqual(self.calls()[-1]['args'],['regedit','Z:'+str(reg).replace('/','\\')])
        cmd=self.p/'bad&command.cmd';cmd.write_text('echo hi\n');app=self.db.identity(cmd)
        self.reject('--confirm','--launch-id',app);self.assertEqual(len(self.calls()),1)
    def test_changed_source_during_scope_query_is_not_run(self):
        exe,app=self.create('before-scope.exe')
        self.script('systemctl','Path(os.environ["CHANGE"]).write_bytes(b"replaced"); sys.exit(3)')
        result=self.cmd('--confirm','--launch-id',app,CHANGE=str(exe))
        self.assertNotEqual(result.returncode,0)
        self.assertEqual(self.calls(),[])
        self.assertIsNone(self.db.row(app)['last_launch'])
    def test_restart_revalidates_source_before_stopping_scope(self):
        exe,app=self.create('before-restart.exe')
        self.script('systemctl','''if sys.argv[2]=="stop":
    (Path(os.environ["TEST"])/"stopped").touch()
else:
    Path(os.environ["CHANGE"]).write_bytes(b"replaced")
sys.exit(0)''')
        result=self.cmd('--confirm','--restart','--launch-id',app,CHANGE=str(exe))
        self.assertNotEqual(result.returncode,0)
        self.assertFalse((self.p/'stopped').exists())
        self.assertEqual(self.calls(),[])
    def test_descendants_hold_env_and_app_guards_until_completion(self):
        exe,app=self.create('parent.exe')
        row=self.db.row(app);scope=self.p/'descendant'
        self.script('systemctl','sys.exit(0 if (Path(os.environ["TEST"])/"descendant").exists() else 3)')
        self.script('umu','(Path(os.environ["TEST"])/"descendant").touch(); sys.exit(0)')
        child=subprocess.Popen(self.argv('--confirm','--launch-id',app),env=self.env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
        try:
            until=time.monotonic()+3
            while not scope.exists() and time.monotonic()<until:time.sleep(.02)
            self.assertTrue(scope.exists())
            self.assertIsNone(child.poll())
            locks=self.data/'mosaic/windows/.locks'
            # The bootstrapper returned; prove both locks remain active.
            with (locks/('env-'+row['prefix'])).open('rb') as guard:
                with self.assertRaises(BlockingIOError):fcntl.flock(guard,fcntl.LOCK_EX|fcntl.LOCK_NB)
            with (locks/app).open('rb') as guard:
                with self.assertRaises(BlockingIOError):fcntl.flock(guard,fcntl.LOCK_EX|fcntl.LOCK_NB)
            self.assertIsNone(self.db.row(app)['last_launch'])
            scope.unlink()
            output=child.communicate(timeout=5)
            self.assertEqual(child.returncode,0,output)
            self.assertGreater(self.db.row(app)['last_launch'],0)
        finally:
            scope.unlink(missing_ok=True)
            if child.poll() is None:child.kill();child.communicate(timeout=5)
    def test_legacy_guard_and_special_runner(self):
        exe=self.p/'LoliLand.exe';exe.write_bytes(pe())
        key=__import__('hashlib').sha256(os.fsencode(exe)).hexdigest()
        legacy=self.data/'mosaic-shell/windows-wine'/key;legacy.mkdir(parents=True,mode=0o700)
        proton=legacy.parent.parent/'windows-proton';proton.mkdir(mode=0o700)
        app=self.db.identity(exe,wine=True)
        self.assertEqual(self.db.row(app)['legacy'],1)
        self.call('--confirm','--launch-id',app)
        self.assertEqual(self.calls()[-1]['tool'],'wine')
        self.assertEqual(self.calls()[-1]['prefix'],str(legacy))
        self.assertIn('jdk.net.unixdomain.tmpdir',self.calls()[-1]['java'])
        self.assertTrue((proton/'.locks'/key).exists())
        self.assertFalse((self.data/'mosaic/windows/.locks'/app).exists())
    def test_msi_maintenance_snapshot_and_missing_main(self):
        dummy,app=self.create('original.exe')
        row=self.db.row(app);root=Path(row['prefix_path']);target=root/'drive_c/Program Files/App/Main.exe'
        target.parent.mkdir(parents=True)
        self.db.db.execute('UPDATE applications SET executable=?,cwd=?,status=?,uninstall=? WHERE id=?',(str(target),str(target.parent),'installed','MsiExec.exe /I {12345678-1234-1234-1234-123456789abc}',app))
        self.db.configure(app,{'runner':'ge-proton','arguments':['forbidden on maintenance'],'desktop':'1920x1080'})
        plan=json.loads(self.call('--repair-preview',app).stdout)
        self.assertEqual(plan['command'],['msiexec','/f','{12345678-1234-1234-1234-123456789abc}'])
        self.reject('--repair-id',app,'--approved-plan',plan['approval'])
        self.reject('--repair-id',app,'--confirm','--approved-plan','stale')
        self.assertEqual(self.calls(),[])
        self.call('--repair-id',app,'--confirm','--approved-plan',plan['approval'])
        self.assertEqual(self.calls()[-1]['args'],plan['command'])
        self.assertEqual(self.db.row(app)['status'],'needs-discovery')
        plan=json.loads(self.call('--uninstall-preview',app).stdout)
        self.db.db.execute('UPDATE applications SET uninstall=? WHERE id=?',('MsiExec.exe /I {12345678-1234-1234-1234-123456789bbb}',app))
        self.reject('--uninstall-id',app,'--confirm','--approved-plan',plan['approval'])
        self.assertEqual(len(self.calls()),1)
        plan=json.loads(self.call('--uninstall-preview',app).stdout)
        self.call('--uninstall-id',app,'--confirm','--approved-plan',plan['approval'])
        self.assertEqual(self.calls()[-1]['args'],plan['command'])
        self.assertEqual(self.db.row(app)['status'],'uninstall-returned')
        self.assertTrue(root.exists())
    def test_no_catalog_python_or_unknown_dispatch(self):
        r=self.call('--list');self.assertEqual(json.loads(r.stdout),[])
        exe,app=self.create('BadArm.exe');exe.write_bytes(pe(0xaa64));self.reject('--confirm','--launch-id',app)
        self.reject('--unknown');self.assertEqual(self.calls(),[])
if __name__=='__main__':unittest.main()
