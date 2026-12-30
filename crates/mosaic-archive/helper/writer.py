"""Creation and safe ZIP updates. Input descriptors are read only; output is already staged."""
import contextlib
import os
import stat
from selection import members
import zipfile
import native as n
from reader import CHUNK, MAX_ENTRIES, MAX_STREAM

FORMAT_MAP={"zip":("zip",None),"seven_zip":("7zip",None),"tar":("pax_restricted",None),
            "tar_gz":("pax_restricted","gzip"),"tar_xz":("pax_restricted","xz"),
            "tar_zst":("pax_restricted","zstd"),"tar_bz2":("pax_restricted","bzip2"),"tar_lz4":("pax_restricted","lz4")}
METHODS={"zip":("deflate","store"),"seven_zip":("lzma2","lzma1","deflate","bzip2","ppmd","store")}
def safe_name(path):
    if not isinstance(path,str) or len(path.encode())>8192 or "\\" in path or "\x00" in path or path.startswith("/") or any(ord(c)<32 for c in path):
        raise n.Failure("unsafe-member")
    parts=path.rstrip("/").split("/")
    if any(p in ("",".","..") for p in parts) or (len(parts[0])>1 and parts[0][1]==":") or len(parts)>96:raise n.Failure("unsafe-member")
    return "/".join(parts)

def sources(paths,names):
    count=0;seen=set()
    def entry(key,st,stream):
        nonlocal count
        key=safe_name(key);count+=1
        if key in seen: raise n.Failure("duplicate-member")
        if count>MAX_ENTRIES:raise n.Failure("entry-limit")
        if not (stat.S_ISDIR(st.st_mode) or stat.S_ISREG(st.st_mode)):raise n.Failure("unsupported-input-type")
        seen.add(key);return (key,st,stream)
    def descendants(fd,prefix):
        for name in sorted(os.listdir(fd)):
            path=safe_name(prefix+"/"+name)
            with contextlib.ExitStack() as stack:
                f=os.open(name,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK|os.O_CLOEXEC,dir_fd=fd)
                stack.callback(os.close,f);st=os.fstat(f)
                yield entry(path,st,None if stat.S_ISDIR(st.st_mode) else f)
                if stat.S_ISDIR(st.st_mode):yield from descendants(f,path)
    if len(paths)!=len(names):raise n.Failure("invalid-input")
    for path,name in zip(paths,names):
        f=os.open(path,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK|os.O_CLOEXEC)
        try:
            st=os.fstat(f);yield entry(name,st,None if stat.S_ISDIR(st.st_mode) else f)
            if stat.S_ISDIR(st.st_mode):yield from descendants(f,name)
        finally:os.close(f)

class Progress:
    def __init__(self,emit):
        self.emit=emit;self.total=0;self.sent=0
    def add(self,nbytes):
        self.total+=nbytes
        if self.total>MAX_STREAM:raise n.Failure("data-limit")
        if self.total-self.sent>=1<<20:self.flush()
    def flush(self):self.emit("P",self.total);self.sent=self.total

def create(paths,names,destination,options,pw,emit):
    kind=options["format"]
    if kind=="rar":
        import rar_writer
        return rar_writer.create(paths,names,destination,options,pw,emit)
    if kind not in FORMAT_MAP:raise n.Failure("unsupported-format")
    if (kind=="seven_zip" and (pw or options.get("solid") is not None or options.get("threads") or options.get("dictionary_bytes") is not None)) or (kind=="zip" and options.get("method") in ("deflate64","lzma","bzip2","ppmd")):
        import seven
        return seven.generated(paths,names,destination,options,pw,emit)
    if options.get("dictionary_bytes") is not None:raise n.Failure("unsupported-option")
    fmt,fil=FORMAT_MAP[kind]
    method=options.get("method");level=options.get("level")
    if method and method not in METHODS.get(kind,(fil or "store",)):raise n.Failure("unsupported-option")
    if options.get("solid") is not None or options.get("threads") or options.get("encrypt_names"): raise n.Failure("unsupported-option")
    if level is not None and (type(level)!=int or not 0<=level<=9 or method=="store" or kind=="tar"):raise n.Failure("unsupported-level")
    a=n.write_new()
    if not a:raise n.Failure("memory-limit")
    progress=Progress(emit)
    try:
        n.ok(n.bind("write_set_format_"+fmt,n.I,n.P)(a),a)
        if fil:
            rc=n.bind("write_add_filter_"+fil,n.I,n.P)(a)
            if not (fil=="lz4" and rc==-20 and os.environ.get("MOSAIC_LZ4","").startswith("/") and os.path.isfile(os.environ["MOSAIC_LZ4"])):n.ok(rc,a)
        if kind in METHODS:
            if method:n.ok(n.write_fmt_option(a,fmt.encode(),b"compression",method.encode()),a)
            if level is not None:n.ok(n.write_fmt_option(a,fmt.encode(),b"compression-level",str(level).encode()),a)
        elif level is not None:n.ok(n.write_filter_option(a,fil.encode(),b"compression-level",str(level).encode()),a)
        if pw:
            if kind!="zip":raise n.Failure("unsupported-encryption")
            n.ok(n.write_password(a,pw),a)
            n.ok(n.write_fmt_option(a,b"zip",b"encryption",b"aes256"),a)
        n.ok(n.set_last_block(a,1),a)
        n.ok(n.write_open(a,os.fsencode(destination)),a)
        for key,st,fd in members(sources(paths,names),options.get("selection")):
            e=n.entry_new()
            if not e:raise n.Failure("memory-limit")
            try:
                n.copy_name(e,key.encode());directory=fd is None
                n.set_filetype(e,stat.S_IFDIR if directory else stat.S_IFREG);n.set_perm(e,st.st_mode&0o777)
                n.set_size(e,0 if directory else st.st_size);n.set_mtime(e,int(st.st_mtime),st.st_mtime_ns%1_000_000_000)
                n.ok(n.write_header(a,e),a)
                if fd is not None:
                    left=st.st_size
                    while left:
                        data=os.read(fd,min(CHUNK,left))
                        if not data:raise n.Failure("source-changed")
                        if n.write_data(a,data,len(data))!=len(data):raise n.Failure("write-failed")
                        left-=len(data);progress.add(len(data))
                    if os.read(fd,1) or os.fstat(fd).st_mtime_ns!=st.st_mtime_ns:raise n.Failure("source-changed")
                n.ok(n.write_finish(a),a)
            finally:n.entry_free(e)
        n.ok(n.write_close(a),a);progress.flush()
    finally:n.write_free(a)
