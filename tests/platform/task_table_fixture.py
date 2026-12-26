"""Run the 6000-row GTK table regression on a private display using synthetic rows only."""
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import tempfile
import time

binary = Path(sys.argv[1]).resolve(strict=True)
stress = 'table::stress::virtualized_model_retains_identity_across_six_thousand_rows'
actions = 'actions::policy::gui_tests::private_actions_dialog_roundtrip'
case = sys.argv[2] if len(sys.argv)>2 else stress
geometry = 'window::persistence::tests::geometry_reopens_at_last_nonmaximized_size'
pause = 'sampling::gtk_tests::pause_timer_manual_refresh_and_resume_use_real_sampler'
units = {'table-units': 'table::', 'sampling-units': 'sampling::gate::', 'history-units': 'workbench::history::tests::', 'backend-units': 'metrics::'}
if case not in {stress, actions, geometry, pause, *units}:
    raise SystemExit('Unknown private fixture')
base = Path('/run/current-system/sw')
bwrap = shutil.which('bwrap')
assert bwrap and os.getuid() != 0
with tempfile.TemporaryDirectory(prefix='mosaic-table-') as name:
    root = Path(name)
    for d in ('run', 'home', 'config', 'data', 'cache', 'state', 'lab', 'empty'):
        (root/d).mkdir(mode=0o700)
    for f in ('autostart', 'environment'):
        (root/'lab'/f).write_text('')
    (root/'lab/rc.xml').write_text('<labwc_config/>')
    addr = 'unix:path=' + str(root/'run/bus')
    conf = root/'bus.conf'
    conf.write_text('<busconfig><type>session</type><auth>EXTERNAL</auth><listen>'+addr+'</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>')
    env = dict(PATH=str(base/'bin'), HOME=str(root/'home'), LANG='C.UTF-8',
               XDG_RUNTIME_DIR=str(root/'run'), XDG_CONFIG_HOME=str(root/'config'),
               XDG_CONFIG_DIRS=str(root/'empty'), XDG_DATA_HOME=str(root/'data'),
               XDG_DATA_DIRS=str(base/'share'), XDG_STATE_HOME=str(root/'state'),
               XDG_CACHE_HOME=str(root/'cache'), DBUS_SESSION_BUS_ADDRESS=addr,
               DBUS_SYSTEM_BUS_ADDRESS=addr, GDK_BACKEND='wayland', GSK_RENDERER='cairo',
               WAYLAND_DISPLAY='wayland-0', WLR_BACKENDS='headless', WLR_RENDERER='pixman',
               WLR_HEADLESS_OUTPUTS='1', WLR_LIBINPUT_NO_DEVICES='1', GTK_A11Y='none',
               GTK_USE_PORTAL='0', GSETTINGS_BACKEND='memory', LP_NUM_THREADS='1')
    def wait(path, child):
        deadline = time.monotonic() + 8
        while not path.is_socket():
            if child.poll() is not None or time.monotonic() > deadline:
                raise RuntimeError('private display/bus failed to start')
            time.sleep(.025)
    children = []
    try:
        children.append(sp.Popen([base/'bin/dbus-daemon', '--nofork', '--config-file='+str(conf)],env=env,stdout=sp.DEVNULL,stderr=sp.DEVNULL))
        wait(root/'run/bus',children[-1])
        children.append(sp.Popen([base/'bin/labwc','-C',root/'lab'],env=env,stdout=sp.DEVNULL,stderr=sp.DEVNULL))
        wait(root/'run/wayland-0',children[-1])
        ps = [bwrap,'--die-with-parent','--unshare-pid','--unshare-net','--ro-bind','/nix/store','/nix/store','--ro-bind',base,base,'--proc','/proc','--dev','/dev','--dir','/etc','--ro-bind-try','/etc/fonts','/etc/fonts','--tmpfs','/tmp','--bind',root,root,'--ro-bind',binary,'/tmp/test']
        (root/'passwd').write_text(f'fixture:x:{os.getuid()}:{os.getgid()}:Fixture:{root}/home:/bin/false\n')
        (root/'group').write_text(f'fixture:x:{os.getgid()}:\n')
        ps += ['--ro-bind',str(root/'passwd'),'/etc/passwd','--ro-bind',str(root/'group'),'/etc/group']
        if case == actions:
            # No real pkexec or authorization agent: test only safe preparation/UI.
            inert = (base/'bin/true').resolve(strict=True)
            assert inert.is_relative_to('/nix/store')
            ps += ['--dir','/usr','--dir','/usr/bin','--ro-bind',inert,'/usr/bin/pkexec']
        args = [units[case], '--skip', stress] if case in units else ['--exact',case,'--ignored']
        ps += ['--','/tmp/test',*args,'--test-threads=1','--nocapture']
        result = sp.run(ps,env=env,timeout=60)
        sys.exit(result.returncode)
    finally:
        for child in reversed(children):
            child.terminate()
            try:
                child.wait(timeout=2)
            except sp.TimeoutExpired:
                child.kill()
                child.wait()
