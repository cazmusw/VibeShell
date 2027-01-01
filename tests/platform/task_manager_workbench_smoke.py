"""Optional end-to-end NixOS test. Run as a regular user:
    python3 tests/platform/task_manager_workbench_smoke.py OUT_DIR BINARY en [TEST_BINARY|-] [LANGUAGE_FIXTURE]
Uses an isolated D-Bus, headless Labwc and private PID/network namespaces.
The requested output directory receives logs and a screenshot; no user processes
are modified. Requires Labwc, grim, dbus-daemon, gdbus, bwrap, wtype and at-spi2-registryd.
"""
import os, subprocess, sys, time, tempfile, shutil, re, json, struct
from pathlib import Path
out = Path(sys.argv[1]).resolve()
bin = Path(sys.argv[2]).resolve()
locale = sys.argv[3]
assert out.is_dir() and bin.is_file() and (locale in {'ru', 'en'}) and (os.getuid() != 0), 'use an existing output directory and binary, run as a normal user'
NATIVE_FAILURE = re.compile(r'(?:Gtk|Gdk|GLib-GObject|GLib|Gio)-CRITICAL|Finalizing Gtk\w+,?[^\n]*children left')
root = Path(tempfile.mkdtemp(prefix='tm-smoke-' + locale + '-', dir=out))
base = Path('/run/current-system/sw/bin')
for d in ['home', 'runtime', 'config', 'cache', 'share', 'state', 'empty', 'labwc']:
    (root / d).mkdir(mode=448)
# This override only configures the synthetic app session.
scale = os.environ.get('MOSAIC_TEST_TASK_SCALE','1')
assert scale in {'1','2'}
theme = os.environ.get('MOSAIC_TEST_THEME')
if theme:
    assert theme in {'light', 'dark'}
    cfg = root/'config/mosaic-shell'
    cfg.mkdir(exist_ok=True)
    (cfg/'config.toml').write_text(f'schema_version=2\nrevision=1\npins=[]\n[theme]\nmode="{theme}"\n')
(root / 'labwc/rc.xml').write_text('<labwc_config><windowRules><windowRule identifier="org.mosaic.TaskManager"><action name="ResizeTo" width="' + ('990' if locale == 'ru' else '670') + '" height="600"/></windowRule></windowRules></labwc_config>')
(root / 'labwc/autostart').write_text('')
(root / 'labwc/environment').write_text('')
addr = 'unix:path=' + str(root / 'runtime/session-bus')
(root / 'private.conf').write_text('<busconfig><type>session</type><auth>EXTERNAL</auth><listen>' + addr + '</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>')
env = {'PATH': str(base), 'LANG': 'C.UTF-8', 'MOSAIC_LANGUAGE': locale, 'HOME': str(root / 'home'), 'XDG_RUNTIME_DIR': str(root / 'runtime'), 'XDG_CONFIG_HOME': str(root / 'config'), 'XDG_CONFIG_DIRS': str(root / 'empty'), 'XDG_DATA_HOME': str(root / 'share'), 'XDG_DATA_DIRS': str(base.parent / 'share'), 'XDG_STATE_HOME': str(root / 'state'), 'XDG_CACHE_HOME': str(root / 'cache'), 'GDK_BACKEND': 'wayland', 'GSK_RENDERER': 'cairo', 'WAYLAND_DISPLAY': 'wayland-0', 'WLR_BACKENDS': 'headless', 'WLR_HEADLESS_OUTPUTS': '1', 'WLR_RENDERER': 'pixman', 'WLR_LIBINPUT_NO_DEVICES': '1', 'GTK_A11Y': 'atspi', 'AT_SPI_BUS_ADDRESS': addr, 'GTK_USE_PORTAL': '0', 'GSETTINGS_BACKEND': 'memory', 'DBUS_SESSION_BUS_ADDRESS': addr, 'DBUS_SYSTEM_BUS_ADDRESS': addr}
language_fixture = Path(sys.argv[5]).resolve() if len(sys.argv)>5 else None
if language_fixture:
    assert language_fixture.is_file()
    env.pop('MOSAIC_LANGUAGE')
    config=root/'config/mosaic-shell'
    config.mkdir(exist_ok=True)
    (config/'config.toml').write_text('schema_version=2\nrevision=1\npins=[]\n[general]\nlanguage="'+locale+'"\n')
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

def describe(path):
    return call([base / 'gdbus', 'call', '--session', '--dest', 'org.mosaic.TaskManager', '--object-path', path, '--method', 'org.gtk.Actions.Describe', 'page'])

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
registry=os.environ.get('MOSAIC_TEST_REGISTRY') or lookup_tool('at-spi2-registryd','*-at-spi2-core-*/libexec/at-spi2-registryd')
assert Path(registry).is_file()
wtype=lookup_tool('wtype','*-wtype-*/bin/wtype')

