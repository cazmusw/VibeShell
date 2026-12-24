"""Private old/new package benchmark. No production HOME, no root, no cache drop.
Run only after orchestrator allocates CPU/I/O. Each execution makes one fixture:
4k: 3980+20 files; 100k: one large flat+20; million: 1000x1000+20.
Numbers are application-cold, filesystem cache uncontrolled (creation warms metadata).
"""
import argparse, json, os, pathlib, re, signal, sqlite3, subprocess, sys, tempfile, time, threading, stat, socket, struct, shutil
P=pathlib.Path
ap=argparse.ArgumentParser(description=__doc__)
ap.add_argument("--binary",required=True,type=P)
ap.add_argument("--engine",required=True,choices=["old","new"])
ap.add_argument("--size",choices=["4k","100k","1m","edges"],default="4k")
ap.add_argument("--trace",choices=["none","detail","summary"],default="none")
ap.add_argument("--timeout",type=float,default=300)
ap.add_argument("--allocate",action="store_true",help="additional opt-in for real 100k/1M fixture")
ap.add_argument("--out",type=P,required=True,help="existing benchmark output directory")
ap.add_argument("--creation-timeout",type=float,default=300)
ap.add_argument("--cleanup",action="store_true",help="remove only benchmark-owned artificial home after logging")
ap.add_argument("--churn",action="store_true",help="separate bounded burst of size changes after single edit")
a=ap.parse_args()
assert a.out.is_dir()
# Linux AF_UNIX pathname limit; the test must not fail merely because its
# temporary fixture path exceeds the daemon socket address capacity.
assert len(os.fsencode(a.out.resolve())) + len("/compare-index-XXXXXXXX/runtime/mosaic-folder-index/socket") < 108, "choose a shorter private --out directory"
os.nice(10)
assert a.binary.is_file() and a.binary.is_absolute() and os.getuid()!=0
assert a.size not in ("100k","1m") or a.allocate, "explicit large fixture authorization required"
assert not(a.size=="1m" and a.trace=="detail"),"million detailed trace deliberately prohibited"
avail=os.statvfs(a.out); assert avail.f_bavail*avail.f_frsize>12*1024**3
assert avail.f_favail>1_500_000 if a.size=="1m" else avail.f_favail>150_000
root=P(tempfile.mkdtemp(prefix="compare-index-",dir=a.out));root.chmod(0o700)
(root/"FIXTURE_ONLY").write_text("8040513420 benchmark-owned fixture\n")
print("FIXTURE",root,flush=True)
for n in ("home","config","cache","runtime","empty","share","state","labwc"): (root/n).mkdir(mode=0o700)
fixture=root/"home"/"fixture"; fixture.mkdir(); big=fixture/"big";big.mkdir();small=fixture/"small";small.mkdir()
N={"4k":3979,"100k":99_999,"1m":999_999,"edges":99}[a.size]
t=time.monotonic()
for n in range(N):
    if n%1024==0 and time.monotonic()-t>a.creation_timeout:raise TimeoutError("fixture creation budget exhausted")
    parent=big
    if a.size=="1m":
        parent=big/f"d{n//1000:04}"
        if n%1000==0:parent.mkdir()
    (parent/f"baseline-entry-{n:07}").touch()
marker=big/"baseline-marker";marker.write_bytes(b"A"*4096)
for n in range(20):(small/f"baseline-small-{n:03}").touch()
if a.size=="edges":
    deep=big
    for _ in range(150):deep=deep/"d";deep.mkdir()
    (deep/"baseline-deep").write_bytes(b"x"*8192)
    os.link(marker,deep/"baseline-hardlink");os.symlink(big,deep/"baseline-cycle")
    sparse=big/"baseline-sparse";sparse.touch()
    with sparse.open("r+b") as f:f.truncate(1<<30)
print("CREATED",N+21,"base files",round(time.monotonic()-t,3),"seconds",flush=True)
def oracle(p):
    # GNU du independently measures allocated blocks incl directories, no links
    # followed, de-dupes hardlinks. Separate logical + allocated metrics.
    allocated=int(subprocess.check_output(["du","-sx","--block-size=1","--",str(p)],text=True).split()[0])
    seen=set();logical=0
    for d,_,files in os.walk(p,followlinks=False):
        for name in files:
            meta=os.lstat(os.path.join(d,name));key=(meta.st_dev,meta.st_ino)
            if key not in seen and stat.S_ISREG(meta.st_mode):seen.add(key);logical+=meta.st_size
    return {"allocated":allocated,"logical":logical}
