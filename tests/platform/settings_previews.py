"""Private GTK/AT-SPI: exercise every actual Shell settings field and native scene family."""
from collections import defaultdict
from pathlib import Path
import hashlib
import re
import subprocess
import time
from gi.repository import GLib
from native_device_actions import ACT, CMP, VAL, PROP

def verify_snapshot_refresh(env, ui, wait, open_page, tool):
    runtime=Path(env["XDG_RUNTIME_DIR"])
    marker=runtime/"preview-fixture-command"
    def command(cmd):
        pending=marker.with_suffix(".tmp")
        pending.write_text(cmd)
        pending.replace(marker)
        wait(lambda:not marker.exists())
    en,ru="Surface corner radius","Скругление элементов"
    inline=("Inline example: "+en,"Образец на странице: "+ru)
    draft=(en+": 11",ru+": 11")
    unavailable=("No session data. The separate sample offers defaults.",
        "Нет данных сеанса. В отдельном образце доступны значения по умолчанию.")
    incompatible=("Session settings are incompatible. The separate sample offers defaults.",
        "Параметры сеанса несовместимы. В отдельном образце доступны значения по умолчанию.")
    open_page("theme")
    ui.press(inline)
    ui.value((en,ru),11,role=52) # spin button (range also has a slider)
    wait(lambda:ui.has(draft))
    command("loss")
    wait(lambda:ui.has(unavailable) and not ui.has(draft))
    assert not ui.find(("Replay","Повторить"),ACT)
    command("reconnect")
    wait(lambda:ui.has(draft) and not ui.has(unavailable))
    # The current editor value has not changed. The scene must nevertheless
    # refresh its related settings; the 112px inline canvas immediately above
    # the caption is rendered from the new light, rather than stale dark, mode.
    ui.wtype=ui.wtype or tool("wtype","*-wtype-*/bin/wtype")
    ui.focus(("Replay","Повторить"))
    def pixel_region():
        b,p=ui.target(draft,CMP,{})
        x,y,w,h=ui.call(b,p,CMP,"GetExtents",GLib.Variant("(u)",(1,)))
        ppm=subprocess.check_output([tool("grim"),"-t","ppm","-"],env=env,timeout=4)
        _,dims,_,body=ppm.split(b"\n",3);sw,sh=map(int,dims.split())
        assert 0<=x<x+w<=sw and 112<y<=sh,(x,y,w,h,sw,sh)
        return hashlib.sha256(b"".join(body[3*(row*sw+x):3*(row*sw+x+w)]
            for row in range(y-105,y-10))).hexdigest()
    time.sleep(.25);dark=pixel_region()
    command("related");time.sleep(.4);light=pixel_region()
    assert dark!=light,"related session setting did not repaint inline scene"
    time.sleep(.35);assert light==pixel_region(),"passive refresh did not settle"
    assert ui.has(draft),"related snapshot discarded the draft"
    command("incompatible")
    wait(lambda:ui.has(incompatible) and not ui.has(draft))
    ui.press(("Preview: "+en,"Предпросмотр: "+ru))
    wait(lambda:ui.has(("Default value; incompatible session settings: 8", "Значение по умолчанию: несовместимые параметры сеанса: 8")))
    ui.press(("Close","Закрыть"),within=("Play example","Показать действие")[env["MOSAIC_SETTINGS_LANGUAGE"]=="ru"])
    open_page("home")
    wait(lambda:ui.has(("Default settings; incompatible session settings", "Параметры по умолчанию: несовместимые параметры сеанса"),prefix=True))
    command("valid")
    wait(lambda:ui.has(("Session settings", "Параметры сеанса"),prefix=True))
    # The route cache intentionally preserves expanded editors. Return to this
    # editor and fold it so the independent all-fields matrix starts closed.
    open_page("theme")
    wait(lambda:ui.has(draft))
    ui.value((en,ru),6,role=52)
    initial=(en+": 6",ru+": 6")
    wait(lambda:ui.has(initial))
    ui.press(inline)
    wait(lambda:not ui.has(initial))
    assert not (runtime/"unexpected-shell-writes").exists()
    print("PASS inline observes same-value provider loss/reconnect, related snapshot, incompatible schema; honest default captions, no Apply",flush=True)

