"""Explicit native review UI + native catalog on disposable XDG fixtures.
Only dialog replies/legacy service are simulated. No Windows program executes.
"""
import hashlib, json, os, re, sqlite3, struct, subprocess, sys, tempfile, unittest
from pathlib import Path
UI=Path(sys.argv.pop(1)).absolute();CAT=Path(sys.argv.pop(1)).absolute()
SCOPE_FIXTURE='--scope-fixture' in sys.argv
if SCOPE_FIXTURE:sys.argv.remove('--scope-fixture')
NO_COMPONENT='--missing-component' in sys.argv
if NO_COMPONENT:sys.argv.remove('--missing-component')

def pe():
    p=bytearray(1024);p[:2]=b'MZ';struct.pack_into('<I',p,60,128)
    struct.pack_into('<4sHHIIIHH',p,128,b'PE\x00\x00',0x8664,1,1,0,0,240,0x22)
    o=152;struct.pack_into('<H',p,o,0x20b);struct.pack_into('<I',p,o+16,4096);struct.pack_into('<II',p,o+32,4096,512)
    struct.pack_into('<II',p,o+56,8192,512);struct.pack_into('<H',p,o+68,2);struct.pack_into('<I',p,o+108,16)
    struct.pack_into('<8sIIIIIIHHI',p,o+240,b'.text',512,4096,512,512,0,0,0,0,0x60000020);return bytes(p)

