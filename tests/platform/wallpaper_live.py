"""Exercise the actual packaged sandbox and frame pipe, never the active desktop."""
import argparse
import json
import os
import select
import subprocess
import tempfile
import time
from pathlib import Path

def read_frame(p,w,h,timeout):
    data=bytearray(); end=time.monotonic()+timeout
    while len(data)<w*h*4:
        left=end-time.monotonic()
        if left<=0 or not select.select([p.stdout],[],[],left)[0]:raise AssertionError("frame deadline exceeded")
        chunk=os.read(p.stdout.fileno(),min(65536,w*h*4-len(data)))
        if not chunk:raise AssertionError("renderer exited without a frame")
        data.extend(chunk)
    return bytes(data)
def until(p,w,h,predicate):
    end=time.monotonic()+10
    while time.monotonic()<end:
        frame=read_frame(p,w,h,end-time.monotonic())
        if predicate(frame): return frame
    raise AssertionError("expected pixels not delivered")
def send(p,obj):
    p.stdin.write(json.dumps(obj).encode()+b'\n');p.stdin.flush()
def main(helper):
    original=Path(__file__).resolve().parents[1]/"fixtures/minimalist-clock"
    w,h=720,420
    with tempfile.TemporaryDirectory() as d:
        tmp=Path(d);cfg=tmp/"config";cfg.mkdir();home=tmp/"home";home.mkdir()
        env={"HOME":str(home),"XDG_CONFIG_HOME":str(cfg),"PATH":os.environ.get("PATH","")}
        def run(action,manifest):
            return subprocess.run([helper,action,manifest],env=env,capture_output=True,timeout=10)
        def start(manifest):
            return subprocess.Popen([helper,"run",manifest,str(w),str(h),"15"],env=env,
                stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=log)
        def stop(p):
            p.stdin.close()
            try:p.wait(4)
            except subprocess.TimeoutExpired:p.kill();p.wait(3)
            p.stdout.close()
        # Copy explicitly licensed and audited unmodified clock project files, not personal data.
        import shutil
        folder=tmp/"clock";folder.mkdir()
        for name in ("clock.html","project.json","style.css","app.js"):
            shutil.copyfile(original/name,folder/name)
        manifest=folder/"project.json"
        assert run("classify", manifest).stdout.strip()==b"web"
        assert run("trusted",manifest).returncode!=0
        assert run("trust",manifest).returncode==0
        props={k:v["value"] for k,v in json.loads(manifest.read_text())["general"]["properties"].items() if "value" in v}
        with (tmp/"browser.log").open("wb") as log:
            p=start(manifest)
            try:
                props["schemecolor"]="1 0 0";send(p,{"properties":props})
                red=until(p,w,h,lambda f:f[0:4]==bytes((0,0,255,255)))
                # Author's timer paints actual new glyphs, not an animated project poster.
                until(p,w,h,lambda f:f[:4]==red[:4] and f!=red)
                props["schemecolor"]="0 0 1"; send(p,{"properties":props})
                until(p,w,h,lambda f:f[:4]==bytes((255,0,0,255)))
            finally:stop(p)
            (folder/"style.css").write_text((folder/"style.css").read_text()+"\n/* changed */\n")
            assert run("trusted",manifest).returncode!=0
            assert run("revoke",manifest).returncode==0
            interactive=tmp/"pointer";interactive.mkdir();m=interactive/"project.json"
            m.write_text('{"type":"web","file":"page.html"}')
            (interactive/'page.html').write_text('<!doctype html><body style="background:red"><script>addEventListener("click",()=>document.body.style.background="lime")</script>')
            assert run("trust",m).returncode==0
            p=start(m)
            try:
                send(p,{"properties":{}})
                until(p,w,h,lambda f:f[:4]==bytes((0,0,255,255)))
                for kind in ("mouseMove","mouseDown","mouseUp"):
                    send(p,{"pointer":{"kind":kind,"x":0.4,"y":0.6,"dx":0,"dy":0}})
                until(p,w,h,lambda f:f[:4]==bytes((0,255,0,255)))
            finally:stop(p)
            sc=tmp/"scene";sc.mkdir(); sm=sc/"project.json"
            sm.write_text(json.dumps({"type":"scene","file":"scene.json"}))
            settings={"general":{"orthogonalprojection":{"width":w,"height":h},"clearcolor":"0 0 0"},
                "objects":[{"id":1,"image":"models/util/solidlayer.json","size":"280 240","origin":"360 210 0",
                            "color":{"user":"tint","value":"1 0 0"}}]}
            (sc/"scene.json").write_text(json.dumps(settings));assert run("classify",sm).stdout.strip()==b"scene"
            off=4*((h//2)*w+w//2)
            p=start(sm)
            try:
                send(p,{"properties":{"tint":"1 0 0"}})
                until(p,w,h,lambda f:f[off:off+4]==bytes((0,0,255,255)) and f[:4]==bytes((0,0,0,255)))
                send(p,{"properties":{"tint":"0 1 0"}})
                until(p,w,h,lambda f:f[off:off+4]==bytes((0,255,0,255)))
            finally:stop(p)
            settings["objects"][0]["effects"]=[{"file":"effect.json"}]
            (sc/"scene.json").write_text(json.dumps(settings));assert run("classify",sm).returncode!=0
    print("Web: exact MIT original tick and red/blue property; tamper denial/revocation; preview click changed layer pixels. Scene: rendered red/green bound layer; unsupported effect refused.")
if __name__=="__main__":
    ap=argparse.ArgumentParser();ap.add_argument("helper");main(ap.parse_args().helper)