def verify(env, ui, wait, open_page, tool):
    private = Path(env["XDG_RUNTIME_DIR"]).parent
    assert private.name.startswith("mosaic-device-test-") and env.get("WLR_BACKENDS") == "headless"
    src = (Path(__file__).resolve().parents[2]/"src/bin/settings_app/fields.rs").read_text()
    fields = re.findall(r'page:\s*"([^"]+)",\s*key:\s*"([^"]+)",\s*name:\s*Text\(\s*"([^"]+)",\s*"([^"]+)"',src)
    assert len(set(key for _,key,_,_ in fields)) == len(fields) == src.count('key: "') and len(fields)>=53
    routes = defaultdict(list)
    for page,key,ru,en in fields:
        routes[page].append((key,ru,en))
    play = ("Play example","Показать действие")
    close = ("Close","Закрыть")
    def bounds(name):
        b,p = ui.target(name,CMP,{})
        return ui.call(b,p,CMP,"GetExtents",GLib.Variant("(u)",(1,)))
    def image():
        data = subprocess.check_output([tool("grim"),"-t","ppm","-"],env=env,timeout=4)
        head,dims,mx,body=data.split(b"\n",3)
        w,h=map(int,dims.split())
        assert head==b"P6" and mx==b"255" and len(body)==w*h*3
        return hashlib.sha256(body).hexdigest()
    def set_trial(names,value):
        b,p=ui.target(names,VAL,{})
        ui.call(b,p,PROP,"Set",GLib.Variant("(ssv)",(VAL,"CurrentValue",GLib.Variant("d",value))))
    evidence=[]
    before_cfg=(private/"config/mosaic-shell/config.toml")
    before=before_cfg.read_bytes() if before_cfg.exists() else None
    verify_snapshot_refresh(env, ui, wait, open_page, tool)
    for route,rows in routes.items():
        open_page(route)
        for key,ru,en in rows:
            ui.press(("Preview: "+en,"Предпросмотр: "+ru))
            geom=bounds(play)
            assert geom[2]>0 and geom[3]>0,(key,geom)
            if key in ("dock.icon_size","theme.radius","panel.height"):
                # Trial controls live inside the modal and have no source-write handler.
                values={"dock.icon_size":(32.,64.),"theme.radius":(0.,15.),"panel.height":(24.,48.)}[key]
                for v in values:
                    set_trial(("Trial value","Пробное значение"),v)
                    time.sleep(.28)
                    evidence.append((key,v,image()))
                assert evidence[-1][2]!=evidence[-2][2],key
            ui.press(play); assert bounds(play)==geom,(key,geom)
            ui.press(close,within=play[env["MOSAIC_SETTINGS_LANGUAGE"]=="ru"])
            wait(lambda:not ui.find(play, ACT))
        print(f"PASS native preview {route}: {len(rows)} isolated scenes",flush=True)
    # A draft in the real row updates its lazy scene before any Apply action.
    open_page("theme");_,_,ru,en=next(f for f in fields if f[1]=="theme.radius")
    inline=("Inline example: "+en,"Образец на странице: "+ru)
    ui.press(inline)
    ui.value((en,ru),11,role=52) # unambiguously use the spin button, not its paired slider
    wait(lambda:ui.has((en+": 11",ru+": 11")))
    ui.press(inline)
    wait(lambda:not ui.has((en+": 11",ru+": 11")))
    print("PASS inline expands, tracks actual unsaved editor, releases scene on close",flush=True)
    open_page("home")
    wait(lambda:ui.find(("Replay sample","Повторить образец"),ACT))
    before_geom=bounds(("Replay sample","Повторить образец"))
    for _ in range(3): ui.press(("Replay sample","Повторить образец"))
    time.sleep(.35)
    assert bounds(("Replay sample","Повторить образец"))==before_geom
    first=image();time.sleep(.35)
    # A compositor cursor can blink elsewhere, so log unchanged/changed rather than
    # infer FPS or GPU use from the output surviving two captures.
    print("Home repeated replay; settled output identical:",first==image(),flush=True)
    open_page("reading")
    if ui.has(("Text size preview","Образец размера текста")):
        name=("GTK text scale","Масштаб текста GTK")
        set_trial(name,1.0);time.sleep(.1);before_image=image()
        set_trial(name,1.8);time.sleep(.1);after_image=image();assert before_image!=after_image
        wait(lambda:ui.has(("Trial: 180% · 12 pt sample baseline","Проба: 180% · базовый образец 12 пт")))
        print("PASS native text-scale draft repainted without Apply",flush=True)
    if ui.has(("Pointer size · schematic","Размер указателя · схема")):
        set_trial(("Cursor size","Размер курсора"),96.)
        wait(lambda:ui.has("96 px"))
    for route,title,trial,live in [
        ("audio",("Volume preview","Образец громкости"),("Silent volume trial","Пробная громкость без звука"),54),
        ("brightness",("Brightness preview","Образец яркости"),("Miniature brightness trial","Пробная яркость миниатюры"),62)]:
        open_page(route)
        ui.press(title)
        wait(lambda:ui.find(trial,VAL))
        set_trial(trial,21)
        wait(lambda:ui.has((f"Control: {live}% · Trial: 21%",f"Регулятор: {live}% · Проба: 21%")))
        print(f"PASS {route} sandbox trial changed without touching the actual fixture level",flush=True)
    assert (before_cfg.read_bytes() if before_cfg.exists() else None)==before
    assert not (Path(env["XDG_RUNTIME_DIR"])/"unexpected-shell-writes").exists()
    diag=(private/"settings.log").read_text(errors="replace")
    assert not any(x in diag for x in ("Gtk-CRITICAL","Gdk-CRITICAL","Theme parser error","thread 'main' panicked")),diag[-1500:]
    print("PASS",len(fields),"real modal previews, static snapshots and selected trial updates; no source writes",flush=True)
