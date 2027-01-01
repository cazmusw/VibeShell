"""Real synthetic ZIP smoke: python3 tests/platform/archive_window_smoke.py OUT_DIR BINARY en|ru [light|dark|system|files].
Set MOSAIC_TEST_ARCHIVE_SCALE to 1, 1.25, 1.5 or 2 for a real scaled headless output.
MOSAIC_TEST_ARCHIVE_SIZE accepts the requested 900x600, 1128x749, 1366x768 and 1920x1080.
Set MOSAIC_TEST_ARCHIVE_ENGINE=1 on the English fixture to edit a synthetic
ZIP comment and exercise Fresh extraction with actual file contents.
Uses private HOME/XDG, Wayland Labwc, D-Bus, registryd, PID/network namespaces and
the application's packaged worker. Never use a personal archive for this test.
"""
import ast, json, os, subprocess, sys, time, tempfile, shutil, re
from archive_atspi import walk_ids, scoped_entries, live_frame, dropdown_state
from pathlib import Path
out = Path(sys.argv[1]).resolve()
bin = Path(sys.argv[2]).resolve()
locale = sys.argv[3]
assert out.is_dir() and bin.is_file() and (locale in {'ru', 'en'}) and (os.getuid() != 0), 'use an existing output directory and binary, run as a normal user'
root = Path(tempfile.mkdtemp(prefix='mosaic-archive-smoke-' + locale + '-', dir=out))
base = Path('/run/current-system/sw/bin')
for d in ['home', 'runtime', 'config', 'cache', 'share', 'state', 'empty', 'labwc']:
    (root / d).mkdir(mode=448)
# Geometry is requested from the real compositor, not GTK environment scaling.
size=os.environ.get('MOSAIC_TEST_ARCHIVE_SIZE','1050x600' if locale=='ru' else '640x600')
assert size in {'640x600','1050x600','900x600','1128x749','1366x768','1920x1080'}
width,height=map(int,size.split('x'))
(root / 'labwc/rc.xml').write_text(f'<labwc_config><windowRules><windowRule identifier="org.mosaic.Archive"><action name="ResizeTo" width="{width}" height="{height}"/></windowRule></windowRules></labwc_config>')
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
theme={'light':'classic_light','dark':'classic_dark','system':'system','files':'files_dark'}[sys.argv[4] if len(sys.argv)>4 else 'light']
# Deliberately use the opposite shell theme: Archive has its own preference.
(cfg/'config.toml').write_text('schema_version=2\nrevision=1\npins=[]\n[theme]\nmode="'+('light' if theme in ('classic_dark','files_dark') else 'dark')+'"\n')
archive_cfg=root/'config/mosaic-archive/interface.json'
archive_cfg.parent.mkdir()
archive_cfg.write_text(json.dumps({'theme':theme,'show_single_tab':False}))
scale=os.environ.get('MOSAIC_TEST_ARCHIVE_SCALE','1')
assert scale in {'1','1.25','1.5','2'}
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
        value=fn()
        if value:
            return value
        assert all((p.poll() is None for p in procs)), [(str(p.args[0]), p.returncode) for p in procs]
        time.sleep(0.1)
    raise RuntimeError('timed out at '+str(fn)+' in '+str(root))

def call(args):
    return subprocess.run([str(x) for x in args], env=env, capture_output=True, text=True, timeout=10)

def atspi(dest, path, method, *args):
    return call([base / 'gdbus','call','--address',addr,'--dest',dest,'--object-path',path,'--method',method,'--',*args])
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
def window_actions():
    import xml.etree.ElementTree as ET
    parent='/org/mosaic/Archive/window'
    result=call([base/'gdbus','introspect','--session','--dest','org.mosaic.Archive','--object-path',parent,'--xml'])
    assert result.returncode==0,result.stderr
    return {f"{parent}/{node.attrib['name']}" for node in ET.fromstring(result.stdout).findall('node')
            if node.attrib.get('name','').isdecimal()}
def enabled(name):
    p=action(path,'Describe',name)
    return p.returncode==0 and '(true,' in p.stdout
def keys(*args):
    v=call([wtype,*args]);assert v.returncode==0,v.stderr
def invoke(k):
    v=action(path,'Activate',k,'[]','{}');assert v.returncode==0,v.stderr
app_root='/org/a11y/atspi/accessible/root'
last_global_scan={}
def children(node):
    response=atspi(owner,node,'org.a11y.atspi.Accessible.GetChildren')
    return [p for d,p in re.findall(r"'(:[0-9.]+)', (?:objectpath )?'([^']+)'",response.stdout)
            if d==owner]
