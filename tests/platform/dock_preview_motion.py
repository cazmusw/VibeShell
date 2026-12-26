"""Audit moving previews on a disposable Pixman/Labwc seat, not the login desktop.

Compile dock_motion_client.c normally and dock_motion_observer.c as -fPIC -shared
with pkg-config gtk4, adding -ldl to the observer. The observer is preloaded only
into the private shell to sample *native* popup positions each GTK clock frame;
those samples do not imply compositor presentation FPS.
"""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import re
import select
import subprocess as sp
import tempfile
import time
import tomllib

from session_isolation import fixture_environment
from dock_behavior import first_bottom_icon
from labwc_preview_timing import wait_for, stop


def measure(args, root, children):
    for folder in ("runtime", "home", "empty", "config/mosaic-shell", "labwc", "share/applications"):
        (root/folder).mkdir(mode=0o700, parents=True)
    (root/"labwc/rc.xml").write_text("<labwc_config/>")
    for filename in ("autostart", "environment"):
        (root/"labwc"/filename).touch()
    (root/"config/mosaic-shell/config.toml").write_text("schema_version=1\nrevision=0\npins=[]\n")
    address = "unix:path="+str(root/"bus")
    (root/"bus.conf").write_text('<busconfig><type>session</type><listen>'+address+'</listen>'
        '<auth>EXTERNAL</auth><policy context="default"><allow own="*"/><allow send_destination="*"/>'
        '<allow receive_sender="*"/></policy></busconfig>')
    env = fixture_environment({**os.environ, "DBUS_SESSION_BUS_ADDRESS":address}, root, root, outputs=1)
    env.update(WLR_LIBINPUT_NO_DEVICES="1")
    for n in range(1,13):
        app = f"mosaic-preview-test-{n:02}"
        (root/"share/applications"/f"{app}.desktop").write_text(
            f"[Desktop Entry]\nType=Application\nName={app}\nExec=false\nIcon=application-x-executable\n")

    def launch(*argv, en=None, **opts):
        p = sp.Popen(argv, env=en or env, **{"stdout":sp.DEVNULL, "stderr":sp.DEVNULL, **opts})
        children.callback(stop, p)
        return p

    def ctl(*cmd):
        return sp.check_output([args.bin_dir/"shellctl", *cmd], env=env, stderr=sp.PIPE, timeout=4).decode()

    launch("dbus-daemon", "--nofork", "--nopidfile", "--config-file="+str(root/"bus.conf"))
    wait_for((root/"bus").is_socket, "private bus")
    launch(args.labwc, "--config-dir", root/"labwc")
    wait_for((root/"runtime/wayland-0").is_socket, "private Wayland display")
    launch(args.bin_dir/"mosaic-services")
    shell_log = children.enter_context((root/"shell.log").open("w+"))
    shell = launch(args.bin_dir/"mosaic-shell", en={**env, "LD_PRELOAD":str(args.observer.resolve())},
                   stderr=shell_log)

    def ready():
        try:
            return ctl("dock", "state")
        except sp.SubprocessError:
            return None

    wait_for(ready, "shell", 10)
    ctl("config", "set", "dock.auto_hide=false\ndock.hover.cards_enabled=true\n"
        "dock.hover.cards_show_delay_ms=0\ndock.magnification=true")

    def windows():
        return [w for line in ctl("windows").splitlines()
                if len(w:=line.split("\t"))>4 and "mosaic-preview-test-" in w[2]]

    for n in range(1,13):
        launch(args.client, str(n))
        wait_for(lambda:len(windows())>=n, f"window {n}")
    for w in windows():
        ctl("window", "minimize", *w[:2])
    wait_for(lambda:len(windows())==12 and all(w[4]=="true" for w in windows()), "all minimized")
    if args.reduced:
        ctl("config", "set", "general.reduced_motion=true")
    state = tomllib.loads(ctl("dock", "state"))
    assert (state["width"], state["height"], state["icon_size"]) == (836,127,52), state
    time.sleep(.45)
    ptr = launch(args.pointer, "1280", "720", stdin=sp.PIPE, stdout=sp.PIPE, text=True, bufsize=1)

    def send(command):
        ptr.stdin.write(command+"\n")
        ptr.stdin.flush()
        assert select.select([ptr.stdout], [], [], 2)[0] and ptr.stdout.readline().strip()=="ok"

    def move(x,y):
        send(f"move {x} {y}")

    def color_frame():
        raw = sp.check_output([args.grim, "-t", "ppm", "-g", "0,480 1280x80", "-"], env=env, timeout=3)
        magic, size, maximum, data = raw.split(b"\n",3)
        assert (magic,size,maximum)==(b"P6",b"1280 80",b"255")
        for n in range(1,13):
            rgb = bytes((40+n*4,190-n*3,45+n*5))
            pos = data.find(rgb*100)
            if pos>=0 and pos%3==0:
                return [n, (pos//3)%1280]
        return None

    def record():
        # A compositor frame may become visible between successive D-Bus calls.
        # Compare identity only when the group remained the same over the screenshot.
        before = ctl("dock", "cards").strip()
        picture = color_frame()
        after = ctl("dock", "cards").strip()
        if before==after and before and picture:
            assert before==key_by_app[picture[0]], ("stale source image", before, picture)
        return [before, picture, after]

    key_by_app = {int(w[2][-3:-1]):w[1] for w in windows()}
    runs, marks = [], []
    def mark(name, what, x):
        marks.append([name, what, time.monotonic_ns()//1000, x])

    for name, trajectory, delay in (
        ("slow", [480,544,608,672,736,800], .160),
        ("fast", list(range(480,841,20)), .015),
        ("reverse", [480,520,560,600,640,680,720,680,640,600,560,520,480], .015),
        ("stop_between", [480,520,560,600,640], .015),
    ):
        move(40,150)
        wait_for(lambda:not ctl("dock", "cards").strip(), "previous preview closed")
        mark(name, "first", 480)
        move(480,665)
        wait_for(lambda:ctl("dock", "cards").strip()==key_by_app[4], "first card")
        wait_for(lambda:(f:=color_frame()) and f[0]==4, "first actual color")
        time.sleep(.28)
        start = time.monotonic()
        mark(name, "start", trajectory[0])
        samples = []
        for x in trajectory+[trajectory[-1]]*5:
            mark(name, "move", x)
            move(x,665)
            time.sleep(delay)
            samples.append([round(1000*(time.monotonic()-start),1),x,*record()])
        time.sleep(.25)
        mark(name, "end", trajectory[-1])
        final = record()
        if not args.observe_only:
            assert final[1] and final[0]==final[2], (name,final)
            assert final[1][0]=={"slow":9,"fast":10,"reverse":4,"stop_between":6}[name], (name, final)
        runs.append([name, samples, final])

    gap = None
    if not args.observe_only and not args.reduced:
        # x=640,y=665 lies in the actual 6/7 gap after magnification settles.
        # It retains only the last preview, not click eligibility.
        before = ctl("dock","cards").strip()
        send("button 272 1")
        send("button 272 0")
        time.sleep(.25)
        assert before==key_by_app[6] and ctl("dock","cards").strip()==before
        assert all(w[3:5]==["false","true"] for w in windows()), "gap became clickable"
        move(680,665)
        wait_for(lambda:ctl("dock","cards").strip()==key_by_app[7],"next app in real icon not selected")
        move(640,719)  # Outside the cross-axis hit lane, not into the card corridor.
        wait_for(lambda:not ctl("dock","cards").strip(),"gap retained outside the row")
        gap = {"retained_app":6,"no_click":True,"next_app":7,"outside_closed":True}

    actions = []
    if args.actions:
        assert not args.reduced
        for action in ("activate","close"):
            move(40,150)
            wait_for(lambda:not ctl("dock", "cards").strip(), "close previous")
            move(480,665)
            wait_for(lambda:(f:=color_frame()) and f[0]==4, "initial group4")
            time.sleep(.25)
            target = next(w for w in windows() if w[2]=='"mosaic-preview-test-05"')
            before = {w[1] for w in windows()}
            move(544,665)
            shot = wait_for(lambda:(f:=color_frame()) and f[0]==5 and f, "group5 actual color")
            assert 364<=shot[1]<428, ("must click while moving",shot)
            # Known fixture tile geometry: card center, or its sibling Close button.
            x,y = (shot[1]+124,510) if action=="activate" else (shot[1]+212,422)
            timestamp = time.monotonic_ns()//1000
            move(x,y)
            send("button 272 1")
            send("button 272 0")
            if action=="activate":
                wait_for(lambda:[w[1] for w in windows() if w[3:5]==["true","false"]]==[target[1]],
                         "wrong card activated")
                ctl("window","minimize",*target[:2])
                wait_for(lambda:any(w[1]==target[1] and w[4]=="true" for w in windows()),"minimized")
            else:
                wait_for(lambda:{w[1] for w in windows()}==before-{target[1]}, "wrong card closed")
            actions.append([action,target[1],shot,x,y,timestamp])
            time.sleep(.35)
            assert shell.poll() is None, ("shell exited",shell.poll())
        # Press a live card, remove its exact toplevel externally before release,
        # and verify that the obsolete press cannot activate any other window.
        move(40,150)
        wait_for(lambda:not ctl("dock","cards").strip(),"clear before stale press")
        # One app was removed by the preceding close; derive the new layout
        # rather than reusing the former 12-app slot coordinate.
        x,y = first_bottom_icon(tomllib.loads(ctl("dock","state")),1280,720,90)
        move(x,y)
        shot = wait_for(color_frame,"visible target before held press")
        target = next(w for w in windows() if w[2]==f'"mosaic-preview-test-{shot[0]:02}"')
        assert ctl("dock","cards").strip()==target[1]
        previous = {w[1] for w in windows()}
        move(shot[1]+124,510)
        send("button 272 1")
        ctl("window","close",*target[:2])
        wait_for(lambda:{w[1] for w in windows()}==previous-{target[1]},"held target disappeared")
        send("button 272 0")
        time.sleep(.35)
        assert all(w[3:5]==["false","true"] for w in windows()), "stale held card activated another window"
        assert shell.poll() is None
        actions.append(["stale_press",target[1],shot])
    shell_log.flush()
    shell_log.seek(0)
    lines = shell_log.readlines()
    assert shell.poll() is None and not any("panicked at" in line for line in lines), "shell panic"
    frames = [[int(v) for v in line.strip().split(",")[1:]] for line in lines
              if re.fullmatch(r"VS04FRAME(?:,-?\d+){11}\n",line)]
    summary = {}
    for name,samples,final in runs:
        stamps = [m for m in marks if m[0]==name]
        observed = [f for f in frames if stamps[0][2]<=f[2]<=stamps[-1][2] and f[5]>1 and f[6]>1]
        assert observed, ("missing native frame observations",name)
        series = [f[3] for i,f in enumerate(observed) if i==0 or f[3]!=observed[i-1][3]]
        popup_count = len({f[0] for f in observed})
        if not args.observe_only:
            assert popup_count==1 and series[0]==127, (name,popup_count,series)
            assert series[-1]=={9:447,10:511,4:127,6:255}[final[1][0]], (name,series)
            assert series[-1]==observed[-1][3] and len(set(f[3] for f in observed[-5:]))==1
            if args.reduced:
                assert all((x-127)%64==0 for x in series), ("reduced motion still interpolates",series)
            else:
                assert any((x-127)%64!=0 for x in series), ("no native intermediate positions",series)
                edge = series.index(max(series))
                assert series[:edge+1]==sorted(series[:edge+1]), (name,series)
                assert series[edge:]==sorted(series[edge:],reverse=True), (name,series)
        summary[name] = {"popups":popup_count,"gtk_frames":len(observed),
                         "positions":series,"first_configured_ms":(observed[0][2]-stamps[0][2])/1000,
                         "max_step":max((abs(x-y) for x,y in zip(series,series[1:])),default=0)}
    return {"state":state,"reduced":args.reduced,"summary":summary,"runs":runs,
            "gtk_frames":frames,"marks":marks,"actions":actions,"gap":gap}


if __name__=="__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--bin-dir",type=Path,required=True)
    p.add_argument("--pointer",required=True)
    p.add_argument("--client",required=True)
    p.add_argument("--observer",type=Path,required=True)
    p.add_argument("--labwc",default="labwc")
    p.add_argument("--grim",default="grim")
    p.add_argument("--reduced",action="store_true")
    p.add_argument("--actions",action="store_true")
    p.add_argument("--observe-only",action="store_true",help="measure unmodified baseline without green assertions")
    with tempfile.TemporaryDirectory(prefix="mosaic-vs04-",dir="/tmp") as tmp, ExitStack() as children:
        print(json.dumps(measure(p.parse_args(),Path(tmp),children)))
