"""Private Labwc/Pixman seat for the numbered Dock audit. Never attaches to a desktop."""
import argparse
from contextlib import contextmanager, ExitStack
import hashlib
import json
import os
from pathlib import Path
import re
import select
import struct
import subprocess as sp
import tempfile
import time
import tomllib
import zlib

from labwc_preview_timing import stop, wait_for
from session_isolation import fixture_environment

def app(i):
    if not 1 <= i <= 36:
        raise ValueError(i)
    return f"audit-{i:02}"

def color(i):
    return bytes((49 + (i*37) % 191, 55 + (i*73) % 185, 71 + (i*113) % 173))

def icon(i):
    def chunk(tag, b):
        return struct.pack('!I', len(b)) + tag + b + struct.pack('!I', zlib.crc32(tag+b))
    return (b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('!2I5B', 32, 32, 8, 2, 0, 0, 0)) +
            chunk(b'IDAT', zlib.compress((b'\0' + color(i)*32)*32)) + chunk(b'IEND', b''))

def audit_args(parser):
    parser.add_argument("--bin-dir", required=True, type=Path)
    parser.add_argument("--pointer", required=True)
    parser.add_argument("--client", required=True, help="compiled dock_audit_client.c")
    parser.add_argument("--labwc", default="labwc")
    parser.add_argument("--grim", default="grim")
    parser.add_argument("--shell-wayland-trace", type=Path)
    parser.add_argument("--randr", help="wlr-randr; required only for non-default outputs")
    parser.add_argument("--mode", choices=("1280x720","1920x1080","2560x1440"), default="1280x720")
    parser.add_argument("--scale", type=float, choices=(1.,1.25,1.5,2.), default=1.)
    return parser

