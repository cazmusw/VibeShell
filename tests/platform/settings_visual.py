"""Measure Settings' real GTK layout under an isolated Wayland session."""
import subprocess
import time
from pathlib import Path
from gi.repository import GLib
from native_device_actions import CMP

def check_open_page(env, ui, out, locale, tool, wait, open_page):
    def box(names, role=None):
        opts = {"role": role} if role is not None else {}
        b,p = ui.target(names, CMP, opts)
        return ui.call(b,p,CMP,"GetExtents",GLib.Variant("(u)",(1,)))
    def geometry():
        return (box(("Search settings","Поиск по настройкам")),
                box(("Test SSID",)))
    def capture(name):
        subprocess.run([tool("grim"),str(out / (locale+"-"+name+".png"))],env=env,check=True)
    def ppm():
        header, dims, maxval, data = subprocess.check_output(
            [tool("grim"),"-t","ppm","-"],env=env).split(b"\n",3)
        w,h=map(int,dims.split())
        assert header==b"P6" and maxval==b"255" and len(data)==w*h*3
        return w,h,data
    def key(*args):
        subprocess.run([tool("wtype","*-wtype-*/bin/wtype"),*args],env=env,check=True)
    capture("wifi-open")
    search, ssid = geometry()
    assert search[0] + search[2] <= ssid[0]+2, ("Wide navigation search must precede the device content",search,ssid)

    # Focus is local: putting it in the search field must not add another
    # ring on the window, sidebar, content or scrolled page. Compare the same
    # settled frame before/after a real keyboard shortcut.
    # A headless seat is born without a physical keyboard/pointer. Focus the
    # AS-verified inert page heading before sending real compositor shortcuts.
    key("-s","80","-k","Shift_L")
    w,h,_=ppm()
    x,y,hw,hh=box(("Wi-Fi",),role=42) if ui.find("Wi-Fi",role=42) else box("Wi-Fi",role=29)
    pointer=tool("mosaic-pointer-fixture","*-mosaic-pointer-fixture-*/bin/mosaic-pointer-fixture")
    with subprocess.Popen([pointer,str(w),str(h)],env=env,stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True) as ptr:
        for action in (f"move {x+hw//2} {y+hh//2}", "button 272 1","button 272 0","quit"):
            ptr.stdin.write(action+"\n");ptr.stdin.flush()
            if action!="quit": assert ptr.stdout.readline().strip()=="ok"
    time.sleep(.20)
    _,_,base=ppm()
    key("-s","80","-M","ctrl","-s","80","-k","f","-s","80","-m","ctrl")
    time.sleep(.25)
    w,h,focused=ppm()
    changes=[(i//3%w,i//3//w) for i in range(0,len(base),3)
             if max(abs(a-b) for a,b in zip(base[i:i+3],focused[i:i+3]))>45]
    assert len(changes)>16,"The focus state must actually be visible"
    x0=min(x for x,_ in changes);x1=max(x for x,_ in changes)
    y0=min(y for _,y in changes);y1=max(y for _,y in changes)
    assert x1-x0 <= search[2]+10 and y1-y0 <= search[3]+10,(x0,x1,y0,y1,search)
    print(f"PASS: keyboard repaint {x1-x0+1}×{y1-y0+1} pixels within search {search[2]}×{search[3]}",flush=True)
    capture("wifi-keyboard")
    key("wifi")
    wait(lambda:ui.has(("Search results","Результаты поиска")))
    key("-k","Escape")
    wait(lambda:ui.has("Test SSID"))
    key("-k","Tab")
    # The shell wins over TOML while online. Explicitly release only this
    # fixture's D-Bus name before testing the offline file-monitor fallback.
    marker=Path(env["XDG_RUNTIME_DIR"])/"stop-shell-fixture"
    owner=ui.call("org.freedesktop.DBus","/org/freedesktop/DBus","org.freedesktop.DBus","NameHasOwner",GLib.Variant("(s)",("org.mosaic.Shell1",)))
    if owner:
        marker.touch();wait(lambda:not marker.exists())
    # Change only the fixture config; verify the paint, not just the TOML.
    path=Path(env["XDG_CONFIG_HOME"])/"mosaic-shell"/"config.toml"
    path.parent.mkdir(exist_ok=True)
    def light():
        _,_,image=ppm()
        return sum(min(image[i:i+3])>210 for i in range(0,len(image),144))>9000
    for rev,mode in enumerate(("light","dark"),1):
        replacement=path.with_suffix(".new")
        replacement.write_text(f"schema_version=2\nrevision={rev}\npins=[]\n[theme]\nmode='{mode}'\n")
        replacement.replace(path)
        wait(lambda:light()==(mode=="light"))
        time.sleep(.35)  # Wait for the toolkit's permitted color transition.
        capture("wifi-"+mode)
    randr=tool("wlr-randr","*-wlr-randr-*/bin/wlr-randr")
    for width in (768,430,375):
        subprocess.run([randr,"--output","HEADLESS-1","--custom-mode",f"{width}x680"],env=env,check=True)
        def compact():
            s, data=geometry()
            # Coordinates are local to the maximized Settings toplevel. At
            # narrow sizes search is over content, not squeezed into the rail.
            window=box(("Mosaic Settings","Настройки Mosaic"),role=23)
            return s[0]>=45 and s[1]+s[3] < data[1] and window[2]<=width
        try:
            wait(compact)
        finally:
            print("Measured", width, geometry(), flush=True)
            capture("wifi-"+str(width))
    for scale,logical in (("1.25",1536),("2",960)):
        subprocess.run([randr,"--output","HEADLESS-1","--custom-mode","1920x1080","--scale",scale],env=env,check=True)
        def scaled():
            win=box(("Mosaic Settings","Настройки Mosaic"),role=23)
            field,_=geometry()
            # AT-SPI component extents are logical (not raster) units under Wayland.
            return abs(win[2]-logical)<=2 and abs(field[3]-search[3])<=4
        wait(scaled)
        print("PASS:",locale,"output scale",scale,"logical width",logical,flush=True)
        capture("scale-"+scale)
    subprocess.run([randr,"--output","HEADLESS-1","--custom-mode","1280x720","--scale","1"],env=env,check=True)

    for route, expected in (("panel-editor", ("Move down: Mosaic menu","Переместить ниже: Меню Mosaic")),
                            ("wallpaper-editor", ("Apply to every connected display","Применить ко всем подключённым мониторам"))):
        open_page(route)
        wait(lambda:ui.has(expected))
        time.sleep(.15)
        capture(route)
    open_page("wifi")
    wait(lambda: ui.has("Test SSID"))
