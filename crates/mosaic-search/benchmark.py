#!/usr/bin/env python3
"""Real disposable files, not SQL-generated rows. Never traverses existing trees."""
import argparse
import json
import os
from pathlib import Path
import resource
import subprocess
import sys
import tempfile
import time
import threading

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument("count",type=int,choices=(1000,100000,1000000))
    parser.add_argument("--confirm-million",action="store_true")
    args=parser.parse_args()
    if args.count == 1000000 and not args.confirm_million:
        parser.error("million-file run requires --confirm-million")
    if os.geteuid()==0: parser.error("never run as root")
    with tempfile.TemporaryDirectory(prefix="mosaic-search-bench-") as tmp:
        base=Path(tmp)
        info=os.statvfs(base)
        # Conservatively reserve inodes and disk for other jobs sharing the runner.
        if info.f_favail < args.count+100000 or info.f_bavail*info.f_frsize < args.count*2500+(1<<30):
            raise SystemExit("insufficient free disk/inode reserve")
        root=base/"tree"
        root.mkdir()
        for i in range(args.count):
            directory=root/f"d{i//1000:05d}"
            if i%1000==0: directory.mkdir()
            (directory/f"mosaic-hit-{i:07d}.dat").touch()
        session=base/"query"
        session.mkdir(mode=0o700)
        env=dict(os.environ,XDG_CACHE_HOME=str(base/"cache"))
        def run(query):
            t=time.perf_counter()
            p=subprocess.Popen([sys.executable,"-B",str(Path(__file__).with_name("service.py")),
                "scan",str(session),"recursive",str(root),query],env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
            first=None
            usable=[]
            preview=None
            def validate_first():
                work=subprocess.run([sys.executable,"-B",str(Path(__file__).with_name("service.py")),
                    "preview",str(session)],env=env,capture_output=True,timeout=30)
                if work.returncode==0 and json.loads(work.stdout)["rows"]:
                    usable.append((time.perf_counter()-t)*1000)
            final={}
            for line in p.stdout:
                event=json.loads(line)
                if event["found"] and first is None:
                    first=time.perf_counter()-t
                    preview=threading.Thread(target=validate_first);preview.start()
                final=event
            err=p.stderr.read()
            _,status,usage=os.wait4(p.pid,0)
            p.returncode=os.waitstatus_to_exitcode(status)
            if p.returncode or not final.get("done"): raise RuntimeError(err.decode())
            full_ms=(time.perf_counter()-t)*1000
            if preview:preview.join()
            if first is not None and not usable:raise RuntimeError("no verified preview in matching query")
            return dict(first_ms=round(first*1000,2) if first is not None else None,
                verified_preview_ms=round(usable[0],2) if usable else None,
                full_ms=round(full_ms,2),user_s=round(usage.ru_utime,3),
                sys_s=round(usage.ru_stime,3),maxrss_kib=usage.ru_maxrss,
                found=final["found"],checked=final["checked"])
        cold=run("ext:dat")
        if cold["found"]!=args.count: raise AssertionError(cold)
        db=base/"cache/mosaic/search/index.sqlite"
        result_bytes=(session/"results.sqlite").stat().st_size
        warm=run("mosaic-hit-0000000.dat")
        file=root/"d00000/renamed.txt"
        (root/"d00000/mosaic-hit-0000000.dat").rename(file)
        update=run("renamed.txt")
        assert warm["found"]==update["found"]==1
        print(json.dumps(dict(files=args.count,cold_all=cold,warm_exact=warm,
              renamed=update,index_bytes=db.stat().st_size,match_spool_bytes=result_bytes)))

if __name__=="__main__": main()
