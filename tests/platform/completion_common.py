"""Check real layout state, monitor stats and the locally derived accent on a private desktop."""
import os
import tomllib

def run(root, cli, db, wait, png):
    def config(): return tomllib.loads(cli("config", "get").stdout)
    def stats(): return tomllib.loads(cli("wallpaper", "stats").stdout)
    def outputs(): return tomllib.loads(cli("outputs").stdout)["outputs"]
    def accent(): return db("org.mosaic.Shell1", "/org/mosaic/Shell1", "org.mosaic.Shell1.GetWallpaperAccent").stdout.strip()
    def patch(value): cli("config", "set", value)

    origin=config()
    patch("dock.enabled=false\npanel.edge='bottom'\npanel.height=50\npanel.all_outputs=false\npanel.background_color='#284159'\npanel.clock_format='date_time'\ntheme.density='compact'\ntheme.radius=6\ntheme.material='wallpaper_tint'\ntheme.surface_opacity=88\ntheme.animation_percent=75\ntheme.accent_source='wallpaper'")
    wait(lambda: not tomllib.loads(cli("dock","state").stdout)["visible"],"disable Dock")
    assert cli("dock","show",check=False).returncode
    wait(lambda:len([o for o in outputs() if o["panel_mapped"] and o["panel_height"]>=50])==1
         and sum(o["panel_mapped"] for o in outputs())==1,"one visible bottom panel with requested height")
    prev=config()["revision"]
    assert cli("config","set","dock.spacing=900",check=False).returncode and config()["revision"]==prev
    assert cli("config","set","theme.surface_opacity=40",check=False).returncode and config()["revision"]==prev
    clip=root/"accent-source.png";clip.write_bytes(png())
    parent=root/"config/mosaic-shell";file=parent/"wallpapers.toml";old=file.read_bytes() if file.exists() else None
    def write(body):
        temp=file.with_suffix(".alternate")
        temp.write_text(body);os.replace(temp,file)
    try:
        table=stats()
        assert table["schema_version"]==1 and table["output_count"]==2
        names=[o["connector"] for o in table["outputs"]]
        for c in names:assert c in {"HEADLESS-1","HEADLESS-2"}
        write("".join(f"[outputs.{c}]\ncolor=[98,60,159]\n" for c in names))
        wait(lambda: "623C9F" in accent() and all(o["kind"]=="color" for o in stats()["outputs"]),"real solid color and renderer report")
        write("".join(f'[outputs.{c}]\nimage="{clip}"\n' for c in names))
        wait(lambda: "187242" in accent(),"derived accent from applied artwork")
        wait(lambda: all(o["kind"]=="image" and o["state"]=="static" and o.get("width")==1 and o.get("height")==1 for o in stats()["outputs"]),"real image report")
        assert str(clip) not in cli("wallpaper","stats").stdout,"diagnostics disclosed file paths"
    finally:
        if old is not None: file.write_bytes(old)
        else: write("outputs={}\n")
    for group in ("dock","panel","theme"):cli("config","reset",group)
    assert config()["dock"]==origin["dock"] and config()["panel"]==origin["panel"]
    print("PASS: live Dock disable, single-output panel geometry, validated layout options, real per-output runtime, unmodified local pixels→accent")


def verify_policy(root,cli,db,wait,ffmpeg):
    import wallpaper_check
    file=root/"config/mosaic-shell/wallpapers.toml"; old=file.read_bytes()
    try:
        # Only the two synthetic outputs in the private headless compositor exist.
        wallpaper_check.prepare(root,str(ffmpeg))
        def row():
            return next((o for o in tomllib.loads(cli("wallpaper","stats").stdout)["outputs"] if o["connector"]=="HEADLESS-1"),{})
        def active():
            r=row()
            return r.get("kind")=="video" and r.get("state")=="running" and r.get("decoder_pid")
        def emit(key,on):db("org.freedesktop.login1","/Fixture","org.mosaic.TestSessionPolicy.Change",key,"true" if on else "false")
        def paused(reason):
            r=row()
            return r.get("state")=="paused" and r.get("reason")==reason and "decoder_pid" not in r
        wait(active,"actual decoder on virtual display")
        emit("lock",True);wait(lambda:paused("session_locked"),"own test session locked stops decoder")
        emit("sleep",True);wait(lambda:paused("sleeping"),"sleep takes precedence")
        emit("sleep",False);wait(lambda:paused("session_locked"),"wake does not bypass lock")
        emit("lock",False);wait(active,"test unlock starts actual decoder")
        print("PASS: real media decoder stops on private login1 lock/sleep, remains paused after wake, starts after unlock")
    finally:
        temp=file.with_suffix(".restore");temp.write_bytes(old);os.replace(temp,file)
