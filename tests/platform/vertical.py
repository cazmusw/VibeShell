"""Launch the real UI/backend on an isolated bus and headless compositor."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import tomllib
from urllib.parse import quote

from session_isolation import exercise_session, fixture_environment

p=argparse.ArgumentParser()
for name in ['labwc','shell','services','ctl','probe','report']:p.add_argument('--'+name,required=True)
p.add_argument('--fixture-bus-dir', type=Path, help=argparse.SUPPRESS)
p.add_argument('--grim')
p.add_argument('--swaybg')
p.add_argument('--screenshot')
p.add_argument('--session')
p.add_argument('--interrupt-session',action='store_true')
p.add_argument('--tray-external',action='store_true')
p.add_argument('--overflow',action='store_true')
p.add_argument('--calendar',action='store_true')
p.add_argument('--control-center',action='store_true')
p.add_argument('--atspi-registry', type=Path, help='Private registry executable for semantic GUI fixtures')
p.add_argument('--notifications',action='store_true')
p.add_argument('--notification-history',action='store_true')
p.add_argument('--session-actions',action='store_true')
p.add_argument('--launcher-check', action='store_true')
p.add_argument('--alt-tab')
p.add_argument('--files')
p.add_argument('--files-dnd', help='Run only the private, full-screen GTK Files drag-and-drop fixture')
p.add_argument('--files-trash')
p.add_argument('--mime-data')
p.add_argument('--pulseaudio')
p.add_argument('--pactl')
p.add_argument('--pacat')
p.add_argument('--hardware-fixture',action='store_true')
p.add_argument('--wifi-fixture')
p.add_argument('--bluetooth-fixture')
p.add_argument('--brightness-fixture')
p.add_argument('--power-fixture')
p.add_argument('--temperatures', action='store_true')
p.add_argument('--cards',action='store_true')
p.add_argument('--live-cards',action='store_true')
p.add_argument('--dbusmenu',action='store_true')
p.add_argument('--wtype')
p.add_argument('--tray',action='store_true')
p.add_argument('--tray-fixture')
p.add_argument('--monitors',action='store_true')
p.add_argument('--dock-behavior',action='store_true')
p.add_argument('--dock-hover-geometry',action='store_true')
p.add_argument('--dock-close',action='store_true')
p.add_argument('--task-manager')
p.add_argument('--dock-edges',action='store_true')
p.add_argument('--drop-fixture')
p.add_argument('--desktop-icons', action='store_true')
p.add_argument('--wallpaper', action='store_true')
p.add_argument('--wallpaper-test-pulse-bin',type=Path,help='Private null-sink spectrum fixture only')
p.add_argument('--wallpaper-video')
p.add_argument('--wallpaper-live',help='Path to packaged isolated Web renderer')
p.add_argument('--wallpaper-shared-video', action='store_true')
p.add_argument('--wl-copy')
p.add_argument('--gvfsd')
p.add_argument('--gio')
p.add_argument('--confirm-trash-delete',action='store_true')
p.add_argument('--pointer')
p.add_argument('--randr')
p.add_argument('--scale',type=float,default=1)
a=p.parse_args()
if a.files_dnd and not (a.pointer and a.wtype and a.grim and a.atspi_registry):
    p.error('--files-dnd requires a virtual pointer, keyboard, screenshot tool and private AT-SPI registry')
if a.notifications and not (a.pointer and a.grim and a.randr):
    p.error('--notifications requires --pointer, --grim and --randr')
if a.notification_history and not (a.pointer and a.grim and a.wtype):
    p.error('--notification-history requires --pointer, --grim and --wtype')
if a.session_actions and not (a.pointer and a.grim):
    p.error('--session-actions requires --pointer and --grim')
if (a.pulseaudio or a.hardware_fixture) and not a.pointer:
    p.error('Audio fixture checks require --pointer')
if a.desktop_icons and not (a.pointer and a.grim and a.wtype and a.wl_copy):
    p.error('--desktop-icons requires --pointer, --grim, --wtype and --wl-copy')
if a.wallpaper and not a.grim:
    p.error('--wallpaper requires --grim')
if a.wallpaper_shared_video and not (a.wallpaper and a.wallpaper_video):
    p.error('--wallpaper-shared-video requires --wallpaper and --wallpaper-video')
if a.fixture_bus_dir is None:
    with tempfile.TemporaryDirectory(prefix='mosaic-private-bus-') as bus_dir:
        config = Path(bus_dir) / 'bus.conf'
        address = 'unix:path=' + quote(str(Path(bus_dir) / 'bus'), safe='/')
        config.write_text(
            '<busconfig><type>session</type><listen>' + address
            + '</listen><auth>EXTERNAL</auth><policy context="default">'
              '<allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/>'
              '</policy></busconfig>'
        )
        env = os.environ.copy()
        for key in ("DBUS_SESSION_BUS_ADDRESS", "DBUS_SYSTEM_BUS_ADDRESS"):
            env.pop(key, None)
        raise SystemExit(subprocess.call(
            ['dbus-run-session', '--config-file=' + str(config), '--', sys.executable,
             __file__, *sys.argv[1:], '--fixture-bus-dir', bus_dir],
            env=env,
        ))

def wait(check,seconds=12):
    end=time.monotonic()+seconds
    while True:
        value=check()
        if value:return value
        if time.monotonic()>end:raise TimeoutError('vertical slice condition timed out')
        time.sleep(.05)

with tempfile.TemporaryDirectory(prefix='mosaic-vertical-') as directory:
    root=Path(directory);runtime=root/'runtime';runtime.mkdir(mode=0o700)
    cfg=root/'labwc';cfg.mkdir();(cfg/'rc.xml').write_text('<labwc_config/>\n');(cfg/'autostart').write_text('');(cfg/'environment').write_text('')
    if a.task_manager:
        from xml.sax.saxutils import quoteattr
        command = quoteattr(a.task_manager)
        (cfg/'rc.xml').write_text(
            '<labwc_config><keyboard><keybind key="C-S-Escape">'
            f'<action name="Execute" command={command}/>'
            '</keybind></keyboard></labwc_config>\n')
    if a.files:
        (cfg/'rc.xml').write_text(
            '<labwc_config><windowRules>'
            '<windowRule identifier="org.mosaic.TransferReceiver">'
            '<action name="MoveTo" x="930" y="400" />'
            '<action name="ToggleAlwaysOnTop" />'
            '</windowRule></windowRules></labwc_config>\n')
    if a.files_dnd:
        (cfg/'rc.xml').write_text('<labwc_config><windowRules><windowRule identifier="org.mosaic.Files">'
                                  '<action name="ToggleFullscreen"/></windowRule></windowRules></labwc_config>\n')
    if a.alt_tab:
        subprocess.run([sys.executable, a.alt_tab, '--config', cfg/'rc.xml', '--apply'],
                       check=True, timeout=5)
    if a.monitors:
        (cfg/'rc.xml').write_text(
            '<labwc_config><keyboard>'
            '<keybind key="F8"><action name="MoveToOutput" output="HEADLESS-1" /></keybind>'
            '<keybind key="F9"><action name="MoveToOutput" output="HEADLESS-2" /></keybind>'
            '</keyboard></labwc_config>\n')
    apps=root/'share/applications';apps.mkdir(parents=True)
    (apps/'mosaic-stage-0-probe.desktop').write_text('[Desktop Entry]\nType=Application\nName=Mosaic fixture\nExec="'+a.probe+'" --hold-window\nIcon=application-x-executable\n')
    if a.launcher_check:
        import launcher_check
        launcher_check.prepare(apps, root, sys.executable, a.probe)
    if a.files:
        from shutil import copyfile
        desktop = Path(__file__).resolve().parents[2] / 'assets/org.mosaic.Files.desktop'
        copyfile(desktop, apps / desktop.name)
    if a.interrupt_session:
        from interrupt_session import desktop_files
        desktop_files(apps,root,sys.executable,a.probe)
    if a.dock_behavior:
        for ident,name in [('mosaic-a.desktop','Alpha'),('mosaic-b.desktop','Beta')]:
            (apps/ident).write_text('[Desktop Entry]\nType=Application\nName='+name+'\nExec=\"'+a.probe+'\" --hold-window\nIcon=application-x-executable\n')
    if a.drop_fixture:
        marker = root / 'unexpected-launch'
        canary = root / 'launch-canary.py'
        canary.write_text(f'from pathlib import Path\nPath({str(marker)!r}).touch()\n')
        launcher = apps / 'tools/editor.desktop'
        launcher.parent.mkdir()
        launcher.write_text(f'[Desktop Entry]\nType=Application\nName=Drop test editor\nExec="{sys.executable}" "{canary}"\n')
    config=root/'config/mosaic-shell';config.mkdir(parents=True)
    config_file=config/'config.toml';config_file.write_text('schema_version=1\nrevision=0\npins=[]\n')
    # Even a graphical smoke test loads providers and desktop integration.
    # Isolate all implicit bus and audio connections before starting any binaries.
    (root / 'home').mkdir()
    (root / 'empty').mkdir()
    env = fixture_environment(os.environ, root, a.fixture_bus_dir,
                              outputs=2 if (a.monitors or a.wallpaper) else 1)
    if a.atspi_registry:
        # Keep accessibility events off the login session's bus just like the test compositor.
        env["AT_SPI_BUS_ADDRESS"] = env["DBUS_SESSION_BUS_ADDRESS"]
        env["GTK_A11Y"] = "atspi"
    if a.files:
        env['PATH'] = f'{Path(a.files).parent}:{env["PATH"]}'
    if a.bluetooth_fixture:
        env['MOSAIC_BLUETOOTH_PAIRING']='1'
    if a.brightness_fixture:
        import brightness_check
        brightness_check.prepare(env, root)
    if os.environ.get('MOSAIC_WAYLAND_TRACE'):env['WAYLAND_DEBUG']='client'
    if a.gvfsd:
        uri_marker=root/'trash-opened'
        handler=root/'trash-handler.py'
        handler.write_text(f'from pathlib import Path\nimport sys\nPath({str(uri_marker)!r}).write_text(sys.argv[1])\n')
        (apps/'mosaic-trash-handler.desktop').write_text(
            f'[Desktop Entry]\nType=Application\nName=Trash handler fixture\n'
            f'Exec="{sys.executable}" "{handler}" %u\nMimeType=x-scheme-handler/trash;\n')
        (root/'config/mimeapps.list').write_text(
            '[Default Applications]\nx-scheme-handler/trash=mosaic-trash-handler.desktop;\n')
    if a.desktop_icons:
        import desktop_icons_check
        desktop_icons_check.prepare(root, env, apps)
    children=[];logs=[]
    def spawn(exe):
        log=(root/(Path(exe).name+str(len(children))+'.log')).open('w+')
        logs.append(log);child=subprocess.Popen([exe],env=env,stdout=log,stderr=log);children.append(child);return child
    def ctl(*args,ok=True):
        result=subprocess.run([a.ctl,*args],env=env,capture_output=True,text=True,timeout=5)
        if ok and result.returncode:raise RuntimeError(result.stderr)
        return result
    def windows():
        result=ctl('windows',ok=False)
        if result.returncode:return []
        return [line.split('\t') for line in result.stdout.splitlines()]
    def fixture():return next((w for w in windows() if w[2]=='"mosaic-stage-0-probe"'),None)
    def bus(name,path,interface,method):
        return subprocess.run(['busctl','--user','--timeout=2s','call',name,path,interface,method],env=env,capture_output=True,text=True,timeout=4)
    try:
        if a.atspi_registry:
            registry = spawn(a.atspi_registry)
            wait(lambda: registry.poll() is None and
                 'org.a11y.atspi.Registry' in bus('org.freedesktop.DBus','/org/freedesktop/DBus',
                                                   'org.freedesktop.DBus','ListNames').stdout)
        log=(root/'labwc.log').open('w+');logs.append(log)
        compositor=subprocess.Popen([a.labwc,'--config-dir',str(cfg)],env=env,stdout=log,stderr=log);children.append(compositor)
        def compositor_ready():
            if compositor.poll() is not None:
                raise RuntimeError(f"Labwc exited before starting ({compositor.returncode})")
            return (runtime / 'wayland-0').is_socket()

        wait(compositor_ready)
        if a.files_dnd:
            from files_dnd_check import run
            run(a, env, root, children, logs, wait)
            raise SystemExit(0)  # Existing finally still shuts down our private compositor and bus clients.
        if a.monitors:
            subprocess.run([a.randr,'--output','HEADLESS-1','--custom-mode','1280x720@60Hz','--pos=-1280,0','--output','HEADLESS-2','--custom-mode','1920x1080@60Hz','--scale','1.5','--pos','0,0'],env=env,check=True,timeout=6)
        if a.overflow:
            subprocess.run([a.randr,"--output","HEADLESS-1","--custom-mode","640x480@60Hz"],env=env,check=True,timeout=5)
        if a.scale!=1:
            subprocess.run([a.randr,'--output','HEADLESS-1','--custom-mode','2560x1440@60Hz','--scale',str(a.scale)],env=env,check=True,timeout=5)
        external_fixture=None
        if a.tray_external:
            log=(root/'external-watcher.log').open('w+');logs.append(log)
            external_fixture=subprocess.Popen([a.tray_fixture,'--watcher'],env=env,stdout=log,stderr=log);children.append(external_fixture)
            wait(lambda:bus('org.mosaic.TrayFixture','/Fixture','org.mosaic.TrayFixture','Events').returncode==0)
        if a.gvfsd:
            log=(root/'gvfsd.log').open('w+');logs.append(log)
            daemon=subprocess.Popen([a.gvfsd,'--no-fuse'],env=env,stdout=log,stderr=log)
            children.append(daemon)
            wait(lambda:bus('org.freedesktop.DBus','/org/freedesktop/DBus',
                            'org.freedesktop.DBus','ListNames').stdout.find('org.gtk.vfs.Daemon')>=0)
        if a.pulseaudio:
            from audio_check import start
            pulse=start(a,env,root,children,logs,wait)
        if a.hardware_fixture:
            from hardware_pactl import initial_state
            fixture_path=root/'audio-hardware.json'
            initial_state(fixture_path)
            env['MOSAIC_HARDWARE_FIXTURE']=str(fixture_path)
        if a.notifications:
            from notifications_check import NotificationCheck
            notifications = NotificationCheck(env['DBUS_SESSION_BUS_ADDRESS'])
        if a.wallpaper:
            import wallpaper_check
            wallpaper_check.prepare(root, a.wallpaper_video, a.wallpaper_shared_video)
            if a.swaybg:
                background = subprocess.Popen([a.swaybg, '-c', '#1e1e2e'], env=env)
                children.append(background)
                wait(lambda: wallpaper_check.pixel(a, env, 'HEADLESS-1') == (30, 30, 46))
        backend=spawn(a.services);ui=spawn(a.shell)
        wait(lambda:bus('org.mosaic.Shell1','/org/mosaic/Shell1','org.mosaic.Shell1','GetHealth').returncode==0)
        check_restored_layout = None
        if a.desktop_icons:
            check_restored_layout = desktop_icons_check.run(a, root, env, children, ctl, wait, windows)
        if a.wallpaper:
            if a.wallpaper_shared_video:
                wallpaper_check.run_shared(a, env, ctl, wait, ui, fixture)
            else:
                wallpaper_check.run(a, env, ctl, wait, ui)
            if a.wallpaper_live:
                import wallpaper_live_outputs
                wallpaper_live_outputs.run(a,env,wait,ui)
        if a.notifications:
            notifications.run(a, env, children, wait)
        if a.notification_history:
            from notification_history_check import run
            run(a, env, children, ctl, wait, config_file)
        if a.dock_behavior:
            wait(lambda:tomllib.loads(ctl('dock','state').stdout)['width']>0)
            assert tomllib.loads(ctl('dock','state').stdout)['layout_revision']>0, 'Empty Dock did not construct its Applications button'
        assert bus('org.mosaic.Services1','/org/mosaic/Services1','org.mosaic.Services1','GetSnapshot').returncode==0
        for name,leaf in [('Shell1','shell1.xml'),('Services1','services1.xml')]:
            xml=subprocess.run(['busctl','--user','--xml-interface','introspect','org.mosaic.'+name,'/org/mosaic/'+name],env=env,capture_output=True,text=True,check=True,timeout=5)
            (Path(a.report).parent/leaf).write_text(xml.stdout)
        duplicate=subprocess.run([a.shell],env=env,capture_output=True,timeout=5);assert duplicate.returncode!=0
        duplicate_backend=subprocess.run([a.services],env=env,capture_output=True,timeout=5);assert duplicate_backend.returncode!=0
        assert '\tshell\tdbus_start_failed\t1' in ctl('logs').stdout
        assert '\tservices\texit\t1' in ctl('logs').stdout
        def dialog():
            return tomllib.loads(ctl('dialog','state').stdout)
        ctl('launcher')
        wait(lambda:dialog()['mapped'] and dialog()['kind']=='launcher')
        if a.grim and a.screenshot:
            time.sleep(.2)
            subprocess.run([a.grim,'-o','HEADLESS-1',a.screenshot],env=env,check=True,timeout=5)
        ctl('dialog','close')
        wait(lambda:not dialog()['mapped'])
        # Settings is an independent xdg-toplevel, not a shell-owned overlay.
        def settings_window():
            return next((row for row in windows() if len(row)==5 and
                         row[2]=='"org.mosaic.Settings"' and row[4]=='false'),None)
        ctl('settings')
        settings_key=wait(settings_window)[:2]
        ctl('window','close',*settings_key)
        wait(lambda:not settings_window())
        if a.launcher_check:
            launcher_check.run(ctl, wait, fixture, root, a.wtype, env, native=a if a.atspi_registry else None)
            w = wait(fixture)
        else:
            ctl('launch','mosaic-stage-0-probe.desktop');w=wait(fixture)
        epoch,ident=w[:2]
        ctl('window','minimize',epoch,ident);wait(lambda:(f:=fixture()) and f[4]=='true')
        ctl('window','activate',epoch,ident);wait(lambda:(f:=fixture()) and f[3]=='true' and f[4]=='false')
        ctl('pin','mosaic-stage-0-probe.desktop')
        wait(lambda:'mosaic-stage-0-probe.desktop' in tomllib.loads(config_file.read_text())['pins'])
        if a.overflow:
            from overflow_check import run
            run(a,env,children,logs,ctl,wait)
        if a.calendar:
            from calendar_check import run
            run(a,env,children,logs,ctl,wait)
        if a.control_center:
            from control_center_check import run
            run(a,env,children,ctl,wait,config_file)
        if a.temperatures:
            from temperatures_check import run
            run(a,env,children,ctl,wait)
        if a.alt_tab:
            from alt_tab_check import run
            run(a,env,children,ctl,wait,windows,(epoch,ident))
        if a.pulseaudio:
            from audio_check import run
            run(a,env,root,children,logs,ctl,wait,pulse)
        if a.pacat:
            from playback_check import run
            run(a,env,children,ctl,wait)
        if a.hardware_fixture:
            from hardware_check import run
            run(a,env,fixture_path,children,ctl,wait)
        if a.cards:
            from cards import run
            run(a,env,children,logs,ctl,wait,windows)
        if a.dbusmenu:
            from menu import run
            backend=run(a,env,children,logs,ctl,wait,backend,spawn,fixture)
        if a.tray:
            from tray import run
            run(a,env,children,logs,ctl,wait,external_fixture)
            if not a.tray_external:
                backend.kill();backend.wait(timeout=5)
                wait(lambda:not tomllib.loads(ctl('tray','state').stdout)['available'])
                backend=spawn(a.services)
                run(a,env,children,logs,ctl,wait)
                report=Path(a.report).parent/'tray.json';data=json.loads(report.read_text());data['backend_restart_recovered']=True;report.write_text(json.dumps(data,indent=2)+'\n')
        if a.monitors:
            from monitors import run
            run(a,env,ctl,wait,fixture)
        if a.dock_behavior:
            from dock_behavior import run
            run(a,env,children,logs,ctl,wait,fixture,windows,config_file)
        if a.dock_hover_geometry:
            from dock_hover_geometry import run
            run(a,env,children,logs,ctl,wait,windows)
        if a.dock_edges:
            from dock_edges import run
            run(a,env,children,ctl,wait)
        if a.drop_fixture:
            from desktop_drop import run
            run(a,env,children,logs,ctl,wait,config_file,launcher,marker)
        if a.gvfsd:
            from trash_check import run
            run(a,env,children,ctl,wait,root,uri_marker)
        ctl('window','close',epoch,ident);wait(lambda:not fixture())
        if a.dock_close:
            from dock_close_check import run
            run(a, env, children, logs, ctl, wait, windows)
        if a.task_manager:
            subprocess.run([a.wtype, '-M', 'ctrl', '-M', 'shift', '-k', 'Escape',
                            '-m', 'shift', '-m', 'ctrl'], env=env, timeout=5, check=True)
            manager = wait(lambda: next((window for window in windows()
                           if window[2] == '"org.mosaic.TaskManager"'), None))
            ctl('window', 'close', *manager[:2])
            wait(lambda: all(window[:2] != manager[:2] for window in windows()))
            (Path(a.report).parent / 'task-manager.json').write_text(
                json.dumps({'passed': True, 'hotkey_opened_independent_window': True}) + '\n')
        assert ctl('window','activate',epoch,ident,ok=False).returncode!=0
        if a.files_trash:
            from trash_check import files_trash
            files_trash(a,env,children,logs,ctl,wait,root,windows)
        if a.cards and a.grim:
            from cards import check_indicators
            check_indicators(a,env,ctl,wait,windows)
        if a.swaybg and not a.wallpaper:
            from dock_behavior import check_transparency
            check_transparency(a,env,ctl,wait)
        if a.dock_behavior and a.grim and a.scale in (1, 1.5):
            from dock_behavior import check_icon_rendering
            check_icon_rendering(a,env,ctl,wait,config_file)
        if a.live_cards:
            from live_cards import run
            run(a,env,root,children,logs,ctl,wait,windows)
        if a.files:
            from file_manager_check import run
            run(a,env,root,children,logs,ctl,wait,windows)
        if a.wifi_fixture:
            from wifi_check import run
            run(a,env,children,ctl,wait,spawn)
        if a.bluetooth_fixture:
            from bluetooth_check import run
            run(a,env,children,ctl,wait,spawn)
        if a.brightness_fixture:
            brightness_check.run(a,env,children,ctl,wait,spawn)
        if a.power_fixture:
            from power_check import run
            run(a,env,ctl,wait,spawn)
        if a.session_actions:
            from session_actions_check import run
            run(a, env, ctl, wait, compositor.pid)
        ui.kill();ui.wait(timeout=5);assert backend.poll() is None
        ui=spawn(a.shell)
        wait(lambda:bus('org.mosaic.Shell1','/org/mosaic/Shell1','org.mosaic.Shell1','GetHealth').returncode==0)
        if check_restored_layout is not None:
            check_restored_layout()
        ctl('launch','mosaic-stage-0-probe.desktop');new=wait(fixture);assert new[0]!=epoch
        assert ctl('window','activate',epoch,ident,ok=False).returncode!=0
        ctl('window','close',*new[:2]);wait(lambda:not fixture())
        ctl('quit');ui.wait(timeout=5);assert ui.returncode==0
        assert bus('org.mosaic.Services1','/org/mosaic/Services1','org.mosaic.Services1','Quit').returncode==0
        backend.wait(timeout=5);assert backend.returncode==0
        if a.interrupt_session:
            from interrupt_session import run
            def ui_ready():
                return bus('org.mosaic.Shell1','/org/mosaic/Shell1','org.mosaic.Shell1','GetHealth').returncode==0
            def backend_ready():
                return bus('org.mosaic.Services1','/org/mosaic/Services1','org.mosaic.Services1','GetHealth').returncode==0
            run(a,env,root,ctl,wait,windows,ui_ready,backend_ready)
        if a.session:
            session = spawn(a.session)
            def same_session_ready(name):
                return bus(name, '/' + name.replace('.', '/'), name, 'GetHealth').returncode == 0

            exercise_session(
                session,
                lambda: same_session_ready('org.mosaic.Shell1'),
                lambda: same_session_ready('org.mosaic.Services1'),
                lambda: ctl('quit'),
                wait,
            )
            assert '\tsession\tui_exit\t0' in ctl('logs').stdout
        if a.session and a.files:
            from shutil import copyfile
            failing = root/'failing-launch'
            failing.mkdir()
            launcher = failing/'mosaic-session'
            copyfile(a.session, launcher)
            launcher.chmod(0o700)
            (failing/'shellctl').symlink_to(a.ctl)
            interpreter = launcher.read_text().splitlines()[0]
            for name, status in [('mosaic-shell', 42), ('mosaic-services', 0)]:
                fixture_script = failing/name
                fixture_script.write_text(f'{interpreter}\nexit {status}\n')
                fixture_script.chmod(0o700)
            assert subprocess.run([launcher], env=env, timeout=5).returncode == 42
            assert '\tsession\tui_exit\t42' in ctl('logs').stdout
        for log in logs:
            log.flush();log.seek(0);text=log.read()
            if Path(log.name).name.startswith(('mosaic-shell','mosaic-services')):
                assert not any(marker in text for marker in ['Gtk-WARNING','Gtk-CRITICAL','GLib-CRITICAL','panicked at']),text[-6000:]
        result={'passed':True,'real_gio_launch':True,'minimize_activate_confirmed':True,'closed_and_old_epoch_rejected':True,'pins_persisted':True,'ui_restart_backend_survived':True,'duplicate_ui_rejected':True,'isolated_bus_and_compositor':True,'manual_runner_cleanup':bool(a.session)}
        if a.wallpaper:
            result['per_monitor_wallpaper_and_reduced_motion'] = True
            if a.wallpaper_live: result['live_web_properties_on_two_displays_and_revocation'] = True
            if a.wallpaper_live and a.randr: result['panoramic_web_pixels_and_single_browser'] = True
            if a.wallpaper_live and a.wallpaper_test_pulse_bin: result['opt_in_synthetic_audio_spectrum_changes_pixels'] = True
        if a.wallpaper_shared_video:
            result['shared_video_decoder'] = True
        elif a.wallpaper_video:
            result['video_wallpaper_loop_and_decoder_shutdown'] = True
        if check_restored_layout is not None:
            result['desktop_icon_layout_restored'] = True
        Path(a.report).write_text(json.dumps(result,indent=2)+'\n');print(json.dumps(result),flush=True)
    except Exception:
        for log in logs:
            log.flush();log.seek(0);text=log.read();print(text[-6000:],file=sys.stderr)
            if os.environ.get('MOSAIC_WAYLAND_TRACE') and Path(log.name).name.startswith('mosaic-shell'):Path(os.environ['MOSAIC_WAYLAND_TRACE']).write_text(text)
        raise
    finally:
        for child in reversed(children):
            if child.poll() is None:child.terminate()
        for child in reversed(children):
            try:child.wait(timeout=5)
            except subprocess.TimeoutExpired:child.kill();child.wait(timeout=3)
        for log in logs:log.close()
