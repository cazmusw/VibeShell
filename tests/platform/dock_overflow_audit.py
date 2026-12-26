"""Regression oracles for actual Dock input, painted extents and compositor-confirmed activation."""
import argparse
import json
import subprocess as sp
import time
from dock_audit_seat import audit_args, audit_seat, wait_for


def rest(s):
    s.move(1, s.height//2)
    wait_for(lambda:not s.state()["animation_active"],"motion failed to settle")
    # Flush Wayland + GTK allocation/render after the last tick.
    time.sleep(.1)


def visible(s):
    b=s.boxes()
    assert b,"no synthetic icons in live compositor image"
    return min(b),max(b)


def edges(s):
    """Hover, settle + click both edges at 3 positions. Do not equate picture and hit target."""
    rows=[]
    for name in ("begin","middle","end"):
        rest(s)
        y=s.height-50
        s.move(s.width//2,y)
        for _ in range(24):
            s.axis("h",-15)
        time.sleep(.28)
        rest(s)
        initial=visible(s)
        s.move(s.width//2,y)
        num={"begin":0, "middle":max(1,(36-initial[1])//3), "end":16}[name]
        for _ in range(num):
            s.axis("h",15)
            time.sleep(.06)
        time.sleep(.22)
        rest(s)
        actual=visible(s)
        if name=="middle":
            assert actual[0]>1 and actual[1]<36, ("not actually an interior position",actual)
        for side in ("left","right"):
            rest(s)
            b=s.boxes()
            i=min(b) if side=="left" else max(b)
            l,t,r,bot=b[i]
            x,y=(l+r)//2,(t+bot)//2
            s.move(x,y)
            rec_id=s.windows()[i][1]
            wait_for(lambda:rec_id in s.ctl("dock","cards").split(), f"hover lost {name}/{side}/{i}")
            time.sleep(.35)
            b=s.boxes()
            l,t,r,bot=b[i]
            assert l<=x<r and t<=y<bot, ("target slid out from under pointer", name,side,i,x,y,b[i])
            # Measure both extents with a fixed RGB tolerance for fractional
            # resampling (not fewer tested pixels or a looser shape assertion).
            # Negative control 125%: middle-left baseline 43x58 vs fixed 60x58;
            # middle-right baseline 52x58 vs fixed 59x58. Reference interior 58x58.
            w,h=s.paint_extent(i,b[i])
            st=s.state()
            expected=st["icon_size"]*st["max_scale"]
            assert abs(w-h)<=3, ("clipped",name,side,i,"width",w,"height",h,"box",b[i])
            assert abs(w-expected)<=4 and abs(h-expected)<=4, ("incorrect scale",name,side,i,w,h,expected)
            assert h>st["icon_size"]+2, ("did not actually magnify",name,side,i,h)
            neighbors=[j for j in (i-1,i+1) if j in b]
            for j in neighbors:
                assert b[j][2]<=l+1 or b[j][0]>=r-1, ("overlapping neighbors",name,side,i,j)
            time.sleep(.3)
            assert s.boxes()[i]==b[i],("drift at stationary pointer",name,side,i,b[i],s.boxes()[i])
            s.click()
            row=wait_for(lambda:(z:=s.windows().get(i)) and z[3:5]==["true","false"] and z,
                         f"{name}/{side} click activated wrong app instead of {i}")
            rows.append({"position":name,"edge":side,"app":i,"box":b[i],"extent":[w,h]})
            s.ctl("window","minimize",*row[:2])
    return rows


def wheel(s):
    y=s.height-50
    s.move(s.width//2,y)
    time.sleep(.28)
    before=visible(s)
    assert before[0]==1 and before[1]<36,before
    for _ in range(8):
        s.axis("v",15);time.sleep(.06)
    mid=visible(s)
    assert mid!=before,("vertical wheel did not move overflow",before,mid)
    for _ in range(36):
        s.axis("v",15);time.sleep(.02)
    rest(s)
    assert visible(s)[1]==36,("last app unreachable",visible(s))
    def activate(i):
        b=s.boxes()[i]
        s.move((b[0]+b[2])//2,(b[1]+b[3])//2)
        time.sleep(.24)
        s.click()
        row=wait_for(lambda:(z:=s.windows().get(i)) and z[3:5]==["true","false"] and z,
                     f"compositor did not confirm activation for {i}")
        s.ctl("window","minimize",*row[:2])
    activate(36)
    s.move(s.width//2,y)
    for _ in range(44):
        s.axis("v",-15);time.sleep(.02)
    rest(s)
    assert visible(s)[0]==1,("cannot scroll back to beginning",visible(s))
    activate(1)
    return {"start":before,"after_eight_vertical":mid,"activated":[36,1]}


def manual_priority(s):
    """No correction may drag the row backwards below the still pointer during a wheel burst."""
    rest(s)
    b=s.boxes()
    i=max(b)
    l,t,r,bot=b[i]
    s.move((l+r)//2,(t+bot)//2)
    time.sleep(.45)
    # Choose a control icon far from the live lens; its pixels follow the adjustment only.
    j=sorted(b)[len(b)//2]
    samples=[s.boxes()[j][0]]
    for _ in range(3):
        s.axis("v",15)
        time.sleep(.08)
        samples.append(s.boxes()[j][0])
    for _ in range(5):
        time.sleep(.1)
        samples.append(s.boxes()[j][0])
    assert samples[0]-samples[-1]>40,("manual scroll failed",samples)
    assert all(b<=a+1 for a,b in zip(samples,samples[1:])),("wheel reversed while pointer stationary",samples)
    assert max(samples[-3:])-min(samples[-3:])<=1,("continued changing at rest",samples)
    return {"stable_control_app":j,"positions":samples}


def smooth(s):
    # Compare identical horizontal motion with/without simultaneous vertical component.
    # Query an unscaled, interior solid icon under a still pointer before releasing fingers.
    s.ctl("config","set","dock.magnification=false\ndock.hover.cards_enabled=false")
    x,y=s.width//2,s.height-50
    results=[]
    for dx,dy in ((95,0),(95,40)):
        s.move(x,y)
        for _ in range(28):s.axis("h",-15)
        time.sleep(.25)
        b0=s.boxes()
        i=sorted(b0)[len(b0)//2]
        s.send(f"smooth {dx} {dy}")
        time.sleep(.12)
        b1=s.boxes()
        dist=b0[i][0]-b1[i][0]
        s.send("smooth-stop")
        results.append(dist)
    assert results[0]>2 and abs(results[0]-results[1])<=2, ("horizontal delta lost, or axes summed",results)
    return {"finger_source":"virtual","pure_dx":results[0],"same_dx_plus_dy":results[1]}


def card_scroll(s):
    """Vertical wheel over a long preview filmstrip must move that strip, not the Dock."""
    s.ctl("config","set","dock.magnification=false\ndock.hover.cards_enabled=true")
    group=11
    keys={n:s.add_sibling(group,n) for n in range(1,11)}
    rest(s)
    b=s.boxes()
    before={n:z[0] for n,z in b.items()}
    l,t,r,bot=b[group]
    x,y=(l+r)//2,(t+bot)//2
    s.move(x,y)
    wait_for(lambda:len(s.ctl("dock","cards").split())==len(keys)+1,"filmstrip did not open")
    def capture():
        raw=sp.check_output([s.args.grim,"-t","ppm","-s","1","-o","HEADLESS-1","-"],env=s.env,timeout=4)
        fmt,sz,maxval,data=raw.split(b'\n',3)
        assert fmt==b'P6' and maxval==b'255'
        width,height=map(int,sz.split())
        colors={n:bytes((31+(n*47)%192,47+(n*83)%187,61+(n*131)%181)) for n in keys}
        present={}
        for n,rgb in colors.items():
            pos=data.find(rgb*8)
            if pos>=0 and data.count(rgb*8)>15:
                assert pos%3==0
                present[n]=((pos//3)%width+3,(pos//3)//width+3)
        return present
    found=wait_for(lambda:(z:=capture()) and len(z)>=2 and z,"no distinct source windows",8)
    point=next(iter(found.values()))
    s.move(*point)
    time.sleep(.15)
    for _ in range(15):
        s.axis("h",15);time.sleep(.06)
    native=wait_for(lambda:(z:=capture()) and max(keys) in z and z,
                    "horizontal control did not reach the last window in the preview")
    for _ in range(15):
        s.axis("h",-15);time.sleep(.06)
    wait_for(lambda:set(capture())==set(found),"horizontal control did not return to first preview page")
    for _ in range(15):
        s.axis("v",15);time.sleep(.06)
    after=wait_for(lambda:(z:=capture()) and max(keys) in z and z,"vertical wheel did not reach the last window in the preview")
    assert set(found)!=set(after),("preview did not scroll",found,after)
    assert {n:z[0] for n,z in s.boxes().items()}==before,"Dock scrolled under the separate popup"
    return {"first_visible":sorted(found),"native_last":sorted(native),
            "last_visible":sorted(after),"dock_unchanged":True}


def keyboard(s,wtype):
    s.move(1,s.height//2)
    s.ctl("config","set","dock.magnification=false\ndock.hover.cards_enabled=false")
    s.ctl("dock","show")
    time.sleep(.15)
    for _ in range(35):
        sp.run([wtype,"-k","Right"],env=s.env,check=True,timeout=3)
    wait_for(lambda:visible(s)[1]==36,"last focused icon never scrolled into the viewport")
    sp.run([wtype,"-k","Return"],env=s.env,check=True,timeout=3)
    wait_for(lambda:(r:=s.windows()[36]) and r[3:5]==["true","false"],
             "keyboard navigation did not activate #36")
    assert visible(s)[1]==36
    return {"keyboard_activated":36}


def short_row(s):
    # A non-overflowing scroller has no user-scroll target. A large wheel burst
    # must not create artificial movement, layout rebuild, or unintended activation.
    s.ctl("config","set","dock.magnification=false\ndock.hover.cards_enabled=false")
    rest(s)
    before=s.boxes()
    revision=s.state()["layout_revision"]
    s.move(s.width//2,s.height-50)
    for axis in ("v","h"):
        for direction in (15,-15):
            for _ in range(3):s.axis(axis,direction)
    rest(s)
    assert s.boxes()==before and s.state()["layout_revision"]==revision
    assert all(r[3:5]==["false","true"] for r in s.windows().values())
    return {"apps":len(before),"unchanged":True}


def reduced(s):
    s.ctl("config","set","general.reduced_motion=true")
    assert s.state()["reduced_motion"]
    result=wheel(s)
    rest(s)
    assert s.state()["max_scale"]==1.0 and not s.state()["animation_active"]
    return result


def geometry(s):
    data=[]
    for i in range(1,37):
        s.add(i)
        wait_for(lambda:len(s.windows())==i,f"window {i} missing")
        time.sleep(.055)
        st=s.state()
        data.append((i,st["icon_size"],st["width"],visible(s)))
        assert st["width"]<=s.width and st["icon_size"]>=32, data[-1]
    return data


if __name__=="__main__":
    parser=audit_args(argparse.ArgumentParser(description=__doc__))
    parser.add_argument("case",choices=("edges","wheel","smooth","keyboard","geometry","cards","manual","short","reduced"))
    parser.add_argument("--wtype",default="wtype")
    args=parser.parse_args()
    with audit_seat(args) as s:
        if args.case=="geometry":
            result=geometry(s)
        else:
            for i in range(1,13 if args.case=="short" else 37):s.add(i)
            rest(s)
            result=keyboard(s,args.wtype) if args.case=="keyboard" else {
                "edges":edges,"wheel":wheel,"smooth":smooth,"cards":card_scroll,"manual":manual_priority,"short":short_row,"reduced":reduced}[args.case](s)
        print(json.dumps({"case":args.case,"scale":s.scale,"logical":[s.width,s.height],"result":result}))
