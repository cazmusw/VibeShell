"""Optional directory-change monitor. Kernel watches, bounded memory, periodic repair."""
import ctypes
import os
import select
import struct
import time
from policy import Mounts, norm, under

MASK = 0x4|0x8|0x40|0x80|0x100|0x200|0x400|0x800
OVERFLOW = 0x4000
IGNORED = 0x8000
HEADER = struct.Struct("=iIII")

class Watch:
    def __init__(self,limit=2048):
        self.lib=ctypes.CDLL(None,use_errno=True)
        self.lib.inotify_init1.argtypes=[ctypes.c_int]
        self.lib.inotify_add_watch.argtypes=[ctypes.c_int,ctypes.c_char_p,ctypes.c_uint32]
        self.fd=self.lib.inotify_init1(os.O_NONBLOCK|os.O_CLOEXEC)
        if self.fd<0: raise OSError(ctypes.get_errno(),"inotify_init1")
        self.paths={}
        self.reverse={}
        self.limit=limit
        self.partial=False
    def __enter__(self):return self
    def __exit__(self,*_):os.close(self.fd)
    def add(self,fd,path):
        if path not in self.reverse and len(self.paths)>=self.limit:
            self.partial=True
            return
        wd=self.lib.inotify_add_watch(self.fd,("/proc/self/fd/%d"%fd).encode(),MASK)
        if wd<0:
            self.partial=True
            return
        old=self.paths.get(wd)
        if old is not None: self.reverse.pop(old,None)
        self.paths[wd]=path
        self.reverse[path]=wd
    def decode(self,block):
        offset=0;dirty=set();overflow=False
        while offset+HEADER.size<=len(block):
            wd,mask,cookie,size=HEADER.unpack_from(block,offset)
            offset+=HEADER.size+size
            if mask&OVERFLOW:overflow=True
            path=self.paths.get(wd)
            if path is not None:
                dirty.add(path)
                if mask&IGNORED:
                    self.paths.pop(wd,None);self.reverse.pop(path,None)
                if mask&(0x400|0x800): dirty.add(os.path.dirname(path))
        return dirty,overflow
    def wait(self,seconds):
        if not select.select([self.fd],[],[],seconds)[0]:return set(),False
        # Coalesce adjacent writes; bound each drain even under continuous churn.
        time.sleep(.075)
        dirty=set();overflow=False
        for _ in range(8):
            try:block=os.read(self.fd,65536)
            except BlockingIOError:break
            paths,rebuild=self.decode(block);dirty.update(paths);overflow|=rebuild
        return dirty,overflow

def maintain(catalog,roots,hidden=False,system=False,progress=None,scope='recursive'):
    roots=[norm(r) for r in roots]
    with Watch() as watch:
        due=time.monotonic()+120
        todo=roots;force=False;changed=False;ready=False
        while True:
            mounts=Mounts()
            for root in todo:
                if not any(under(root,r) for r in roots):continue
                for _ in catalog.reconcile(root,mounts,recursive=scope!='folder',one_mount=scope=='disk',hidden=hidden,system=system,force=force,
                                           watch=watch.add,yield_cached=False):
                    pass
            if progress and (not ready or changed):progress({"ready":True,"changed":changed,"watching":len(watch.paths),"partial":watch.partial})
            ready=True
            dirty,overflow=watch.wait(max(0,due-time.monotonic()))
            changed=bool(dirty) or overflow or watch.partial and time.monotonic()>=due
            if overflow or time.monotonic()>=due:
                due=time.monotonic()+120
                todo=roots;force=overflow
            else:
                # A CLOSE_WRITE/ATTRIB may leave directory timestamps untouched.
                with catalog.db:
                    catalog.db.executemany("DELETE FROM dirs WHERE path=?",((p,) for p in dirty))
                todo=sorted((p for p in dirty if any(under(p,r) for r in roots)),key=len)
                todo=[p for n,p in enumerate(todo) if not any(under(p,r) for r in todo[:n])]
                force=False