class NativeUi(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory();self.addCleanup(tmp.cleanup);self.home=Path(tmp.name)
        self.data=self.home/'data';self.data.mkdir();self.root=self.data/'mosaic/windows';self.bin=self.home/'bin';self.bin.mkdir()
        self.env={'HOME':str(self.home),'XDG_DATA_HOME':str(self.data),'PATH':str(self.bin),'LANG':'C','QUEUE':str(self.home/'queue'),'BAD':str(self.home/'bad'),'LEGACY':str(self.home/'legacy'),'DIALOGS':str(self.home/'dialogs')}
        self.write('zenity', '''import json,os,sys
from pathlib import Path
q=Path(os.environ['QUEUE']); seq=json.loads(q.read_text());a=sys.argv[1:]
def bad(detail):
    with open(os.environ['BAD'],'a') as f: print(detail,file=f)
    raise SystemExit(90)
with open(os.environ['DIALOGS'],'a') as f: print(json.dumps(a),file=f)
if not seq:bad(a)
kind,need,reply=seq.pop(0)
if kind!=a[0] or not all(any(s in x for x in a) for s in need):bad((kind,need,a))
if kind=='--question' and '--default-cancel' not in a:bad(a)
q.write_text(json.dumps(seq))
if reply is None:raise SystemExit(1)
if reply=='__mutate__':
    with open(os.environ['MUTATE'],'ab') as f:f.write(b'replacement')
    reply=''
print(reply)
''')
        self.write('mosaic-windows-service-v1', '''import os,sys
from pathlib import Path
p=Path(os.environ['LEGACY']);p.write_text(' '.join(sys.argv[1:]));assert sys.argv[1:]==['--list'];print('[]')
''')
    def write(self,name,s):
        p=self.bin/name;p.write_text('#!'+sys.executable+'\n'+s);p.chmod(0o700)
    def cat(self,*a):
        return json.loads(subprocess.check_output([CAT,*map(str,a)],env=self.env))
    def run_ui(self,seq,ok=True,args=('--native-manage',)):
        q=Path(self.env['QUEUE']);q.write_text(json.dumps(seq));p=subprocess.run([UI,'--en',*args],env=self.env,capture_output=True,text=True,timeout=25)
        bad=Path(self.env['BAD']);self.assertFalse(bad.exists(),bad.read_text() if bad.exists() else '')
        self.assertEqual(p.returncode==0,ok,(p.stderr,q.read_text()));self.assertEqual(json.loads(q.read_text()),[])
        if args==('--native-manage',):self.assertFalse(Path(self.env['LEGACY']).exists())
    def menu(self,action):return ('--list',['Native Windows catalog'],action)
    def appmenu(self,action):return ('--list',['Recorded state'],action)
    def init(self):return self.cat('--init-catalog','--confirm')
    def source(self,name='setup.exe'):
        p=self.data/name;p.write_bytes(pe());return p
    def legacy_prefix(self):
        p=self.data/'mosaic-shell/windows-wine'/('a'*64);p.mkdir(parents=True);return p
    def app(self,prefix,name='Example'):
        p=prefix/'drive_c/Program Files'/name/(name+'.exe');p.parent.mkdir(parents=True);p.write_bytes(pe())
        reg=prefix/'system.reg';v=str(p.relative_to(prefix/'drive_c')).replace('/',r'\\')
        with reg.open('a') as f:f.write('[Software\\\\Microsoft\\\\Windows\\\\CurrentVersion\\\\Uninstall\\\\'+name+'] 1\n"DisplayName"="'+name+'"\n"DisplayIcon"="C:'+r'\\'+v+',0"\n"DisplayVersion"="1.0"\n')
        return p
    def register(self,p):
        q=self.cat('--identity-preview','--new-environment','--',p)
        return self.cat('--identity','--confirm','--approved-plan',q['approval'],'--new-environment','--',p)
    @unittest.skipUnless(NO_COMPONENT,'requires UI compiled without native catalog')
    def test_missing_native_component_never_calls_legacy(self):
        self.run_ui([('--error',['Native catalog unavailable','legacy launcher will not be invoked'],'')],False)
        self.assertFalse(self.root.exists())
    def test_explicit_native_init_and_legacy_default(self):
        self.run_ui([self.menu('init'),('--question',['Initialize the native catalog'],None)])
        self.assertFalse(self.root.exists())
        self.run_ui([self.menu('init'),('--question',['Initialize the native catalog'],''),('--info',['Catalog initialized'],'')])
        self.assertTrue((self.root/'applications.db').exists())
        self.run_ui([('--list',['Native Windows catalog','Open Windows file'],None)],args=('--manage',))
        self.assertEqual(Path(self.env['LEGACY']).read_text(),'--list')
    def test_migration_cancel_and_exact_apply(self):
        self.init();prefix=self.legacy_prefix();p=self.app(prefix);save=prefix/'save.dat';save.write_bytes(b'keep')
        ask=('--question',['Import metadata only',str(prefix),str(p),'Example'],None)
        self.run_ui([self.menu('migrate'),ask]);self.assertEqual(self.cat('--list'),[])
        self.run_ui([self.menu('migrate'),(ask[0],ask[1],''),('--info',['Added: 1','Preserved: 0'],'')])
        self.assertEqual(len(self.cat('--list')),1);self.assertEqual(p.read_bytes(),pe());self.assertEqual(save.read_bytes(),b'keep')
    def test_stale_migration_plan_not_applied(self):
        self.init();prefix=self.legacy_prefix();p=self.app(prefix);self.env['MUTATE']=str(p)
        self.run_ui([self.menu('migrate'),('--question',['Import metadata only',str(p)],'__mutate__'),('--error',['review','changed'],'')],False)
        self.assertEqual(self.cat('--list'),[]);self.assertEqual(p.read_bytes(),pe()+b'replacement')
    def test_explicit_selected_environment_and_rescan(self):
        self.init();p=self.source()
        self.run_ui([self.menu('identity'),('--file-selection',[],str(p)),('--list',['Choose an environment','New private environment'],'new'),('--question',['Register without running Windows',str(p),'New private environment'],''),('--info',['Catalog record registered','not installed'],'')])
        old=self.cat('--list')[0];self.assertEqual(old['executable'],str(p))
        self.run_ui([self.menu('identity'),('--file-selection',[],str(p)),('--list',['Choose an environment',old['prefix']],old['prefix']),('--question',['Register without running Windows',str(p),old['prefix'],old['prefix_path']],''),('--info',[old['id'],'Catalog record registered'],'')])
        self.assertEqual([r['id'] for r in self.cat('--list')],[old['id']]);self.assertNotIn(old['status'],('installed','running'))
        target=self.app(Path(old['prefix_path']))
        self.run_ui([self.menu(old['id']),self.appmenu('rescan'),('--question',['Import metadata only',str(target)],''),('--info',['Added: 1'],'')])
        self.assertEqual(len(self.cat('--list')),2);self.assertTrue(target.exists())
    def maintenance_fixture(self):
        self.init();source=self.source();a=self.register(source);prefix=Path(next(r['prefix_path'] for r in self.cat('--list') if r['id']==a['id']));target=self.app(prefix)
        q=self.cat('--rescan-preview',a['id']);self.cat('--rescan-id',a['id'],'--confirm','--approved-plan',q['approval'])
        app=next(r for r in self.cat('--list') if r['executable']==str(target));save=prefix/'save.dat';save.write_bytes(b'keep save')
        with sqlite3.connect(self.root/'applications.db') as db:
            db.execute('update applications set status=? where id=?',('installer-finished',a['id']));db.execute('update applications set uninstall=? where id=?',('MsiExec.EXE /I{12345678-1234-1234-1234-123456789abc}',app['id']))
        return app,source,target,save,prefix
    def test_uninstaller_and_repair_are_review_only(self):
        app,source,target,save,prefix=self.maintenance_fixture();before=self.cat('--list')
        for action,arg in [('uninstall','/x'),('repair','/f')]:
            self.run_ui([self.menu(app['id']),self.appmenu(action),('--info',['Read-only',arg,'msiexec','No Windows process was launched'],'')])
        self.assertEqual(self.cat('--list'),before);self.assertTrue(source.exists());self.assertTrue(target.exists());self.assertEqual(save.read_bytes(),b'keep save')
    def test_retirement_cancel_preserves_environment(self):
        app,source,target,save,prefix=self.maintenance_fixture();before=self.cat('--list')
        self.run_ui([self.menu(app['id']),self.appmenu('retire'),('--question',['Move the entire environment to backup',str(prefix),app['id'],'saves'],None)])
        self.assertEqual(self.cat('--list'),before);self.assertTrue(prefix.exists());self.assertTrue(source.exists());self.assertEqual(save.read_bytes(),b'keep save')
    def recovery_journal(self):
        views=[json.loads(line) for line in Path(self.env['DIALOGS']).read_text().splitlines()]
        text=next(x for x in reversed(views[-1]) if 'Recovery journal:' in x)
        return re.search(r'Recovery journal: ([a-f0-9-]{36})',text).group(1)
    def test_retirement_unverified_or_active_scope_blocks(self):
        app,source,target,save,prefix=self.maintenance_fixture();before=self.cat('--list')
        if SCOPE_FIXTURE:
            scopes=self.data/'scope-fixtures';scopes.mkdir();(scopes/app['id']).write_text('active')
        self.run_ui([self.menu(app['id']),self.appmenu('retire'),('--question',['Move the entire environment to backup',str(prefix)],''),('--error',['Native operation did not confirm success','scope'],'')],False)
        self.assertEqual(self.cat('--list'),before);self.assertTrue(source.exists());self.assertTrue(target.exists());self.assertEqual(save.read_bytes(),b'keep save')
    @unittest.skipUnless(SCOPE_FIXTURE,'requires explicit synthetic inactive-scope provider')
    def test_retire_and_restore_actual_files_with_exact_tokens(self):
        app,source,target,save,prefix=self.maintenance_fixture();before=self.cat('--list')
        self.run_ui([self.menu(app['id']),self.appmenu('retire'),('--question',['Move the entire environment to backup',str(prefix),app['id']],''),('--info',['Move to backup confirmed','Recovery journal'],'')])
        j=self.recovery_journal();self.assertFalse(prefix.exists());self.assertTrue(source.exists())
        back=Path(next(r['prefix_path'] for r in self.cat('--list') if r['id']==app['id']));self.assertEqual((back/save.relative_to(prefix)).read_bytes(),b'keep save')
        self.run_ui([self.menu('restore'),('--entry',['Recovery journal UUID'],j),('--question',['Restore the original location',str(prefix),str(back),j],''),('--info',['Restore confirmed',str(prefix)],'')])
        self.assertEqual(self.cat('--list'),before);self.assertEqual(save.read_bytes(),b'keep save');self.assertEqual(target.read_bytes(),pe())
    @unittest.skipUnless(SCOPE_FIXTURE,'requires explicit synthetic inactive-scope provider')
    def test_single_leftover_backup_and_restore(self):
        app,source,target,save,prefix=self.maintenance_fixture()
        with sqlite3.connect(self.root/'applications.db') as db:db.execute('update applications set status=? where id=?',('uninstall-returned',app['id']))
        before=self.cat('--list')
        # Native discovery never manufactures proof that a file belongs to this
        # app. The initial rescan-only fixture must be refused without mutation.
        self.run_ui([self.menu(app['id']),self.appmenu('leftovers'),('--error',['Native operation did not confirm success'],'')],False)
        self.assertEqual(self.cat('--list'),before);self.assertEqual(target.read_bytes(),pe())
        # Represent a pre-existing, verified legacy v1 ownership record using
        # the exact bytes of this disposable test-only file.
        with sqlite3.connect(self.root/'applications.db') as db:
            db.execute('insert into owned(id,executable,proof) values(?,?,?)',(app['id'],str(target),json.dumps({'size':target.stat().st_size,'sha256':hashlib.sha256(target.read_bytes()).hexdigest()})))
        self.run_ui([self.menu(app['id']),self.appmenu('leftovers'),('--question',['Move only this verified file to backup',str(target),'1024 B'],''),('--info',['Move to backup confirmed','Recovery journal'],'')])
        j=self.recovery_journal();self.assertFalse(target.exists());self.assertTrue(source.exists());self.assertEqual(save.read_bytes(),b'keep save')
        self.run_ui([self.menu('restore-file'),('--entry',['Recovery journal UUID'],j),('--question',['Restore the original location',str(target),j],''),('--info',['Restore confirmed',str(target)],'')])
        self.assertEqual(self.cat('--list'),before);self.assertEqual(target.read_bytes(),pe());self.assertEqual(save.read_bytes(),b'keep save')
if __name__=='__main__':unittest.main()