class AuditSeat:
    def __init__(self, args, root, children):
        self.args, self.root, self.children = args, root, children
        self.clients = {}
        for folder in ("runtime", "home", "empty", "config/mosaic-shell/dock-icons", "labwc", "share/applications"):
            (root/folder).mkdir(mode=0o700, parents=True)
        (root/"labwc/rc.xml").write_text("<labwc_config/>\n")
        for f in ("autostart", "environment"):
            (root/"labwc"/f).touch()
        cfg = ["schema_version=2", "revision=0", "pins=[]", "[dock_icons]"]
        for i in range(1,37):
            aid, data = app(i), icon(i)
            name = hashlib.sha256(data).hexdigest()+".png"
            (root/"config/mosaic-shell/dock-icons"/name).write_bytes(data)
            (root/"share/applications"/(aid+".desktop")).write_text(
                f"[Desktop Entry]\nType=Application\nName={aid}\nExec=false\nIcon=application-x-executable\n")
            cfg.append(f"'{aid}.desktop'='{name}'")
        (root/"config/mosaic-shell/config.toml").write_text("\n".join(cfg)+"\n")
        addr = "unix:path="+str(root/"bus")
        (root/"bus.conf").write_text('<busconfig><type>session</type><listen>'+addr+'</listen><auth>EXTERNAL</auth>'
                '<policy context="default"><allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/></policy></busconfig>')
        self.env = fixture_environment({**os.environ,"DBUS_SESSION_BUS_ADDRESS":addr},root,root,outputs=1)
        self.env.update(LP_NUM_THREADS="1", WLR_LIBINPUT_NO_DEVICES="1")
        self.launch(["dbus-daemon","--nofork","--nopidfile","--config-file="+str(root/"bus.conf")])
        wait_for((root/"bus").is_socket,"private D-Bus unavailable")
        self.launch([args.labwc,"--config-dir",root/"labwc"])
        wait_for((root/"runtime/wayland-0").is_socket,"private Labwc unavailable")
        mode, scale = getattr(args,"mode","1280x720"), getattr(args,"scale",1.)
        width,height = map(int,mode.split("x"))
        if mode != "1280x720" or scale != 1.:
            assert args.randr, "non-default output needs --randr"
            sp.run([args.randr, "--output", "HEADLESS-1", "--custom-mode", mode+"@60Hz",
                    "--scale", str(scale)], env=self.env, stdout=sp.DEVNULL, check=True, timeout=5)
        self.launch([args.bin_dir/"mosaic-services"])
        opts = {}
        if trace := getattr(args, "shell_wayland_trace", None):
            opts = {"env":{**self.env,"WAYLAND_DEBUG":"client"}, "stderr":children.enter_context(trace.open("x"))}
        self.launch([args.bin_dir/"mosaic-shell"], **opts)
        def ready():
            try: return self.state()
            except (sp.SubprocessError,ValueError): return None
        wait_for(ready,"Mosaic UI did not respond",8)
        out = tomllib.loads(self.ctl("outputs"))["outputs"][0]
        self.width,self.height = out["width"],out["height"]
        assert abs(self.width-width/scale)<=1 and abs(self.height-height/scale)<=1, out
        self.scale=scale
        self.pointer = self.launch([args.pointer,str(self.width),str(self.height)], stdin=sp.PIPE,stdout=sp.PIPE,
                                   text=True,bufsize=1)
        self.move(1,self.height//2)

    def launch(self, argv, **kwargs):
        opts = {"env":self.env,"stdout":sp.DEVNULL,"stderr":sp.DEVNULL,**kwargs}
        p = sp.Popen(argv, **opts)
        self.children.callback(stop,p)
        return p

    def ctl(self,*cmd):
        return sp.check_output([self.args.bin_dir/"shellctl",*cmd],env=self.env,stderr=sp.PIPE,timeout=4).decode()

    def state(self): return tomllib.loads(self.ctl("dock","state"))
    def window_rows(self):
        return [line.split("\t") for line in self.ctl("windows").splitlines()]

    def windows(self):
        rows = self.window_rows()
        return {int(row[2][-3:-1]):row for row in rows if len(row)>=5 and re.fullmatch(r'"audit-[0-9]{2}"',row[2])}

    def add(self,i, minimize=True):
        if i in self.clients: raise ValueError(f"{app(i)} already present")
        self.clients[i] = self.launch([self.args.client,app(i)])
        row=wait_for(lambda:self.windows().get(i),f"{app(i)} did not register",6)
        if minimize:
            self.ctl("window","minimize",*row[:2])
            wait_for(lambda:(r:=self.windows().get(i)) and r[4]=="true","minimize not confirmed")
        return row

    def add_sibling(self,i,variant):
        """Another process/toplevel in an existing group, with visually identifiable preview."""
        group=lambda:[r for r in self.window_rows() if len(r)>=5 and r[2]==f'"{app(i)}"']
        previous={r[1] for r in group()}
        self.launch([self.args.client,app(i),str(variant)])
        row=wait_for(lambda:next((r for r in group() if r[1] not in previous),None),
                     "new group member missing")
        self.ctl("window","minimize",*row[:2])
        wait_for(lambda:any(z[1]==row[1] and z[4]=="true" for z in group()),"group minimize not confirmed")
        return row[1]

    def remove(self,i):
        stop(self.clients.pop(i))
        wait_for(lambda:i not in self.windows(),f"{app(i)} did not disappear")

    def send(self,line):
        self.pointer.stdin.write(line+"\n"); self.pointer.stdin.flush()
        if not select.select([self.pointer.stdout],[],[],3)[0] or self.pointer.stdout.readline().strip()!="ok":
            raise RuntimeError("private pointer did not acknowledge "+line)
    def move(self,x,y): self.send(f"move {int(x)} {int(y)}")
    def down(self): self.send("button 272 1")
    def up(self): self.send("button 272 0")
    def click(self): self.down(); self.up()
    def axis(self,axis,delta):
        assert axis in ("h","v")
        self.send(f"axis {axis} {delta}")

    def boxes(self, candidates=None):
        """Exclusive-end bounds of exact unique-color pixels in the Dock's painted surface."""
        st=self.state()
        y0=self.height-st["height"]-12
        h=self.height-y0
        raw=sp.check_output([self.args.grim,"-t","ppm","-s","1","-g",f"0,{y0} {self.width}x{h}","-"],
                            env=self.env,timeout=4,stderr=sp.PIPE)
        fmt,sz,maxval,data=raw.split(b'\n',3)
        assert (fmt,sz,maxval)==(b'P6', f'{self.width} {h}'.encode(),b'255')
        result={}
        for i in (self.clients if candidates is None else candidates):
            # One solid RGB color per app; border resampling can cost up to one pixel per side.
            rgb=color(i)
            for y in range(h):
                row=data[y*self.width*3:(y+1)*self.width*3]
                start=row.find(rgb*3)
                if start<0 or start%3: continue
                x0=start//3; x1=(row.rfind(rgb*3)+9)//3
                if i not in result: result[i]=(x0,y+y0,x1,y+y0+1)
                else:
                    l,t,r,_=result[i];result[i]=(min(x0,l),t,max(x1,r),y+y0+1)
        return result

    def paint_extent(self,i,exact):
        """Measure the solid icon using a bounded RGB mask despite fractional resampling.

        A small fixed per-channel tolerance includes edge pixels interpolated by
        grim/Pixman. The symmetric shape oracle still rejects missing columns.
        """
        l,t,r,b=exact
        x,y=max(0,l-10),max(0,t-10)
        w,h=min(self.width,r+10)-x,min(self.height,b+10)-y
        raw=sp.check_output([self.args.grim,"-t","ppm","-s","1","-g",f"{x},{y} {w}x{h}","-"],
                            env=self.env,timeout=4)
        fmt,sz,maxval,data=raw.split(b"\n",3)
        assert (fmt,sz,maxval)==(b"P6",f"{w} {h}".encode(),b"255")
        rgb=color(i)
        points=[(k%w,k//w) for k in range(w*h)
                if max(abs(data[k*3+d]-rgb[d]) for d in range(3))<=16]
        return (max(p[0] for p in points)-min(p[0] for p in points)+1,
                max(p[1] for p in points)-min(p[1] for p in points)+1)


@contextmanager
def audit_seat(args):
    with tempfile.TemporaryDirectory(prefix="mosaic-dock-audit-",dir="/tmp") as name, ExitStack() as children:
        yield AuditSeat(args,Path(name),children)

if __name__=="__main__":
    parser=audit_args(argparse.ArgumentParser(description=__doc__))
    parser.add_argument("--count",type=int,default=12,choices=range(1,37))
    args=parser.parse_args()
    with audit_seat(args) as s:
        for i in range(1,args.count+1): s.add(i)
        time.sleep(.4)
        print(json.dumps({"state":s.state(),"visible":s.boxes(),"windows":list(s.windows())}))
