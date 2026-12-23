"""Focused native smoke test. Never connects to the caller's Wayland or D-Bus.

Usage: python3 tests/platform/modernization_check.py /nix/store/...-mosaic-shell-tools...
Requires labwc, dbus-daemon, gdbus and grim in PATH. One temporary session, no systemctl.
"""
from pathlib import Path
import argparse
import ast
import re
import os
import shutil
import stat
import struct
import subprocess
import tempfile
import time
import tomllib
import zlib

def wait(check, why, timeout=12):
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        result = check()
        if result:
            return result
        time.sleep(0.08)
    raise RuntimeError(f"Timed out: {why}")

def png():
    def chunk(name, body):
        return struct.pack(">I", len(body)) + name + body + struct.pack(">I", zlib.crc32(name + body))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR",struct.pack(">IIBBBBB", 1, 1, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(b"\x00\x18\x72\x42")) + chunk(b"IEND", b""))

def run(package, root, atspi=None, shell_only=False, fixture_python=None, ffmpeg=None):
    root = root.resolve()
    if os.getuid()==0:
        raise RuntimeError("Run as a regular user, never as root.")
    tools = {n: shutil.which(n) for n in ("labwc","dbus-daemon","gdbus","grim")}
    if not all(tools.values()):
        raise RuntimeError("Required: labwc, dbus-daemon, gdbus, grim")
    b = package.resolve() / "bin"
    for part in ("home","run","config","data","cache","state","empty","labwc","a11y"):
        (root/part).mkdir(mode=0o700)
    for name in ("autostart","environment"):
        (root/"labwc"/name).write_text("")
    (root/"labwc/rc.xml").write_text("<labwc_config><windowRules><windowRule identifier=\"org.mosaic.*\"><action name=\"MoveTo\" x=\"25\" y=\"45\"/></windowRule></windowRules></labwc_config>")
    socket=root/"session-bus"; address="unix:path="+str(socket)
    services = "" if not atspi else f"<servicedir>{atspi.resolve()}/share/dbus-1/services</servicedir>"
    (root/"bus.conf").write_text(f'<busconfig><type>session</type><auth>EXTERNAL</auth><listen>{address}</listen>{services}<policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>')
    env = {"HOME": str(root/"home"),"PATH":str(b)+os.pathsep+os.environ.get("PATH","/usr/bin"),
           "LANG":"C.UTF-8","XDG_RUNTIME_DIR":str(root/"run"),"XDG_CONFIG_HOME":str(root/"config"),
           "XDG_DATA_HOME":str(root/"data"),"XDG_DATA_DIRS":str(root/"empty"),"XDG_CONFIG_DIRS":str(root/"empty"),
           "XDG_CACHE_HOME":str(root/"cache"),"XDG_STATE_HOME":str(root/"state"),"DBUS_SESSION_BUS_ADDRESS":address,
           "DBUS_SYSTEM_BUS_ADDRESS":address,"WAYLAND_DISPLAY":"wayland-0","WLR_BACKENDS":"headless",
           "WLR_HEADLESS_OUTPUTS":"2","WLR_RENDERER":"pixman","WLR_LIBINPUT_NO_DEVICES":"1",
           "GDK_BACKEND":"wayland","GSK_RENDERER":"cairo","GTK_A11Y":"atspi" if atspi else "none",
           "GSETTINGS_BACKEND":"memory","GTK_USE_PORTAL":"0","PULSE_SERVER":"unix:"+str(root/"run/pulse/native")}
    procs=[];logs=[]
    def launch(args,tag):
        log=(root/(tag+".log")).open("wb");logs.append(log)
        p=subprocess.Popen(list(map(str,args)),stdout=log,stderr=log,env=env);procs.append(p);return p
    def cmd(*args,check=True):
        return subprocess.run(list(map(str,args)),env=env,check=check,timeout=12,capture_output=True,text=True)
    def cli(*args,check=True): return cmd(b/"shellctl",*args,check=check)
    def db(bus,path,method,*args,check=True):return cmd(tools["gdbus"],"call","--session","--dest",bus,"--object-path",path,"--method",method,*args,check=check)
    def owner(name):
        return db("org.freedesktop.DBus","/org/freedesktop/DBus","org.freedesktop.DBus.NameHasOwner",name,check=False).stdout.strip()=="(true,)"
    def config(): return tomllib.loads(cli("config","get").stdout)
    def grab(name):
        # A normal xdg-toplevel is placed by the compositor, not forcibly pinned
        # to HEADLESS-1. Retain the output containing the most visual detail.
        frames = [subprocess.run([tools["grim"], "-o", output, "-"], env=env, check=True,
                                timeout=8, capture_output=True).stdout for output in ("HEADLESS-1","HEADLESS-2")]
        frame = max(frames, key=len)
        assert frame.startswith(b"\x89PNG") and len(frame)>1000
        (root/(name+".png")).write_bytes(frame)
    try:
        launch([tools["dbus-daemon"],"--nofork","--config-file="+str(root/"bus.conf")],"dbus")
        wait(lambda:socket.exists() and stat.S_ISSOCK(socket.stat().st_mode),"private bus")
        launch([tools["labwc"],"-C",root/"labwc"],"labwc")
        wait(lambda:(root/"run/wayland-0").exists(),"headless Wayland")
        if atspi:
            # No systemd user unit or inherited accessibility bus is used.
            out = db("org.a11y.Bus","/org/a11y/bus","org.a11y.Bus.GetAddress").stdout
            aux = ast.literal_eval(out.strip())[0]
            assert aux.startswith("unix:")
            env["AT_SPI_BUS_ADDRESS"] = aux
            launch([atspi.resolve()/"libexec/at-spi2-registryd"],"a11y-registry")
            def registry_ready():
                return cmd(tools["gdbus"],"call","--address",aux,"--dest","org.freedesktop.DBus",
                           "--object-path","/org/freedesktop/DBus","--method","org.freedesktop.DBus.NameHasOwner",
                           "org.a11y.atspi.Registry",check=False).stdout.strip() == "(true,)"
            wait(registry_ready,"private accessibility registry")
        if fixture_python:
            if not ffmpeg: raise RuntimeError("session policy test requires an FFmpeg executable")
            # Permit just the test-provided decoder and its ffprobe sibling in development builds.
            env["PATH"] = str(ffmpeg.resolve().parent)+os.pathsep+env["PATH"]
            launch([fixture_python.resolve(),Path(__file__).with_name("session_policy_fixture.py").resolve(),root],"private-session-fixture")
            wait(lambda:owner("org.freedesktop.login1"),"private mock logind (never the host bus)")
        launch([b/"mosaic-session"],"session")
        wait(lambda:owner("org.mosaic.Shell1") and owner("org.mosaic.Services1"),"both private services")
        wait(lambda:cli("config","get",check=False).returncode==0,"working shell")
        start=config()
        listener=launch([tools["gdbus"],"monitor","--session","--dest","org.mosaic.Shell1","--object-path","/org/mosaic/Shell1"],"events")
        wait(lambda:"Monitoring signals" in (root/"events.log").read_text(),"D-Bus listener")
        if not shell_only:
            cli("settings","personalization");wait(lambda:owner("org.mosaic.Settings"),"independent settings application")
            time.sleep(0.55);grab("settings")
        cli("config","set","theme.mode='light'\ntheme.accent='#254687'\ngeneral.reduced_motion=true")
        assert config()["theme"]["accent"]=="#254687"
        wait(lambda:"ConfigChanged" in (root/"events.log").read_text(),"live config signal")
        time.sleep(0.28);grab("light")
        old=db("org.mosaic.Shell1","/org/mosaic/Shell1","org.mosaic.Shell1.ResetConfig",str(start["revision"]),"theme",check=False)
        assert old.returncode and "Conflict" in old.stderr
        cli("config","reset","theme");assert config()["general"]["reduced_motion"]
        source=root/"example.toml";source.write_text("schema_version=1\nrevision=19\npins=['fixture.desktop']\n")
        cli("config","import",source);assert config()["pins"]==["fixture.desktop"]
        active=root/"config/mosaic-shell/config.toml";active.write_bytes(b"damaged\xff")
        cli("config","recover");assert config()["pins"]!=["fixture.desktop"]
        assert list(active.parent.glob("config.toml.damaged-*"))
        cli("config","reset","all")
        import completion_common
        completion_common.run(root,cli,db,wait,png)
        if fixture_python: completion_common.verify_policy(root,cli,db,wait,ffmpeg.resolve())
        if not shell_only:
            bwrap = shutil.which("bwrap")
            if not bwrap: raise RuntimeError("Full test requires bwrap for process-list privacy")
            launch([bwrap, "--die-with-parent", "--unshare-pid", "--unshare-net", "--ro-bind", "/", "/",
                    "--dev", "/dev", "--proc", "/proc", "--bind", root, root, "--",
                    b/"mosaic-task-manager", "--page", "performance"],"task-manager")
            wait(lambda:owner("org.mosaic.TaskManager"),"task manager")
            time.sleep(0.6);grab("task-manager")
        launch([b/"mosaic-files"],"files");wait(lambda:owner("org.freedesktop.FileManager1"),"file manager")
        target=root/"example.png";target.write_bytes(png())
        wpfile=root/"config/mosaic-shell/wallpapers.toml";old=wpfile.read_bytes() if wpfile.exists() else None
        db("org.mosaic.Shell1","/org/mosaic/Shell1","org.mosaic.Shell1.PreviewWallpaper","HEADLESS-1",str(target))
        time.sleep(0.5);grab("wallpaper-preview")
        assert (wpfile.read_bytes() if wpfile.exists() else None)==old,"preview unexpectedly applied"
        if atspi:
            # This establishes tree transport, not Orca speech.
            out=db("org.a11y.Bus","/org/a11y/bus","org.a11y.Bus.GetAddress").stdout
            a11y_address = ast.literal_eval(out.strip())[0]
            assert a11y_address.startswith("unix:")
            def accessible(dest, method, *args, path="/org/a11y/atspi/accessible/root"):
                return cmd(tools["gdbus"], "call", "--address", a11y_address, "--dest", dest,
                           "--object-path", path, "--method", method, *args, check=False)
            def app_roots():
                reply = accessible("org.a11y.atspi.Registry", "org.a11y.atspi.Accessible.GetChildren")
                if reply.returncode:
                    return {}
                found = {}
                for bus, path in re.findall(r"\('([^']+)', (?:objectpath )?'([^']+)'\)", reply.stdout):
                    name = accessible(bus, "org.freedesktop.DBus.Properties.Get",
                                      "org.a11y.atspi.Accessible", "Name", path=path)
                    label = re.search(r"<\s*'([^']+)'\s*>", name.stdout)
                    if label:
                        found[label[1].casefold()] = (bus, path)
                return found
            roots = wait(app_roots, "private AT-SPI application tree")
            if not shell_only:
                def centers():
                    values = app_roots()
                    setting = next((v for k,v in values.items() if "setting" in k or "настрой" in k), None)
                    task = next((v for k,v in values.items() if "task" in k or "задач" in k), None)
                    return (setting, task) if setting and task else None
                for bus,path in wait(centers, "accessible Settings and Task Manager roots"):
                    reply = accessible(bus, "org.a11y.atspi.Accessible.GetChildren", path=path)
                    assert reply.returncode == 0 and "/org/" in reply.stdout
            def current_files_title():
                roots=app_roots()
                app=next((v for k,v in roots.items() if "files" in k or "файл" in k),None)
                if app is None: return ""
                kids=accessible(app[0],"org.a11y.atspi.Accessible.GetChildren",path=app[1])
                for child,path in re.findall(r"\('([^']+)', (?:objectpath )?'([^']+)'\)",kids.stdout):
                    a=accessible(child,"org.freedesktop.DBus.Properties.Get","org.a11y.atspi.Accessible","Name",path=path)
                    if "Mosaic" in a.stdout:return a.stdout
                return ""
            for lang,title in [("en","Files · Mosaic"),("ru","Файлы · Mosaic")]:
                cli("config","set",f"general.language='{lang}'")
                wait(lambda:title in current_files_title(),f"already-open Files title in {lang}")
            cli("config","set","general.language='system'")
            print("PASS: live RU/EN change of the active Files window verified via AT-SPI (without reopening tabs)")
            print(f"PASS: private AT-SPI registry exports accessible application tree ({len(roots)} roots)")
        cli("quit");wait(lambda:not owner("org.mosaic.Shell1") and not owner("org.mosaic.Services1"),"stop only this private session")
        print("PASS: Shell1, Services1, Files; settings signal, revision conflict, scoped reset, import, corruption recovery and wallpaper preview without apply")
        if not shell_only: print("PASS: standalone Settings and Task Manager")
    finally:
        for p in reversed(procs):
            if p.poll() is None:p.terminate()
            try:p.wait(timeout=4)
            except subprocess.TimeoutExpired:p.kill();p.wait()
        for log in logs:log.close()

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("package",type=Path);p.add_argument("--output",type=Path);p.add_argument("--at-spi",type=Path)
    p.add_argument("--shell-only",action="store_true"); p.add_argument("--session-fixture-python",type=Path);p.add_argument("--ffmpeg",type=Path)
    a=p.parse_args()
    if a.output:
        a.output.mkdir(mode=0o700,parents=False,exist_ok=False);run(a.package,a.output,a.at_spi,a.shell_only,a.session_fixture_python,a.ffmpeg)
    else:
        with tempfile.TemporaryDirectory(prefix="mosaic-private-smoke-") as tmp:run(a.package,Path(tmp),a.at_spi,a.shell_only,a.session_fixture_python,a.ffmpeg)