def cache_entries():
    result=atspi(owner,'/org/a11y/atspi/cache','org.a11y.atspi.Cache.GetItems')
    assert result.returncode==0,result.stderr
    return ast.literal_eval(re.sub(r"\b(objectpath|uint32|int32) |@[a-z0-9()]+ ","",result.stdout))[0]
def tree():
    ids,clipped=walk_ids(app_root,children)
    last_global_scan.update(reached=len(ids),clipped=clipped)
    return atspi(owner,'/org/a11y/atspi/cache','org.a11y.atspi.Cache.GetItems').stdout
try:
    launch([base/'dbus-daemon','--nofork','--config-file='+str(root/'private.conf')],'dbus')
    wait(lambda:(root/'runtime/session-bus').is_socket())
    launch([registry],'registry')
    launch([base/'labwc','-C',root/'labwc'],'labwc')
    wait(lambda:(root/'runtime/wayland-0').is_socket())
    if scale!='1' or 'MOSAIC_TEST_ARCHIVE_SIZE' in os.environ:
        randr=lookup_tool('wlr-randr','*-wlr-randr-*/bin/wlr-randr')
        result=call([randr,'--output','HEADLESS-1','--custom-mode',f'{round(max(1280,width+80)*float(scale))}x{round(max(800,height+80)*float(scale))}@60Hz','--scale',scale])
        assert result.returncode==0,result.stderr
        measured_scale=re.search(r'Scale:\s*([0-9.]+)',call([randr]).stdout)
        assert measured_scale and abs(float(measured_scale[1])-float(scale))<0.001
    launch([*sandbox,bin,'--',backup],'archive')
    path='/org/mosaic/Archive/window/1'
    wait(lambda:enabled('extract'));wait(atspi_owner);owner=atspi_owner()
    def local(en,ru): return en if locale=='en' else ru
    def nodes():
        result=tree()
        (root/'tree.txt').write_text(result)
        return ast.literal_eval(re.sub(r"\b(objectpath|uint32|int32) |@[a-z0-9()]+ ", "", result))[0]
    def find(name, role=None, entries=None):
        return [e for e in (nodes() if entries is None else entries)
                if e[6]==name and (role is None or e[7]==role)]
    def read_text(node):
        value=atspi(owner,node[0][1],'org.a11y.atspi.Text.GetText','0','-1')
        if value.returncode!=0: return None
        return ast.literal_eval(value.stdout)[0]
    def text_of(name):
        for e in find(name):
            if 'org.a11y.atspi.Text' in e[5]:
                value=read_text(e)
                if value is not None: return value
        return None
    def address(): return text_of(local('Location','Адрес'))
    def action_on(e):
        v=atspi(owner,e[0][1],'org.a11y.atspi.Action.DoAction','0')
        assert v.returncode==0 and 'true' in v.stdout,(e[6],v.stdout,v.stderr)
    def focus_control(e):
        # GtkDropDown's focused node is its internal toggle button (role 62).
        # GtkCheckButton uses role 7. Both have real keyboard tab chains.
        for _ in range(60):
            state=atspi(owner,e[0][1],'org.a11y.atspi.Accessible.GetState')
            flags=ast.literal_eval(re.sub(r"\buint32 ","",state.stdout))[0][0]
            if flags & (1<<12): return
            keys('-k','Tab')
        raise AssertionError('Cannot reach '+e[6]+' by keyboard')
    def dropdown_selected(field,value):
        es=nodes(); by={e[0][1]:e for e in es}
        # LabelledBy exposes the stable field name and the current value in its
        # nested label. For the small legacy theme dialog, the accessible
        # combo name itself is the current value.
        for combo in find(field,11,es)+find(value,11,es):
            if combo[6]==value or any(e[6]==value and child_of(e,combo[0][1],by) for e in es):
                return True
        return False
    def choose_dropdown(current,target,steps,field=None):
        caption=field or current
        wait(lambda:dropdown_selected(caption,current))
        control=wait(lambda:next(iter(find(caption,62)),None))
        focus_control(control)
        keys('-k','space','-k','Home',*(['-k','Down']*steps),'-k','Return')
        wait(lambda:dropdown_selected(field or target,target))
    def extraction_scope(title):
        # The old global walk silently stopped at 500 nodes. In the late EN
        # extraction scenario several earlier document windows are still open.
        # Start from the one current live native frame, preserving the same
        # traversal bound. Do not satisfy assertions with stale cached nodes.
        tops=children(app_root)
        frame=live_frame(tops,cache_entries(),title)
        if frame is None:
            return [],{'frames':len(tops),'frame':None,'global':dict(last_global_scan)}
        ids,clipped=walk_ids(frame,children)
        assert not clipped, f'Extraction subtree exceeds traversal bound: {len(ids)}'
        entries=scoped_entries(cache_entries(),ids)
        return entries,{'frames':len(tops),'frame':frame,'reachable':len(ids),
                        'cached':len(entries),'global':dict(last_global_scan)}

    def extraction_dropdown(title, field, current, target, steps):
        evidence={}
        def selected_control(value):
            entries,stats=extraction_scope(title)
            evidence.update(stats)
            evidence['controls']=[(e[0][1],e[6],e[7]) for e in entries
                                  if e[7] in {11,62}][:24]
            evidence['displayed']=[e[6] for e in entries
                                   if e[7]==29 and e[6] in {current,target}]
            return dropdown_state(entries,field,value)
        try:
            control=wait(lambda:selected_control(current))
            print('PASS AT-SPI extraction precondition',field,current,
                  control[0][1],evidence,flush=True)
            focus_control(control)
            keys('-k','space','-k','Home',*(['-k','Down']*steps),'-k','Return')
            updated=wait(lambda:selected_control(target))
            assert updated[0][1]==control[0][1], 'dropdown changed identity'
            print('PASS AT-SPI extraction selected',field,target,updated[0][1],flush=True)
        except (RuntimeError,AssertionError) as failure:
            # Print the observed, bounded live-frame diagnostics before the
            # original failure propagates; no timeout increase or substitution.
            control_id=locals().get('control')
            if control_id is not None:
                state=atspi(owner,control_id[0][1],'org.a11y.atspi.Accessible.GetState')
                evidence['toggle_state']=state.stdout.strip()[:160]
            print('Extraction dropdown failure',field,current,target,evidence,
                  type(failure).__name__,flush=True)
            raise
    def row(prefix):
        return next((e for e in nodes() if e[7]==90 and
                     (e[6]==prefix or e[6].startswith(prefix+' '))),None)
    def close_buttons(entries=None):
        return find(local('Close tab','Закрыть вкладку'),43,entries)
    def selected(n):
        prefix=local('Selected: ','Выбрано: ')+str(n)+' ('
        return any(e[6].startswith(prefix) for e in nodes())
    def place(addr,name):
        current=address()
        if current!=addr: print('Waiting for address:',repr(current),'expected:',repr(addr),flush=True)
        return current==addr and row(name)
    def modal(title):
        return next((e for e in find(title) if e[7] in {16,23,69}),None)
    def closed(title):
        # Do not recurse into disappearing Wayland toplevels. First wait for
        # the live top-level list to drop the window, then traverse new children.
        cache=atspi(owner,'/org/a11y/atspi/cache','org.a11y.atspi.Cache.GetItems')
        es=ast.literal_eval(re.sub(r"\b(objectpath|uint32|int32) |@[a-z0-9()]+ ","",cache.stdout))[0]
        frames=atspi(owner,'/org/a11y/atspi/accessible/root','org.a11y.atspi.Accessible.GetChildren').stdout
        return not any(e[6]==title and e[7] in {16,23,69} and e[0][1] in frames for e in es)
    def child_of(e,parent,by):
        p=e[2][1]; seen=set()
        while p in by and p not in seen:
            if p==parent: return True
            seen.add(p);p=by[p][2][1]
        return False
    def path_has(title,p):
        es=nodes(); by={e[0][1]:e for e in es}
        panel=next((e for e in find(title,entries=es) if e[7] in {16,23,69}),None)
        return bool(panel and any(e[6]==str(p) and child_of(e,panel[0][1],by) for e in es))
    def stage(label):
        log=root/'archive.log'
        print(label,'GDK criticals:',log.read_text(errors='replace').count('Gdk-CRITICAL'),flush=True)

    root_address=str(backup)+'!/'
    search=local('Filter archive contents','Фильтр содержимого')
    wait(lambda:place(root_address,'Root notes.txt'))
    def verify_files_dark(screen):
        # Check colors as actually rendered by the Archive binary, not a mock
        # widget or two source files with coincidentally similar literals.
        from collections import Counter
        palette=(Path(__file__).resolve().parents[2] /
                 'crates/mosaic-files/src/explorer-dark.css').read_text()
        colors=dict(re.findall(r'--files-([a-z-]+):\s*#([0-9a-fA-F]{6});',palette))
        frame=root/(screen+'.ppm')
        capture=call([base/'grim','-t','ppm','-o','HEADLESS-1',frame])
        assert capture.returncode==0,capture.stderr
        with frame.open('rb') as f:
            assert f.readline().strip()==b'P6'
            width,height=map(int,f.readline().split())
            assert f.readline().strip()==b'255'
            rgb=f.read()
        assert len(rgb)==width*height*3
        counts=Counter(zip(rgb[0::3],rgb[1::3],rgb[2::3]))
        sampled={role:counts[tuple(bytes.fromhex(colors[role]))]
                 for role in ('canvas','nav','field','text')}
        print('Files Dark exact rendered RGB, pixel counts:',screen,sampled,flush=True)
        assert sampled['canvas']>2000 and sampled['nav']>1000 and sampled['text']>20, sampled
        if screen!='settings-files-dark':
            # The address/filter fields are present in the main window, but a
            # narrow settings notebook can cover them completely.
            assert sampled['field']>100, sampled
        else:
            # The notebook body (not the small strip of the main window behind
            # it) must actually take the shared canvas, not Adwaita gray.
            dominant_surface=next(rgb for rgb,_ in counts.most_common() if rgb!=(0,0,0))
            assert dominant_surface==tuple(bytes.fromhex(colors['canvas'])), dominant_surface
    if theme=='files_dark':
        verify_files_dark('initial-files-dark')
    frame=find(local('Fixture archive.zip — Mosaic Archive Manager','Fixture archive.zip — Архиватор Mosaic'),23)
    assert frame, 'incorrect native title'
    frame_extents=atspi(owner,frame[0][0][1],'org.a11y.atspi.Component.GetExtents','1')
    assert frame_extents.returncode==0,frame_extents.stderr
    # Preserve the measured client area separately from the compositor request;
    # neither measures reference WinRAR or a physical screen.
    measured=ast.literal_eval(frame_extents.stdout)[0]
    assert measured[2]>0 and measured[3]>0,measured
    print('GTK native frame extent:',measured,'requested:',size,'scale:',scale,flush=True)
    # Measure accessible buttons and their text in the actual GTK tree, not
    # CSS constants or a reimplemented layout. GtkMenuButton uses a child
    # toggle; only actual visible toolbar command buttons enter this check.
    controls=nodes()
    by_id={e[0][1]:e for e in controls}
    toolbar_names={local(en,ru) for en,ru in [('Add','Добавить'),('Extract To','Извлечь'),
        ('Test','Тест'),('View','Просмотр'),('Delete','Удалить'),('Find','Найти')]}
    buttons=[e for e in controls if e[7]==43 and e[6] in toolbar_names]
    assert buttons,'no native toolbar buttons found'
    def extents(node):
        p=atspi(owner,node[0][1],'org.a11y.atspi.Component.GetExtents','1')
        assert p.returncode==0,p.stderr
        return ast.literal_eval(p.stdout)[0]
    for button in buttons:
        box=extents(button)
        assert box[2]>0 and box[3]>0,(button[6],box)
        labels=[e for e in controls if e[7]==29 and e[6]==button[6] and child_of(e,button[0][1],by_id)]
        for label in labels:
            rect=extents(label)
            assert rect[0]>=box[0]-1 and rect[0]+rect[2]<=box[0]+box[2]+1, (button[6],box,rect)
    print('GTK measured toolbar buttons:',[(e[6],extents(e)[2]) for e in buttons],flush=True)
    assert find('CRC32'), 'missing default CRC32'
    if not find(search):
        invoke('filter')
        wait(lambda:find(search))
        keys('-k','Escape')
    with zipfile.ZipFile(backup) as z:
        crc=f"{z.getinfo('Root notes.txt').CRC:08X}"
    assert crc in row('Root notes.txt')[6], 'CRC32 cell does not match ZIP member'
    row_node=row('Root notes.txt')
    geom=atspi(owner,row_node[0][1],'org.a11y.atspi.Component.GetExtents','1')
    assert geom.returncode==0,geom.stderr
    bounds=ast.literal_eval(geom.stdout)[0]
    print('GTK row geometry (window logical px):',bounds,flush=True)
    assert 20<=bounds[3]<=26, bounds
    assert row('..'), 'parent navigation row missing'
    assert not close_buttons(), 'single tab should be hidden'
    settings_title=local('Settings','Настройки')
    # Change theme through the actual dialog, check persistence and restore the
    # fixture's requested theme. Reopen is the check of the saved selection.
    theme_title=local('Themes…','Темы…')
    theme_values=['Classic Light','Classic Dark','System',local('Files Dark','Тёмная, как в Проводнике')]
    theme_keys=['classic_light','classic_dark','system','files_dark']
    current_theme=theme_keys.index(theme)
    other_theme=(current_theme+1)%len(theme_keys)
    for old,new in ((current_theme,other_theme),(other_theme,current_theme)):
        invoke('themes');wait(lambda:modal(theme_title))
        choose_dropdown(theme_values[old],theme_values[new],new)
        action_on(wait(lambda:next(iter(find('OK',43)),None)))
        wait(lambda:closed(theme_title))
        assert json.loads(archive_cfg.read_text())['theme']==theme_keys[new]
    if theme=='files_dark':
        # The same theme is selectable in General settings, with a keyboard.
        field=local('Theme','Тема')
        invoke('settings');wait(lambda:modal(settings_title))
        verify_files_dark('settings-files-dark')
        capture=call([base/'grim','-o','HEADLESS-1',root/'settings-files-dark.png'])
        assert capture.returncode==0
        choose_dropdown(theme_values[3],theme_values[0],0,field)
        action_on(wait(lambda:next(iter(find(local('OK','ОК'),43)),None)))
        wait(lambda:closed(settings_title))
        assert json.loads(archive_cfg.read_text())['theme']=='classic_light'
        invoke('settings');wait(lambda:modal(settings_title))
        choose_dropdown(theme_values[0],theme_values[3],3,field)
        action_on(wait(lambda:next(iter(find(local('OK','ОК'),43)),None)))
        wait(lambda:closed(settings_title))
        assert json.loads(archive_cfg.read_text())['theme']=='files_dark'
        verify_files_dark('live-files-dark')
    if os.environ.get('MOSAIC_TEST_ARCHIVE_ENGINE')=='1':
        # Apply toolbar size/order and visibility and then restore defaults so
        # subsequent checks still use the user's original control layout.
        invoke('settings');wait(lambda:modal(settings_title))
        choose_dropdown('36 px','40 px',3,'Icon size')
        action_on(wait(lambda:next(iter(find('Later',43)),None)))
        action_on(wait(lambda:next(iter(find('OK',43)),None)))
        wait(lambda:closed(settings_title))
        prefs=json.loads(archive_cfg.read_text())
        assert prefs['toolbar_icon_size']==40 and prefs['toolbar'][:2]==['extract','add']
        invoke('settings');wait(lambda:modal(settings_title))
        assert dropdown_selected('Icon size','40 px')
        action_on(wait(lambda:next(iter(find('Show / hide',43)),None)))
        action_on(wait(lambda:next(iter(find('OK',43)),None)))
        wait(lambda:closed(settings_title))
        assert 'add' not in json.loads(archive_cfg.read_text())['toolbar']
        assert not find('Add',43), 'hidden toolbar command still visible'
        invoke('settings');wait(lambda:modal(settings_title))
        choose_dropdown('40 px','36 px',2,'Icon size')
        action_on(wait(lambda:next(iter(find('Reset',43)),None)))
        action_on(wait(lambda:next(iter(find('OK',43)),None)))
        wait(lambda:closed(settings_title))
        prefs=json.loads(archive_cfg.read_text())
        assert prefs['toolbar_icon_size']==36 and prefs['toolbar'][:2]==['add','extract']
        for show in (False,True):
            invoke('file-list-options');wait(lambda:modal(settings_title))
            toggle=wait(lambda:next(iter(find('CRC32',7)),None))
            assert bool(toggle[9][0] & (1<<4))!=show
            focus_control(toggle);keys('-k','space')
            action_on(wait(lambda:next(iter(find('OK',43)),None)))
            wait(lambda:closed(settings_title))
            assert ('crc' in json.loads(archive_cfg.read_text())['columns'])==show
            wait(lambda:bool(find('CRC32',20))==show)
            assert (crc in row('Root notes.txt')[6])==show
    # Select only the synthetic parent using GTK's accessibility selection interface.
    p=row('..')
    picked=atspi(owner,p[2][1],'org.a11y.atspi.Selection.SelectChild',str(p[3]))
    assert picked.returncode==0 and 'true' in picked.stdout,picked.stderr
    wait(lambda:not enabled('extract'))
    assert not any(enabled(a) for a in ('remove','rename','copy','preview','drag-copy'))
    assert selected(0), 'parent must not count as an archive member'
    invoke('select-all');wait(lambda:selected(4))
    invoke('invert-selection');wait(lambda:selected(0))
    # Only two regular files are immediately visible at root; the other
    # three belong to src/docs. Neither selection nor archive-wide bytes
    # may silently replace the current-folder count.
    assert find(local('Files: 2 · Folders: 2','Файлы: 2 · Папки: 2'))
    # The ZIP fixture is larger than its payload; do not mistake overhead for savings.
    with zipfile.ZipFile(backup) as z:
        payload = sum(i.file_size for i in z.infolist())
    assert len(original) > payload
    if width >= 780:  # wide, savings cell shown (otherwise available in tooltip)
        assert any(e[6].startswith(local('Size increased by ','Размер вырос на ')) for e in nodes())
    assert not any(e[6].startswith(local('Ratio: ','Сжатие: ')) for e in nodes())
    # Independently toggle optional panes, then return to the default table.
    invoke('details');invoke('tree')
    wait(lambda:row('Root notes.txt'))
    invoke('details');invoke('tree')
    shot=call([base/'grim','-o','HEADLESS-1',root/'archive-loaded.png'])
    assert shot.returncode==0 and (root/'archive-loaded.png').stat().st_size>5000
    # Navigate via the real editable address. Up is enabled even in the ZIP root.
    keys('-s','150','-M','ctrl','-k','l','-m','ctrl','-s','150','src','-k','Return')
    wait(lambda:place(root_address+'src','main.rs'))
    invoke('up');wait(lambda:place(root_address,'Root notes.txt'))
    invoke('up');wait(lambda:place(str(root),backup.name))
    assert not enabled('extract'), 'filesystem location treated like an archive'
    invoke('back');wait(lambda:place(root_address,'Root notes.txt'))
    invoke('back');wait(lambda:place(root_address+'src','main.rs'))
    invoke('forward');wait(lambda:place(root_address,'Root notes.txt'))
    invoke('forward');wait(lambda:place(str(root),backup.name))
    invoke('back');wait(lambda:place(root_address,'Root notes.txt'))
    # Accessible keyboard filter must expose the actual typed text and selected result.
    from urllib.parse import unquote, urlparse
    def copied():
        result=call([base/'wl-paste','--no-newline','--type','text/uri-list'])
        if result.returncode: return None
        return [Path(unquote(urlparse(uri).path)) for uri in result.stdout.splitlines()]
    invoke('select-all')
    invoke('copy')
    batch=wait(lambda:paths if (paths:=copied()) and len(paths)>1 else None)
    src=next(p for p in batch if p.name=='src')
    assert (src/'util.rs').read_text()=='Synthetic archive GUI fixture: src/util.rs'
    assert any(p.name=='Root notes.txt' for p in batch)
    keys('-M','ctrl','-k','f','-m','ctrl','-s','120','main.rs','-s','260')
    wait(lambda:text_of(search)=='main.rs' and row('main.rs'))
    assert not row('Root notes.txt')
    invoke('select-all');wait(lambda:enabled('copy') and selected(1))
    if len(sys.argv)>5:
        assert locale=='en'
        from archive_drag_check import check
        pointer=Path(sys.argv[5]).resolve();receiver=Path(sys.argv[6]).resolve();assert pointer.is_file() and receiver.is_file()
        check(root=root,env=env,pointer=pointer,receiver=receiver,sandbox=sandbox,launch=launch,wait=wait,tree=tree,atspi=atspi,owner=owner,invoke=invoke,enabled=enabled,base=base,call=call)
        assert backup.read_bytes()==original
        sys.exit(0)
    invoke('copy')
    wait(lambda:len(copied() or [])==1)
    files=wait(copied)
    assert len(files)==1 and files[0].name=='main.rs'
    assert files[0].read_text()=='Synthetic archive GUI fixture: src/main.rs'
    assert not files[0].with_name('util.rs').exists()
    # Opening another archive leaves the original window intact.
    other=root/'Another.zip'
    with zipfile.ZipFile(other,'w') as z:z.writestr('other.txt','synthetic')
    v=call([*sandbox,bin,'--',other]);assert v.returncode==0
    wait(lambda:find(local('Another.zip — Mosaic Archive Manager','Another.zip — Архиватор Mosaic'),23))
    assert row('other.txt') and not close_buttons()
    keys('-M','ctrl','-k','w','-m','ctrl')
    wait(lambda:not find(local('Another.zip — Mosaic Archive Manager','Another.zip — Архиватор Mosaic'),23) and address()==root_address)
    status=action('/org/mosaic/Archive','Describe','archive-jobs')
    assert status.returncode==0 and 'version' in status.stdout and str(backup) not in status.stdout
    sample=call([base/'grim','-o','HEADLESS-1',root/'window.png'])
    assert sample.returncode==0 and (root/'window.png').stat().st_size>5000
    bad=call([*sandbox,bin,'--unsupported']);assert bad.returncode!=0
    from archive_dialog_check import check as check_dialogs
    check_dialogs(root=root,binary=bin,sandbox=sandbox,call=call,wait=wait,modal=modal,closed=closed,
                  nodes=nodes,child_of=child_of,action_on=action_on,keys=keys,atspi=atspi,owner=owner,
                  local=local,read_text=read_text,choose_dropdown=choose_dropdown)
    # Trigger both Files integrations on explicit targets. Inspect the actual modal result,
    # not cached text from the underlying archive window, then dismiss the modal first.
    target=root/'CLI target.zip'
    with zipfile.ZipFile(target,'w') as z:z.writestr('unique-cli.txt','marker')
    stage('before CLI info')
    v=call([*sandbox,bin,'--info','--',target]);assert v.returncode==0
    info=local('Archive information','Информация об архиве')
    wait(lambda:modal(info) and path_has(info,target))
    report=wait(lambda:(result if (result:=text_of(local('Operation result','Результат операции'))) and
                        local('Format:', 'Формат:') in result and 'ZIP' in result.upper() else None))
    assert local('Files: 1','Файлы: 1') in report,report
    stage('info displayed')
    close=next(iter(find(local('Close','Закрыть'),43)),None)
    if close: action_on(close)
    else: keys('-M','alt','-k','F4','-m','alt')
    wait(lambda:closed(info));stage('info closed')
    v=call([*sandbox,bin,'--convert','--',backup]);assert v.returncode==0
    convert=local('Convert archive','Конвертация архива')
    wait(lambda:modal(convert) and path_has(convert,backup))
    assert not path_has(convert,target), 'conversion must display explicit source, not a previous modal'
    stage('convert displayed')
    action_on(wait(lambda:next(iter(find(local('Close','Закрыть'),43)),None)))
    wait(lambda:closed(convert));stage('convert closed')
    # Optional slower engine workflow on the EN fixture only.
    if os.environ.get('MOSAIC_TEST_ARCHIVE_ENGINE')=='1':
        assert locale=='en'
        target=root/'Comment fixture.zip'
        with zipfile.ZipFile(target,'w') as z:
            z.writestr('kept.txt','fixture content');z.comment=b'old comment'
        previous=window_actions()
        v=call([*sandbox,bin,'--new-window','--',target]);assert v.returncode==0
        # The D-Bus action must belong to this exact synthetic document;
        # taking the first window would edit and verify different ZIPs.
        path=wait(lambda:next(iter(ids)) if len(ids:=window_actions()-previous)==1 else None)
        wait(lambda:row('kept.txt') and enabled('comment'))
        invoke('comment')
        wait(lambda:modal('Archive comment') and path_has('Archive comment',target))
        wait(lambda:text_of('Operation result')=='old comment')
        e=next((e for e in find('Operation result') if 'org.a11y.atspi.EditableText' in e[5]),None)
        assert e,'comment is not editable through accessibility'
        v=atspi(owner,e[0][1],'org.a11y.atspi.EditableText.SetTextContents','new comment (synthetic)')
        assert v.returncode==0 and 'true' in v.stdout
        wait(lambda:text_of('Operation result')=='new comment (synthetic)')
        action_on(wait(lambda:next(iter(find('Save comment',43)),None)))
        def written():
            with zipfile.ZipFile(target) as z:
                return z.comment==b'new comment (synthetic)' and z.read('kept.txt')==b'fixture content'
        wait(written);print('comment backend publish confirmed',flush=True)
        close=next(iter(find('Close',43)),None)
        if close: action_on(close)
        else: keys('-M','alt','-k','F4','-m','alt')
        wait(lambda:closed('Archive comment'))
        assert backup.read_bytes()==original

        target=root/'Extraction fixture.zip'
        with zipfile.ZipFile(target,'w') as z:
            for name,value in [('old.txt','from archive'),('newer.txt','archive must not replace'),('missing.txt','only update mode may create')]:
                z.writestr(zipfile.ZipInfo(name,date_time=(2025,1,1,12,0,0)),value)
        dest=root/'destination';dest.mkdir()
        for name,value,date in [('old.txt','old destination',946684800),('newer.txt','newer destination',1893456000)]:
            item=dest/name;item.write_text(value);os.utime(item,(date,date))
        v=call([*sandbox,bin,'--extract-here','--',target]);assert v.returncode==0
        extraction_title='Extraction path and options'
        wait(lambda:modal(extraction_title))
        def extraction_find(name,role=None,interface=None):
            entries,_=extraction_scope(extraction_title)
            return next((e for e in find(name,role,entries)
                         if interface is None or interface in e[5]),None)
        e=wait(lambda:extraction_find('Destination directory',interface='org.a11y.atspi.EditableText'))
        v=atspi(owner,e[0][1],'org.a11y.atspi.EditableText.SetTextContents',str(dest))
        assert v.returncode==0 and 'true' in v.stdout,(v.stdout,v.stderr)
        assert read_text(e)==str(dest), 'destination value did not reach extraction frame'
        extraction_dropdown(extraction_title,'Update files','Extract and replace files','Fresh existing files only',2)
        extraction_dropdown(extraction_title,'Conflicts when merging into an existing directory','Ask','Replace',1)
        action_on(wait(lambda:extraction_find('OK',43)))
        wait(lambda:(dest/'old.txt').read_text()=='from archive')
        assert (dest/'newer.txt').read_text()=='newer destination'
        assert not (dest/'missing.txt').exists(),'Fresh incorrectly created absent file'
        print('PASS GUI Fresh only existing older file updated; newer and absent preserved')
        assert backup.read_bytes()==original

    # Real byte-for-byte regression for the five-byte, 375-byte-container report.
    # Open a separate GUI window, do not add a fixture endpoint to the product.
    growth=root/'Growth.zip'
    with zipfile.ZipFile(growth,'w',compression=zipfile.ZIP_STORED) as z:
        z.writestr('x','12345')
    with zipfile.ZipFile(growth,'a') as z:
        z.comment=b'p'*(375-growth.stat().st_size)
    assert growth.stat().st_size==375
    grow_original=growth.read_bytes()
    opened=call([*sandbox,bin,'--',growth]);assert opened.returncode==0,opened.stderr
    wait(lambda:find(local('Growth.zip — Mosaic Archive Manager','Growth.zip — Архиватор Mosaic'),23))
    if width < 780:
        # Full size details are available in the inspector even on a narrow window.
        keys('-k','F8')
    expected=local('Size increased by 370 bytes · 75×','Размер вырос на 370 Б · в 75 раз')
    wait(lambda:find(expected))
    print('PASS 5-byte payload, 375-byte container:',expected,flush=True)
    if width < 780:
        # Keep the whole-container figure available even while one member is selected.
        item=row('x')
        assert item
        pick=atspi(owner,item[2][1],'org.a11y.atspi.Selection.SelectChild',str(item[3]))
        assert pick.returncode==0 and 'true' in pick.stdout
        wait(lambda:find(local('Member details','Сведения об элементе')) and find(expected))
    assert growth.read_bytes()==grow_original
    # A mode-0444 regular file within a writable directory remains readable
    # but must not advertise any in-place write. No operation on it is attempted.
    protected=root/'Read-only.zip'
    with zipfile.ZipFile(protected,'w') as z: z.writestr('readonly-file','contents')
    protection_bytes=protected.read_bytes()
    protected.chmod(0o444)
    before=window_actions()
    opened=call([*sandbox,bin,'--new-window','--',protected]);assert opened.returncode==0,opened.stderr
    path=wait(lambda:next(iter(ids)) if len(ids:=window_actions()-before)==1 else None)
    wait(lambda:enabled('test') and enabled('extract'))
    assert not any(enabled(op) for op in ('comment','add','mkdir','paste','sync','remove','rename'))
    assert protected.read_bytes()==protection_bytes and (protected.stat().st_mode & 0o777)==0o444
    print('PASS readable mode-0444 archive has no in-place write commands',flush=True)
    assert backup.read_bytes()==original
    config=root/'config/mosaic-archive/interface.json'
    if config.exists():
        p=json.loads(config.read_text());assert not p['session'] and not p['recent']
        assert p['theme']==theme, 'archive theme preference incorrectly changed'
    print('Functional checks complete: real codec + private Wayland + AT-SPI. Exact CRC, parent safety, FS/ZIP history, filter, separate windows, CLI modal targets, no persisted paths or content change:',locale,theme,scale,root,flush=True)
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
        txt=log.read_text(errors='replace'); print('runtime diagnostics:',txt[-1600:]); assert not any(v in txt for v in ['Gtk-CRITICAL','Gdk-CRITICAL','panicked at','Gtk-WARNING']),txt
print('PASS: archive smoke with strict GTK/GDK diagnostic gate',locale,theme,scale,root,flush=True)
