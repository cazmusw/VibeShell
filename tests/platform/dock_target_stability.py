"""Private Labwc/Pixman regressions 01/02: stable app IDs and actual single activations."""
import argparse
import json
from pathlib import Path
import tempfile
import time

from dock_audit_seat import audit_args, audit_seat, wait_for


def group(s):
    keys = s.ctl("dock", "cards").strip().split()
    if not keys:
        return None
    return next((i for i, row in s.windows().items() if row[1] == keys[0]), None)


def active(s):
    return [i for i, w in s.windows().items() if w[3:5] == ["true", "false"]]


def minimize(s, i):
    row = s.windows()[i]
    s.ctl("window", "minimize", *row[:2])
    wait_for(lambda: s.windows()[i][4] == "true", "target did not minimize")


def transactions(trace):
    # A visible window alone cannot distinguish one activation request from two.
    return sum(".activate(wl_seat" in l and "foreign_toplevel_handle" in l
               for l in trace.read_text(errors="replace").splitlines())


def clicked(s, trace, i, count, finish):
    finish()
    wait_for(lambda: active(s) == [i], f"expected only app {i} after release")
    time.sleep(.15)
    assert transactions(trace) - count == 1, (i, transactions(trace) - count)
    minimize(s, i)


def shown(s, i):
    wait_for(lambda: group(s) == i, f"card for {i} missing")
    time.sleep(.24)
    assert group(s) == i


def center_from(box):
    return (box[0]+box[2])/2


def center(s, i):
    l, _, r, _ = s.boxes()[i]
    return (l+r)/2


def keep(s, i, x, operation):
    operation()
    shown(s, i)
    assert abs(center(s, i)-x) <= 2, (i,x,center(s,i))


def tile(s, trace):
    for i in range(1,13):
        s.add(i)
    time.sleep(.65)
    # The user explicitly requested 8 px of genuine lower-motion room.
    # Keep the original width and exact four pointer/click coordinates below.
    assert (s.state()["width"],s.state()["height"]) == (836,127 + 8)
    log = []
    for y in [612, 625, 636, 665]:
        s.move(50,150)
        time.sleep(.34)
        s.move(480,665)
        shown(s,4)
        time.sleep(.24)
        l,t,r,b=s.boxes()[4]
        assert l<=480<r and t<=y<b,(y,(l,t,r,b))
        s.move(480,y)
        time.sleep(.04)
        scale=s.state()["max_scale"]
        assert scale>1.85 and group(s)==4,(y,scale,group(s))
        clicked(s,trace,4,transactions(trace),s.click)
        log.append([y,scale,4])
    # Travel deliberately slower than the hide delay across both sides of
    # the transparent bridge. The card must remain usable without a second click.
    s.move(50,150)
    time.sleep(.4)
    s.move(480,665)
    shown(s,4)
    for y in range(660,500,-4):
        s.move(480,y)
        time.sleep(.025)
        assert group(s)==4, ("crossing",y)
    clicked(s,trace,4,transactions(trace),s.click)
    s.move(50,150)
    time.sleep(.4)
    s.move(480,665)
    shown(s,4)
    s.move(544,665)
    shown(s,5)
    return log


def churn(s,trace):
    for i in range(1,37):
        s.add(i)
    time.sleep(.5)
    # Start: adding/removing an item AFTER the cursor cannot move the target.
    initial=s.boxes()
    i=min(initial,key=lambda n:abs(center_from(initial[n])-616))
    s.move(center(s,i),670)
    shown(s,i)
    x=center(s,i)
    keep(s,i,x,lambda:s.remove(36))
    keep(s,i,x,lambda:s.add(36))
    # End: check an interior app, not the last icon.
    for _ in range(45):
        s.axis("h",15)
    time.sleep(.65)
    s.move(616,670)
    shown(s,26)
    x=center(s,26)
    for n in range(1,12):
        keep(s,26,x,lambda:s.remove(n))
    clicked(s,trace,26,transactions(trace),s.click)
    return {"start":i,"end":26,"removed":list(range(1,12))}


def middle(s,trace):
    for n in range(1,37):
        s.add(n)
    time.sleep(.45)
    s.move(1200,670)
    for _ in range(4): s.axis("h",15)
    time.sleep(.55)
    s.move(616,670)
    time.sleep(.48)
    i=next(n for n, (l,t,r,b) in s.boxes().items() if l<=616<r and t<=670<b)
    shown(s,i)
    x=center(s,i)
    keep(s,i,x,lambda:s.remove(1))
    keep(s,i,x,lambda:s.add(1))
    # Press, unrelated removal, then release: no re-target and exactly one action.
    count=transactions(trace)
    s.down()
    keep(s,i,x,lambda:s.remove(2))
    clicked(s,trace,i,count,s.up)
    s.move(40,150)
    time.sleep(.4)
    s.move(616,670)
    shown(s,i)
    before=s.boxes()
    successor=min((n for n,b in before.items() if b[0]>before[i][0]),key=lambda n:before[n][0])
    x=center(s,i)
    count=transactions(trace)
    s.down()
    s.remove(i)
    time.sleep(.25)
    s.up()
    time.sleep(.25)
    assert not active(s) and transactions(trace)==count
    shown(s,successor)
    assert abs(center(s,successor)-x)<=2
    # No pointer on the dock: preserve the first complete icon at the same x.
    s.move(50,150)
    time.sleep(.45)
    boxes=s.boxes()
    visible=[(b[0],n) for n,b in boxes.items() if b[2]-b[0]>=s.state()["icon_size"]-1 and b[0]>12]
    first=min(visible)[1]
    x=center(s,first)
    s.remove(3)
    time.sleep(.34)
    assert abs(center(s,first)-x)<=2,(first,x,center(s,first))
    return {"middle":i,"successor":successor,"outside":first}


if __name__=="__main__":
    parser=audit_args(argparse.ArgumentParser(description=__doc__))
    parser.add_argument("--case",choices=("tile","churn","middle","all"),default="all")
    args=parser.parse_args()
    modes={"tile":tile,"churn":churn,"middle":middle}
    results={}
    for name in (modes if args.case=="all" else [args.case]):
        with tempfile.TemporaryDirectory(prefix="mosaic-target-trace-") as directory:
            args.shell_wayland_trace=Path(directory)/"private-protocol.log"
            with audit_seat(args) as seat:
                results[name]=modes[name](seat,args.shell_wayland_trace)
    print(json.dumps(results))
