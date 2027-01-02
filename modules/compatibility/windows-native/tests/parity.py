"""Black-box compatibility on disposable v1 data, not a mock of the Rust service."""
from pathlib import Path
import tempfile, os, sys, json, sqlite3, subprocess, unittest
sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
from windows.catalog import Catalog
from windows import runners

BINARY=Path(sys.argv.pop(1)).absolute()
class Native(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.data=Path(self.tmp.name)
        self.db=Catalog(self.data)
        self.addCleanup(self.db.close)
        exe=self.data/'Пример portable.exe'; exe.write_bytes(b'local functional fixture')
        self.ident=self.db.identity(exe)
        self.prefix=self.db.prefix(self.ident)
        (self.prefix/'drive_c').mkdir()
        other=self.data/'Another tool.exe'; other.write_bytes(b'other')
        self.second=self.db.identity(other,selected=self.db.row(self.ident)['prefix'])
        for i in range(60): self.db.event(self.ident,'test '+str(i))
    def call(self,*args,ok=True):
        p=subprocess.run([BINARY,*args],text=True,capture_output=True,env={'XDG_DATA_HOME':str(self.data),'PATH':'/no-programs'})
        if not ok:
            self.assertNotEqual(p.returncode,0); self.assertFalse(p.stdout); return
        self.assertEqual(p.returncode,0,p.stderr); return json.loads(p.stdout)
    def test_inventory(self):
        self.assertEqual(self.call('--list'),self.db.rows())
        self.assertEqual(self.call('--logs-id',self.ident),[dict(r) for r in self.db.db.execute('select at,event from events where app=? order by seq desc limit 50',(self.ident,))])
        self.assertEqual(self.call('--folder-id',self.ident),{'uri':(self.prefix/'drive_c').as_uri()})
        self.call('--logs-id',"' or 1=1 --",ok=False)
    def test_readonly_bounds(self):
        original=self.db.db.execute('pragma user_version').fetchone()[0]
        self.db.db.execute('pragma user_version=9'); self.call('--list',ok=False)
        self.assertEqual(self.db.db.execute('pragma user_version').fetchone()[0],9)
        self.db.db.execute(f'pragma user_version={original}')
        path=self.db.root/'applications.db'
        link=self.db.root/'link'; os.link(path,link); self.call('--list',ok=False)
        link.unlink(); self.assertEqual(self.call('--list'),self.db.rows())
        path.rename(link); path.symlink_to(link); self.call('--list',ok=False)
    def test_config_rollback(self):
        target={'runner':'wine-staging','arguments':['hello','a b','кириллица'],'display':'xwayland'}
        self.call('--config-id',self.ident,'--configuration',json.dumps(target),ok=False)
        self.call('--config-id',self.ident,'--confirm','--configuration',json.dumps(target))
        self.assertEqual(json.loads(self.db.row(self.ident)['config']),runners.config(json.dumps(target)))
        self.assertEqual(self.db.row(self.second)['runner'],'auto')
        self.call('--rollback-id',self.ident,'--confirm')
        self.assertEqual(self.db.row(self.ident)['config'],'{}')
        self.assertEqual(self.db.row(self.ident)['runner'],'auto')
        for bad in [{'scale':200},{'runner':'arbitrary'},{'environment':{'LD_PRELOAD':'/bad'}},{'arguments':[2]},{'extra':True}]:
            self.call('--config-id',self.ident,'--configuration',json.dumps(bad),'--confirm',ok=False)
        self.assertEqual(self.db.row(self.ident)['config'],'{}')
    def test_snapshot(self):
        self.call('--backup-catalog',ok=False)
        self.db.db.execute('pragma journal_mode=WAL')
        self.db.event(self.ident,'wal-visible')
        dbfile=Path(self.call('--backup-catalog','--confirm')['backup'])
        self.assertTrue(dbfile.is_relative_to(self.db.root/'backups')); self.assertEqual(dbfile.stat().st_mode & 0o777,0o600)
        # Real old implementation opens the snapshot as its catalog, not a JSON export.
        restore=self.data/'restored'; restored=Catalog(restore); restored.close()
        (restore/'mosaic/windows/applications.db').write_bytes(dbfile.read_bytes())
        restored=Catalog(restore)
        try:
            self.assertEqual(restored.rows(),self.db.rows())
            self.assertEqual([tuple(x) for x in restored.db.execute('select * from events')],[tuple(x) for x in self.db.db.execute('select * from events')])
            self.assertEqual(restored.db.execute('pragma integrity_check').fetchone()[0],'ok')
        finally: restored.close()
    def test_symlink_folder(self):
        (self.prefix/'drive_c').rmdir(); (self.prefix/'drive_c').symlink_to(self.data)
        self.call('--folder-id',self.ident,ok=False)
    def test_reject_unsafe_schema(self):
        self.db.db.execute('create trigger unwanted after update on applications begin delete from events; end')
        self.call('--config-id',self.ident,'--configuration','{"runner":"wine-staging"}','--confirm',ok=False)
        self.assertEqual(self.db.row(self.ident)['runner'],'auto')
        self.assertEqual(self.db.db.execute('select count(*) from events').fetchone()[0],60)

if __name__=='__main__': unittest.main()
