"""Public worker entry point: only private temporary ZIPs; input is never overwritten."""
from pathlib import Path
import tempfile, sys, zipfile, unittest, os, time
from unittest.mock import patch
sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"scripts/archive-sandbox"))
from inputs import Pins
sys.path.insert(0,str(Path(__file__).resolve().parents[2]/"crates/mosaic-archive/helper"))
import worker, native

class ArchiveDrop(unittest.TestCase):
    def setUp(self):
        self.temp=tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root=Path(self.temp.name)
        self.archive=self.root/'0'
        with zipfile.ZipFile(self.archive,'w') as z:
            z.writestr('folder/base','old')
            z.writestr('docs/вложенный/','')
            z.writestr('docs/note','message')
            z.writestr('locked','keep')
        self.original=self.archive.read_bytes()
    def attestation(self,n):
        with Pins(time.monotonic()+3,attest=True) as pins:
            for i in range(n):pins.mount_input(self.root/str(i),f'/inputs/{i}',[])
            return patch.dict(os.environ,MOSAIC_DROP_INPUTS=pins.manifest())
    def change(self,op,files=()):
        dest=self.root/'out.zip'
        if op.get('action')=='drop_add':op={**op,'manifest':op.get('manifest',self.manifest)}
        with self.attestation(1+len(files)):
            worker.run(dict(op='update',inputs=1+len(files),names=list(files),change=op),str(self.root),str(dest))
        self.assertEqual(self.original,self.archive.read_bytes())
        return zipfile.ZipFile(dest)
    def test_external_tree_nested(self):
        src=self.root/'1';src.mkdir();(src/'empty').mkdir();(src/'файл').write_bytes(b'test\x00')
        with self.change(dict(action='add',prefix='folder',mode='only_new'),['новое имя']) as z:
            self.assertEqual(z.read('folder/новое имя/файл'),b'test\x00')
            self.assertIn('folder/новое имя/empty/',z.namelist())
            self.assertEqual(z.testzip(),None)
    def test_copy_and_move_implicit_directory(self):
        for move in [False,True]:
            with self.change(dict(action='relocate',roots=['docs'],prefix='folder',move=move)) as z:
                self.assertEqual(z.read('folder/docs/note'),b'message')
                self.assertIn('folder/docs/вложенный/',z.namelist())
                self.assertEqual('docs/note' in z.namelist(),not move)
                self.assertEqual(z.testzip(),None)
    def preview(self,names,prefix):
        from unittest.mock import patch
        rows=[]
        with self.attestation(len(names)+1),patch.object(worker,'emit',lambda tag,obj:rows.append(obj) if tag=='E' else setattr(self,'manifest',obj) if tag=='A' else None):
            worker.run(dict(op='plan_drop',inputs=len(names)+1,names=names,prefix=prefix),str(self.root))
        return rows
    def test_collision_decisions_and_stale_review(self):
        src=self.root/'1';src.write_bytes(b'new!')
        rows=self.preview(['base'],'folder');self.assertEqual(len(rows),1)
        self.assertEqual((rows[0]['name'],rows[0]['prior_size'],rows[0]['size']),('folder/base',3,4))
        for action in ['skip','replace','rename']:
            op=dict(action='drop_add',prefix='folder',decisions=[dict(row=rows[0],action=action)])
            with self.change(op,['base']) as z:
                self.assertEqual(z.read('folder/base'),b'new!' if action=='replace' else b'old')
                if action=='rename':self.assertEqual(z.read('folder/base (1)'),b'new!')
                self.assertIsNone(z.testzip())
        src.write_bytes(b'different');self.assertRaises(native.Failure,self.change,op,['base'])
        self.assertEqual(self.archive.read_bytes(),self.original)
    def test_conflict_requires_explicit_review_even_if_file_appears_later(self):
        src=self.root/'1';src.mkdir()
        original=self.preview(['folder'],'');self.assertEqual(original,[])
        (src/'base').write_text('surprise')
        self.assertRaises(native.Failure,self.change,dict(action='drop_add',prefix='',decisions=[]),['folder'])
        self.assertEqual(self.archive.read_bytes(),self.original)
    def test_rename_keeps_other_incoming_names(self):
        src=self.root/'1';src.mkdir();(src/'base').write_text('renamed');(src/'base (1)').write_text('retained')
        rows=self.preview(['folder'],'')
        self.assertEqual(len(rows),1)
        with self.change(dict(action='drop_add',prefix='',decisions=[dict(row=rows[0],action='rename')]),['folder']) as z:
            for k,v in [('base',b'old'),('base (1)',b'retained'),('base (2)',b'renamed')]:self.assertEqual(z.read('folder/'+k),v)
    def test_nonconflicting_addition_and_replaced_root_are_not_silently_adopted(self):
        src=self.root/'1';src.mkdir();(src/'a').write_bytes(b'old')
        self.assertEqual(self.preview(['new'],''),[])
        op=dict(action='drop_add',prefix='',decisions=[],manifest=getattr(self,'manifest',None))
        (src/'b').write_bytes(b'new')
        with self.assertRaises(native.Failure):self.change(op,['new'])
        (src/'b').unlink();self.preview(['new'],'');op['manifest']=getattr(self,'manifest',None)
        src.rename(self.root/'retired');src.mkdir();(src/'a').write_bytes(b'old')
        with self.assertRaises(native.Failure):self.change(op,['new'])
        self.assertEqual(self.archive.read_bytes(),self.original)
    def test_insufficient_output_space_fails_before_altering_original(self):
        from types import SimpleNamespace
        src=self.root/'1';src.write_bytes(b'new')
        self.preview(['incoming'],'folder')
        with patch('zip_edit.os.statvfs',return_value=SimpleNamespace(f_bavail=1,f_frsize=4096)):
            with self.assertRaises(OSError):self.change(dict(action='drop_add',prefix='folder',decisions=[]),['incoming'])
        self.assertEqual(self.original,self.archive.read_bytes())
    def test_password_refusal_keeps_original_protected_zip(self):
        import writer,reader
        src=self.root/'selected';src.write_bytes(b'isolated fixture');out=self.root/'protected.zip'
        writer.create([str(src)],['item'],str(out),{'format':'zip'},b'test-only-correct',lambda *_:None)
        before=out.read_bytes()
        def stream(password):
            pieces=[];reader.walk(str(out),password,None,True,lambda t,v:pieces.append(v) if t=='D' else None);return b''.join(pieces)
        self.assertEqual(stream(b'test-only-correct'),src.read_bytes())
        with self.assertRaises(native.Failure) as refused:stream(b'test-only-wrong')
        self.assertEqual(refused.exception.code,'password-required-or-incorrect');self.assertEqual(out.read_bytes(),before)
    def test_no_self_descendant_missing_or_duplicate_target(self):
        for roots,dst in [(['docs'],'docs'),(['docs'],'docs/вложенный'),(['docs'],''),(['docs'],'locked'),(['docs'],'missing'),(['missing'],'folder'),(['docs','docs/note'],'folder')]:
            with self.assertRaises(native.Failure):
                self.change(dict(action='relocate',roots=roots,prefix=dst,move=True))
            self.assertEqual(self.archive.read_bytes(),self.original)
if __name__=='__main__':unittest.main()
