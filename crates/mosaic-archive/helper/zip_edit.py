"""Rewrite plain ZIPs into a separate file; no old member is extracted onto the filesystem."""
import os
import errno
import shutil
import stat
import time
import zipfile
import native as n
import drop_review
from writer import Progress, sources, safe_name
from reader import CHUNK, MAX_ENTRIES
SUPPORTED={zipfile.ZIP_STORED,zipfile.ZIP_DEFLATED,zipfile.ZIP_BZIP2,zipfile.ZIP_LZMA}
def supported_archive(archive):
    """Can this container be rewritten by *this* editor? Never assess signer identity.

    Use the already parsed, bounded central directory from the worker listing. Read
    access is independent: a negative or unknown result simply means read-only.
    """
    keys = set()
    if archive.infolist() and min(i.header_offset for i in archive.infolist()) != 0:
        return False  # For example, a self-extracting stub would be lost.
    if archive.start_dir >= 24:
        archive.fp.seek(archive.start_dir - 24)
        footer = archive.fp.read(24)
        if footer[8:] == b"APK Sig Block 42":
            # The magic alone can be ordinary stored member data. The APK block
            # is framed by two identical uint64 sizes, excluding the first one.
            length = int.from_bytes(footer[:8], 'little')
            if 24 <= length <= archive.start_dir - 8:
                archive.fp.seek(archive.start_dir - length - 8)
                if archive.fp.read(8) == footer[:8]:
                    return False
    try:
        for entry in archive.infolist():
            key = safe_name(entry.filename)
            if (key in keys or entry.orig_filename != entry.filename or entry.flag_bits & 1
                    or entry.compress_type not in SUPPORTED
                    or (entry.external_attr >> 16) & 0o170000 not in (0, stat.S_IFREG, stat.S_IFDIR)):
                return False
            keys.add(key)
            upper = key.upper()
            if (upper == 'APPXSIGNATURE.P7X' or upper.startswith('_XMLSIGNATURES/')
                    or (upper.startswith('META-INF/') and upper.count('/') == 1 and (
                        upper.startswith('META-INF/SIG-') or upper.endswith(('.SF','.RSA','.DSA','.EC'))))):
                return False
    except n.Failure:
        return False
    return True


def require_editable(path):
    # Re-check the actual input at execution, even if an earlier dialog enabled Edit.
    eligible = []
    from reader import extra_zip
    extra_zip(path, lambda z: eligible.append(supported_archive(z)), metadata=False)
    if eligible != [True]:
        raise n.Failure('unsupported-edit')

def copy(src,dst,pr):
    while data:=src.read(CHUNK):
        pr.add(len(data));dst.write(data)
def sync_sets(oldmap,paths,names):
    fresh={}
    for key,st,fd in sources(paths,names):
        directory=fd is None
        if key in oldmap and oldmap[key].is_dir()!=directory:raise n.Failure("name-conflict")
        fresh[key]=directory
    return dict(added=sorted(fresh.keys()-oldmap.keys()), removed=sorted(oldmap.keys()-fresh.keys()),
                replaced=sorted(k for k in oldmap.keys()&fresh.keys() if not fresh[k]))

def plan(path,paths,names,emit):
    with zipfile.ZipFile(path) as old:
        entries=old.infolist()
        if len(entries)>MAX_ENTRIES:raise n.Failure("entry-limit")
        keys={}
        for e in entries:
            k=safe_name(e.filename)
            if k in keys or e.flag_bits&1 or e.compress_type not in SUPPORTED:raise n.Failure("unsupported-edit")
            keys[k]=e
        for action,names in sync_sets(keys,paths,names).items():
            for name in names:emit("E",{"action":action,"path":name})
