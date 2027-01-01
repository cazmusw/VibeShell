"""Official 7-Zip adapter. All archive processing stays inside the no-network worker."""
from selection import members
import contextlib
import datetime
import os
import re
import stat
import subprocess
import tempfile
import zlib
from pathlib import Path
import native
from reader import CHUNK, MAX_ENTRIES, MAX_NAME, MAX_STREAM
from writer import sources, safe_name, Progress

def available():
    p=os.environ.get("MOSAIC_7ZZ","")
    return p.startswith("/") and os.path.isfile(p)

@contextlib.contextmanager
def command(args,pw,cwd=None):
    if not available():raise native.Failure("unsupported-format")
    if pw and (b"\n" in pw or b"\r" in pw):raise native.Failure("invalid-password")
    proc=subprocess.Popen([os.environ["MOSAIC_7ZZ"],*args],cwd=cwd,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,
                          env={"LC_ALL":"C.UTF-8","TZ":"UTC","PATH":"/tools"})
    try:
        try:
            if pw:proc.stdin.write((pw+b"\n")*2)
            proc.stdin.close()
        except BrokenPipeError:pass
        yield proc.stdout
        if proc.wait()!=0:raise native.Failure("password-required-or-incorrect" if pw else "invalid-or-unsupported")
    finally:
        if proc.poll() is None:proc.kill()
        proc.wait();proc.stdout.close()

def drain(args,pw,cwd=None):
    with command(args,pw,cwd) as output:
        while output.read(CHUNK):pass

