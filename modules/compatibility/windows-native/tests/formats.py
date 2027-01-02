"""Nonexecuting parser matrix. These are generated fixtures, NOT 60 tested Windows products."""
import json,struct,os,sys,subprocess,tempfile,unittest
from pathlib import Path
BINARY=Path(sys.argv.pop(1)).absolute()
from fixtures import pe
class Format(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory();self.addCleanup(self.tmp.cleanup);self.dir=Path(self.tmp.name)
    def inspect(self,data,name='Пример.exe',ok=True):
        p=self.dir/name;p.write_bytes(data);proc=subprocess.run([BINARY,'--inspect','--',str(p)],env={'PATH':'/no-programs'},capture_output=True,text=True)
        if not ok: self.assertNotEqual(proc.returncode,0);self.assertEqual(proc.stdout,'');return
        self.assertEqual(proc.returncode,0,proc.stderr);r=json.loads(proc.stdout)
        self.assertFalse(r['executed']);return r
    def test_arch_subsystems_families(self):
        for machine,arch in [(0x8664,'x86-64'),(0x14c,'x86')]:
            for subsys,sub in [(2,'gui'),(3,'console')]:
                for label,marker,section in [('Inno Setup',b'Inno Setup Setup Data (6.2.0)',b'.rsrc'),('NSIS',b'\xef\xbe\xad\xdeNullsoftInst',b'.data'),('InstallShield',b'InstallShield',b'.rsrc'),('Squirrel',b'Squirrel',b'.rsrc'),('WiX Burn',b'WixBundle',b'.wixburn'),('MSI Bootstrapper',b'MsiBootstrapper',b'.rsrc')]:
                    with self.subTest(arch=arch,subsystem=sub,family=label):
                        r=self.inspect(pe(machine,subsys,section,marker))
                        self.assertEqual((r['arch'],r['subsystem'],r['family'],r['kind']),(arch,sub,label,'installer'));self.assertTrue(r['requires_confirmation'])
                for clr in (False,True):
                    r=self.inspect(pe(machine,subsys,clr=clr),name='Setup installer.exe')
                    self.assertEqual(r['kind'],'choice');self.assertEqual(r['managed_runtime'],clr)
                    self.assertEqual(r['suggestion'],'terminal' if sub=='console' else 'launch')
    def test_unsupported(self):
        for data in [pe(0xaa64),pe(0x1c4),pe(flags=0x2022),pe(subsystem=1),pe(subsystem=10),pe(machine=0x8664,subsystem=0)]:
            r=self.inspect(data);self.assertFalse(r['can_launch']);self.assertEqual(r['kind'],'unsupported')
    def test_bad_geometry(self):
        seed=pe();cases=[seed[:2],seed[:127],seed[:149],seed[:388],seed[:500],seed[:-1],bytes(len(seed))]
        for off,fmt,val in [(60,'I',65535),(132,'H',0x14c),(134,'H',0),(134,'H',97),(148,'H',2),(152,'H',0x222),(152+60,'I',0),(152+240+20,'I',900)]:
            b=bytearray(seed);struct.pack_into('<'+fmt,b,off,val);cases.append(bytes(b))
        for i,data in enumerate(cases):
            with self.subTest(i=i): self.inspect(data,ok=False)
    def test_name_and_content(self):
        self.assertEqual(self.inspect(pe(),name='ренейм.bin')['arch'],'x86-64')
        self.assertEqual(self.inspect(pe(payload=b'Please read the Squirrel user manual',section=b'.text'))['kind'],'choice')
        self.assertEqual(self.inspect(pe(overlay=b'PK\x03\x04' + bytes(60)))['suggestion'],'inspect-archive')
        self.assertEqual(self.inspect(b'Windows Registry Editor Version 5.00\r\n',name='safe.reg')['kind'],'registry')
        self.inspect(b'not a registry file',name='other.reg',ok=False)
        self.assertEqual(self.inspect(b'@echo hello',name='foo.cmd')['kind'],'script')
        self.inspect(b'\x00'*32,name='foo.bat',ok=False)
    def test_symlink_fifo(self):
        p=self.dir/'real.exe';p.write_bytes(pe());f=self.dir/'fake.exe';f.symlink_to(p)
        for path in [f,self.dir/'fifo.exe']:
            if path!=f: os.mkfifo(path)
            r=subprocess.run([BINARY,'--inspect','--',path],capture_output=True,timeout=3);self.assertNotEqual(r.returncode,0);self.assertFalse(r.stdout)

    def test_metadata_imports(self):
        def wide(s): return (s+'\0').encode('utf-16le')
        def pad(b): return b+bytes(-len(b)%4)
        def block(key,val,ty=0,kids=()):
            prefix=pad(struct.pack('<HHH',0,len(val)//(2 if ty else 1),ty)+wide(key))
            raw=pad(prefix+val)+b''.join(pad(k) for k in kids)
            return struct.pack('<H',len(raw))+raw[2:]
        a=block('CompanyName',wide('Проверка'),1);b=block('ProductVersion',wide('2.5.1'),1)
        raw=block('VS_VERSION_INFO',b'',kids=[block('StringFileInfo',b'',1,[block('041904b0',b'',1,[a,b])])])
        image=bytearray(pe(section=b'.rsrc'));base=512;rva=4096
        for off,val,sub in [(0,16,24),(24,1,48),(48,1049,72)]:
            struct.pack_into('<H',image,base+off+14,1);struct.pack_into('<II',image,base+off+16,val,sub | (0x80000000 if off!=48 else 0))
        struct.pack_into('<II',image,base+72,rva+96,len(raw));image[base+96:base+96+len(raw)]=raw
        struct.pack_into('<II',image,152+112+16,rva,512)
        r=self.inspect(image)
        self.assertEqual(r['version_metadata'],{'CompanyName':'Проверка','ProductVersion':'2.5.1'})
        self.assertTrue(r['unverified_metadata'])
        image[base+96:base+98]=b'\xff\xff';r=self.inspect(image)
        self.assertEqual(r['version_metadata'],{});self.assertTrue(r['inspection_warnings'])
        image=bytearray(pe(section=b'.idata'));struct.pack_into('<II',image,152+112+8,rva,40)
        struct.pack_into('<I',image,base+12,rva+42);image[base+42:base+52]=b'D3D11.DLL\0'
        r=self.inspect(image);self.assertEqual(r['import_hints'],['DirectX'])
    def test_compound_and_shell_link(self):
        for ext,kind,cls in [('msi','installer',0x84),('msp','patch',0x86)]:
            data=bytearray(1024);data[:8]=bytes.fromhex('d0cf11e0a1b11ae1');struct.pack_into('<HHH',data,26,3,0xfffe,9)
            data[512+66]=5;data[512+80:512+96]=bytes([cls,16,12,0,0,0,0,0,192,0,0,0,0,0,0,70])
            self.assertEqual(self.inspect(data,name='Example.'+ext)['kind'],kind)
            data[512+80]=0;self.inspect(data,name='Invalid.'+ext,ok=False)
        h=bytearray(76);h[:20]=bytes.fromhex('4c0000000114020000000000c000000000000046')
        struct.pack_into('<I',h,20,2);prefix=b'C:\\Program Files\\Demo\\Tool.exe\0';u=bytearray(28)
        struct.pack_into('<IIIII',u,0,28+len(prefix)+1,28,1,0,28);struct.pack_into('<I',u,24,28+len(prefix))
        data=h+u+prefix+b'\0';r=self.inspect(data,name='Tool.lnk')
        self.assertEqual(r['unverified_local_target'],prefix[:-1].decode());struct.pack_into('<I',data,20,34)
        self.assertIsNone(self.inspect(data,name='Args.lnk')['unverified_local_target'])

if __name__=='__main__':unittest.main()
