"""Actual Mosaic Dock phase06 regression on a private native Labwc output."""
import argparse
import json
from pathlib import Path
import subprocess as sp
import time
from dock_audit_seat import audit_args, audit_seat, wait_for
from dock_target_stability import group


def patch(s, text):
    return s.ctl("config", "set", text)


def stripe(s):
    # Compare a fixed central strip to the same desktop with the Dock disabled.
    h = min(220, s.height)
    raw = sp.check_output([s.args.grim, "-t", "ppm", "-s", "1",
                           "-g", f"{s.width//2-20},{s.height-h} 40x{h}", "-"],
                          env=s.env, timeout=4)
    magic, dims, maxval, rgb = raw.split(b'\n', 3)
    assert (magic, dims, maxval) == (b'P6', f"40 {h}".encode(), b'255')
    return [rgb[i:i+120] for i in range(0, len(rgb), 120)]


def settled(s):
    wait_for(lambda: not s.state()["animation_active"], "Dock animation did not settle")
    time.sleep(.10)


def margin_case(s, baseline, margin):
    patch(s, f"dock.bottom_margin={margin}")
    settled(s)
    current = stripe(s)
    changed = [i for i, (a, b) in enumerate(zip(current, baseline)) if a != b]
    assert changed, "Dock painted strip not found"
    measured = len(current) - 1 - max(changed)
    # At 100% compare physical rows exactly; at fractional scale the -s1
    # logical raster rounds device pixels, so at most one row is allowed.
    tol = 0 if s.scale == 1 else 1
    assert abs(measured-margin) <= tol, ("bottom margin", margin, measured, s.scale)
    return measured, s.state()["exclusive_zone"]


def icon_center(s, n):
    # The audit fixture's boxes() crops to the legacy margin=12.
    l, t, r, b = wait_for(lambda: s.boxes().get(n), "test icon not painted")
    return (l+r)//2, (t+b)//2


