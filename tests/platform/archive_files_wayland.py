"""Packaged Archive ⇄ Files, actual two-process Wayland, isolated generated inputs only."""
import hashlib, json, os, select, shutil, subprocess, sys, tempfile, threading, time, zipfile
from pathlib import Path
from gi.repository import Gio, GLib

def main():
    archive_app,files_app,pointer_bin,registry,out=map(Path,sys.argv[1:6])
    large=sys.argv[6:]==['large'];assert large or len(sys.argv)==6
    assert os.getuid()!=0 and not out.exists()
    out.mkdir(mode=0o700)
    with tempfile.TemporaryDirectory(prefix='mosaic-archive-pair-',dir='/var/tmp') as name:
        root=Path(name); config=root/'labwc';config.mkdir()
        dirs={k:root/v for k,v in [('HOME','home'),('XDG_RUNTIME_DIR','run'),('XDG_CONFIG_HOME','config'),('XDG_CACHE_HOME','cache'),('XDG_DATA_HOME','data'),('XDG_STATE_HOME','state')]}
        for v in dirs.values():v.mkdir(mode=0o700)
        addr='unix:path='+str(dirs['XDG_RUNTIME_DIR']/'bus')
        env=dict(dirs,PATH='/run/current-system/sw/bin',LANG='C.UTF-8',MOSAIC_LANGUAGE='en',GDK_BACKEND='wayland',GSK_RENDERER='cairo',WAYLAND_DISPLAY='wayland-0',WLR_BACKENDS='headless',WLR_HEADLESS_OUTPUTS='1',WLR_RENDERER='pixman',WLR_LIBINPUT_NO_DEVICES='1',GTK_A11Y='atspi',AT_SPI_BUS_ADDRESS=addr,GTK_USE_PORTAL='0',GSETTINGS_BACKEND='memory',DBUS_SESSION_BUS_ADDRESS=addr,DBUS_SYSTEM_BUS_ADDRESS=addr,XDG_DATA_DIRS='/run/current-system/sw/share')
        (root/'bus.conf').write_text('<busconfig><type>session</type><auth>EXTERNAL</auth><listen>'+addr+'</listen><policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy></busconfig>')
        (config/'rc.xml').write_text('<labwc_config><windowRules>'+''.join(
            f'<windowRule identifier="org.mosaic.{app}"><serverDecoration>no</serverDecoration><action name="ResizeTo" width="850" height="680"/><action name="MoveTo" x="{x}" y="10"/></windowRule>'
            for app,x in [('Archive',10),('Files',900)])+'</windowRules></labwc_config>')
        for f in ('environment','autostart'):(config/f).touch()
        sandbox=['bwrap','--die-with-parent','--unshare-pid','--unshare-net','--ro-bind','/','/','--dev','/dev','--proc','/proc','--bind',str(root),str(root),'--']
        workspace=dirs['HOME']/'Pair'; workspace.mkdir()
        dest=workspace/'Received';dest.mkdir()
        if large:
            assert shutil.disk_usage(root).free>=10*(1<<30),'insufficient guest disk for two real 4 GiB copies'
            source=workspace/'Большой файл 4 GiB.bin'
            with source.open('xb') as f:
                for pos in [0,(1<<30)+37,(2<<30)-1,(3<<30)+127,(4<<30)-1]:
                    f.seek(pos);f.write(b'X')
            assert source.stat().st_size==4<<30
            sources=[source]
        else:
            folder=workspace/'Package 100';folder.mkdir();(folder/'пустая папка').mkdir();(folder/'Nested').mkdir()
            for i in range(100):
                file=(folder if i%2 else folder/'Nested')/f'файл {i:03}.dat'
                file.write_bytes(f'{i:03} '.encode()+bytes(range(256)))
            single=workspace/'Один файл.txt';single.write_bytes(b'one file\x00\xff')
            sources=[single,folder]
        archive=root/'Pair.zip'
        with zipfile.ZipFile(archive,'w') as z:z.writestr('Target/','');z.writestr('sentinel.txt',b'unchanged')
        def digest(stream):return hashlib.file_digest(stream,'sha256').hexdigest()
        def inventory(p):
            def file_digest(item):
                with item.open('rb') as f:return digest(f)
            if not p.is_dir():return {'':file_digest(p)}
            return {i.relative_to(p).as_posix():None if i.is_dir() else file_digest(i) for i in p.rglob('*')}
        expected={p.name:inventory(p) for p in sources}
        def correct_zip():
            with zipfile.ZipFile(archive) as z:
                for src in sources:
                    anchor='Target/'+src.name;actual={}
                    for info in z.infolist():
                        key=info.filename.rstrip('/')
                        if key!=anchor and not key.startswith(anchor+'/'):continue
                        rel=key[len(anchor):].lstrip('/')
                        if info.is_dir():
                            if rel:actual[rel]=None
                        else:
                            with z.open(info) as f:actual[rel]=digest(f)
                    assert actual==expected[src.name],src.name
                assert z.read('sentinel.txt')==b'unchanged'
        procs=[];logs=[];snaps=threading.Event();capture_errors=[];capture_times=[]
        def start(args,label,pipe=False):
            log=(root/(label+'.log')).open('wb');logs.append(log)
            p=subprocess.Popen(args,env=env,stdout=subprocess.PIPE if pipe else log,stdin=subprocess.PIPE if pipe else None,stderr=log,text=pipe)
            procs.append(p);return p
        def call(args):
            return subprocess.run(args,env=env,timeout=10,check=True,capture_output=True,text=True)
        def wait(cb,sec=20):
            end=time.monotonic()+sec
            while time.monotonic()<end:
                result=cb()
                if result:return result
                assert all(p.poll() is None for p in procs),[(p.args[0],p.poll()) for p in procs]
                time.sleep(.1)
            raise AssertionError('timeout in '+str(cb.__name__))
        def capture():
            while not snaps.is_set() and len(capture_times)<160:
                t=time.monotonic()
                try:call(['grim','-s','0.5','-o','HEADLESS-1',str(out/f'frame-{len(capture_times):04}.png')])
                except Exception as e:capture_errors.append(str(type(e)));return
                capture_times.append(t);snaps.wait(max(0,.35-(time.monotonic()-t)))
        recorder=None
        try:
            start(['dbus-daemon','--nofork','--config-file='+str(root/'bus.conf')],'bus');wait(lambda:(dirs['XDG_RUNTIME_DIR']/'bus').is_socket())
            start([registry],'registry');start(['labwc','-C',str(config)],'labwc');wait(lambda:(dirs['XDG_RUNTIME_DIR']/'wayland-0').is_socket())
            call(['wlr-randr','--output','HEADLESS-1','--custom-mode','1800x800@60Hz','--scale','1'])
            start(['wtype','-s','3600000'],'keyboard')
            start([*sandbox,archive_app,'--',archive],'archive');start([*sandbox,files_app,workspace],'files')
            bus=Gio.DBusConnection.new_for_address_sync(addr,Gio.DBusConnectionFlags.AUTHENTICATION_CLIENT|Gio.DBusConnectionFlags.MESSAGE_BUS_CONNECTION,None,None)
            def db(owner,path,iface,method,sig=None,vals=()):
                return bus.call_sync(owner,path,iface,method,GLib.Variant(sig,vals) if sig else None,None,Gio.DBusCallFlags.NONE,4000,None).unpack()
            origin='/org/a11y/atspi/accessible/root';prefix='org.a11y.atspi.'
            def lookup(name,role,only=None):
                apps=db(prefix+'Registry',origin,prefix+'Accessible','GetChildren')[0]
                for owner,_ in apps:
                    if only is not None and owner!=only:continue
                    nodes=[origin];seen={origin}
                    for path in nodes:
                        try:kids=db(owner,path,prefix+'Accessible','GetChildren')[0]
                        except GLib.Error:continue
                        for dest,child in kids:
                            if dest==owner and child not in seen:
                                seen.add(child);nodes.append(child)
                        assert len(nodes)<1200,'unexpected test tree'
                    cache=db(owner,'/org/a11y/atspi/cache',prefix+'Cache','GetItems')[0]
                    for e in cache:
                        if e[0][1] in seen and e[7]==role and e[6]==name:
                            rect=db(owner,e[0][1],prefix+'Component','GetExtents','(u)',(1,))[0]
                            if rect[2]>0 and rect[3]>0:return owner,e[0][1],rect
            pointer=start([pointer_bin,'1800','800'],'pointer',True)
            def cmd(line):
                pointer.stdin.write(line+'\n');pointer.stdin.flush()
                assert select.select([pointer.stdout],[],[],3)[0] and pointer.stdout.readline().strip()=='ok'
            owners={name:wait(lambda:lookup(label,29))[0] for name,label in [('Archive','Target'),('Files','Received')]}
            def at(label,app,icon=False):
                _,_,(x,y,w,h)=wait(lambda:lookup(label,29,owners[app]));cx=(900 if app=='Files' else 10)+x+(max(-15,-x+3) if icon else min(w//2,25))
                cy=10+y+h//2
                assert 0<cx<1800 and 0<cy<800,(label,cx,cy)
                return (cx,cy)
            def drag(a,b):
                print('Real Wayland drag:',a,b,flush=True)
                cmd('move %d %d'%a);time.sleep(.12);cmd('button 272 1')
                for i in range(1,15):
                    cmd('move %d %d'%(a[0]+(b[0]-a[0])*i//14,a[1]+(b[1]-a[1])*i//14));time.sleep(.055)
                cmd('button 272 0')
            def address(path):
                # Activate the native entry in the Archive window; use a full member
                # address so spring navigation cannot turn Target into Target/Target.
                cmd('move 200 30');cmd('button 272 1');cmd('button 272 0')
                call(['wtype','-M','ctrl','-k','l','-m','ctrl','-s','100',str(archive)+'!/'+path,'-k','Return'])
            def choose(button):
                owner,p,_=wait(lambda:lookup(button,43,owners['Archive']))
                assert db(owner,p,prefix+'Action','DoAction','(i)',(0,))[0]
            if not large:
                recorder=threading.Thread(target=capture);recorder.start()
                before=archive.read_bytes()
                drag(at(sources[0].name,'Files',True),at('Target','Archive'));choose('Cancel')
                wait(lambda:not lookup('Add new',43,owners['Archive']));assert archive.read_bytes()==before
            threshold=1000 if large else 45
            for src in sources:
                address(''); prior=archive.stat().st_ino
                drag(at(src.name,'Files',True),at('Target','Archive'));choose('Add new')
                wait(lambda:archive.stat().st_ino!=prior,threshold)
            correct_zip()
            address('Target')
            for src in sources:
                dst=dest/src.name
                drag(at(src.name,'Archive'),at('Received','Files',True))
                if src.is_dir():wait(lambda:dst.is_dir() and len(list(dst.rglob('*')))==len(expected[src.name]),threshold)
                else:wait(lambda:dst.is_file() and dst.stat().st_size==src.stat().st_size,threshold)
                assert inventory(dst)==expected[src.name] and inventory(src)==expected[src.name]
            correct_zip()
            report={'cases':[], 'sentinel_unchanged':True,'exact_sha256_tree_both_directions':True,'cancel_preserves_zip':not large}
            for src in sources:
                case={'source':src.name,'regular_files':sum(v is not None for v in expected[src.name].values()),'directories':sum(v is None for v in expected[src.name].values())}
                if not src.is_dir():case.update(logical_bytes=src.stat().st_size,source_allocated=src.stat().st_blocks*512,destination_allocated=(dest/src.name).stat().st_blocks*512,sha256=expected[src.name][''])
                report['cases'].append(case)
            if not large:
                snaps.set();recorder.join();assert not capture_errors and len(capture_times)>=2
                (out/'timing.json').write_text(json.dumps([round(t-capture_times[0],3) for t in capture_times]));report['frames']=len(capture_times)
            (out/'result.json').write_text(json.dumps(report,ensure_ascii=False))
            print('PASS genuine Files→Archive→Files, byte and structure comparisons:',json.dumps(report,ensure_ascii=False))
        finally:
            snaps.set()
            if recorder:recorder.join(12)
            for p in reversed(procs):
                if p.poll() is None:p.terminate()
            for p in reversed(procs):
                try:p.wait(2)
                except subprocess.TimeoutExpired:p.kill();p.wait()
            for f in logs:f.close()
if __name__=='__main__':main()