def generated(paths,names,destination,options,pw,emit):
    if not available():raise native.Failure("unsupported-format")
    is_zip=options.get("format")=="zip"
    opts=[];m={"lzma2":"LZMA2","lzma1":"LZMA","deflate":"Deflate","bzip2":"BZip2","ppmd":"PPMd","store":"Copy"}
    if is_zip:m={"deflate64":"Deflate64","lzma":"LZMA","ppmd":"PPMd","bzip2":"BZip2"}
    method=options.get("method");level=options.get("level");threads=options.get("threads");solid=options.get("solid");dictionary=options.get("dictionary_bytes")
    if dictionary is not None:
        if is_zip or method not in (None,"lzma1","lzma2") or type(dictionary)!=int or dictionary not in tuple(m<<20 for m in (1,4,8,16,32)):raise native.Failure("unsupported-option")
        method=method or "lzma2"
    if method:
        if method not in m:raise native.Failure("unsupported-option")
        opts.append(("-mm=" if is_zip else "-m0=")+m[method]+(":d="+str(dictionary//(1<<20))+"m" if dictionary is not None else ""))
    if level is not None:
        if type(level)!=int or not 0<=level<=9:raise native.Failure("unsupported-level")
        opts.append("-mx="+str(level))
    if threads is None:threads=1  # Avoid the engine reserving pools for every host CPU in a bounded worker.
    if threads is not None:
        if type(threads)!=int or not 1<=threads<=128:raise native.Failure("unsupported-option")
        opts.append("-mmt="+str(threads))
    if solid is not None:
        if is_zip or type(solid)!=bool:raise native.Failure("unsupported-option")
        opts.append("-ms="+("on" if solid else "off"))
    if options.get("encrypt_names") and not pw:raise native.Failure("invalid-password")
    if is_zip and options.get("encrypt_names"):raise native.Failure("unsupported-option")
    if pw:opts+=["-p","-mem=AES256" if is_zip else "-mhe="+("on" if options.get("encrypt_names") else "off")]
    with tempfile.TemporaryDirectory(prefix="7z-job-",dir="/tmp") as tmp:
        root=Path(tmp)/"inputs";root.mkdir();out=Path(tmp)/("archive.zip" if is_zip else "archive.7z");prog=Progress(emit)
        # 7-Zip takes names relative to cwd. Stage only validated regular inputs, not aliases.
        for key,st,fd in members(sources(paths,names),options.get("selection")):
            target=root/key
            if fd is None:target.mkdir(mode=0o700,parents=True,exist_ok=True)
            else:
                target.parent.mkdir(parents=True,exist_ok=True)
                with open(target,"xb") as f:
                    while data:=os.read(fd,CHUNK):prog.add(len(data));f.write(data)
                if target.stat().st_size!=st.st_size or os.fstat(fd).st_mtime_ns!=st.st_mtime_ns:raise native.Failure("source-changed")
                os.chmod(target,st.st_mode&0o777);os.utime(target,ns=(st.st_mtime_ns,st.st_mtime_ns))
        listing=Path(tmp)/"names";listing.write_text("\n".join(sorted(x.name for x in root.iterdir()))+"\n",encoding="utf-8")
        drain(["a","-tzip" if is_zip else "-t7z","-bd","-bsp0","-bb0","-y","-spd","-scsUTF-8",*opts,str(out),"@"+str(listing)],pw,root)
        with out.open("rb") as src,open(destination,"wb") as dest:
            while data:=src.read(CHUNK):dest.write(data)
        prog.flush()

def stamp(v):
    if not v:return None
    try:return int(datetime.datetime.fromisoformat(v).replace(tzinfo=datetime.timezone.utc).timestamp())
    except (ValueError,OverflowError,OSError):return None
def decimal(v):
    return int(v) if v and v.isascii() and v.isdigit() and len(v)<=20 else None
def listing(path,pw):
    with command(["l","-slt","-ba","-sccUTF-8","-bd","-bsp0","--",path],pw) as out:
        data=out.read((32<<20)+1)
        if len(data)>32<<20:raise native.Failure("metadata-limit")
    text=data.decode("utf-8","strict").replace("\r\n","\n").strip("\n")
    if text.startswith("Enter password:\n"):text=text[len("Enter password:\n"):]
    if not text:return []
    entries=[];names=set()
    for block in text.split("\n\n"):
        fields={}
        for line in block.splitlines():
            if " = " not in line:raise native.Failure("ambiguous-metadata")
            k,v=line.split(" = ",1)
            if k in fields or (not fields and k!="Path") or len(k)>100:raise native.Failure("ambiguous-metadata")
            fields[k]=v
        path_name=fields.get("Path",""); size=decimal(fields.get("Size"))
        if not path_name or len(path_name.encode())>MAX_NAME or path_name in names or size is None:raise native.Failure("ambiguous-metadata")
        names.add(path_name)
        attrs=fields.get("Attributes","").split();unix=next((x for x in attrs if len(x)==10 and x[0] in "-dlcbps"),"")
        kind=("symlink" if ("Symbolic Link" in fields or unix.startswith("l")) else "hardlink" if "Hard Link" in fields else
              "directory" if fields.get("Folder")=="+" or unix.startswith("d") or any(a.startswith("D") for a in attrs) else
              "special" if unix and not unix.startswith("-") else "file")
        crc=fields.get("CRC","");crc32=int(crc,16) if re.fullmatch(r"[a-fA-F0-9]{8}",crc) else None
        entries.append(dict(id=len(entries),path=path_name,kind=kind,size=size,compressed=decimal(fields.get("Packed Size")),modified=stamp(fields.get("Modified")),
                            created=stamp(fields.get("Created")),method=fields.get("Method"),crc32=crc32,mode=None,owner=None,
                            encrypted={"+":True,"-":False}.get(fields.get("Encrypted")),comment=None))
        if len(entries)>MAX_ENTRIES:raise native.Failure("entry-limit")
    return entries

def walk(path,pw,selection,op,emit,fmt):
    entries=listing(path,pw)
    ids=None if selection is None else set(selection)
    if ids is not None and (len(ids)!=len(selection) or any(type(i)!=int or i<0 or i>=len(entries) for i in ids)):raise native.Failure("invalid-selection")
    if op=="test":drain(["t","-bd","-bsp0","-bb0","--",path],pw)
    total=0
    with tempfile.TemporaryDirectory(prefix="7z-select-",dir="/tmp") as tmp:
        selected=Path(tmp)/"entry"
        for e in entries:
            if ids is not None and e["id"] not in ids:continue
            emit("E",e)
            if op=="visit" and e["kind"]=="file":
                safe_name(e["path"]);selected.write_text(e["path"]+"\n",encoding="utf-8")
                length=crc=0
                with command(["x","-so","-ssc","-spd","-scsUTF-8","-bd","-bsp0","-bb0","-i@"+str(selected),"--",path],pw) as out:
                    while data:=out.read(CHUNK):
                        length+=len(data);total+=len(data)
                        if length>e["size"] or total>MAX_STREAM:raise native.Failure("data-limit")
                        crc=zlib.crc32(data,crc);emit("D",data)
                if length!=e["size"] or (e["crc32"] is not None and crc!=e["crc32"]):raise native.Failure("incomplete-data")
            emit("F",b"")
    emit("A",{"format":fmt,"filters":[],"count":len(entries)})