def update(path,dest,paths,names,op,emit):
    with zipfile.ZipFile(path) as old,zipfile.ZipFile(dest,"w",allowZip64=True) as new:
        drop=op.get('action') in ('drop_add','relocate')
        def reserve():
            space=os.statvfs(new.fp.fileno())
            if space.f_bavail*space.f_frsize < 64<<20:raise OSError(errno.ENOSPC,'insufficient staging space')
        tick=0
        def report(tag,payload):
            nonlocal tick
            if drop and tag=='P' and time.monotonic()>=tick:
                reserve();tick=time.monotonic()+0.2
            emit(tag,payload)
        last_info=-1
        def member(name):
            nonlocal last_info
            if drop and time.monotonic()>=last_info:
                emit('M',name.encode());last_info=time.monotonic()+0.12
        if drop:reserve()
        pr=Progress(report)
        entries=old.infolist()
        if len(entries)>MAX_ENTRIES:raise n.Failure("entry-limit")
        oldmap={}; keys=[]
        for info in entries:
            if info.orig_filename!=info.filename:raise n.Failure("unsafe-member")
            key=safe_name(info.filename);keys.append(key)
            mode=(info.external_attr>>16)&0o170000
            if (info.flag_bits&1) or info.compress_type not in SUPPORTED or mode not in (0,stat.S_IFREG,stat.S_IFDIR):
                raise n.Failure("unsupported-edit")
            if key in oldmap:raise n.Failure("duplicate-member")
            oldmap[key]=info
        action=op["action"];ids=op.get("ids",[]);target=op.get("id")
        if action in ("replace","rename"):ids=[target]
        if len(set(ids))!=len(ids) or any(type(i)!=int or not 0<=i<len(entries) for i in ids):raise n.Failure("selection-changed")
        removed=set();renamed={};copies={};written=set()
        prefix=op.get("prefix","")
        # Require a directory from this very catalog, including implied directories.
        dirs=drop_review.parents(oldmap)
        names=drop_review.mapped(prefix,names,oldmap,dirs)
        reviewed=action=='drop_add'
        if reviewed:
            incoming,rows,choices=drop_review.checked(oldmap,dirs,paths,names,op.get('decisions'),op.get('manifest'))
            action='add'
        if action=="relocate":
            roots=op.get("roots");move=op.get("move")
            if not isinstance(roots,list) or not 1<=len(roots)<=2048 or type(move)!=bool:
                raise n.Failure("selection-changed")
            roots={safe_name(item) for item in roots}
            if len(roots)!=len(op["roots"]):raise n.Failure("selection-changed")
            targets={}
            for root in roots:
                if root not in dirs and root not in oldmap:raise n.Failure("selection-changed")
                if prefix==root or prefix.startswith(root+"/"):raise n.Failure("unsafe-member")
                parent=root
                while "/" in parent:
                    parent=parent.rsplit("/",1)[0]
                    if parent in roots:raise n.Failure("selection-changed")
                dst=(prefix+"/" if prefix else "")+root.rsplit("/",1)[-1]
                if dst in oldmap or dst in dirs or dst in targets.values():raise n.Failure("name-conflict")
                targets[root]=dst
            for key in keys:
                parent=key
                while parent not in roots and "/" in parent:parent=parent.rsplit("/",1)[0]
                if parent in roots:
                    (renamed if move else copies)[key]=safe_name(targets[parent]+key[len(parent):])
        if action=="sync":
            live=sync_sets(oldmap,paths,names)
            if live!=op.get("confirmed"):raise n.Failure("selection-changed")
            removed.update(live["removed"]);action="add"
        if action=="new_folder":
            dst=safe_name(op["new_path"])
            if any(k==dst or k.startswith(dst+"/") or (dst.startswith(k+"/") and not prior.is_dir()) for k,prior in oldmap.items()):raise n.Failure("name-conflict")
            info=zipfile.ZipInfo(dst+"/",time.localtime()[:6]);info.external_attr=((stat.S_IFDIR|0o755)<<16)|0x10;info.create_system=3
            new.writestr(info,b"");written.add(dst)
        elif action=="remove":
            for i in ids:
                k=keys[i];removed.add(k)
                if entries[i].is_dir():removed.update(p for p in keys if p.startswith(k+"/"))
        elif action=="rename":
            orig=keys[target];dst=safe_name(op["new_path"])
            if entries[target].is_dir() and dst.startswith(orig+"/"):raise n.Failure("unsafe-member")
            for k in keys:
                if k==orig or (entries[target].is_dir() and k.startswith(orig+"/")):renamed[k]=dst+k[len(orig):]
        elif action=="replace" and entries[target].is_dir():raise n.Failure("unsupported-edit")
        elif action not in ("replace","add","relocate"):raise n.Failure("unsupported-edit")
        if action=="replace" and (len(paths)!=1 or not os.path.isfile(paths[0])):raise n.Failure("unsupported-input-type")
        if action in ("add","replace"):
            for name,st,fd in sources(paths,[keys[target]] if action=="replace" else names):
                if reviewed:
                    if name not in incoming:raise n.Failure('selection-changed')
                    incoming.remove(name)
                    if name in rows:
                        if fd is None or rows[name]!=drop_review.conflict(name,st,oldmap[name]):raise n.Failure('selection-changed')
                        name=choices[name]
                        if name is None:continue
                    elif name in oldmap:
                        if fd is None and oldmap[name].is_dir():continue
                        raise n.Failure('selection-changed')
                prev=oldmap.get(name)
                if prev and action=="add":
                    if op.get("mode")=="only_new":continue
                    if prev.is_dir()!=(fd is None): raise n.Failure("name-conflict")
                    if op.get("mode")=="newer" and time.localtime(st.st_mtime)[:6]<=prev.date_time:continue
                member(name);removed.add(name);written.add(name)
                info=zipfile.ZipInfo(name+("/" if fd is None else ""),time.localtime(max(315532800,min(st.st_mtime,4354819198)))[:6])
                info.compress_type=zipfile.ZIP_STORED if fd is None else zipfile.ZIP_DEFLATED
                info.external_attr=(st.st_mode&0o100777 if fd is not None else stat.S_IFDIR|0o755)<<16
                if prev is not None and action=="replace":
                    # The editor's private 0600 staging file is not member metadata.
                    info.compress_type=prev.compress_type;info.comment=prev.comment
                    info.create_system=prev.create_system;info.internal_attr=prev.internal_attr
                    info.external_attr=prev.external_attr & ~(0o7000 << 16)
                with new.open(info,"w",force_zip64=True) as out:
                    if fd is not None:
                        with os.fdopen(os.dup(fd),"rb") as src:copy(src,out,pr)
                        if os.fstat(fd).st_mtime_ns!=st.st_mtime_ns:raise n.Failure("source-changed")
        if reviewed and (incoming or drop_review.scan(oldmap,dirs,paths,names)[2]!=op['manifest']):raise n.Failure('selection-changed')
        for key,orig in zip(keys,entries):
            if key in removed:continue
            for name in ([key,copies[key]] if key in copies else [renamed.get(key,key)]):
                if name in written:raise n.Failure("name-conflict")
                member(name);written.add(name)
                clone=zipfile.ZipInfo(name+("/" if orig.is_dir() else ""),orig.date_time)
                clone.compress_type=orig.compress_type;clone.comment=orig.comment;clone.create_system=orig.create_system
                clone.external_attr=orig.external_attr&~(0o7000<<16);clone.internal_attr=orig.internal_attr
                with old.open(orig) as src,new.open(clone,"w",force_zip64=True) as out:copy(src,out,pr)
        # Do not publish a hierarchy in which a regular member would shadow a directory.
        files={safe_name(item.filename) for item in new.filelist if not item.is_dir()}
        for name in written:
            prefix=""
            for part in name.split("/")[:-1]:
                prefix=prefix+"/"+part if prefix else part
                if prefix in files:raise n.Failure("name-conflict")
        new.comment=old.comment;pr.flush()
        if drop:reserve()
