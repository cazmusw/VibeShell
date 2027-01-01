#!/usr/bin/env python3
"""Exercise the actual packaged no-network worker. Uses only synthetic/upstream positive fixtures."""
import argparse
import base64
import binascii
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import tarfile
import tempfile
import time
import zipfile

# Official libarchive-3.8.11 release tarball, same integrity pin as nix/archive-library.nix.
UPSTREAM = base64.b64decode("o9wIcrGznaNNwY7xuUTw8R/9N0JdcK4EvmeSefHPQ9I=").hex()
RAR = [
    (["test_read_format_rar_binary_data.rar"], 2, "632be20601e637dc42234ff8216e7197d28ce295c96e4394b539f5320dc453bb"),
    (["test_read_format_rar5_stored.rar"], 1, "fef9ad8cf601b43f76c6320075f62267c6e5c0a526d750a70b80c919a4a0aad8"),
    ([f"test_read_format_rar5_multiarchive.part{i:02}.rar" for i in range(1,9)], 2, "93aa32147fa2191889302c530a9967d4fdd5160cde0054f5062087505e7fc51f"),
    ([f"test_read_format_rar_multivolume.part{i:04}.rar" for i in range(1,5)], 4, "f4998ea4465458ae4422173bbfd8520d6741bcd55f7f9f3a331737c9236cbf13"),
]
def run(worker, sources, job, target=None):
    cmd=[str(worker)]
    for p in sources:cmd+=["--input",str(p)]
    if target is not None:cmd+=["--output",str(target)]
    start=time.monotonic()
    proc=subprocess.run(cmd,input=json.dumps(dict(job,inputs=len(sources))).encode(),
                        stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,timeout=45)
    frames=[];pos=0;data=proc.stdout
    while pos<len(data):
        tag=chr(data[pos]);size=struct.unpack_from(">I",data,pos+1)[0];pos+=5
        assert size<=131072 and pos+size<=len(data)
        frames.append((tag,data[pos:pos+size]));pos+=size
    if proc.returncode or not frames or frames[-1][0]!="Z":
        error=next((v.decode("ascii","replace") for k,v in frames if k=="!"),"worker stopped")
        raise RuntimeError(error)
    return frames,time.monotonic()-start

def roundtrips(w,d):
    src=d/"Данные с пробелами.txt";src.write_bytes(("пример 12345678, строка.\n"*4096).encode())
    expected=hashlib.sha256(src.read_bytes()).digest()
    for fmt in ("zip","seven_zip","tar","tar_gz","tar_xz","tar_zst","tar_bz2","tar_lz4"):
        out=d/(fmt+".fixture");out.touch(mode=0o600);opts={"format":fmt};pw=None
        if fmt in ("zip","seven_zip"):pw="known test passphrase"
        if fmt=="seven_zip":opts.update(encrypt_names=True,threads=2,solid=True)
        _,enc=run(w,[src],{"op":"create","options":opts,"names":[src.name],"password":pw},out)
        catalog,_=run(w,[out],{"op":"list","password":pw});entries=[json.loads(v) for t,v in catalog if t=="E"]
        assert len(entries)==1 and entries[0]["path"]==src.name
        frames,dec=run(w,[out],{"op":"visit","selected":[0],"password":pw})
        data=b"".join(v for t,v in frames if t=="D")
        assert hashlib.sha256(data).digest()==expected
        run(w,[out],{"op":"test","password":pw})
        print(f"{fmt}: verified {len(data)} -> {out.stat().st_size} B; create {enc:.3f}s | stream {dec:.3f}s")
    for mode in ("deflate64","bzip2","lzma","ppmd"):
        for protected in (False,True):
            out=d/(mode+str(protected)+".zip");out.touch(mode=0o600)
            pw="known fixture password" if protected else None
            run(w,[src],{"op":"create","options":{"format":"zip","method":mode},"names":[src.name],"password":pw},out)
            frames,_=run(w,[out],{"op":"visit","password":pw})
            assert hashlib.sha256(b"".join(v for t,v in frames if t=="D")).digest()==expected
        print(f"ZIP {mode}: normal and known-password samples verified")
    # Open an archive with a different name/extension by contents; no self-extractor execution.
    alternate=d/"notes-without-extension";alternate.write_bytes((d/"tar_zst.fixture").read_bytes())
    frames,_=run(w,[alternate],{"op":"list"});desc=next(json.loads(v) for k,v in frames if k=="A");assert "zstd" in desc["filters"]