# Compute oracle before timing: cache temperature uncontrolled; do not claim cold OS cache.
expected={big:oracle(big),small:oracle(small)}
(root/"labwc/rc.xml").write_text('<labwc_config><windowRules><windowRule identifier="org.mosaic.Files"><action name="ToggleFullscreen"/></windowRule></windowRules></labwc_config>')
for n in ("autostart","environment"):(root/"labwc"/n).write_text("")
addr="unix:path="+str(root/"runtime/bus");(root/"session.conf").write_text('<busconfig><type>session</type><auth>EXTERNAL</auth><listen>'+addr+'</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>')
base=P("/run/current-system/sw")
env=dict(PATH=str(base/"bin"),HOME=str(root/"home"),LANG="C.UTF-8",MOSAIC_LANGUAGE="ru",XDG_CONFIG_HOME=str(root/"config"),XDG_CONFIG_DIRS=str(root/"empty"),XDG_CACHE_HOME=str(root/"cache"),XDG_RUNTIME_DIR=str(root/"runtime"),XDG_STATE_HOME=str(root/"state"),XDG_DATA_HOME=str(root/"share"),XDG_DATA_DIRS=str(base/"share"),DBUS_SESSION_BUS_ADDRESS=addr,DBUS_SYSTEM_BUS_ADDRESS=addr,WAYLAND_DISPLAY="wayland-0",GSK_RENDERER="cairo",GDK_BACKEND="wayland",WLR_BACKENDS="headless",WLR_LIBINPUT_NO_DEVICES="1",WLR_RENDERER="pixman",WLR_HEADLESS_OUTPUTS="1",GTK_USE_PORTAL="0",GSETTINGS_BACKEND="memory",GTK_A11Y="none")
from files_system_search import sandbox_for
children=[];files=[];phases={};stop_sample=threading.Event()
def spawn(cmd,label):
    f=(root/(label+".log")).open("wb");files.append(f)
    p=subprocess.Popen(cmd,env=env,stdout=f,stderr=f,start_new_session=True)
    children.append(p);return p
def stop(p):
    # process group is private to benchmark, do not signal any system service.
    if p.poll() is not None:return
    try:os.killpg(p.pid,signal.SIGTERM)
    except ProcessLookupError:pass
    try:p.wait(5)
    except subprocess.TimeoutExpired:os.killpg(p.pid,signal.SIGKILL);p.wait()
def wait(f,timeout=None):
    until=time.monotonic()+(timeout or a.timeout)
    while time.monotonic()<until:
        result=f()
        if result:return result
        time.sleep(.025)
    raise TimeoutError("benchmark phase timed out")
def cache():
    if a.engine=="old":
        try:return {os.fsdecode(bytes(e["path"])):{"allocated":e["bytes"]} for e in json.loads((root/"cache/mosaic-files/folder-sizes.json").read_bytes())["entries"]}
        except (OSError,ValueError,KeyError):return {}
    p=root/"cache/mosaic-folder-index/index.db"
    try:
        # Read-only connection; no checkpoint or writes by harness.
        with sqlite3.connect("file:"+str(p)+"?mode=ro",uri=True,timeout=.05) as c:
            return {os.fsdecode(path):{"logical":l,"allocated":k,"verified":open_n==0 and stale==0 and partial==0} for path,l,k,open_n,stale,partial in c.execute("SELECT roots.path,dirs.last_l,dirs.last_a,dirs.open_count,dirs.stale_count,dirs.partial_count FROM roots JOIN dirs ON roots.dir=dirs.id WHERE roots.policy=0")}
    except (OSError,sqlite3.Error):return {}
def runapp(label):
    cmd=sandbox_for(root,a.binary,False)
    if a.engine=="new":
        daemon=a.binary.with_name("mosaic-folder-index");assert daemon.is_file()
        if "/dev/mosaic-folder-index" not in cmd:
            i=cmd.index("--");cmd[i:i]=["--ro-bind",str(daemon),"/dev/mosaic-folder-index"]
    cmd += [str(fixture)]
    if a.trace=="detail":
        cmd=["strace","-f","-ttt","-yy","-e","trace=newfstatat,statx,getdents64,openat,openat2,inotify_add_watch,rename,renameat,renameat2,clock_nanosleep","-s","128","-o",str(root/(label+".trace"))]+cmd
    elif a.trace=="summary":
        cmd=["strace","-f","-c","-o",str(root/(label+".trace-summary"))]+cmd
    return spawn(cmd,label)
