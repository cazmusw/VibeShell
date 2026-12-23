'use strict';
// This is the packaged browser process. Project JavaScript never receives Node,
// Electron, preload IPC, native input devices, or a reference to this process.
const {app, BrowserWindow, protocol, session} = require('electron');
const fs = require('node:fs');
const path = require('node:path');
const readline = require('node:readline');
const config = JSON.parse(fs.readFileSync('/control/config.json', 'utf8'));
const origin = 'mosaic://project';
const entry = origin + '/' + config.entry.split('/').map(encodeURIComponent).join('/');
app.enableSandbox();
app.disableHardwareAcceleration();
protocol.registerSchemesAsPrivileged([{scheme:'mosaic',privileges:{standard:true,secure:true,supportFetchAPI:true}}]);
const mime = {html:'text/html',htm:'text/html',css:'text/css',js:'text/javascript',mjs:'text/javascript',json:'application/json',
  svg:'image/svg+xml',ico:'image/x-icon',png:'image/png',jpg:'image/jpeg',jpeg:'image/jpeg',webp:'image/webp',gif:'image/gif',apng:'image/apng',avif:'image/avif',
  mp4:'video/mp4',webm:'video/webm',ogg:'audio/ogg',wav:'audio/wav',woff:'font/woff',woff2:'font/woff2',ttf:'font/ttf',otf:'font/otf'};
const csp = "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; media-src 'self'; connect-src 'self'; worker-src 'none'; frame-src 'none'; child-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'";
let win, loaded = false, writable = true, properties = {}, hasProperties = false;
function asLiteral(value) { return JSON.stringify(JSON.stringify(value)); }
async function deliver() {
  if (!loaded || !hasProperties) return;
  const wrapped = Object.fromEntries(Object.entries(properties).map(([k,v])=>[k,{value:v}]));
  await win.webContents.executeJavaScript(`window.wallpaperPropertyListener?.applyUserProperties?.(JSON.parse(${asLiteral(wrapped)}))`).catch(()=>{});
  if (!win.isDestroyed()) win.webContents.invalidate();
}
const input = readline.createInterface({input:process.stdin,crlfDelay:Infinity});
input.on('close', ()=>app.quit());
input.on('line', line=>{
  if (line.length>262144) return;
  try {
    const message = JSON.parse(line);
    if(message.properties && typeof message.properties==='object' && !Array.isArray(message.properties)){
      properties=message.properties; hasProperties=true; void deliver();
    } else if (loaded && message.pointer) {
      // Only local pointer events over the visible preview. No host-wide input/keyboard API.
      const {kind,x,y,dx,dy}=message.pointer;
      if (!['mouseMove','mouseDown','mouseUp','mouseWheel'].includes(kind) || ![x,y].every(Number.isFinite) || x<0||y<0||x>1||y>1) return;
      const at={type:kind,x:Math.round(x*(config.width-1)),y:Math.round(y*(config.height-1))};
      if(kind==='mouseUp'||kind==='mouseDown')Object.assign(at,{button:'left',clickCount:1});
      if(kind==='mouseWheel'){
        if(![dx,dy].every(Number.isFinite))return;
        Object.assign(at,{deltaX:Math.max(-120,Math.min(120,dx)),deltaY:Math.max(-120,Math.min(120,dy))});
      }
      win.webContents.sendInputEvent(at);
    } else if (loaded && Array.isArray(message.spectrum) && message.spectrum.length===128 &&
               message.spectrum.every(v=>Number.isFinite(v) && v>=0 && v<=1)) {
      void win.webContents.executeJavaScript(`window.__mosaicAudio?.(JSON.parse(${asLiteral(message.spectrum)}))`).catch(()=>{});
    }
  } catch {}
});
const denied = () => new Response(null,{status:403});
app.whenReady().then(async()=>{
  const ses = session.fromPartition('mosaic-private',{cache:false});
  ses.setPermissionRequestHandler((_w,_p,cb)=>cb(false));
  ses.setPermissionCheckHandler(()=>false);
  ses.setDevicePermissionHandler(()=>false);
  ses.on('will-download',event=>event.preventDefault());
  ses.webRequest.onBeforeRequest((d,cb)=>cb({cancel:!d.url.startsWith(origin+'/') && !d.url.startsWith('data:image/')}));
  ses.protocol.handle('mosaic',(request)=>{
    try{
      const u=new URL(request.url), name=decodeURIComponent(u.pathname.slice(1));
      if(request.method!=='GET'||u.hostname!=='project'||!Object.hasOwn(config.files,name)) return denied();
      const f=path.join('/assets',name);
      let body=fs.readFileSync(f);
      const ext=path.extname(name).slice(1).toLowerCase();
      if((ext==='html'||ext==='htm')&&name===config.entry){
        // Install the Web Wallpaper API before the author's first inline script.
        const bootstrap='<script>let __audioCb;window.wallpaperRegisterAudioListener=f=>{if(typeof f==="function")__audioCb=f};window.__mosaicAudio=a=>__audioCb?.(a);<\/script>';
        let html=body.toString('utf8');const doctype=/^\s*<!doctype[^>]*>/i.exec(html);
        const at=doctype?doctype[0].length:0;body=Buffer.from(html.slice(0,at)+bootstrap+html.slice(at));
      }
      return new Response(body,{headers:{'Content-Type':mime[ext]||'application/octet-stream',
        'Content-Security-Policy':csp,'X-Content-Type-Options':'nosniff','Cache-Control':'no-store'}});
    } catch {return denied();}
  });
  const {width,height,fps}=config;
  win=new BrowserWindow({width,height,show:false,useContentSize:true,frame:false,webPreferences:{
    offscreen:true,session:ses,sandbox:true,contextIsolation:true,nodeIntegration:false,nodeIntegrationInWorker:false,
    webSecurity:true,webviewTag:false,plugins:false,devTools:false,backgroundThrottling:false,spellcheck:false}});
  const contents=win.webContents;
  contents.setAudioMuted(true);
  contents.setWindowOpenHandler(()=>({action:'deny'}));
  contents.on('will-navigate',e=>e.preventDefault());
  contents.on('will-frame-navigate',e=>e.preventDefault());
  contents.on('will-attach-webview',e=>e.preventDefault());
  contents.on('render-process-gone',()=>app.exit(3));
  win.setContentSize(width,height);
  contents.setFrameRate(fps);
  contents.on('paint',(_e,_dirty,image)=>{
    if(!loaded||!writable)return;
    const size=image.getSize();
    if(size.width!==width||size.height!==height)return;
    const raw=image.toBitmap();
    if(raw.length!==width*height*4)return;
    writable=process.stdout.write(raw);
    if(!writable)process.stdout.once('drain',()=>{writable=true;});
  });
  await win.loadURL(entry);
  loaded=true;
  await deliver();
  contents.invalidate();
}).catch(e=>{console.error('Wallpaper browser:',e.message);app.exit(2);});
