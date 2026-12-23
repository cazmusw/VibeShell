"""Real synthetic ZIP smoke: python3 tests/platform/archive_window_smoke.py OUT_DIR BINARY en|ru.
Uses private HOME/XDG, Wayland Labwc, D-Bus, registryd, PID/network namespaces and
the application's packaged worker. Never use a personal archive for this test.
"""
import os, subprocess, sys, time, tempfile, shutil, re
from pathlib import Path
out = Path(sys.argv[1]).resolve()
bin = Path(sys.argv[2]).resolve()
locale = sys.argv[3]
assert out.is_dir() and bin.is_file() and (locale in {'ru', 'en'}) and (os.getuid() != 0), 'use an existing output directory and binary, run as a normal user'
root = Path(tempfile.mkdtemp(prefix='mosaic-archive-smoke-' + locale + '-', dir=out))
base = Path('/run/current-system/sw/bin')
for d in ['home', 'runtime', 'config', 'cache', 'share', 'state', 'empty', 'labwc']:
    (root / d).mkdir(mode=448)
(root / 'labwc/rc.xml').write_text('<labwc_config><windowRules><windowRule identifier="org.mosaic.Archive"><action name="ResizeTo" width="' + ('1050' if locale == 'ru' else '640') + '" height="600"/></windowRule></windowRules></labwc_config>')
if len(sys.argv)>5:
    cfg=root/'labwc/rc.xml'
    cfg.write_text(cfg.read_text().replace('</windowRules>','<windowRule title="File transfer"><action name="MoveTo" x="45" y="45"/><action name="ResizeTo" width="370" height="205"/></windowRule><windowRule identifier="org.mosaic.TransferReceiver"><action name="MoveTo" x="920" y="365"/><action name="ToggleAlwaysOnTop"/></windowRule></windowRules>'))
(root / 'labwc/autostart').write_text('')
(root / 'labwc/environment').write_text('')
addr = 'unix:path=' + str(root / 'runtime/session-bus')
(root / 'private.conf').write_text('<busconfig><type>session</type><auth>EXTERNAL</auth><listen>' + addr + '</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>')
env = {'PATH': str(base), 'LANG': 'C.UTF-8', 'MOSAIC_LANGUAGE': locale, 'HOME': str(root / 'home'), 'XDG_RUNTIME_DIR': str(root / 'runtime'), 'XDG_CONFIG_HOME': str(root / 'config'), 'XDG_CONFIG_DIRS': str(root / 'empty'), 'XDG_DATA_HOME': str(root / 'share'), 'XDG_DATA_DIRS': str(base.parent / 'share'), 'XDG_STATE_HOME': str(root / 'state'), 'XDG_CACHE_HOME': str(root / 'cache'), 'GDK_BACKEND': 'wayland', 'GSK_RENDERER': 'cairo', 'WAYLAND_DISPLAY': 'wayland-0', 'WLR_BACKENDS': 'headless', 'WLR_HEADLESS_OUTPUTS': '1', 'WLR_RENDERER': 'pixman', 'WLR_LIBINPUT_NO_DEVICES': '1', 'GTK_A11Y': 'atspi', 'AT_SPI_BUS_ADDRESS': addr, 'GTK_USE_PORTAL': '0', 'GSETTINGS_BACKEND': 'memory', 'DBUS_SESSION_BUS_ADDRESS': addr, 'DBUS_SYSTEM_BUS_ADDRESS': addr}
cfg=root/'config/mosaic-shell'
cfg.mkdir()
theme='light' if len(sys.argv)>4 and sys.argv[4]=='light' else 'dark'
(cfg/'config.toml').write_text('schema_version=2\nrevision=1\npins=[]\n[theme]\nmode="'+theme+'"\n')
procs = []
logs = []

def launch(args, label):
    f = (root / (label + '.log')).open('wb')
    logs.append(f)
    p = subprocess.Popen([str(a) for a in args], env=env, stdout=f, stderr=f)
    procs.append(p)
    return p