def check(s, args):
    for i in range(1,5):
        s.add(i)
    patch(s, "dock.show_utilities=false\ndock.background_color='#126cae'\ndock.transparency_percent=0\ndock.magnification=false\ndock.hover.cards_enabled=false")
    s.move(10,100)
    settled(s)
    patch(s, "dock.enabled=false")
    wait_for(lambda: not s.state()["visible"], "disable Dock")
    time.sleep(.15)
    baseline = stripe(s)
    patch(s, "dock.enabled=true")
    wait_for(lambda: s.state()["visible"], "enable Dock")
    margins = {str(m): margin_case(s, baseline, m) for m in (12,0,6,24,12)}
    # GTK reports its zone separately from margin; measure an actual
    # maximized toplevel instead of inferring the compositor's work area.
    workarea = {}
    if args.probe:
        log = s.root/"maximized.log"
        with log.open("w") as f:
            maximized = s.launch([args.probe, "maximized"], stdout=f)
            for margin in (0,6,12,24):
                patch(s, f"dock.bottom_margin={margin}")
                settled(s)
                time.sleep(.15)
                sizes = [line.split()[1:] for line in log.read_text().splitlines() if line.startswith("SIZE ")]
                assert sizes, "maximized fixture has no allocation"
                workarea[str(margin)] = list(map(int,sizes[-1]))
            assert workarea["0"][1] - workarea["24"][1] == 24, workarea
            assert list(workarea["0"])[0] == list(workarea["24"])[0], workarea
            # Hover headroom must not affect maximized windows. The idle
            # plate and lower animation track stay fixed while zoom changes.
            gaps = {}
            for gap, zoom in ((0, 60), (4, 60), (4, 90), (48, 90)):
                patch(s, f"dock.magnification=true\ndock.window_gap={gap}\ndock.hover.zoom_percent={zoom}")
                settled(s)
                sizes = [line.split()[1:] for line in log.read_text().splitlines() if line.startswith("SIZE ")]
                gaps[gap, zoom] = int(sizes[-1][1])
                assert abs(gaps[gap, zoom] + gap - gaps[0, 60]) <= (s.scale != 1), gaps
            patch(s, "dock.window_gap=4")
            maximized.terminate(); maximized.wait(3)
        patch(s,"dock.bottom_margin=12")
    patch(s, "dock.magnification=true\ndock.hover.cards_enabled=true\ndock.hover.hold_to_bottom_edge=false")
    settled(s)
    x,y = icon_center(s,2)
    s.move(x,y)
    wait_for(lambda: group(s)==2 and s.state()["max_scale"]>1.8,"real hover")
    s.move(x,s.height-1)
    wait_for(lambda: group(s) is None and s.state()["max_scale"]<1.01,"disabled hold")
    patch(s, "dock.hover.hold_to_bottom_edge=true")
    s.move(10,100)
    x,y = icon_center(s,2)
    s.move(x,y)
    wait_for(lambda: group(s)==2 and s.state()["max_scale"]>1.8,"real hover with edge")
    # Slow continuous movement tests the last in-Dock padding as well as the gap.
    for yy in range(y,s.height,4):
        s.move(x,yy); time.sleep(.018)
    s.move(x,s.height-1)
    time.sleep(.65)
    if args.stock:
        assert group(s) is None and s.state()["max_scale"]<1.01
        return {"stock": True, "margins": margins, "workarea":workarea}
    assert group(s)==2 and s.state()["max_scale"]>1.8, ("bottom hold",group(s),s.state())
    if args.probe:
        log = s.root/"background-click.log"
        with log.open("w") as f:
            desktop = s.launch([args.probe, "desktop"], stdout=f)
            wait_for(lambda: "READY" in log.read_text(), "background fixture ready")
            time.sleep(.15)
            # No extra clickable region. The independent layer receives it,
            # while the original hovered app remains minimized.
            s.click()
            wait_for(lambda: "DESKTOP_CLICK" in log.read_text(), "underlying click while held")
            assert s.windows()[2][4] == "true", "gap click activated Dock app"
            assert group(s)==2, "click changed held group"
            desktop.terminate(); desktop.wait(3)
    s.move(1,s.height-1)
    wait_for(lambda: group(s) is None and s.state()["max_scale"]<1.01,"exit projection")

    # Side docks keep their original four-pixel margin and reservation.
    patch(s,"dock.edge='left'\ndock.magnification=false\ndock.hover.cards_enabled=false\ndock.bottom_margin=0")
    wait_for(lambda: (v:=s.state())["height"]>v["width"]>0, "side dock")
    settled(s)
    def side_strip():
        return sp.check_output([s.args.grim,"-t","ppm","-s","1","-g",
                                f"0,{s.height//2-20} 100x40","-"], env=s.env,timeout=4)
    left_before = side_strip(),s.state()["exclusive_zone"]
    patch(s,"dock.bottom_margin=24")
    settled(s)
    assert (side_strip(),s.state()["exclusive_zone"]) == left_before, "bottom margin leaked to side dock"
    patch(s,"dock.edge='bottom'\ndock.bottom_margin=12\ndock.magnification=true\ndock.hover.cards_enabled=true\ndock.auto_hide=true\ndock.show_delay_ms=100\ndock.hide_delay_ms=250")
    s.move(10,100)
    if args.probe:
        log=s.root/"autohide-maximized.log"
        with log.open("w") as f:
            desktop = s.launch([args.probe,"maximized"],stdout=f)
            wait_for(lambda: "SIZE " in log.read_text(),"maximized fixture")
        time.sleep(.2)
    wait_for(lambda: not s.state()["visible"] and s.state()["trigger_mapped"], "autohide initially hidden")
    s.move(s.width//2,s.height-1)
    wait_for(lambda: s.state()["visible"],"autohide physical edge reveal")
    assert s.state()["exclusive_zone"]==0
    x,y = icon_center(s,2)
    s.move(x,y)
    wait_for(lambda: group(s)==2 and s.state()["max_scale"]>1.8,"autohide hover")
    s.move(x,s.height-1)
    time.sleep(.75)
    assert group(s)==2 and s.state()["visible"] and not s.state()["trigger_mapped"], ("autohide hold",s.state())
    if args.probe:
        before = log.read_text().count("DESKTOP_CLICK")
        s.click()
        wait_for(lambda: log.read_text().count("DESKTOP_CLICK")==before+1,"underlying last-row click with autohide")
        assert s.windows()[2][4]=="true"
        desktop.terminate(); desktop.wait(3)
    s.move(1,s.height-1)
    wait_for(lambda: not s.state()["visible"] and s.state()["trigger_mapped"], "hold ended, hidden trigger restored")
    s.move(s.width//2,s.height-1)
    wait_for(lambda: s.state()["visible"], "autohide re-reveal")

    # Turning the option off during a held generation must end it, not wait
    # for another pointer event.
    x,y=icon_center(s,2)
    s.move(x,y)
    wait_for(lambda: group(s)==2 and s.state()["max_scale"]>1.8,"second hold")
    s.move(x,s.height-1)
    time.sleep(.60)
    assert group(s)==2
    patch(s,"dock.hover.hold_to_bottom_edge=false")
    wait_for(lambda: group(s) is None and s.state()["max_scale"]<1.01,"turn off active hold")
    # Closing the held app must not transfer its hover to a replacement.
    patch(s,"dock.auto_hide=false\ndock.hover.hold_to_bottom_edge=true")
    s.move(10,100)
    settled(s)
    x,y=icon_center(s,2)
    s.move(x,y)
    wait_for(lambda: group(s)==2 and s.state()["max_scale"]>1.8,"held app before removal")
    s.move(x,s.height-1)
    time.sleep(.55)
    assert group(s)==2
    s.remove(2)
    wait_for(lambda: group(s) is None and s.state()["max_scale"]<1.01,"removed held target not replaced")
    return {"stock": False, "margins": margins, "workarea":workarea, "held": True,
            "side_unchanged":True,"autohide":True,"click_through":bool(args.probe)}


if __name__=="__main__":
    p = audit_args(argparse.ArgumentParser(description=__doc__))
    p.add_argument("--stock", action="store_true")
    p.add_argument("--probe", type=Path)
    args = p.parse_args()
    with audit_seat(args) as s:
        print(json.dumps(check(s,args)), flush=True)
