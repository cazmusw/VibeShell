"""Bounded optional actual daemon probe of expressly requested roots only.
No file contents, no names/paths emitted other than the allowed root literal;
no root privilege, no mount crossing, no cache drop. New temporary private
index DB contains metadata while running; scope approval needed before execute.
"""
import argparse,json,os,pathlib,socket,struct,subprocess,tempfile,time,signal,shutil
ap=argparse.ArgumentParser(description=__doc__)
ap.add_argument("--daemon",required=True,type=pathlib.Path)
ap.add_argument("--root",choices=["/home","/nix/store","/var","/"],required=True)
ap.add_argument("--seconds",type=int,default=5,choices=range(1,11))
ap.add_argument("--authorize-metadata",action="store_true",required=True)
a=ap.parse_args();assert a.authorize_metadata and os.getuid()!=0 and a.daemon.is_file()
with tempfile.TemporaryDirectory(prefix="mosaic-real-metadata-",dir="/tmp") as temp:
    root=pathlib.Path(temp);root.chmod(0o700)
    for n in ("runtime","cache","home"): (root/n).mkdir(mode=0o700)
    env=dict(PATH="/run/current-system/sw/bin",HOME=str(root/"home"),XDG_RUNTIME_DIR=str(root/"runtime"),XDG_CACHE_HOME=str(root/"cache"),LANG="C.UTF-8")
    cmd=["nice","-n","15","ionice","-c","3",str(a.daemon)]
    p=subprocess.Popen(cmd,env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,start_new_session=True)
    start=time.monotonic();deadline=start+a.seconds
    last=None;first=None;messages=0;rss=0
    try:
        sock=socket.socket(socket.AF_UNIX)
        while time.monotonic()<deadline:
            try:sock.connect(str(root/"runtime/mosaic-folder-index/socket"));break
            except OSError:time.sleep(.03)
        else:raise TimeoutError("service startup budget")
        with sock:
            body=json.dumps({"Subscribe":{"id":1,"generation":1,"roots":[{"path":list(os.fsencode(a.root)),"priority":"Visible","policy":"SameMount"}]}}).encode()
            sock.sendall(struct.pack(">I",len(body))+body)
            def recv(n):
                b=b""
                while len(b)<n:
                    remaining=deadline-time.monotonic()
                    if remaining<=0:raise TimeoutError
                    sock.settimeout(remaining);x=sock.recv(n-len(b))
                    if not x: raise EOFError
                    b+=x
                return b
            try:
                while time.monotonic()<deadline:
                    n=struct.unpack(">I",recv(4))[0];assert 0<n<=1048576
                    for _,snap in json.loads(recv(n))["Batch"]["rows"]:
                        messages+=1
                        if first is None:first=round((time.monotonic()-start)*1000,3)
                        last={key:snap.get(key) for key in ["freshness","completeness","work","reason"]}
                        # Do not print totals for personal folders. Good enough
                        # to quantify behavior without revealing personal usage.
                        last["has_committed_value"]=snap.get("last") is not None
                        try:
                            fields=(pathlib.Path("/proc")/str(p.pid)/"status").read_text()
                            import re
                            m=re.search(r"^VmRSS:\s*(\d+)",fields,re.M)
                            if m:rss=max(rss,int(m.group(1)))
                        except OSError:pass
                        if snap.get("freshness")=="Verified" and snap.get("last"):deadline=time.monotonic();break
            except (TimeoutError,socket.timeout):pass
    finally:
        try:os.killpg(p.pid,signal.SIGTERM)
        except ProcessLookupError:pass
        try:p.wait(2)
        except subprocess.TimeoutExpired:os.killpg(p.pid,signal.SIGKILL);p.wait()
    print(json.dumps({"root":a.root,"budget_seconds":a.seconds,"wall_ms":round((time.monotonic()-start)*1000,3),"first_response_ms":first,"responses":messages,"last_state":last,"sampled_peak_rss_kib":rss,"mode":"read-only metadata via native service; same mount; temporary db removed"}))
