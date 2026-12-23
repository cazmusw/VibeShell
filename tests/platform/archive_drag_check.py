"""Support for archive_window_smoke; all pointer events go to its private test compositor."""
import subprocess,time,re
from pathlib import Path
from urllib.parse import urlparse,unquote

def check(*,root, env, pointer, receiver, sandbox, launch, wait, tree, atspi, owner, invoke, enabled, base, call):
    assert 'mosaic-archive-smoke-' in str(root) and not str(root).startswith('/run/user/')
    # Existing filter is "main.rs" and exactly one regular member is selected.
    wait(lambda:enabled('drag-copy'))
    invoke('drag-copy')
    def find_button():
        snapshot=tree();(root/"drag-confirm.txt").write_text(snapshot)
        for seg in snapshot.split("), (("):
            if "'Continue', 43, " in seg and 'org.a11y.atspi.Action' in seg:
                return re.findall(r"'(/org/[^']+)'",seg)[0]
        return None
    ids=[]
    def find():
        found=find_button()
        if found:ids.append(found)
        return bool(found)
    wait(find)
    go=atspi(owner,ids[0],'org.a11y.atspi.Action.DoAction','0')
    assert go.returncode==0 and 'true' in go.stdout,(go.stdout,go.stderr)
    wait(lambda:bool(list((root/'runtime').glob('mosaic-archive-transfers/copy-*/main.rs'))))
    report=root/'drop-receipt'
    launch([*sandbox,receiver,report],'drop-receiver')
    time.sleep(.65)
    pointer_proc=subprocess.Popen([str(pointer),'1280','720'],env=env,stdin=subprocess.PIPE,stdout=subprocess.PIPE,text=True)
    def pt(s):
        pointer_proc.stdin.write(s+'\n');pointer_proc.stdin.flush()
        assert pointer_proc.stdout.readline().strip()=='ok'
    try:
        # Labwc places the entire transfer dialog at (45,45) and receiver at (920,365).
        # The suggested source button fills the remaining space between note and Extract.
        for start_y in (179,158,195):
            pt(f'move 200 {start_y}');time.sleep(.12);pt('button 272 1')
            for x,y in [(220,start_y),(280,start_y),(480,250),(680,350),(950,440),(1010,460)]:
                time.sleep(.085);pt(f'move {x} {y}')
            time.sleep(.16);pt('button 272 0');time.sleep(.35)
            if report.is_file():break
        if not report.exists():call([base/'grim','-o','HEADLESS-1',root/'failed-drag.png'])
        assert report.exists(),'receiver did not receive a Wayland drag'
        offers=report.read_text().splitlines();assert len(offers)==1
        offered=Path(unquote(urlparse(offers[0]).path))
        assert offered.name=='main.rs' and offered.parent.parent==root/'runtime/mosaic-archive-transfers'
        assert (offered.stat().st_mode & 0o777)==0o600 and (offered.parent.stat().st_mode & 0o777)==0o700
        assert list(offered.parent.iterdir())==[offered]
        assert offered.read_bytes()==b'Synthetic archive GUI fixture: src/main.rs'
        import os
        if os.environ.get('MOSAIC_TEST_TRANSFER_EXPIRY')=='1':
            end=time.monotonic()+126
            while offered.exists() and time.monotonic()<end:time.sleep(.4)
            assert not offered.exists() and not offered.parent.exists(),'temporary transfer was not reclaimed'
            print('PASS: real two-minute transfer lifetime expired and removed its private folder',flush=True)
        print('PASS: independent GTK drop target received one private COPY URI with exact contents and 0600 permissions',flush=True)
    finally:
        if pointer_proc.poll() is None:
            pointer_proc.stdin.write('quit\n');pointer_proc.stdin.flush();pointer_proc.wait(3)
