"""Integration with real same-filesystem XDG Trash. Synthetic paths and an empty PATH."""
import json, os, sys, tempfile, subprocess, unittest, urllib.parse
from pathlib import Path
from fixtures import pe
BINARY=Path(sys.argv.pop(1)).absolute()
class Downloads(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory();self.addCleanup(tmp.cleanup)
        self.home=Path(tmp.name)
        self.data=self.home/'.local/share'
        self.root=self.data/'mosaic/windows'
        self.managed=self.root/'downloads'
        self.other=self.home/'Downloads'
        self.tokens={}
        self.env={'HOME':str(self.home),'XDG_DATA_HOME':str(self.data),'PATH':''}
        for p in (self.managed,self.other):p.mkdir(mode=0o700,parents=True)
        self.root.chmod(0o700)
    def command(self,*args,ok=True):
        if args[0] in ('trash','permanent','hide'):
            preview=self.command('preview',*args[2:])
            args=(*args[:2],*[row['approval'] for row in preview['rows']])
        p=subprocess.run([BINARY,'--downloads',*map(str,args)],env=self.env,text=True,capture_output=True,timeout=4)
        if not ok:
            self.assertNotEqual(p.returncode,0);return
        self.assertEqual(p.returncode,0,p.stderr);return json.loads(p.stdout)
    def record(self,p,state='installed',kind='installer',origin='vendor'):
        p.write_bytes(pe(section=b'.rsrc',payload=b'InstallShield') if kind=='installer' else b'one')
        r=self.command('record',p,kind,state,origin,'part-set','fixture-app'); self.tokens[r['id']]=r['producerToken'];return r['id']
    def test_batch_trash_and_undo_by_desktop(self):
        one=self.managed/'Игровой setup.exe';two=self.other/'component.bin'
        a=self.record(one);b=self.record(two,kind='part')
        rows=self.command('list','','size');self.assertEqual({r['id'] for r in rows},{a,b})
        self.assertEqual(len(self.command('list','Игровой','date')),1)
        self.assertTrue(next(r for r in rows if r['id']==a)['suggested'])
        self.assertFalse(next(r for r in rows if r['id']==b)['suggested'])
        pr=self.command('preview',a,b);self.assertEqual(len(pr['rows']),2)
        r=self.command('trash','--confirm',a,b);self.assertTrue(all(x['ok'] for x in r['results']))
        self.assertEqual(r['freedBytes'],0);self.assertFalse(one.exists());self.assertFalse(two.exists())
        for orig in (one,two):
            info=[p for p in (self.data/'Trash/info').iterdir() if 'Path='+urllib.parse.quote(str(orig),safe='/')+'\n' in p.read_text()]
            self.assertEqual(len(info),1);back=self.data/'Trash/files'/info[0].name[:-10];self.assertTrue(back.is_file())
            back.rename(orig);self.assertGreater(orig.stat().st_size,0)
    def test_portable_and_active_refusal(self):
        p=self.managed/'run.exe';i=self.record(p,kind='portable')
        self.assertFalse(self.command('trash','--confirm',i)['results'][0]['ok']);self.assertTrue(p.exists())
        self.assertTrue(self.command('trash','--confirm-portable',i)['results'][0]['ok'])
        p=self.managed/'pending';i=self.record(p,'active','temporary')
        self.assertFalse(self.command('trash','--confirm',i)['results'][0]['ok'])
        self.command('cancel',i);self.assertTrue(p.exists())
        self.assertFalse(self.command('trash','--confirm',i)['results'][0]['ok'])
        self.command('settle',i,'bad-token','cancelled',ok=False);self.command('settle',i,self.tokens[i],'cancelled');self.assertTrue(p.exists())
        self.assertTrue(self.command('trash','--confirm',i)['results'][0]['ok'])
    def test_stale_link_batch_and_hide(self):
        p=self.managed/'a';i=self.record(p);q=self.managed/'b';j=self.record(q)
        p.rename(self.managed/'old');p.symlink_to(q)
        self.assertFalse(self.command('preview',i)['rows'][0]['eligible'])
        r=self.command('trash','--confirm',i,j);self.assertEqual([x['ok'] for x in r['results']],[False,True])
        self.assertTrue(p.is_symlink());self.command('hide','--confirm',i)
        self.assertNotIn(i,[x['id'] for x in self.command('list','','date')])
    def test_trash_unavailable_no_silent_delete(self):
        p=self.managed/'a';i=self.record(p);(self.data/'Trash').symlink_to(self.other,target_is_directory=True)
        r=self.command('trash','--confirm',i);self.assertFalse(r['results'][0]['ok']);self.assertTrue(p.is_file())
        self.command('permanent','--confirm',i,ok=False)
        r=self.command('permanent','--confirm-permanent',i);self.assertTrue(r['results'][0]['ok']);self.assertFalse(p.exists())
    def test_source_scope_hardlink_and_mutation(self):
        p=self.root/'prefix-data';p.write_bytes(b'protected')
        self.command('record',p,'temporary','unused','src','','',ok=False)
        p=self.managed/'part';i=self.record(p,kind='part');p.write_bytes(b'new')
        self.assertFalse(self.command('trash','--confirm',i)['results'][0]['ok'])
        q=self.managed/'q';u=self.record(q);os.link(q,self.managed/'link')
        self.assertFalse(self.command('trash','--confirm',u)['results'][0]['ok'])
        self.assertEqual(q.stat().st_nlink,2)
    def test_stale_preview_and_busy_source(self):
        import fcntl
        p=self.managed/'source';i=self.record(p,'active','temporary')
        old=self.command('preview',i)['rows'][0]['approval']
        self.command('settle',i,self.tokens[i],'unused')
        proc=subprocess.run([BINARY,'--downloads','trash','--confirm',old],env=self.env,capture_output=True,text=True)
        self.assertFalse(json.loads(proc.stdout)['results'][0]['ok'])
        with p.open('rb') as f:
            fcntl.flock(f,fcntl.LOCK_SH)
            self.assertFalse(self.command('trash','--confirm',i)['results'][0]['ok'])
        self.assertTrue(p.exists())
    def test_parent_replacement(self):
        d=self.managed/'part';d.mkdir()
        p=d/'one';i=self.record(p)
        d.rename(self.managed/'old');d.symlink_to(self.managed/'old',target_is_directory=True)
        self.assertFalse(self.command('trash','--confirm',i)['results'][0]['ok']);self.assertTrue(p.exists())
    def test_registered_app_and_shared_profile_preserved(self):
        sys.path.insert(0,str(Path(__file__).resolve().parents[2]))
        from windows.catalog import Catalog
        p=self.managed/'keep.exe';i=self.record(p,kind='portable')
        db=Catalog(self.data)
        try:
            ident=db.identity(p);prefix=db.prefix(ident);saved=prefix/'save.dat';saved.write_bytes(b'protected')
            r=self.command('trash','--confirm-portable',i)['results'][0]
            self.assertFalse(r['ok']);self.assertTrue(p.exists())
            self.assertEqual(saved.read_bytes(),b'protected');self.assertEqual(db.row(ident)['executable'],str(p))
        finally:db.close()
    def test_active_part_blocks_other_parts_and_unknown_preview(self):
        p=self.other/'installer.bin';i=self.record(p,kind='part')
        q=self.other/'installer2.bin';j=self.record(q,'active','part')
        self.assertFalse(self.command('trash','--confirm',i)['results'][0]['ok'])
        self.command('settle',j,self.tokens[j],'completed')
        self.assertTrue(self.command('trash','--confirm',i)['results'][0]['ok']);self.assertTrue(q.exists())
if __name__=='__main__':unittest.main()
