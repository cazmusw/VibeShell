"""Existing v1 data, legacy prefixes and real Rust CLI on isolated XDG fixtures."""
from pathlib import Path
import tempfile, os, sys, json, sqlite3, subprocess, unittest, struct, hashlib
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
from windows.catalog import Catalog, signature
from fixtures import pe
BINARY=Path(sys.argv.pop(1)).absolute()
class NativeLifecycle(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup)
        self.data=Path(self.tmp.name)/"data";self.data.mkdir()
        self.root=self.data/'mosaic/windows'
    def call(self,*args,ok=True):
        p=subprocess.run([BINARY,*args],text=True,capture_output=True,env={'XDG_DATA_HOME':str(self.data),'PATH':'/no-programs','HOME':self.tmp.name})
        if not ok:
            self.assertNotEqual(p.returncode,0);self.assertFalse(p.stdout);return
        self.assertEqual(p.returncode,0,p.stderr);return json.loads(p.stdout)
    def prefix(self, key='a'):
        pref=self.data/'mosaic-shell/windows-wine'/(key*64);pref.mkdir(parents=True)
        return pref
    def add(self,prefix,name='First'):
        app=prefix/'drive_c/Program Files'/name/(name+'.exe')
        app.parent.mkdir(parents=True);app.write_bytes(pe())
        # unverified metadata only, executable identified separately
        reg=prefix/'system.reg'
        v=str(app.relative_to(prefix/'drive_c')).replace('/',r'\\')
        with reg.open('a') as fd:
            fd.write('[Software\\\\Microsoft\\\\Windows\\\\CurrentVersion\\\\Uninstall\\\\'+name+'] 1\n"DisplayName"="'+name+'"\n"DisplayIcon"="C:'+r'\\'+v+',0"\n"DisplayVersion"="1.0"\n')
        return app
    def link(self,pref,target,name):
        desktop=pref/'drive_c/users/user/Desktop';desktop.mkdir(parents=True,exist_ok=True)
        path=desktop/(name+'.lnk')
        h=bytearray(76);h[:20]=bytes.fromhex('4c0000000114020000000000c000000000000046')
        struct.pack_into('<I',h,20,2)
        p=b'C:\\'+str(target.relative_to(pref/'drive_c')).replace('/','\\').encode()+b'\0'
        u=bytearray(28);struct.pack_into('<IIIII',u,0,28+len(p)+1,28,1,0,28);struct.pack_into('<I',u,24,28+len(p))
        path.write_bytes(h+u+p+b'\0')
        return path
    def init(self):
        self.call('--init-catalog','--confirm')
    def review(self):
        return self.call('--migrate-preview')
    def import_(self,plan,ok=True):
        return self.call('--migrate','--confirm','--approved-plan',plan['approval'],ok=ok)
    def rows(self):
        return self.call('--list')
    def test_init_idempotent(self):
        self.assertEqual(self.rows(),[]);self.assertFalse(self.root.exists())
        self.call('--init-catalog',ok=False);self.assertFalse(self.root.exists())
        self.init();self.assertEqual(self.rows(),[]);db=self.root/'applications.db'
        by=db.read_bytes();self.init();self.assertEqual(db.read_bytes(),by)
        old=Catalog(self.data);self.addCleanup(old.close);self.assertEqual(old.rows(),[])
        old.db.execute('pragma user_version=9');by=db.read_bytes()
        self.call('--init-catalog','--confirm',ok=False);self.assertEqual(db.read_bytes(),by)
    def test_shared_import_and_backup(self):
        self.init();pref=self.prefix();a=self.add(pref)
        b=pref/'drive_c/Program Files/B/Second.exe';b.parent.mkdir(parents=True);b.write_bytes(pe(0x14c))
        self.link(pref,b,'Second')
        keep=pref/'keep-user.dat';keep.write_bytes(b'personal saved data')
        self.assertEqual(self.rows(),[])
        plan=self.review();self.assertEqual(len(plan['entries']),2);self.assertEqual(self.rows(),[])
        result=self.import_(plan);self.assertEqual(result['added'],2)
        self.assertIsNotNone(result['backup']);self.assertEqual(keep.read_bytes(),b'personal saved data')
        old=Catalog(self.data);self.addCleanup(old.close)
        rows=old.rows();self.assertEqual(len(rows),2);self.assertEqual(len({r['prefix'] for r in rows}),1);self.assertEqual(len({r['id'] for r in rows}),2)
        self.assertTrue(all(r['legacy']==1 for r in rows));self.assertEqual({r['signature'] for r in rows},{signature(a),signature(b)})
        oldrow=next(r for r in rows if r['executable']==str(a));old.configure(oldrow['id'],{'runner':'wine-staging','arguments':['hello']})
        again=self.import_(self.review());self.assertEqual(again['added'],0);self.assertEqual({r['id'] for r in old.rows()},{r['id'] for r in rows})
        self.assertEqual(old.row(oldrow['id'])['runner'],'wine-staging')
        backup=sqlite3.connect(result['backup']);self.addCleanup(backup.close)
        self.assertEqual(backup.execute('pragma integrity_check').fetchone()[0],'ok');self.assertEqual(backup.execute('select count(*) from applications').fetchone()[0],0)
    def test_stale_review_and_refusal(self):
        self.init();pref=self.prefix();a=self.add(pref);plan=self.review();a.write_bytes(pe()+b'substitution')
        self.import_(plan,ok=False);self.assertEqual(self.rows(),[])
        self.import_(self.review());self.assertEqual(len(self.rows()),1)
        plan=self.review();self.add(pref,'Other');self.import_(plan,ok=False);self.assertEqual(len(self.rows()),1)
    def test_symlink_and_unc_not_adopted(self):
        self.init();pref=self.prefix();hidden=self.data/'outside.exe';hidden.write_bytes(pe())
        app=pref/'drive_c/Program Files/Evil/Bad.exe';app.parent.mkdir(parents=True);app.symlink_to(hidden)
        self.link(pref,app,'Attack')
        plan=self.review();self.assertEqual(plan['entries'],[]);self.import_(plan)
        self.assertEqual(self.rows(),[]);self.assertTrue(hidden.exists())
    def test_rescan_existing_prefix(self):
        old=Catalog(self.data);self.addCleanup(old.close)
        source=self.data/'installer.exe';source.write_bytes(pe())
        ident=old.identity(source);pref=old.prefix(ident);app=self.add(pref)
        p=self.call('--rescan-preview',ident)
        self.call('--rescan-id',ident,'--confirm','--approved-plan',p['approval'])
        rows=old.rows();self.assertEqual(len(rows),2);self.assertEqual(len({r['prefix'] for r in rows}),1)
        self.assertEqual(next(r for r in rows if r['status']=='installed')['executable'],str(app))
        self.assertEqual(old.row(ident)['executable'],str(source))
    def identity_preview(self,path,*opts):
        return self.call('--identity-preview',*opts,'--',str(path))
    def identity(self,path,plan,*opts,ok=True):
        return self.call('--identity','--confirm','--approved-plan',plan['approval'],*opts,'--',str(path),ok=ok)
    def test_selected_identity_and_rename(self):
        old=Catalog(self.data);self.addCleanup(old.close)
        source=self.data/'setup.exe';source.write_bytes(pe())
        p=self.identity_preview(source,'--new-environment')
        first=self.identity(source,p,'--new-environment')
        row=old.row(first['id']);prefix=row['prefix']
        self.assertEqual(row['signature'],signature(source))
        self.assertEqual(self.identity(source,self.identity_preview(source,'--environment',prefix),'--environment',prefix)['id'],first['id'])
        old.configure(first['id'],{'runner':'ge-proton','arguments':['hello']})
        renamed=source.with_name('renamed.exe');source.rename(renamed)
        self.assertEqual(self.identity(renamed,self.identity_preview(renamed,'--environment',prefix),'--environment',prefix)['id'],first['id'])
        self.assertEqual(old.row(first['id'])['runner'],'ge-proton')
        self.assertEqual(old.row(first['id'])['executable'],str(renamed))
        second=self.identity(renamed,self.identity_preview(renamed,'--new-environment'),'--new-environment')
        self.assertNotEqual(second['id'],first['id'])
        preview=self.identity_preview(renamed)
        self.assertEqual(preview['action'],'choose-environment');self.assertEqual(len(preview['candidates']),2);self.assertIsNone(preview['approval'])
        self.assertEqual(len(old.rows()),2)
    def test_registration_stale_and_active_prefix(self):
        import fcntl
        old=Catalog(self.data);self.addCleanup(old.close)
        source=self.data/'setup.exe';source.write_bytes(pe())
        p=self.identity_preview(source,'--new-environment');source.write_bytes(pe()+b'substitution')
        self.identity(source,p,'--new-environment',ok=False);self.assertEqual(old.rows(),[])
        id=old.identity(source);row=old.row(id)
        lockdir=self.root/'.locks';lockdir.mkdir(mode=0o700,exist_ok=True)
        other=self.data/'another.exe';other.write_bytes(pe(0x14c))
        p=self.identity_preview(other,'--environment',row['prefix'])
        with (lockdir/('env-'+row['prefix'])).open('wb') as lock:
            os.fchmod(lock.fileno(),0o600);fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
            self.identity(other,p,'--environment',row['prefix'],ok=False)
        self.assertEqual(len(old.rows()),1)
    def test_shortcut_atomic_opaque(self):
        old=Catalog(self.data);self.addCleanup(old.close)
        source=self.data/'setup.exe';source.write_bytes(pe());ident=old.identity(source)
        old.db.execute("update applications set name=? where id=?",("Friendly\nExec=unexpected%f",ident))
        self.call('--shortcut-id',ident,ok=False)
        out=Path(self.call('--shortcut-id',ident,'--confirm')['path'])
        data=out.read_text()
        self.assertIn("Exec=mosaic-umu-run --launch-id "+ident+"\n",data)
        self.assertNotIn(str(source),data)
        self.assertEqual(len([s for s in data.splitlines() if s.startswith('Exec=')]),1)
        self.assertEqual(out.stat().st_mode & 0o777,0o600)
        self.assertEqual(self.call('--shortcut-id',ident,'--confirm')['path'],str(out))
        out.write_bytes(b'customized');self.call('--shortcut-id',ident,'--confirm',ok=False)
        self.assertEqual(out.read_bytes(),b'customized')
    def test_orphan_database_sidecars(self):
        self.root.mkdir(parents=True,mode=0o700)
        side=self.root/'applications.db-wal';side.write_bytes(b'old WAL')
        self.call('--init-catalog','--confirm',ok=False);self.assertEqual(side.read_bytes(),b'old WAL')
        self.assertFalse((self.root/'applications.db').exists())
    def test_import_backup_wal_and_unchanged_idempotence(self):
        old=Catalog(self.data);self.addCleanup(old.close)
        old.db.execute('pragma journal_mode=WAL')
        src=self.data/'existing.exe';src.write_bytes(pe());ident=old.identity(src)
        old.event(ident,'visible only in current committed WAL')
        pref=self.prefix();self.add(pref)
        result=self.import_(self.review());self.assertEqual(result['added'],1)
        backup=sqlite3.connect(result['backup']);self.addCleanup(backup.close)
        self.assertEqual(backup.execute('select id from applications').fetchall(),[(ident,)])
        self.assertEqual(backup.execute('select event from events').fetchall(),[('visible only in current committed WAL',)])
        self.assertEqual(backup.execute('pragma integrity_check').fetchone()[0],'ok')
        count=len(list((self.root/'backups').iterdir()))
        again=self.import_(self.review());self.assertIsNone(again['backup']);self.assertEqual(len(list((self.root/'backups').iterdir())),count)
    def test_import_new_database_identity_requires_review(self):
        self.init();pref=self.prefix();self.add(pref);plan=self.review()
        db=self.root/'applications.db'
        original=db.read_bytes();other=self.root/'fresh.tmp';other.write_bytes(original);other.chmod(0o600);other.replace(db)
        self.import_(plan,ok=False);self.assertEqual(self.rows(),[])
if __name__=='__main__':unittest.main()
