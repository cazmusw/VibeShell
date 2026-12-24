"""Bounded private benchmark supervisor; reads only the launched process tree.
Samples are not exact I/O accounting; guard can overshoot between samples.
Linux /proc I/O accounting can include waited-for children, so summing
per-process maxima is conservative and may count an operation more than once.
"""
import argparse, os, pathlib, signal, subprocess, sys, time, shutil
P=pathlib.Path
ap=argparse.ArgumentParser();ap.add_argument('--out',type=P,required=True);ap.add_argument('--max-seconds',type=float,required=True);ap.add_argument('--max-write-bytes',type=int,required=True);ap.add_argument('command',nargs=argparse.REMAINDER);a=ap.parse_args()
assert a.out.is_dir() and a.command and a.command[0]=='--' and a.max_seconds>0 and a.max_write_bytes>0
out=a.out.resolve();before=set(out.iterdir());proc=subprocess.Popen(a.command[1:],start_new_session=True);started=time.monotonic();known={};peak=0;reason=None;last=None

def identity(pid):
 try:
  raw=(P('/proc')/str(pid)/'stat').read_text();f=raw[raw.rfind(')')+2:].split();return int(f[19])
 except (OSError,ValueError,IndexError):return None

def sample():
 q=[proc.pid] if proc.poll() is None else [];seen=set()
 # Keep previously discovered children even if reparented during normal exit.
 q.extend(pid for pid,start in known if identity(pid)==start)
 while q:
  pid=q.pop();start=identity(pid)
  if start is None or (pid,start) in seen:continue
  seen.add((pid,start));base=P('/proc')/str(pid)
  try:
   for task in (base/'task').iterdir():
    try:q.extend(map(int,(task/'children').read_text().split()))
    except (OSError,ValueError):pass
   vals={k:int(v.strip()) for k,v in (line.split(':',1) for line in (base/'io').read_text().splitlines())}
   known[(pid,start)]=max(known.get((pid,start),0),vals.get('write_bytes',0))
  except (OSError,ValueError):pass
 return sum(known.values())

def stop_own():
 if proc.poll() is None:
  proc.send_signal(signal.SIGINT)
  try:proc.wait(15)
  except subprocess.TimeoutExpired:pass
 sample()
 for sig in (signal.SIGTERM,signal.SIGKILL):
  for pid,start in list(known):
   if identity(pid)==start:
    try:os.kill(pid,sig)
    except ProcessLookupError:pass
  if proc.poll() is None:
   try:proc.wait(3)
   except subprocess.TimeoutExpired:pass
  time.sleep(.25)
 # If interrupted before benchmark's finally, remove only owned artificial HOME.
 for root in set(out.iterdir())-before:
  if root.is_dir() and root.name.startswith('compare-index-') and not root.is_symlink():
   marker=root/'FIXTURE_ONLY';home=root/'home'
   if marker.is_file() and not marker.is_symlink() and marker.read_text()=='8040513420 benchmark-owned fixture\n' and home.is_dir() and not home.is_symlink():
    shutil.rmtree(home);print('GUARD CLEANED artificial HOME only',flush=True)

while proc.poll() is None:
 peak=max(peak,sample());v=os.statvfs(out);free=v.f_bavail*v.f_frsize;inodes=v.f_favail;elapsed=time.monotonic()-started;last=(free,inodes)
 if peak>a.max_write_bytes:reason='sampled own-descendant cumulative write budget';break
 if free<12*1024**3:reason='free disk below 12GiB';break
 if inodes<1_500_000:reason='free inodes below 1.5M';break
 if elapsed>a.max_seconds:reason='whole benchmark runtime budget';break
 time.sleep(.25)
if reason:
 print('GUARD STOP',reason,'elapsed_s',round(time.monotonic()-started,3),'sampled_write_bytes',peak,'free_bytes_inodes',last,flush=True);stop_own();sys.exit(124)
peak=max(peak,sample());v=os.statvfs(out)
print('GUARD RESULT','exit',proc.returncode,'elapsed_s',round(time.monotonic()-started,3),'sampled_own_write_bytes',peak,'threshold',a.max_write_bytes,'free_bytes',v.f_bavail*v.f_frsize,'free_inodes',v.f_favail,flush=True)
sys.exit(proc.returncode)
