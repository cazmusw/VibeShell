"""Run cached Settings controls test on an isolated compositor without personal devices, bus or files."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

def main(test_exe):
    binary=Path(test_exe).resolve(strict=True)
    assert os.getuid()!=0 and binary.is_file() and os.access(binary,os.X_OK)
    base=Path('/run/current-system/sw')
    args=['cached_settings_tests::cached_routes_follow_external_settings_without_overwriting_drafts','--ignored','--exact','--nocapture','--test-threads=1']
    with tempfile.TemporaryDirectory(prefix='mosaic-live-settings-',dir='/tmp') as tmp:
        root=Path(tmp);run=root/'run';run.mkdir(mode=0o700);cfg=root/'config';cfg.mkdir()
        (cfg/'rc.xml').write_text('<labwc_config/>');(cfg/'environment').write_text('');(cfg/'autostart').write_text('')
        home=root/'home';home.mkdir(mode=0o700);bus='unix:path='+str(run/'bus')
        env=dict(HOME=str(home),XDG_RUNTIME_DIR=str(run),XDG_CONFIG_HOME=str(cfg),XDG_DATA_DIRS=str(base/'share'),
                 PATH=str(base/'bin'),LANG='C.UTF-8',DBUS_SESSION_BUS_ADDRESS=bus,DBUS_SYSTEM_BUS_ADDRESS=bus,
                 GDK_BACKEND='wayland',WAYLAND_DISPLAY='wayland-0',WLR_BACKENDS='headless',WLR_HEADLESS_OUTPUTS='1',
                 WLR_RENDERER='pixman',GSK_RENDERER='cairo',WLR_LIBINPUT_NO_DEVICES='1',GTK_A11Y='none',
                 GTK_USE_PORTAL='0',GSETTINGS_BACKEND='memory',MOSAIC_PRIVATE_CLOCK='1')
        conf=root/'bus.conf';conf.write_text(f'<busconfig><type>session</type><auth>EXTERNAL</auth><listen>{bus}</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>')
        guard=[]
        with (root/'fixture.log').open('wb') as log:
            try:
                for command in [[str(base/'bin/dbus-daemon'),'--nofork','--config-file='+str(conf)],[str(base/'bin/labwc'),'-C',str(cfg)]]:
                    guard.append(subprocess.Popen(command,env=env,stdout=log,stderr=log))
                for _ in range(120):
                    if (run/'bus').is_socket() and (run/'wayland-0').is_socket(): break
                    time.sleep(.025)
                assert (run/'bus').is_socket() and (run/'wayland-0').is_socket()
                cmd=[shutil.which('bwrap') or str(base/'bin/bwrap'),'--die-with-parent','--unshare-pid','--unshare-net',
                     '--ro-bind','/nix/store','/nix/store','--ro-bind',str(base),str(base),'--dev','/dev','--proc','/proc',
                     '--dir','/etc','--ro-bind-try','/etc/fonts','/etc/fonts','--tmpfs','/tmp','--bind',tmp,tmp,
                     '--ro-bind',str(binary),'/tmp/mosaic-preview-test','--','/tmp/mosaic-preview-test',*args]
                result=subprocess.run(cmd,capture_output=True,text=True,timeout=20,env=env)
                print(result.stdout+result.stderr,end='');assert result.returncode==0 and '1 passed' in result.stdout
                assert not any(v in result.stderr for v in ('Gtk-CRITICAL','Gdk-CRITICAL','panicked at')),result.stderr
            finally:
                for child in reversed(guard):
                    child.terminate()
                    try: child.wait(2)
                    except subprocess.TimeoutExpired: child.kill();child.wait()
if __name__=='__main__':main(sys.argv[1])
