"""Optional end-to-end NixOS test. Run as a regular user:
    python3 tests/platform/task_manager_workbench_smoke.py OUT_DIR BINARY en
Uses an isolated D-Bus, headless Labwc and private PID/network namespaces.
The requested output directory receives logs and a screenshot; no user processes
are modified. Requires labwc, grim, dbus-daemon, gdbus and bwrap.
"""
import os, subprocess, sys, time, tempfile, shutil
from pathlib import Path
out = Path(sys.argv[1]).resolve()
bin = Path(sys.argv[2]).resolve()
locale = sys.argv[3]
assert out.is_dir() and bin.is_file() and (locale in {'ru', 'en'}) and (os.getuid() != 0), 'use an existing output directory and binary, run as a normal user'
root = Path(tempfile.mkdtemp(prefix='tm-smoke-' + locale + '-', dir=out))
base = Path('/run/current-system/sw/bin')
for d in ['home', 'runtime', 'config', 'cache', 'share', 'state', 'empty', 'labwc']:
    (root / d).mkdir(mode=448)
(root / 'labwc/rc.xml').write_text('<labwc_config><windowRules><windowRule identifier="org.mosaic.TaskManager"><action name="ResizeTo" width="' + ('990' if locale == 'ru' else '670') + '" height="600"/></windowRule></windowRules></labwc_config>')
(root / 'labwc/autostart').write_text('')
(root / 'labwc/environment').write_text('')
addr = 'unix:path=' + str(root / 'runtime/session-bus')
(root / 'private.conf').write_text('<busconfig><type>session</type><auth>EXTERNAL</auth><listen>' + addr + '</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>')
env = {'PATH': str(base), 'LANG': 'C.UTF-8', 'MOSAIC_LANGUAGE': locale, 'HOME': str(root / 'home'), 'XDG_RUNTIME_DIR': str(root / 'runtime'), 'XDG_CONFIG_HOME': str(root / 'config'), 'XDG_CONFIG_DIRS': str(root / 'empty'), 'XDG_DATA_HOME': str(root / 'share'), 'XDG_DATA_DIRS': str(base.parent / 'share'), 'XDG_STATE_HOME': str(root / 'state'), 'XDG_CACHE_HOME': str(root / 'cache'), 'GDK_BACKEND': 'wayland', 'GSK_RENDERER': 'cairo', 'WAYLAND_DISPLAY': 'wayland-0', 'WLR_BACKENDS': 'headless', 'WLR_HEADLESS_OUTPUTS': '1', 'WLR_RENDERER': 'pixman', 'WLR_LIBINPUT_NO_DEVICES': '1', 'GTK_A11Y': 'none', 'GTK_USE_PORTAL': '0', 'GSETTINGS_BACKEND': 'memory', 'DBUS_SESSION_BUS_ADDRESS': addr, 'DBUS_SYSTEM_BUS_ADDRESS': addr}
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
bwrap = shutil.which('bwrap')
assert bwrap, 'bubblewrap is required; do not run without PID isolation'
sandbox = [bwrap, '--die-with-parent', '--unshare-pid', '--unshare-net', '--ro-bind', '/', '/', '--dev', '/dev', '--proc', '/proc', '--bind', str(root), str(root), '--']
try:
    launch([base / 'dbus-daemon', '--nofork', '--config-file=' + str(root / 'private.conf')], 'dbus')
    wait(lambda: (root / 'runtime/session-bus').is_socket())
    launch([base / 'labwc', '-C', root / 'labwc'], 'labwc')
    wait(lambda: (root / 'runtime/wayland-0').is_socket())
    proc = launch([*sandbox, bin, '--page', 'performance'], 'tasks')
    path = '/org/mosaic/TaskManager/window/1'
    wait(lambda: describe(path).returncode == 0)
    wait(lambda: 'performance' in describe(path).stdout)
    time.sleep(6)
    shot = root / 'performance.png'
    s = call([base / 'grim', '-o', 'HEADLESS-1', shot])
    assert s.returncode == 0 and shot.stat().st_size > 5000
    kinds = ['processes', 'details', 'history', 'startup', 'users', 'services', 'network', 'storage', 'gpu', 'power', 'system', 'settings', 'performance']
    for k in kinds:
        p = call([*sandbox, bin, '--page', k])
        assert p.returncode == 0, (k, p.stderr[-800:])
        wait(lambda: k in describe(path).stdout)
    bad = call([*sandbox, bin, '--page', 'does-not-exist'])
    assert bad.returncode != 0
    assert not (root / 'state/mosaic-task-manager/app-history-v1.tsv').exists(), 'history must be opt-in'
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
        print('runtime diagnostics:', log.read_text(errors='replace')[-1600:])
