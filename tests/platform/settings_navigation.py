"""Read and navigate a private, simulated GTK session; never press Apply or Record."""
import re
import subprocess
import time
from pathlib import Path

from gi.repository import GLib
from native_device_actions import ACC, ACT, CMP
from settings_workbench import EDIT, TEXT

def verify(env, ui, wait, open_page, tool, locale, screenshots=None):
    assert Path(env["XDG_RUNTIME_DIR"]).parent.name.startswith("mosaic-device-test-")
    assert env["WLR_BACKENDS"] == "headless"
    def key(*args):
        subprocess.run([tool("wtype","*-wtype-*/bin/wtype"), *args], env=env,timeout=5,check=True)
    def edit(names,v):
        b,p=ui.target(names,EDIT,{})
        assert ui.call(b,p,EDIT,"SetTextContents",GLib.Variant("(s)",(v,)))
    def raw(names):
        b,p=ui.target(names,EDIT,{})
        return ui.call(b,p,TEXT,"GetText",GLib.Variant("(ii)",(0,-1)))
    def snap(name):
        if screenshots is not None:
            time.sleep(.32)   # Capture a settled native frame, not the navigation crossfade.
            subprocess.run([tool("grim"),str(screenshots/(locale+"-settings-"+name+".png"))],env=env,check=True)
    def page(tag):
        wait(lambda:ui.find(tag, role=83))
    open_page("home")
    wait(lambda:ui.has(("Connected displays","Подключено дисплеев")))
    wait(lambda:ui.has(("Changed this session","Изменено в этом сеансе")))
    wait(lambda:ui.has("mosaic-fixture",prefix=True))
    if screenshots is not None:
        sw,sp=ui.target(("Search settings","Поиск по настройкам"),CMP,{})
        _,_,rail,_=ui.call(sw,sp,CMP,"GetExtents",GLib.Variant("(u)",(1,)))
        assert 180<=rail<=260,("wide navigation must not absorb spare content width",rail)
    snap("home")
    # Search a bilingual related term; activate the actual field, not just its section.
    entry=("Search settings","Поиск по настройкам")
    name=("Preferred monitor","Предпочитаемый монитор")
    back=("Back (Alt+Left)","Назад (Alt+←)")
    forward=("Forward (Alt+Right)","Вперёд (Alt+→)")
    key("-s","40","-k","Shift_L")  # create a keyboard for the headless seat
    edit(entry,"dock monitor")
    wait(lambda:ui.find(name,ACT))
    ui.press(name)
    wait(lambda:raw(name)=="DP-1")
    b,p=ui.target(name,EDIT,{"focusable":True})
    def focused():
        if ui.call(b,p,ACC,"GetState")[0] & (1<<12): return True
        children=ui.call(b,p,ACC,"GetChildren")
        return any(ui.call(o,n,ACC,"GetState")[0] & (1<<12) for o,n in children)
    try: wait(focused)
    except AssertionError:
        nodes=ui.call(b,"/org/a11y/atspi/cache","org.a11y.atspi.Cache","GetItems")
        print("focus diagnostic",[(v[6],v[7],v[9]) for v in nodes if v[9][0] & (1<<12)],"target",ui.call(b,p,ACC,"GetState"),flush=True)
        raise
    edit(name,"PRIVATE-DRAFT")
    # Capture viewport location in window coordinates. Returning forward should
    # keep the fixture draft, focused target geometry and original search query.
    def bounds():
        a,z=ui.target(name,EDIT,{})
        return ui.call(a,z,CMP,"GetExtents",GLib.Variant("(u)",(1,)))
    time.sleep(.28)
    before=bounds()
    ui.press(back);wait(lambda:raw(entry)=="dock monitor")
    wait(lambda:ui.find(name,ACT))
    ui.press(forward);wait(lambda:raw(name)=="PRIVATE-DRAFT")
    time.sleep(.28)
    after=bounds()
    assert abs(before[1]-after[1])<=5,(before,after)
    # A compositor locale signal rebuilds ordinary page captions, not the
    # unapplied draft. This file is consumed only by the synthetic D-Bus owner.
    for language in ("ru" if locale=="en" else "en", locale):
        (Path(env["XDG_RUNTIME_DIR"])/"fixture-language").write_text(language)
        wait(lambda:raw(name[language=="ru"])=="PRIVATE-DRAFT")
    print("PASS:",locale,"search → actual focused field → draft → Back restores query → Forward restores draft and reading position; RU↔EN preserves unapplied text",flush=True)
    open_page("theme");wait(lambda:ui.has(("Surface material","Материал поверхностей")))
    wait(lambda:ui.has(("Current Mosaic appearance","Текущее оформление Mosaic")))
    snap("theme")
    # Each category and each catalog route must expose its exact localized heading.
    catalog=(Path(__file__).resolve().parents[2]/"src/bin/settings_app/catalog.rs").read_text()
    routes=re.findall(r'\bid: "([a-z0-9-]+)",\s*name: Text\(\s*"([^"]+)",\s*"([^"]+)"',catalog.split("pub fn available_schema")[0])
    assert len(routes)>45,len(routes)
    for route,ru,en in routes:
        open_page(route)
        try: page(ru if locale=="ru" else en)
        except AssertionError:
            print("missing native heading",route,ru if locale=="ru" else en,flush=True); raise
    print("PASS:",locale,len(routes),"localized native route headings",flush=True)
