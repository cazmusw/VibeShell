"""One real xdg-toplevel for device, display, appearance and panel actions."""
import json
from pathlib import Path
import select
import signal
import subprocess
import sys
import time
import tomllib

from native_device_actions import Actions


def run(args, env, processes, ctl, wait, config_file):
    ui = Actions(env, wait, wtype=args.wtype)
    def config():
        return tomllib.loads(ctl('config','get').stdout)

    def shown(route):
        state=tomllib.loads(ctl('dialog','state').stdout)
        return state['mapped'] and state['kind']==route and state['connector']=='HEADLESS-1'

    def close():
        ctl('dialog','close')
        wait(lambda:not tomllib.loads(ctl('dialog','state').stdout)['mapped'])

    def keys(*values):
        subprocess.run([args.wtype,'-s','70',*[v for key in values for v in ('-k',key)]],
                       env=env,check=True,timeout=5)

    def pid():
        value=subprocess.check_output(['busctl','--user','call','org.freedesktop.DBus','/org/freedesktop/DBus',
                                       'org.freedesktop.DBus','GetConnectionUnixProcessID','s','org.mosaic.Settings'],
                                      env=env,text=True,timeout=4)
        return int(value.split()[1])

    original=config()
    ctl('control-center','HEADLESS-1')
    wait(lambda:shown('control-center'))
    initial=pid()
    # Keyboard access changes the live setting, not a local decorative toggle.
    for expected in [not original['general']['do_not_disturb'],original['general']['do_not_disturb']]:
        ui.focus(('Do not disturb','Не беспокоить'))
        keys('space')
        wait(lambda:config()['general']['do_not_disturb']==expected)

    for route,command in [
        ('wifi',('wifi','show')),('bluetooth',('bluetooth','show')),('brightness',('brightness','show')),
        ('power',('power','show')),('audio',('settings','audio-editor')),('media',('settings','media')),
        ('wallpaper',('settings','wallpaper-editor')),('panel',('settings','panel-editor')),
    ]:
        ctl(*command)
        wait(lambda:shown(route))
        assert pid()==initial,route

    order=original['panel']['order']
    assert order[0]=='menu'
    ui.press(('Move down: Mosaic menu','Переместить ниже: Меню Mosaic'))
    wait(lambda:config()['panel']['order'][1]=='menu')
    ui.press(('Move up: Mosaic menu','Переместить выше: Меню Mosaic'))
    wait(lambda:config()['panel']['order']==order)

    # Real pointer presses on the **panel** still reach the native pages; unlike
    # their obsolete layer popovers these are not expected to occupy fixed pixels.
    pointer=subprocess.Popen([args.pointer,'1280','720'],env=env,stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
    processes.append(pointer)
    def send(value):
        pointer.stdin.write(value+'\n');pointer.stdin.flush()
        assert select.select([pointer.stdout],[],[],3)[0]
        assert pointer.stdout.readline().strip()=='ok'
    send('move 25 100')
    old_hidden=original['panel']['hidden']
    def set_first(first,hide=()):
        slots=list(dict.fromkeys([*first,*order]))
        ctl('config','set','panel.order='+json.dumps(slots)+'\npanel.hidden='+json.dumps(list(dict.fromkeys([*old_hidden,*hide]))))
        wait(lambda:config()['panel']['order']==slots)
    try:
        for first,expected,hidden in [
            (['wifi'],'wifi',()),(['bluetooth'],'bluetooth',()),(['audio'],'audio',()),
            (['appearance'],'theme',()),(['dock'],'dock',()),(['media'],'media',()),
            (['power'],'power',()),(['brightness'],'brightness',()),(['temperatures'],'temperatures',()),
            (['audio','wifi'],'wifi',('audio',)),
        ]:
            close()
            set_first(first,hidden)
            time.sleep(.20)
            send('move 16 16');send('button 272 1');send('button 272 0')
            wait(lambda:shown(expected))
    finally:
        ctl('config','set','panel.order='+json.dumps(order)+'\npanel.hidden='+json.dumps(old_hidden))
        if pointer.poll() is None:
            pointer.stdin.write('quit\n')
            pointer.stdin.flush()
            pointer.wait(timeout=3)

    ctl('settings','diagnostics')
    wait(lambda:shown('diagnostics'))
    ui.press(('Quit Mosaic Shell','Завершить оболочку Mosaic'))
    ui.press(('Cancel','Отмена'))
    assert shown('diagnostics')  # Both shell and Settings are still alive.

    ctl('settings','media')
    wait(lambda:shown('media'))
    def player(name):
        events=config_file.with_name(name+'-mpris-events')
        proc=subprocess.Popen([sys.executable,str(Path(__file__).with_name('mpris_player.py')),
                               name,name, str(events)],env=env)
        processes.append(proc)
        wait(lambda:events.exists() and events.read_text().splitlines()==['ready'])
        return proc,lambda:events.read_text().splitlines()

    alpha,alpha_events=player('mosaic_alpha')
    wait(lambda:ui.has('First Movement'))
    alpha.send_signal(signal.SIGUSR1)
    wait(lambda:ui.has('Second Movement'))
    beta,beta_events=player('mosaic_beta')
    # Select the second player using the same focus/keyboard input as a person.
    ui.focus(('Медиаплеер','Media player','Проигрыватель','mosaic_alpha'))
    keys('space','End','Return')
    wait(lambda:ui.has('First Movement'))
    for i,(names,method) in enumerate([
        (('Воспроизвести','Play'),'Play'),(('Пауза','Pause'),'Pause'),
        (('Следующий трек','Next track'),'Next'),(('Предыдущий трек','Previous track'),'Previous'),
    ]):
        ui.press(names)
        wait(lambda:len(beta_events())==i+2)
        assert beta_events()[-1]==method
    assert alpha_events()==['ready']
    beta.terminate();beta.wait(timeout=3)
    wait(lambda:ui.has('Second Movement'))
    alpha.terminate();alpha.wait(timeout=3)
    close()
    (Path(args.report).parent/'control-center.json').write_text(json.dumps({
        'native_pages_and_aliases':True, 'single_settings_pid':True, 'typed_dnd_and_panel_layout':True,
        'panel_pins_reach_native_settings':True, 'mpris_targets_selected_player':True,
        'close_uses_mapped_native_window':True, 'shell_quit_cancelled':True,
    },indent=2)+'\n')
