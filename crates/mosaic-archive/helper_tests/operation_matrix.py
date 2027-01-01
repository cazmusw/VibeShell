"""Benign data preservation and format-option tests through the codec worker entry point."""
from pathlib import Path
import struct
import tempfile
import unittest
import zipfile
from classic import run
import native
import rar_writer

class FormatContract(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.base = Path(work.name)
        self.ins = self.base / 'in'; self.ins.mkdir()
        self.src = self.ins / '0'; self.out = self.base / 'stage'

    def list_metadata(self):
        return next(v for tag,v in run(self.ins, self.out, dict(op='list',inputs=1)) if tag=='A')

    def assert_read_only(self):
        before=self.src.read_bytes()
        self.assertIs(self.list_metadata().get('editable'),False)
        run(self.ins,self.out,dict(op='test',inputs=1))
        for change in (dict(action='set_comment',comment='preview'),dict(action='remove',ids=[0])):
            with self.assertRaises(native.Failure) as e:
                run(self.ins,self.out,dict(op='update',inputs=1,names=[],change=change))
            self.assertEqual(e.exception.code,'unsupported-edit')
            self.assertFalse(self.out.exists()); self.assertEqual(self.src.read_bytes(),before)

    def test_normal_zip_editable_even_without_extension(self):
        with zipfile.ZipFile(self.src,'w') as z:z.writestr('файл.txt','данные')
        self.assertIs(self.list_metadata().get('editable'),True)
        run(self.ins,self.out,dict(op='update',inputs=1,names=[],change=dict(action='set_comment',comment='ok')))
        with zipfile.ZipFile(self.out) as z:self.assertEqual(z.comment,b'ok')

    def test_ordinary_stored_data_with_apk_text_is_not_a_signing_block(self):
        with zipfile.ZipFile(self.src, 'w', compression=zipfile.ZIP_STORED) as z:
            z.writestr('notes.txt', b'Entry discussing the literal marker: APK Sig Block 42')
        self.assertIs(self.list_metadata().get('editable'), True)

    def test_nesting_empty_directories_and_contents_survive_three_formats(self):
        import hashlib
        self.src.mkdir()
        (self.src / 'пусто').mkdir()
        (self.src / '子').mkdir()
        members = {'子/零.txt': b'', 'файл': bytes(range(256)) * 128}
        for name, data in members.items():
            (self.src / name).write_bytes(data)
        for fmt in ('zip', 'seven_zip', 'tar'):
            with self.subTest(format=fmt):
                run(self.ins, self.out, dict(op='create',inputs=1,names=['root'],options=dict(format=fmt)))
                packed = self.base / 'coded'; packed.mkdir(exist_ok=True)
                self.out.rename(packed / '0')
                run(packed, self.out, dict(op='test',inputs=1))
                frames=run(packed, self.out, dict(op='visit',inputs=1))
                files, directories = {}, set()
                for tag, value in frames:
                    if tag == 'E':
                        key = value['path'].rstrip('/')
                        if value['kind'] == 'directory': directories.add(key)
                        else: files[key] = hashlib.sha256()
                    elif tag == 'D': files[key].update(value)
                self.assertEqual(directories, {'root', 'root/子','root/пусто'})
                self.assertEqual({name: h.digest() for name,h in files.items()},
                                 {'root/'+name: hashlib.sha256(data).digest() for name,data in members.items()})

    def test_signed_container_markers_keep_original_read_only(self):
        for marker in ('META-INF/RELEASE.SF','Meta-Inf/RELEASE.RSA','AppxSignature.p7x'):
            with self.subTest(marker=marker):
                with zipfile.ZipFile(self.src,'w') as z:
                    z.writestr('file.txt',b'mosaic test');z.writestr(marker,b'fixture marker, not a signature')
                self.assert_read_only()

    def test_own_encrypted_zip_is_read_only_and_wrong_password_is_not_a_success(self):
        self.src.write_bytes(b'five!')
        run(self.ins,self.out,dict(op='create',inputs=1,names=['fixture.txt'],
            options=dict(format='zip'),password='fixture-known-correct'))
        self.src.write_bytes(self.out.read_bytes()); self.out.unlink()
        self.assertIs(self.list_metadata().get('editable'),False)
        with self.assertRaises(native.Failure) as err:
            run(self.ins,self.out,dict(op='test',inputs=1,password='fixture-intentionally-wrong'))
        self.assertEqual(err.exception.code,'password-required-or-incorrect')
        frames=run(self.ins,self.out,dict(op='visit',inputs=1,password='fixture-known-correct'))
        self.assertEqual(b''.join(data for tag,data in frames if tag=='D'),b'five!')

    def test_apk_signing_block_container_is_not_rewritten(self):
        with zipfile.ZipFile(self.src,'w') as z:z.writestr('file.txt',b'mosaic test')
        original=self.src.read_bytes(); e=original.rindex(b'PK\x05\x06'); cd=struct.unpack_from('<L',original,e+16)[0]
        # Container framing only; this deliberately does not emulate or validate any signature.
        block=struct.pack('<Q',24)*2+b'APK Sig Block 42'
        self.src.write_bytes(original[:cd]+block+original[cd:e+16]+struct.pack('<L',cd+len(block))+original[e+20:])
        self.assert_read_only()

    def test_rar5_output_gate_refuses_other_containers_even_with_rar_suffix(self):
        output = self.base / 'new.rar'
        for header in (b'', b'PK\x03\x04', b'Rar!\x1a\x07\x00'):
            output.write_bytes(header)
            with self.assertRaises(native.Failure) as e:rar_writer.require_rar5_output(output)
            self.assertEqual(e.exception.code,'rar-operation-failed')
        output.write_bytes(b'Rar!\x1a\x07\x01\x00')
        rar_writer.require_rar5_output(output)  # header check only; independent payload test remains mandatory

    def test_recovery_record_not_silently_advertised_on_zip(self):
        self.src.write_bytes(b'five!')
        with self.assertRaises(native.Failure) as e:
            run(self.ins,self.out,dict(op='create',inputs=1,names=['five'],options=dict(format='zip',recovery_percent=3)))
        self.assertEqual(e.exception.code,'unsupported-option');self.assertFalse(self.out.exists())

if __name__=='__main__':unittest.main()
