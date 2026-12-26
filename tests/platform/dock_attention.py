"""Check actual notification delivery, icon pixels, and compositor activation in a private seat."""
import argparse
import time
import subprocess
import select
from dock_audit_seat import app, audit_args, audit_seat
from labwc_preview_timing import wait_for

def heights(seat, *apps, seconds=2.1):
    values = {i: set() for i in apps}
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        boxes = seat.boxes()
        for i in apps:
            assert i in boxes, ("missing real icon", i, boxes)
            values[i].add(boxes[i][1])
    return {i: max(points)-min(points) for i,points in values.items()}

def crop(seat, i):
    l,t,r,b=seat.boxes([i])[i]
    # The fixed badge is painted by the native Dock, not by the test. Sample
    # only the synthetic icon and its corner; the banner lives on another edge.
    x,y=max(0,l-7),max(0,t-14)
    width=min(seat.width,r+10)-x
    height=min(seat.height,b+8)-y
    return subprocess.check_output([seat.args.grim,"-t","ppm","-s","1","-g",
                                    f"{x},{y} {width}x{height}","-"],env=seat.env,timeout=4).split(b"\n",3)[-1]

def activate(seat, i):
    row=seat.windows()[i]
    seat.ctl("window","activate",*row[:2])
    wait_for(lambda:seat.windows()[i][3]=="true","activation unconfirmed")