def wait(fn):
    end = time.monotonic() + 10
    while time.monotonic() < end:
        if fn():
            return
        assert all((p.poll() is None for p in procs)), [(str(p.args[0]), p.returncode) for p in procs]
        time.sleep(0.1)
    raise RuntimeError('timed out')

def call(args):
    return subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=10)

def atspi(dest, path, method, *args):
    return call([base / 'gdbus','call','--address',addr,'--dest',dest,'--object-path',path,'--method',method,*args])
def atspi_owner():
    p=atspi('org.a11y.atspi.Registry','/org/a11y/atspi/accessible/root','org.a11y.atspi.Accessible.GetChildren')
    hit=re.search(r"(':[0-9]+[.][0-9]+')",p.stdout)
    return hit[0].strip("'") if hit else None
def lookup_tool(name, pattern):
    system=shutil.which(name,path=str(base))
    if system: return system
    candidates=sorted(Path('/nix/store').glob(pattern))
    if not candidates: raise SystemExit('Missing test prerequisite: '+name)
    return str(candidates[-1])
registry=lookup_tool('at-spi2-registryd','*-at-spi2-core-*/libexec/at-spi2-registryd')
wtype=lookup_tool('wtype','*-wtype-*/bin/wtype')

bwrap = shutil.which('bwrap')
assert bwrap, 'bubblewrap is required'
sandbox = [bwrap, '--die-with-parent', '--unshare-pid','--unshare-net', '--ro-bind','/','/', '--dev','/dev','--proc','/proc','--bind',str(root),str(root),'--']
import zipfile
backup=root/'Fixture archive.zip'
with zipfile.ZipFile(backup,'w',compression=zipfile.ZIP_DEFLATED) as z:
    for name in ['Root notes.txt','src/main.rs','src/util.rs','docs/Отчёт.txt','A long file '+('x'*130)+'.txt']:
        z.writestr(name,'Synthetic archive GUI fixture: '+name)
original=backup.read_bytes()
def action(path,method,name, *tail):
    return call([base/'gdbus','call','--session','--dest','org.mosaic.Archive','--object-path',path,'--method','org.gtk.Actions.'+method,name,*tail])
def enabled(name):
    p=action(path,'Describe',name)
    return p.returncode==0 and '(true,' in p.stdout
def keys(*args):
    v=call([wtype,*args]);assert v.returncode==0,v.stderr
def invoke(k):
    v=action(path,'Activate',k,'[]','{}');assert v.returncode==0,v.stderr
def tree():
    nodes=['/org/a11y/atspi/accessible/root'];seen=set(nodes)
    for o in nodes:
        ch=atspi(owner,o,'org.a11y.atspi.Accessible.GetChildren')
        for d,p in re.findall(r"'(:[0-9.]+)', (?:objectpath )?'([^']+)'",ch.stdout):
            if d==owner and p not in seen and len(nodes)<500:
                nodes.append(p);seen.add(p)
    return atspi(owner,'/org/a11y/atspi/cache','org.a11y.atspi.Cache.GetItems').stdout
