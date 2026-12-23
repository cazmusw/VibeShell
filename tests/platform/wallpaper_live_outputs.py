"""Check actual layer-shell pixels and project authorisation on two fixture outputs."""
import json
import shutil
import subprocess
from pathlib import Path
from wallpaper_check import pixel

def run(args,env,wait,ui):
    cfg=Path(env['XDG_CONFIG_HOME'])/'mosaic-shell'
    tmp=cfg.parent.parent
    project=tmp/'wallpaper-clock';project.mkdir()
    original=Path(__file__).resolve().parents[1]/'fixtures/minimalist-clock'
    for name in ['clock.html','app.js','style.css','project.json']:shutil.copyfile(original/name,project/name)
    manifest=project/'project.json'
    def ctl(cmd):subprocess.run([args.wallpaper_live,cmd,manifest],env=env,check=True,timeout=10)
    def write(path,body):
        staged=path.with_suffix('.next');staged.write_text(body);staged.replace(path)
    config=cfg/'wallpapers.toml';previous=config.read_text()
    props=cfg/'wallpaper-properties.json'
    def colors(a,b):
        values={'outputs':{str(manifest):{'HEADLESS-1':{'schemecolor':a},'HEADLESS-2':{'schemecolor':b}}}}
        write(props,json.dumps(values))
    def match(name,rgb):return all(abs(a-b)<=3 for a,b in zip(pixel(args,env,name),rgb))
    ctl('trust')
    try:
        colors('1 0 0','0 0 1')
        text=''.join('[outputs.'+name+']\nimage='+json.dumps(str(manifest))+'\nfit="fill"\nfps=12\ncolor=[18,24,30]\n' for name in ['HEADLESS-1','HEADLESS-2'])
        write(config,text);wait(lambda:match('HEADLESS-1',(255,0,0)) and match('HEADLESS-2',(0,0,255)),20)
        colors('1 0 0','0 1 0')
        wait(lambda:match('HEADLESS-1',(255,0,0)) and match('HEADLESS-2',(0,255,0)))
        ctl('revoke')
        wait(lambda:match('HEADLESS-1',(18,24,30)) and match('HEADLESS-2',(18,24,30)))
        # Place two private outputs next to each other. Distinct halves must come from
        # a single browser (not two identical full-page backgrounds).
        if args.randr:
            subprocess.run([args.randr,'--output','HEADLESS-1','--custom-mode','640x480@60Hz','--pos=0,0',
                            '--output','HEADLESS-2','--custom-mode','640x480@60Hz','--pos=640,0'],env=env,check=True,timeout=8)
            pan=tmp/'panorama';pan.mkdir();pm=pan/'project.json'
            pm.write_text('{"type":"web","file":"page.html"}')
            (pan/'page.html').write_text('<!doctype html><style>body{margin:0;background:linear-gradient(to right,#f00 50%, #00f 50%);height:100vh}</style>')
            subprocess.run([args.wallpaper_live,'trust',pm],env=env,check=True,timeout=10)
            def row(name):
                return '[outputs.'+name+']\nimage='+json.dumps(str(pm))+'\nspan_displays=true\nfit="fill"\nfps=12\n'
            write(config,row('HEADLESS-1')+row('HEADLESS-2'))
            def browser_count():
                pids=set()
                for taskfile in (Path('/proc')/str(ui.pid)/'task').glob('*/children'):
                    try:pids.update(taskfile.read_text().split())
                    except FileNotFoundError:pass
                count=0
                for pid in pids:
                    try:
                        if b'/app/driver.cjs' in (Path('/proc')/pid/'cmdline').read_bytes():count+=1
                    except FileNotFoundError:pass
                return count
            wait(lambda:match('HEADLESS-1',(255,0,0)) and match('HEADLESS-2',(0,0,255)) and browser_count()==1,22)
            def renderer_report():
                import tomllib
                answer=subprocess.run([args.ctl,"wallpaper","stats"],env=env,timeout=4,capture_output=True,text=True)
                if answer.returncode: return False
                records=tomllib.loads(answer.stdout).get("outputs",[])
                if len(records)!=2:return False
                ids={r.get("decoder_pid") for r in records}
                return (len(ids)==1 and None not in ids and all(r.get("kind")=="web" and r.get("decoder_processes",0)>=2
                    and r.get("decoder_rss_bytes",0)>0 and r.get("decoder_cpu_percent",-1)>=0 for r in records)
                    and str(pm) not in answer.stdout)
            wait(renderer_report,12)
        if args.wallpaper_test_pulse_bin:
            import wallpaper_spectrum
            wallpaper_spectrum.run(args,env,wait,tmp,config,write,match)
    finally:
        write(config,previous)