def protected_layout(s, announce):
    # A real native keyboard menu and a genuine seat button press must retain their
    # original targets. Release through the same input paths used by a person.
    s.ctl("config","set","general.reduced_motion=true\ndock.magnification=false\ndock.hover.cards_enabled=false")
    def key(name):
        # wtype creates a fresh virtual keyboard. Give the compositor its
        # keymap/focus setup interval before key-down; otherwise key-down can
        # precede wl_keyboard.enter (only key-up reaches GTK).
        subprocess.run([s.args.wtype,"-s","100","-k",name],env=s.env,check=True,timeout=4)
    def menu_pixels():
        return subprocess.check_output([s.args.grim,"-t","ppm","-s","1","-g",
            f"0,{s.height-320} {s.width}x210","-"],env=s.env,timeout=4).split(b"\n",3)[-1]
    def distance(a,b):
        return sum(x!=y for x,y in zip(a,b))
    s.ctl("dock","show")
    closed=menu_pixels()
    key("Menu")
    wait_for(lambda:distance(closed,menu_pixels())>600,"keyboard did not open the native menu")
    previous=[menu_pixels()]
    def stable_menu():
        frame=menu_pixels()
        steady=distance(previous[0],frame)<50 and distance(closed,frame)>600
        previous[0]=frame
        return frame if steady else None
    opened=wait_for(stable_menu,"native menu did not settle")
    revision=s.state()["layout_revision"]
    announce(5)
    assert 5 not in s.boxes([5]),"new icon changed an open menu's button tree"
    assert s.state()["layout_revision"]==revision,"keyboard anchor was rebuilt"
    assert distance(opened,menu_pixels())<400,"keyboard menu dismissed or moved on receipt"
    key("Escape")
    # The first Escape dismisses the xdg_popup; the compositor then restores
    # the Dock's exclusive keyboard surface asynchronously. Do not send the
    # second key into the disappearing popup. Keyboard protection stays active
    # until that second Escape, so the button tree must still be unchanged.
    wait_for(lambda:distance(closed,menu_pixels())<50 and not s.state()["animation_active"],
             "native menu did not finish dismissing")
    assert s.state()["layout_revision"]==revision and 5 not in s.boxes([5]),"keyboard hold released with popup"
    key("Escape")
    wait_for(lambda:5 in s.boxes([5]),"deferred item missing after keyboard interaction")
    activate(s,3)
    l,t,r,b=s.boxes()[1]
    s.move((l+r)//2,(t+b)//2)
    s.down()
    try:
        prior=s.state()["layout_revision"]
        announce(6)
        assert s.state()["layout_revision"]==prior and 6 not in s.boxes([6]),"held target moved"
    finally:
        s.up()
    wait_for(lambda:s.windows()[1][3]=="true","held pointer did not enter the original app")
    wait_for(lambda:6 in s.boxes([6]),"deferred item missing after pointer release")
    s.move(1,s.height//2)
    activate(s,2)

def protected_utility(s, announce):
    # Prove the native Applications utility target before testing its held
    # press; a grid press has no application ID in Dock::hit.
    import tomllib
    s.ctl("config", "set", "dock.show_utilities=true")
    def idle():
        st = s.state()
        return st if not st['animation_active'] else None
    state = wait_for(idle, "utility layout did not settle")
    right = (s.width + state['width']) // 2
    x, y = right - 42, s.height - 12 - 35
    def launcher():
        result = tomllib.loads(s.ctl("dialog", "state"))
        return result['mapped'] and result['kind'] == 'launcher'
    s.move(x, y); s.click()
    wait_for(launcher, "native utility target is not Applications")
    s.ctl("dialog", "close")
    wait_for(lambda:not launcher(), "utility dialog did not close")
    s.move(x, y); s.down()
    try:
        prior = s.state()['layout_revision']
        announce(7)
        assert 7 not in s.boxes([7]), "temporary app inserted during utility press"
        assert s.state()['layout_revision'] == prior, "utility button tree rebuilt during native press"
    finally:
        s.up()
    wait_for(launcher, "release did not open the original utility")
    s.ctl("dialog", "close")
    wait_for(lambda:7 in s.boxes([7]), "deferred item missing after utility release")
    s.ctl("config", "set", "dock.show_utilities=false")
    s.move(1, s.height//2)


def run(s):
    one,two,other=1,2,3
    for i in (one,two,other):
        s.clients[i]=s.launch([s.args.client,app(i),"notifications"],stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True,bufsize=1)
        wait_for(lambda:s.windows().get(i),"missing real test window")
    activate(s,other)
    wait_for(lambda:not s.state()["animation_active"],"initial Dock frames did not settle")
    rest_top={i:s.boxes([i])[i][1] for i in (one,two)}
    def command(i, text):
        p=s.clients[i]
        p.stdin.write(text+"\n"); p.stdin.flush()
        assert select.select([p.stdout],[],[],4)[0],("native client timed out",i,text)
        result=p.stdout.readline().strip()
        assert result not in ("0",""),("D-Bus operation failed",i,text)
        return result
    n=command(one,"notify")
    m=command(two,"notify")
    assert command(one,"replace "+n)==n
    assert command(two,"close "+m)=="closed"
    first=heights(s,one,two,other)
    assert first[one]>=3 and first[two]>=3 and first[other]<=1,first
    assert s.windows()[other][3]=="true","notification stole focus"
    activate(s,one)
    activate(s,other)
    assert command(one,"replace "+n)==n
    second=heights(s,one,two)
    assert second[one]<=1 and second[two]>=3,second
    s.ctl("config","set","general.reduced_motion=true")
    assert heights(s,two)[two]<=1,"reduced motion still moves"
    s.ctl("config","set","general.reduced_motion=false")
    assert heights(s,two)[two]>=3,"reduced motion cleared unread"
    activate(s,two)
    # The active window event precedes the final paint resetting the last lift.
    # Wait for the original rest positions and idle frame clock, then require
    # zero motion for the entire same multi-cycle observation interval.
    def settled():
        boxes=s.boxes([one,two])
        return all(i in boxes and boxes[i][1]==rest_top[i] for i in (one,two)) and not s.state()["animation_active"]
    wait_for(settled,"acknowledged icons did not return to rest")
    assert heights(s,one,two)=={one:0,two:0},"activation did not stop movement"
    activate(s,other)
    s.ctl("config","set","general.reduced_motion=true")
    clear=crop(s,one)
    command(one,"notify")
    wait_for(lambda:sum(a!=b for a,b in zip(clear,crop(s,one)))>=24,"static unread badge not painted")
    assert heights(s,one)[one]<=1,"visible static cue still moved"
    activate(s,one)
    activate(s,other)
    wait_for(lambda:crop(s,one)==clear,"acknowledged static badge persisted")
    activate(s,two)
    # Checking a real synthetic installed desktop entry that currently has no window.
    # A passive notification may expose its real launcher but must not launch it.
    from notifications_check import Client
    from gi.repository import GLib
    sender=Client(s.env["DBUS_SESSION_BUS_ADDRESS"])
    def announce(i):
        return sender.notify("Not running",app=app(i),hints={"desktop-entry":GLib.Variant("s",app(i)+".desktop")})
    protected_layout(s,announce)
    protected_utility(s,announce)
    idle=4
    s.ctl("config","set","general.reduced_motion=true")
    announce(idle)
    wait_for(lambda:idle in s.boxes([idle]),"installed app without a window has no Dock attention")
    assert idle not in s.windows(),"receiving a notification launched an app"
    assert s.windows()[two][3]=="true","temporary attention item stole focus"
    s.add(idle,minimize=False)
    activate(s,idle)
    s.remove(idle)
    wait_for(lambda:idle not in s.boxes([idle]),"already-acknowledged item survived window closure")
    activate(s,two)
    s.ctl("config","set","general.reduced_motion=false\ngeneral.do_not_disturb=true")
    command(one,"notify")
    assert heights(s,one)[one]<=1,"ordinary suppressed notification bounced"
    s.ctl("config","set","general.do_not_disturb=false")
    assert heights(s,one)[one]<=1,"leaving quiet mode replayed an old notification"
    print({"before":first,"after_confirmed_activation_and_replacement":second})

if __name__=="__main__":
    parser=audit_args(argparse.ArgumentParser(description=__doc__))
    parser.add_argument("--wtype",default="wtype",help="private compositor virtual keyboard")
    with audit_seat(parser.parse_args()) as seat:
        run(seat)