bwrap = shutil.which('bwrap')
assert bwrap, 'bubblewrap is required; do not run without PID isolation'
# Do not expose the real home, processes, system bus, network, or mutable system configuration.
sandbox = [bwrap, '--die-with-parent', '--unshare-user', '--unshare-pid', '--unshare-net',
    '--ro-bind', '/nix/store', '/nix/store', '--ro-bind', str(base.parent), str(base.parent),
    '--proc','/proc','--dev','/dev','--dir','/etc','--ro-bind-try','/etc/fonts','/etc/fonts',
    '--tmpfs','/tmp','--bind',str(root),str(root)]
(root/'passwd').write_text(f'fixture:x:{os.getuid()}:{os.getgid()}:Fixture:{root}/home:/bin/false\n')
(root/'group').write_text(f'fixture:x:{os.getgid()}:\n')
sandbox += ['--ro-bind',str(root/'passwd'),'/etc/passwd','--ro-bind',str(root/'group'),'/etc/group']
for executable in [bin, *[Path(x).resolve(strict=True) for x in sys.argv[4:6] if x != '-']]:
    if not executable.is_relative_to('/nix/store'):
        sandbox.extend(['--ro-bind',str(executable),str(executable)])
sandbox.append('--')
try:
    launch([base / 'dbus-daemon', '--nofork', '--config-file=' + str(root / 'private.conf')], 'dbus')
    wait(lambda: (root / 'runtime/session-bus').is_socket())
    launch([registry], 'a11y-registry')
    launch([base / 'labwc', '-C', root / 'labwc'], 'labwc')
    wait(lambda: (root / 'runtime/wayland-0').is_socket())
    if 'MOSAIC_TEST_TASK_SCALE' in os.environ:
        randr=lookup_tool('wlr-randr','*-wlr-randr-*/bin/wlr-randr')
        result=call([randr,'--output','HEADLESS-1','--custom-mode',f'{1280*int(scale)}x{800*int(scale)}@60Hz','--scale',scale])
        assert result.returncode==0,result.stderr
        actual=call([randr]); assert re.search(r'(?m)^\s*Scale:\s+'+scale+r'(?:\.0+)?\s*$',actual.stdout),actual.stdout
    proc = launch([*sandbox, bin, '--page', 'performance'], 'tasks')
    path = '/org/mosaic/TaskManager/window/1'
    wait(lambda: describe(path).returncode == 0)
    wait(lambda: 'performance' in describe(path).stdout)
    wait(atspi_owner)
    owner=atspi_owner()
    # GTK exports accessibility objects lazily: discover the real tree, not just
    # the initial cache entry for the window. Restricted to this test application.
    def tree():
        paths=['/org/a11y/atspi/accessible/root']; seen=set(paths)
        for obj in paths:
            children=atspi(owner,obj,'org.a11y.atspi.Accessible.GetChildren')
            for dest,node in re.findall(r"'(:[0-9.]+)', (?:objectpath )?'([^']+)'",children.stdout):
                if dest==owner and node not in seen and len(paths)<600:
                    paths.append(node);seen.add(node)
        return paths
    nodes=tree()
    cache=atspi(owner,'/org/a11y/atspi/cache','org.a11y.atspi.Cache.GetItems')
    assert cache.returncode==0,cache.stderr
    (root/'atspi.txt').write_text(cache.stdout)
    search='Search this page' if locale=='en' else 'Поиск по текущему разделу'
    assert search in cache.stdout,(len(nodes),cache.stdout[:420])
    def keyboard(*args):
        sent=call([wtype,*args]);assert sent.returncode==0,sent.stderr
    keyboard('-s','200','-M','ctrl','-k','f','-m','ctrl','-s','200','uid:0','-s','150')
    time.sleep(.2)
    found=False
    for seg in cache.stdout.split("), (("):
        if search not in seg or 'EditableText' not in seg: continue
        paths=re.findall(r"'(/org/[^']+)'",seg);node=paths[0]
        count=atspi(owner,node,'org.freedesktop.DBus.Properties.Get','org.a11y.atspi.Text','CharacterCount')
        value=atspi(owner,node,'org.a11y.atspi.Text.GetText','0','5')
        assert '<5>' in count.stdout, count.stdout
        if 'uid:0' in value.stdout:
            found=True;break
    assert found,'Ctrl+F and keyboard typing did not reach an AT-SPI text field'
    keyboard('-M','ctrl','-k','a','-m','ctrl','-k','BackSpace')
    print('PASS: visible navigation and keyboard search exposed to AT-SPI in private session',flush=True)
    time.sleep(3)

    shot = root / 'performance.png'
    s = call([base / 'grim', '-o', 'HEADLESS-1', shot])
    assert s.returncode == 0 and shot.stat().st_size > 5000
    kinds = ['processes', 'details', 'history', 'startup', 'users', 'services', 'network', 'storage', 'gpu', 'power', 'system', 'settings', 'performance']
    for k in kinds:
        p = call([*sandbox, bin, '--page', k])
        assert p.returncode == 0, (k, p.stderr[-800:])
        wait(lambda: k in describe(path).stdout)
        if k in ('processes', 'details'):
            time.sleep(.35)
            if k == 'processes':
                tree()
                names = atspi(owner,'/org/a11y/atspi/cache','org.a11y.atspi.Cache.GetItems')
                assert names.returncode == 0, names.stderr
                expected = ('Run new task', 'End task', 'More commands') if locale == 'en' else ('Запустить новую задачу', 'Завершить задачу', 'Дополнительные команды')
                for label in expected:
                    assert label in names.stdout, ('missing named page command', label)
                (root/'atspi-processes.txt').write_text(names.stdout)
            image=root/(k+'.png')
            assert call([base/'grim','-o','HEADLESS-1',image]).returncode==0 and image.stat().st_size>5000
    # New navigation is exposed as read-only window actions.
    def invoke(action, argv="[]"):
        result=call([base/'gdbus','call','--session','--dest','org.mosaic.TaskManager',
            '--object-path',path,'--method','org.gtk.Actions.Activate',action,argv,'{}'])
        assert result.returncode==0,(action,result.stderr)
    invoke('related-processes',"[<'uid:0'>]")
    wait(lambda:'details' in describe(path).stdout)
    keyboard('-s','100','-M','ctrl','-k','Page_Down','-m','ctrl','-s','100')
    wait(lambda:'services' in describe(path).stdout)
    invoke('related-service'," [<(false, 'example.service')>]")
    wait(lambda:'services' in describe(path).stdout)
    if len(sys.argv)>4 and sys.argv[4] != '-':
        fixture=Path(sys.argv[4]).resolve()
        result=subprocess.run([*sandbox,str(fixture),'--exact','table::stress::virtualized_model_retains_identity_across_six_thousand_rows','--ignored','--nocapture'],env=env,capture_output=True,text=True,timeout=45)
        (root/'stress.log').write_text(result.stdout+'\n'+result.stderr)
        assert result.returncode==0 and '1 passed' in result.stdout, (result.stdout,result.stderr)
        assert not NATIVE_FAILURE.search(result.stderr), result.stderr
        assert 'PASS grouped category headers remain free of column cells' in result.stdout, result.stdout
        print(result.stdout.strip(),flush=True)
    if language_fixture:
        other='en' if locale=='ru' else 'ru'
        invoke('related-processes',"[<'uid:0'>]")
        wait(lambda:'details' in describe(path).stdout)
        invoke('paused')
        swap=call([*sandbox,language_fixture,addr,other]);assert swap.returncode==0,swap.stderr
        path='/org/mosaic/TaskManager/window/2'
        wait(lambda:'details' in describe(path).stdout)
        pause=call([base/'gdbus','call','--session','--dest','org.mosaic.TaskManager','--object-path',path,'--method','org.gtk.Actions.Describe','paused'])
        assert 'true' in pause.stdout, pause.stdout
        tree()
        translated=atspi(owner,'/org/a11y/atspi/cache','org.a11y.atspi.Cache.GetItems')
        title='Search this page' if other=='en' else 'Поиск по текущему разделу'
        matched=False
        for seg in translated.stdout.split("), (("):
            if title in seg and 'EditableText' in seg:
                node=re.findall(r"'(/org/[^']+)'",seg)[0]
                value=atspi(owner,node,'org.a11y.atspi.Text.GetText','0','5')
                if 'uid:0' in value.stdout:
                    matched=True
        assert matched,'language did not update or current query lost'
        print('PASS: live language, page, pause and search survived a real Shell1 notification',flush=True)
    bad = call([*sandbox, bin, '--page', 'does-not-exist'])
    assert bad.returncode != 0
    assert not list((root/'state/mosaic-task-manager').glob('app-history-v*')), 'history must be opt-in'
    # Allowlist the numeric evidence that may leave this synthetic guest.
    geometry={}
    for page in ('processes','details','performance'):
        data=(root/(page+'.png')).read_bytes()
        assert data[:8] == b'\x89PNG\r\n\x1a\n' and data[12:16] == b'IHDR',page
        geometry[page]=struct.unpack('>II',data[16:24])
        if 'MOSAIC_TEST_TASK_SCALE' in os.environ:
            assert geometry[page] == (1280*int(scale),800*int(scale)),(page,geometry[page])
    metrics={}
    if len(sys.argv)>4 and sys.argv[4] != '-':
        profile=next((x for x in (root/'stress.log').read_text().splitlines() if x.startswith('PROFILE ')), None)
        assert profile is not None, 'fixture did not measure real GTK frames'
        metrics={k:float(v) for k,v in re.findall(r'([a-z0-9_]+)=([0-9]+(?:[.][0-9]+)?)',profile)}
        assert metrics['samples']==40 and metrics['rows']==6000 and metrics['bound_cells']>0 and metrics['frame_intervals']>=25
    (root/'ui-report.json').write_text(json.dumps({'locale':locale,'theme':theme or 'system','output_scale':int(scale),'capture_pixels':geometry,'live_pages':len(kinds),'named_process_commands':3,'keyboard_search':True,'stress':metrics},indent=2))
    print('PASS', locale, '13 live routed states + rejection + opt-in history;', root, flush=True)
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
    log = root / 'tasks.log'
    if log.exists():
        log_text=log.read_text(errors='replace')
        print('runtime diagnostics:',log_text[-1600:])
        assert not NATIVE_FAILURE.search(log_text), 'native critical or orphaned GTK children in Task Manager'
