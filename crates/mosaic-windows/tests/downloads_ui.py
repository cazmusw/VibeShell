"""Actual Rust UI process + actual Rust catalog; only dialogs/Wine are controlled.
Build the UI with MOSAIC_WINDOWS_CATALOG=<absolute catalog> and no MOSAIC_WINDOWS_DIALOG.
The suite does not claim GUI rendering or Windows compatibility."""
import json, os, sys, subprocess, tempfile, struct, unittest, fcntl
from pathlib import Path
# The optional fault fixture calls the real catalog and mutates only its response.
# Generate it before compiling a separate UI with MOSAIC_WINDOWS_CATALOG=<fixture>.
if len(sys.argv)>2 and sys.argv[1]=='--write-catalog-fixture':
    p=Path(sys.argv[2]);p.write_text('#!'+sys.executable+'\n'+"""import json,os,subprocess,sys
mode=os.environ.get('FAULT','')
if mode=='record-denied' and sys.argv[1:3]==['--downloads','record']:
    print('synthetic registration unavailable',file=sys.stderr);sys.exit(1)
p=subprocess.run([os.environ['REAL_CATALOG'],*sys.argv[1:]],capture_output=True)
if p.returncode==0 and sys.argv[1:3]==['--downloads','trash'] and mode:
    v=json.loads(p.stdout);rows=v['results']
    if mode=='truncated': rows.pop()
    elif mode=='reordered': rows.reverse()
    elif mode=='duplicate': rows[1].update(id=rows[0]['id'],ok=False,canOfferPermanent=True)
    elif mode=='unexpected': rows[1]['id']='3b7aa3cf-f58d-4027-8fd5-d99404cad1ba'
    elif mode=='malformed': rows[1]['ok']='true'
    elif mode=='extra': rows.append(rows[0])
    print(json.dumps(v))
elif p.returncode==0 and sys.argv[1:3]==['--downloads','record'] and mode=='receipt-denied':
    print(json.dumps({'id':'invalid','producerToken':None}))
else: sys.stdout.buffer.write(p.stdout)
sys.stderr.buffer.write(p.stderr);sys.exit(p.returncode)
""");p.chmod(0o700);sys.exit(0)
UI=Path(sys.argv.pop(1)).absolute();CAT=Path(sys.argv.pop(1)).absolute()
FAULTS='--faults' in sys.argv
if FAULTS:sys.argv.remove('--faults')
MISSING_COMPONENT='--missing-component' in sys.argv
if MISSING_COMPONENT:sys.argv.remove('--missing-component')
class DownloadsUi(unittest.TestCase):
    def setUp(self):
        tmp=tempfile.TemporaryDirectory();self.addCleanup(tmp.cleanup);self.h=Path(tmp.name)
        self.d=self.h/'data';self.root=self.d/'mosaic/windows';self.man=self.root/'downloads'
        self.man.mkdir(parents=True,mode=0o700);self.root.chmod(0o700)
        self.bindir=self.h/'bin';self.bindir.mkdir()
        self.env={'HOME':str(self.h),'XDG_DATA_HOME':str(self.d),'LANG':'C','PATH':str(self.bindir),'Q':str(self.h/'queue'),'BAD':str(self.h/'unexpected-dialog'),'INST':str(self.h/'installed'),'EXE':str(self.man/'Мой Setup.msi'),'REAL_CATALOG':str(CAT)}
        self.write('zenity',"""import os,json,sys
q=os.environ['Q']; seq=json.load(open(q));args=sys.argv[1:]
def bad(detail,code):
    with open(os.environ['BAD'],'a') as f: print(detail,file=f)
    raise SystemExit(code)
if not seq: bad(args,90)
kind,need,reply=seq.pop(0)
if kind!=args[0] or not all(any(s in a for a in args) for s in need): bad((kind,need,args),91)
if kind=='--question' and '--default-cancel' not in args:bad(args,92)
json.dump(seq,open(q,'w'))
if reply is None:raise SystemExit(1)
print(reply)
""")
        self.write('mosaic-windows-service-v1',"""import sys,os,json,time
from pathlib import Path
a=sys.argv[1:]; p=os.environ['EXE'];marker=Path(os.environ['INST'])
if a[:1]==['--inspect']:print(json.dumps({'kind':'installer','family':'MSI'}))
elif a==['--list']:print(json.dumps([{'id':'6e1ca3cf-f58d-4027-8fd5-d99404cad1ba','executable':p,'last_launch':int(time.time()),'status':'installer-finished'}] if marker.exists() else []))
elif '--install' in a and a[-1]==p:
    if 'FAILING' in os.environ:raise SystemExit(23)
    marker.write_text('fixture')
else:raise SystemExit(94)
""")
    def write(self,name,code):
        p=self.bindir/name;p.write_text('#!'+sys.executable+'\n'+code);p.chmod(0o755)
    def ledger(self,*args):
        return json.loads(subprocess.check_output([CAT,'--downloads',*args],env=self.env))
    def run_ui(self,args,queue,ok=True):
        q=Path(self.env['Q']);q.write_text(json.dumps(queue))
        p=subprocess.run([UI,'--en',*args],env=self.env,capture_output=True,text=True,timeout=12)
        unexpected=Path(self.env['BAD']);self.assertFalse(unexpected.exists(),unexpected.read_text() if unexpected.exists() else '')
        self.assertEqual(p.returncode==0,ok,(p.stderr,q.read_text()));self.assertEqual(json.loads(q.read_text()),[])
    def test_select_search_sort_cancel_and_then_batch_trash(self):
        ids=[];paths=[]
        for n in ('Кириллица','Other'):
            p=self.man/(n+'.tmp');p.write_bytes(n.encode());paths.append(p)
            ids.append(self.ledger('record',p,'temporary','unused','Source','parts','linked')['id'])
        s='|'.join(ids)
        self.run_ui(['--downloads'],[('--list',['Search…'],'search'),('--entry',['Search name'],'Source'),('--list',['Sort by size'],'size'),
            ('--list',['Review cleanup suggestions'],'suggest'),('--list',['--checklist','TRUE','Кириллица',str(paths[1])],s),
            ('--list',['Move to Trash'],'trash'),('--question',['0 bytes',str(paths[0]),str(paths[1])],None),('--list',['Downloads'],None)])
        self.assertTrue(all(p.exists() for p in paths))
        self.run_ui(['--downloads'],[('--list',['Select files'],'view'),('--list',['--checklist','FALSE'],s),
            ('--list',['Move to Trash'],'trash'),('--question',['0 bytes',str(paths[0]),str(paths[1])],''),
            ('--info',['0 bytes freed',str(paths[0]),str(paths[1])],''),('--list',['Downloads'],None)])
        self.assertFalse(any(p.exists() for p in paths));self.assertEqual(len(list((self.d/'Trash/info').iterdir())),2)
    def setup_msi(self):
        p=Path(self.env['EXE']);b=bytearray(1024);b[:8]=bytes.fromhex('d0cf11e0a1b11ae1');struct.pack_into('<HHH',b,26,3,0xfffe,9);b[512+66]=5;b[512+80:512+96]=bytes([132,16,12,0,0,0,0,0,192,0,0,0,0,0,0,70]);p.write_bytes(b);return p
    def test_confirmed_install_checkbox_starts_off(self):
        p=self.setup_msi();self.run_ui(['--',p],[('--list',['Run original installer'],'install'),('--list',['Runner for this launch'],'auto'),('--question',['Proceed with this operation'],''),
            ('--list',['FALSE','--checklist','Move installer to Trash'],'')])
        self.assertTrue(p.exists());self.assertEqual(self.ledger('list','','date')[0]['state'],'installed')
    def test_failed_install_keeps_file_no_cleanup_offer(self):
        p=self.setup_msi();self.env['FAILING']='1'
        self.run_ui(['--',p],[('--list',['Run original installer'],'install'),('--list',['Runner for this launch'],'auto'),('--question',['Proceed with this operation'],''),('--error',[],'')],False)
        self.assertTrue(p.exists());r=self.ledger('list','','date')[0];self.assertFalse(r['suggested']);self.assertFalse(r['eligible'])
        self.assertEqual(r['state'],'needs-verification');self.assertFalse(Path(self.env['INST']).exists())
    def installer_choices(self):
        return [('--list',['Run original installer'],'install'),('--list',['Runner for this launch'],'auto'),('--question',['Proceed with this operation'],'')]
    def test_protected_failed_install_allows_approved_retry_without_cleanup(self):
        self.test_failed_install_keeps_file_no_cleanup_offer()
        p=Path(self.env['EXE']);original=p.read_bytes();before=self.ledger('list','','date')[0];del self.env['FAILING']
        self.run_ui(['--',p],self.installer_choices()+[('--info',['Download tracking could not start','No cleanup will be offered for this launch','record limit or path already tracked'],'')])
        self.assertTrue(Path(self.env['INST']).exists());self.assertEqual(p.read_bytes(),original)
        self.assertEqual(self.ledger('list','','date'),[before]);self.assertFalse(before['eligible']);self.assertFalse(before['suggested'])
    def test_known_active_download_blocks_relaunch(self):
        p=self.setup_msi();self.ledger('record',p,'installer','active','fixture','','');before=self.ledger('list','','date')
        self.run_ui(['--',p],self.installer_choices()+[('--error',['Download history has an active or potentially removable record'],'')],False)
        self.assertFalse(Path(self.env['INST']).exists());self.assertTrue(p.exists());self.assertEqual(self.ledger('list','','date'),before)
    def test_stale_formerly_eligible_download_blocks_untracked_relaunch(self):
        p=self.setup_msi();self.ledger('record',p,'installer','installed','fixture','','');p.write_bytes(p.read_bytes()+b'x');before=self.ledger('list','','date')
        self.assertFalse(before[0]['identityMatches']);self.assertFalse(before[0]['eligible'])
        self.run_ui(['--',p],self.installer_choices()+[('--error',['Download history has an active or potentially removable record'],'')],False)
        self.assertFalse(Path(self.env['INST']).exists());self.assertTrue(p.exists());self.assertEqual(self.ledger('list','','date'),before)
    def test_unknown_ledger_blocks_untracked_relaunch(self):
        p=self.setup_msi();self.ledger('record',p,'installer','installed','fixture','','')
        with (self.root/'download-history.lock').open('rb') as lock:
            fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
            self.run_ui(['--',p],self.installer_choices()+[('--error',['Download history could not be verified'],'')],False)
        self.assertFalse(Path(self.env['INST']).exists());self.assertTrue(p.exists())
    @unittest.skipUnless(FAULTS,'requires UI compiled with test response fixture')
    def test_registration_unavailable_but_no_record_allows_launch(self):
        p=self.setup_msi();self.env['FAULT']='record-denied';before=p.read_bytes()
        self.run_ui(['--',p],self.installer_choices()+[('--info',['Download tracking could not start','No cleanup will be offered for this launch','synthetic registration unavailable'],'')])
        self.assertTrue(Path(self.env['INST']).exists());self.assertEqual(p.read_bytes(),before);self.assertEqual(self.ledger('list','','date'),[])
    @unittest.skipUnless(FAULTS,'requires UI compiled with test response fixture')
    def test_corrupt_enrollment_reply_with_active_row_blocks_launch(self):
        p=self.setup_msi();self.env['FAULT']='receipt-denied'
        self.run_ui(['--',p],self.installer_choices()+[('--error',['Download history has an active or potentially removable record'],'')],False)
        self.assertFalse(Path(self.env['INST']).exists());self.assertTrue(p.exists());self.assertEqual(self.ledger('list','','date')[0]['state'],'active')
    @unittest.skipUnless(MISSING_COMPONENT,'requires UI compiled without native catalog')
    def test_legacy_launch_without_ledger(self):
        p=self.setup_msi()
        self.run_ui(['--',p],self.installer_choices()+[('--info',['Native Downloads component is not installed','No cleanup will be offered for this launch'],'')])
        self.assertTrue(Path(self.env['INST']).exists());self.assertTrue(p.exists())
    @unittest.skipUnless(MISSING_COMPONENT,'requires UI compiled without native catalog')
    def test_missing_component_with_existing_ledger_blocks(self):
        p=self.setup_msi();self.ledger('record',p,'installer','installed','fixture','','')
        self.run_ui(['--',p],self.installer_choices()+[('--error',['Download history could not be verified','Native Downloads component is not installed'],'')],False)
        self.assertFalse(Path(self.env['INST']).exists());self.assertTrue(p.exists())
    @unittest.skipUnless(FAULTS,'requires UI compiled with test response fixture')
    def test_mismatched_results_are_not_attributed_or_retried(self):
        for mode in ('truncated','reordered','duplicate','unexpected','malformed','extra'):
            with self.subTest(mode=mode):
                paths=[self.man/(mode+str(i)+'.tmp') for i in range(2)]
                for p in paths:p.write_bytes(b'fixture')
                ids=[self.ledger('record',p,'temporary','unused','Source','','')['id'] for p in paths]
                self.env['FAULT']=mode
                self.run_ui(['--downloads'],[('--list',['Select files'],'view'),('--list',['--checklist'],'|'.join(ids)),
                    ('--list',['Move to Trash'],'trash'),('--question',['0 bytes',str(paths[0]),str(paths[1])],''),
                    ('--error',['Could not verify per-file results','Some files may already have changed'],'')],False)
                self.assertFalse(any(p.exists() for p in paths))  # real catalog acted before malformed response
        self.assertEqual(len(list((self.d/'Trash/info').iterdir())),12)
if __name__=='__main__':unittest.main()
