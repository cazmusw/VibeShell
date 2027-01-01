"""A writable ZIP may replace only a regular member explicitly reviewed by its user."""
from pathlib import PurePosixPath
import hashlib, json, os, re, time
import native as n
from writer import safe_name, sources
from reader import MAX_ENTRIES


def parents(old):
    dirs={''}
    for key,info in old.items():
        if info.is_dir():dirs.add(key)
        while '/' in key:
            key=key.rsplit('/',1)[0]
            if key in dirs:break
            dirs.add(key)
        if len(dirs)>2*MAX_ENTRIES:raise n.Failure('entry-limit')
    return dirs


def mapped(prefix,names,old,dirs):
    if prefix and (safe_name(prefix)!=prefix or prefix not in dirs or prefix in old and not old[prefix].is_dir()):
        raise n.Failure('selection-changed')
    return [safe_name(prefix+'/'+safe_name(k)) for k in names] if prefix else names


def conflict(key,st,info):
    return dict(name=key,size=st.st_size,modified_ns=st.st_mtime_ns,device=st.st_dev,inode=st.st_ino,
                prior_size=info.file_size,prior_crc=info.CRC,prior_date='%04d-%02d-%02d %02d:%02d:%02d'%info.date_time,
                date=time.strftime('%Y-%m-%d %H:%M:%S',time.localtime(st.st_mtime)))


def scan(old,dirs,paths,names):
    pinned=os.environ.get('MOSAIC_DROP_INPUTS','')
    if not re.fullmatch('[0-9a-f]{64}',pinned):raise n.Failure('selection-changed')
    tree=hashlib.sha256(('mosaic.drop.v1:'+pinned+'\0').encode())
    used=set();collisions={}
    for key,st,fd in sources(paths,names):
        used.add(key)
        item=[key,'directory'] if fd is None else [key,'file',st.st_dev,st.st_ino,st.st_size,st.st_mtime_ns,st.st_ctime_ns,st.st_mode]
        tree.update(json.dumps(item,ensure_ascii=True,separators=(',',':')).encode('ascii')+b'\0')
        # Do not silently flatten or overwrite an incompatible hierarchy.
        if key in dirs and fd is not None or key in old and old[key].is_dir()!=(fd is None):
            raise n.Failure('name-conflict')
        if key in old and fd is not None:
            collisions[key]=conflict(key,st,old[key])
            if len(collisions)>2048:raise n.Failure('entry-limit')
    return used,collisions,tree.hexdigest()


def preview(archive,paths,names,prefix,emit):
    old={safe_name(i.filename):i for i in archive.infolist()};dirs=parents(old)
    _,rows,manifest=scan(old,dirs,paths,mapped(prefix,names,old,dirs))
    for row in rows.values():emit('E',row)
    emit('A',manifest)


def checked(old,dirs,paths,names,decisions,reviewed_manifest):
    incoming,rows,manifest=scan(old,dirs,paths,names)
    if manifest!=reviewed_manifest:raise n.Failure('selection-changed')
    if not isinstance(decisions,list) or len(decisions)!=len(rows):raise n.Failure('selection-changed')
    used=set(old)|dirs|incoming;seen=set();targets={}
    for d in decisions:
        row=d['row'];key=row['name'];action=d['action']
        if key in seen or rows.get(key)!=row:raise n.Failure('selection-changed')
        seen.add(key)
        if action=='skip':targets[key]=None
        elif action=='replace':targets[key]=key
        elif action=='rename':
            p=PurePosixPath(key);ext=p.suffix;stem=p.name[:-len(ext)] if ext else p.name
            for i in range(1,len(used)+2):
                alt=safe_name(str(p.with_name(f'{stem} ({i}){ext}')))
                if alt not in used:targets[key]=alt;used.add(alt);break
        else:raise n.Failure('invalid-request')
    return incoming,rows,targets
