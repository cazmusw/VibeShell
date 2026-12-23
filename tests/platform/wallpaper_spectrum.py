"""Private null sink -> actual parec mono/stereo FFT -> Web API -> measured layer pixels."""
import json
import math
import struct
import subprocess
from pathlib import Path

def run(args,env,wait,tmp,config,write,match):
    assert Path(env['XDG_RUNTIME_DIR']).resolve()==(tmp/'runtime').resolve()
    native=tmp/'runtime/pulse/native'
    assert env['PULSE_SERVER']==f'unix:{native}'
    native.parent.mkdir(exist_ok=True,mode=0o700)
    bin=args.wallpaper_test_pulse_bin
    server=subprocess.Popen([bin/'pulseaudio','-n','--daemonize=no','--use-pid-file=no','--exit-idle-time=-1',
           '-L',f'module-native-protocol-unix socket={native} auth-anonymous=1','-L','module-null-sink sink_name=fixture'],
           env=env,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
    try:
        def command(*a):
            r=subprocess.run([bin/'pactl',*a],env=env,capture_output=True,timeout=4)
            return r
        wait(lambda:command('info').returncode==0)
        project=tmp/'spectrum';project.mkdir();manifest=project/'project.json'
        manifest.write_text('{"type":"web","file":"page.html"}')
        (project/'page.html').write_text('<!doctype html><body style="background:blue"><script>wallpaperRegisterAudioListener(s=>{if(s.length===128 && Math.max(...s)>0.08)document.body.style.background="lime"})</script>')
        subprocess.run([args.wallpaper_live,'trust',manifest],env=env,check=True,timeout=10)
        row='[outputs.HEADLESS-1]\nimage='+json.dumps(str(manifest))+'\nfit="fill"\nfps=15\n'
        write(config,row);wait(lambda:match('HEADLESS-1',(0,0,255)))
        assert b'parec' not in command('list','source-outputs').stdout
        write(config,row+'spectrum_project='+json.dumps(str(manifest))+'\n')
        wait(lambda:b'parec' in command('list','source-outputs').stdout)
        samples=b''.join(struct.pack('<hh',int(20000*math.sin(2*math.pi*1400*i/22050)),0) for i in range(22050*2))
        subprocess.run([bin/'pacat','--device=fixture','--raw','--format=s16le','--rate=22050','--channels=2'],
                 env=env,input=samples,check=True,timeout=10)
        wait(lambda:match('HEADLESS-1',(0,255,0)))
        write(config,row);wait(lambda:b'parec' not in command('list','source-outputs').stdout)
    finally:
        server.terminate()
        try:server.wait(4)
        except subprocess.TimeoutExpired:server.kill();server.wait()
