"""Generate reproducible nonexecuting inspection evidence; never a compatibility score."""
import hashlib, json, os, struct, subprocess, sys, tempfile
from pathlib import Path
from fixtures import pe

binary=Path(sys.argv[1]).absolute()
out=Path(sys.argv[2])
rows=[]
def record(path, label, origin, expect, arch=None, family=None, suggestion=None):
    raw=path.read_bytes()
    proc=subprocess.run([binary,'--inspect','--',path],text=True,capture_output=True,env={'PATH':'/no-programs'})
    result=json.loads(proc.stdout) if proc.returncode==0 else {'kind':'rejected','reason':proc.stderr.strip()}
    ok=result.get('kind')==expect and all(x is None or result.get(k)==x for k,x in [('arch',arch),('family',family),('suggestion',suggestion)])
    rows.append({'case':label,'origin':origin,'sha256':hashlib.sha256(raw).hexdigest(),
                 'expect':{'kind':expect,'arch':arch,'family':family,'suggestion':suggestion},'actual':result,
                 'classification':'pass' if ok else 'fail','installer_executed':False,'ui':'not tested','launch':'not tested','removal':'not tested'})
with tempfile.TemporaryDirectory() as tmp:
    root=Path(tmp); src=root/'fixture.s'
    src.write_text('.global start\n.text\nstart:\n xor %eax,%eax\n ret\n')
    for bits,em,arch,machine in [(32,'i386pe','x86',0x14c),(64,'i386pep','x86-64',0x8664)]:
        obj=root/f'{bits}.o';subprocess.run(['as',f'--{bits}','-o',obj,src],check=True)
        for sub,num,action in [('windows',2,'launch'),('console',3,'terminal')]:
            path=root/f'{bits}_{sub}.exe'
            subprocess.run(['ld','-m'+em,'--no-insert-timestamp','--subsystem',sub,'-e','start','-o',path,obj],check=True)
            record(path,f'{arch} {sub}','locally linked benign PE','choice',arch,'PE',action)
            for family,marker,section in [('Inno Setup',b'Inno Setup Setup Data (6.2.0)',b'.rsrc'),
                    ('NSIS',b'\xef\xbe\xad\xdeNullsoftInst',b'.data'),('InstallShield',b'InstallShield',b'.rsrc'),
                    ('Squirrel',b'Squirrel',b'.rsrc'),('WiX Burn',b'WixBundle',b'.wixburn'),
                    ('MSI Bootstrapper',b'MsiBootstrapper',b'.rsrc')]:
                path.write_bytes(pe(machine,num,section,marker));record(path,f'{arch} {sub} {family}','synthetic family marker','installer',arch,family,'install')
            path.write_bytes(pe(machine,num,clr=True));record(path,f'{arch} {sub} CLR','synthetic CLR header','choice',arch,'PE',action)
    path=root/'sample.exe'
    for label,blob,arch in [('ARM',pe(0x1c4),'ARM'),('ARM64',pe(0xaa64),'ARM64'),('DLL',pe(flags=0x2022),'x86-64'),
                          ('driver',pe(subsystem=1),'x86-64'),('firmware',pe(subsystem=10),'x86-64'),('unknown-subsystem',pe(subsystem=0),'x86-64')]:
        path.write_bytes(blob);record(path,label,'synthetic unsupported header','unsupported',arch)
    sample=pe()
    for i,buf in enumerate([sample[:2],sample[:127],sample[:149],sample[:388],sample[:500],sample[:-1],bytes(len(sample))]):
        path.write_bytes(buf);record(path,f'truncated-{i}','synthetic invalid image','rejected')
    for label,off,fmt,val in [('bad-offset',60,'I',65535),('machine-mismatch',132,'H',0x14c),('no-sections',134,'H',0),
                              ('section-count',134,'H',97),('small-optional',148,'H',2),('bad-magic',152,'H',0x222),('bad-headers',212,'I',0),('bad-section-offset',412,'I',900)]:
        data=bytearray(sample);struct.pack_into('<'+fmt,data,off,val);path.write_bytes(data);record(path,label,'synthetic invalid image','rejected')
result={'coverage':'Classification only. Four locally linked benign programs; other files are synthetic parser fixtures. No third-party product acceptance.',
        'unique_hashes':len({r['sha256'] for r in rows}),'cases':rows}
out.write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n');print(len(rows),'cases;',result['unique_hashes'],'unique hashes')
if any(r['classification']!='pass' for r in rows):raise SystemExit(1)