def measure(label,expected,verified=False):
    begin=time.time();t=time.monotonic()
    def condition():
        rows=cache()
        for p,values in expected.items():
            row=rows.get(str(p),{})
            if row.get("allocated")!=values["allocated"]:return False
            if a.engine=="new" and (row.get("logical")!=values["logical"] or (verified and not row.get("verified"))):return False
        return rows
    wait(condition);phases[label]={"begin_wall":begin,"end_wall":time.time(),"elapsed_ms":round((time.monotonic()-t)*1000,3)};print(label,phases[label],flush=True)

# Aggregate /proc samples only for descendants of private benchmark process
# (never inspect cmdline, environment, paths, or any unrelated processes).
def sample(group,record):
    clk=os.sysconf("SC_CLK_TCK")
    while not stop_sample.is_set():
        # Process group membership via /proc stat; this includes traced GUI and
        # service children that retain the group. Detached process explicitly
        # excluded from metric; tracer overhead reported separately.
        rss=cpu=read_bytes=write_bytes=0;count=0
        queue=[group];seen=set()
        while queue:
            pid=queue.pop()
            if pid in seen:continue
            seen.add(pid);proc=P("/proc")/str(pid)
            try:
                # Read only child links of already identified benchmark
                # processes; never enumerate unrelated process metadata.
                for task in (proc/"task").iterdir():
                    try:queue.extend(map(int,(task/"children").read_text().split()))
                    except (OSError,ValueError):pass
                raw=(proc/"stat").read_text();f=raw[raw.rfind(")")+2:].split()
                count+=1;cpu+=int(f[11])+int(f[12]);rss+=int(f[21])*os.sysconf("SC_PAGE_SIZE")
                text=(proc/"io").read_text();values={k:int(v.strip()) for k,v in (line.split(":",1) for line in text.splitlines())}
                read_bytes+=values.get("read_bytes",0);write_bytes+=values.get("write_bytes",0)
            except (OSError,IndexError,ValueError):continue
        record["rss_peak_bytes"]=max(record.get("rss_peak_bytes",0),rss);record["cpu_sample_max_s"]=max(record.get("cpu_sample_max_s",0),cpu/clk)
        record["read_bytes_sample_max"]=max(record.get("read_bytes_sample_max",0),read_bytes);record["write_bytes_sample_max"]=max(record.get("write_bytes_sample_max",0),write_bytes);record["processes_peak"]=max(record.get("processes_peak",0),count)
        stop_sample.wait(.2)