def classic(w,d):
    src=d/'classic-src';payload=b'abc12345'*(1<<19);src.write_bytes(payload)
    comment='Привет\nclassic ZIP'
    for method in ('deflate','lzma'):
        out=d/(method+'-comment.zip');out.touch(mode=0o600)
        run(w,[src],dict(op='create',names=[src.name],options=dict(format='zip',method=method,comment=comment)),out)
        frames,_=run(w,[out],dict(op='list'));assert ('C',comment.encode()) in frames
        with zipfile.ZipFile(out) as z:assert z.comment==comment.encode() and z.read(src.name)==payload
        original=out.read_bytes();edited=d/(method+'-edited.zip');edited.touch(mode=0o600)
        run(w,[out],dict(op='update',names=[],change=dict(action='set_comment',comment='changed')),edited)
        with zipfile.ZipFile(edited) as z:assert z.comment==b'changed' and z.read(src.name)==payload
        assert out.read_bytes()==original
    for method in ('lzma1','lzma2'):
        out=d/(method+'-dictionary.7z');out.touch(mode=0o600)
        run(w,[src],dict(op='create',names=[src.name],options=dict(format='seven_zip',method=method,dictionary_bytes=1<<20)),out)
        frames,_=run(w,[out],dict(op='visit'));assert b''.join(v for k,v in frames if k=='D')==payload
    print('Classic ZIP comments and LZMA dictionary: verified guarded roundtrips')

def rar(w,d,upstream):
    with upstream.open("rb") as f:assert hashlib.file_digest(f,"sha256").hexdigest()==UPSTREAM
    with tarfile.open(upstream) as dist:
        for inputs,count,expected in RAR:
            parts=[]
            for name in inputs:
                member=dist.getmember("libarchive-3.8.11/libarchive/test/"+name+".uu")
                assert member.isfile() and member.size<2<<20
                lines=dist.extractfile(member).read().splitlines();i=next(i for i,s in enumerate(lines) if s.startswith(b"begin "))
                content=b"".join(binascii.a2b_uu(s) for s in lines[i+1:] if s not in (b"end",b"`",b" ",b""))
                part=d/name;part.write_bytes(content);parts.append(part)
            frames,_=run(w,parts,{"op":"visit"});n=sum(json.loads(v)["kind"]=="file" for k,v in frames if k=="E")
            actual=hashlib.sha256(b"".join(v for k,v in frames if k=="D")).hexdigest()
            assert n==count and actual==expected
            run(w,parts,{"op":"test"});print(f"{inputs[0]}: {count} regular members, {len(parts)} volume(s); SHA-256 verified")
            if len(parts) > 1:
                for op in ('list', 'test', 'visit'):
                    try:
                        run(w, parts[:-1], {'op':op})
                    except Exception as error:
                        assert str(error) == 'missing-volume', (op, str(error))
                    else:
                        raise AssertionError(f'{op} accepted the missing final volume of {inputs[0]}')
                print(f'{inputs[0]}: missing final volume identified before listing/testing/streaming')

def bounded_index(worker,root):
    source=root/"paged-test.zip"
    with zipfile.ZipFile(source,"w") as archive:
        for i in range(600):archive.writestr(f"folder/file-{i:04}.txt",b"data")
    db=root/"private-index.sqlite";db.touch(mode=0o600)
    frames,_=run(worker,[source],{"op":"index"},db)
    assert any(k=="A" and json.loads(v)["count"]==600 for k,v in frames)
    rows,_=run(worker,[db],{"op":"index_page","cursor":256,"limit":256,"query":""})
    assert [json.loads(v)["id"] for k,v in rows if k=="E"]==list(range(256,512))
    assert next(json.loads(v)["next"] for k,v in rows if k=="A")==512
    print("Private guarded index/page verified")

if __name__=="__main__":
    parser=argparse.ArgumentParser();parser.add_argument("worker",type=Path);parser.add_argument("--upstream",type=Path)
    args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="mosaic-archive-cases-") as temp:
        directory=Path(temp);roundtrips(args.worker.resolve(),directory);classic(args.worker.resolve(),directory);bounded_index(args.worker.resolve(),directory)
        if args.upstream:rar(args.worker.resolve(),directory,args.upstream)