try:
    launch([base/'dbus-daemon','--nofork','--config-file='+str(root/'private.conf')],'dbus')
    wait(lambda:(root/'runtime/session-bus').is_socket())
    launch([registry],'registry')
    launch([base/'labwc','-C',root/'labwc'],'labwc')
    wait(lambda:(root/'runtime/wayland-0').is_socket())
    launch([*sandbox,bin,'--',backup],'archive')
    path='/org/mosaic/Archive/window/1'
    wait(lambda:enabled('extract'));wait(atspi_owner);owner=atspi_owner()
    snapshot=tree();(root/'tree.txt').write_text(snapshot)
    search='Filter archive contents' if locale=='en' else 'Фильтр содержимого'
    assert search in snapshot and 'Root notes.txt' in snapshot,(snapshot[:1200],root)
    # Capture the completed live listing, not a transient frame during a tab switch.
    invoke('details');invoke('tree')
    wait(lambda:enabled('extract'))
    first=tree();assert 'Root notes.txt' in first
    time.sleep(.28)
    shot=call([base/'grim','-o','HEADLESS-1',root/'archive-loaded.png']);assert shot.returncode==0 and (root/'archive-loaded.png').stat().st_size>5000
    # Navigate to an inferred folder via keyboard, not an internal test hook.
    keys('-s','150','-M','ctrl','-k','l','-m','ctrl','-s','150','-k','BackSpace','src','-k','Return')
    wait(lambda:enabled('up'))
    assert 'main.rs' in tree()
    invoke('back');wait(lambda:enabled('forward'))
    keys('-M','ctrl','-k','f','-m','ctrl','-s','120','main.rs','-s','260')
    current=tree();assert search in current
    read=False
    for seg in current.split("), (("):
        if search in seg and 'EditableText' in seg:
            node=re.findall(r"'(/org/[^']+)'",seg)[0]
            text=atspi(owner,node,'org.a11y.atspi.Text.GetText','0','7')
            read |= 'main.rs' in text.stdout
    assert read,'screen reader could not read keyboard-typed filter'
    invoke('details');invoke('tree')
    invoke('select-all');wait(lambda:enabled('copy'))
    if len(sys.argv)>5:
        assert locale=='en'
        from archive_drag_check import check
        pointer=Path(sys.argv[5]).resolve();receiver=Path(sys.argv[6]).resolve();assert pointer.is_file() and receiver.is_file()
        check(root=root,env=env,pointer=pointer,receiver=receiver,sandbox=sandbox,launch=launch,wait=wait,tree=tree,atspi=atspi,owner=owner,invoke=invoke,enabled=enabled,base=base,call=call)
        assert backup.read_bytes()==original
        sys.exit(0)
    # Existing app, separate tab; close and restore via keyboard actions.
    other=root/'Another.zip'
    with zipfile.ZipFile(other,'w') as z:z.writestr('other.txt','synthetic')
    v=call([*sandbox,bin,'--',other]);assert v.returncode==0
    wait(lambda:enabled('prev-tab'));invoke('close');wait(lambda:enabled('reopen'));invoke('reopen')
    wait(lambda:enabled('next-tab'));invoke('prev-tab')
    invoke('root') if enabled('root') else None
    status=action('/org/mosaic/Archive','Describe','archive-jobs');assert status.returncode==0 and 'version' in status.stdout and str(backup) not in status.stdout
    sample=call([base/'grim','-o','HEADLESS-1',root/'window.png']);assert sample.returncode==0 and (root/'window.png').stat().st_size>5000
    bad=call([*sandbox,bin,'--unsupported']);assert bad.returncode!=0
    # Trigger both Files integrations on another explicit target while the first archive is open.
    target=root/'CLI target.zip'
    with zipfile.ZipFile(target,'w') as z:z.writestr('unique-cli.txt','marker')
    v=call([*sandbox,bin,'--info','--',target]);assert v.returncode==0
    wait(lambda:enabled('extract'))
    content=tree()
    assert 'unique-cli.txt' in content and ('Format' in content or 'Формат' in content), 'details must show newly requested target'
    v=call([*sandbox,bin,'--convert','--',backup]);assert v.returncode==0
    time.sleep(.25);content=tree()
    assert str(backup) in content,'conversion must display the explicit source, not a previous tab'
    assert backup.read_bytes()==original
    config=root/'config/mosaic-archive/interface.json'
    if config.exists():
        import json
        p=json.loads(config.read_text());assert not p['session'] and not p['recent']
    print('PASS: real codec + private Wayland + AT-SPI. Archive root, inferred directories, history, typed filter, selection, tabs, no persisted archive paths or content change:',locale,root,flush=True)
finally:
    for p in reversed(procs):
        if p.poll() is None:
            p.terminate()
    for p in reversed(procs):
        try:
            p.wait(2)
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait(1)
    for f in logs:
        f.close()
    log = root / 'archive.log'
    if log.exists():
        txt=log.read_text(errors='replace'); print('runtime diagnostics:',txt[-1600:]); assert not any(v in txt for v in ['Gtk-CRITICAL','panicked at','Gtk-WARNING']),txt