try:
    spawn(["dbus-daemon","--nofork","--config-file="+str(root/"session.conf")],"dbus");wait(lambda:(root/"runtime/bus").is_socket(),10)
    spawn(["labwc","-C",str(root/"labwc")],"labwc");wait(lambda:(root/"runtime/wayland-0").is_socket(),10)
    p=runapp("cold");resources={};sampler=threading.Thread(target=sample,args=(p.pid,resources),daemon=True);sampler.start()
    measure("cold_persisted_small",{small:expected[small]})
    measure("cold_persisted_both",expected,verified=a.engine=="new")
    before_blocks=os.lstat(marker).st_blocks*512;prior=time.time();marker.write_bytes(b"B"*65536)
    # Marker has exactly one allocation change, oracle after mutation is outside
    # timed phase except for this independent metadata validation cost.
    expected[big]["allocated"]+=os.lstat(marker).st_blocks*512-before_blocks
    expected[big]["logical"]+=65536-4096
    measure("single_mutation_persisted",expected,verified=a.engine=="new");phases["single_mutation_persisted"]["mutation_wall"]=prior
    if a.churn:
        old_blocks=os.lstat(marker).st_blocks*512;old_logical=marker.stat().st_size
        burst=time.monotonic()
        for i in range(30):
            marker.write_bytes(b"X"*(4096+(i+1)*4096));time.sleep(.025)
        phases["churn_duration_ms"]=round((time.monotonic()-burst)*1000,3)
        expected[big]["allocated"]+=os.lstat(marker).st_blocks*512-old_blocks
        expected[big]["logical"]+=marker.stat().st_size-old_logical
        measure("post_churn_persisted",expected,verified=a.engine=="new")
    time.sleep(.25);stop_sample.set();sampler.join(2);stop(p)
    phases["resources"]=resources;phases["cold_stop"]=time.time()
    time.sleep(.25)
    if a.engine=="new":
        # A GUI sandbox and the external benchmark controller have different
        # PID namespaces; SO_PEERCRED can report pid=0 and reject the peer.
        # Run the real daemon and raw restart client in the SAME private
        # namespace. First revalidate there, then warm resubscribe and actual
        # daemon restart in that unchanged mount/PID namespace.
        helper=P(__file__).with_name("files_index_restart_probe.py")
        shutil.copyfile(helper,root/"restart-probe.py")
        (root/"restart-expected.json").write_text(json.dumps({str(p):v for p,v in expected.items()}))
        daemon=a.binary.with_name("mosaic-folder-index")
        py=str(P(sys.executable).resolve())
        assert py.startswith("/nix/store/"), "use the Nix Python runtime in the private sandbox"
        cmd=[shutil.which("bwrap") or "bwrap","--die-with-parent","--unshare-pid","--unshare-net","--tmpfs","/",
             "--dev","/dev","--proc","/proc","--dir","/tmp",
             "--ro-bind","/nix/store","/nix/store","--bind",str(root),str(root),
             "--ro-bind",str(daemon),"/daemon","--chdir","/",
             "--",py,str(root/"restart-probe.py"),str(root),str(a.timeout)]
        if a.trace=="detail":
            cmd=["strace","-f","-ttt","-yy","-e","trace=newfstatat,statx,getdents64,openat,openat2,inotify_add_watch,rename,renameat,renameat2,clock_nanosleep","-s","128","-o",str(root/"restart.trace")]+cmd
        elif a.trace=="summary":
            cmd=["strace","-f","-c","-o",str(root/"restart.trace-summary")]+cmd
        p=spawn(cmd,"restart")
        try: rc=p.wait(timeout=3*a.timeout+40)
        except subprocess.TimeoutExpired:
            stop(p);raise TimeoutError("same-namespace restart probe budget")
        assert rc==0,(rc,(root/"restart.log").read_text(errors="replace")[-2000:])
        result=json.loads((root/"restart.log").read_text().splitlines()[-1])
        phases.update(result)
    else:
        p=runapp("restart")
        time.sleep(2);phases["restart_observation"]={"elapsed_ms":2000,"note":"old JSON rows preexist; persisted cache cannot distinguish revalidation"}
        stop(p)
    if a.trace=="detail":
        def syscall_counts(trace,lo,hi):
            out={"fixture_file_stats":0,"entry_stats":0,"marker_stats":0,"small_stats":0,"fixture_getdents":0,"fixture_inotify_add_watch":0}
            try:
                with trace.open(errors="replace") as stream:
                    for line in stream:
                        fields=line.split(maxsplit=2)
                        if len(fields)<3:continue
                        try:t=float(fields[1])
                        except ValueError:continue
                        if not lo<=t<=hi:continue
                        body=fields[2]
                        if ("newfstatat(" in body or "statx(" in body) and '"baseline-' in body:
                            out["fixture_file_stats"]+=1
                            for name in ("entry","marker","small"):
                                if '"baseline-'+name in body:out[name+"_stats"]+=1
                        if "getdents64(" in body and str(fixture) in body:out["fixture_getdents"]+=1
                        if "inotify_add_watch(" in body and str(fixture) in body:out["fixture_inotify_add_watch"]+=1
            except OSError:pass
            return out
        mutation=phases["single_mutation_persisted"]["mutation_wall"]
        phases["trace_cold"]=syscall_counts(root/"cold.trace",0,mutation)
        phases["trace_mutation"]=syscall_counts(root/"cold.trace",mutation,phases["cold_stop"])
        phases["trace_restart"]=syscall_counts(root/"restart.trace",0,float("inf"))
        if a.engine=="new":
            for phase in ("restart_prepare","warm_reopen_ipc","daemon_restart_ipc"):
                bounds=phases[phase]
                phases["trace_"+phase]=syscall_counts(root/"restart.trace",bounds["begin_wall"],bounds["end_wall"])
finally:
    stop_sample.set()
    for p in reversed(children):stop(p)
    for f in files:f.close()
    (root/"metrics.json").write_text(json.dumps(phases,indent=2));print("FINAL",json.dumps(phases),flush=True)
    if a.cleanup and (root/"FIXTURE_ONLY").read_text()=="8040513420 benchmark-owned fixture\n":
        shutil.rmtree(root/"home")
        print("CLEANED artificial HOME only; logs and index retained",flush=True)
