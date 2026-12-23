'use strict';
const canvas=document.querySelector('canvas'), ctx=canvas.getContext('2d',{alpha:false});
let props={}, scene=null, images=new Map();
function read(p){return p.user && Object.hasOwn(props,p.user)?props[p.user].value:p.value;}
function rgb(v){const c=(Array.isArray(v)?v:String(v).split(/\s+/)).map(x=>Math.max(0,Math.min(255,255*Number(x)||0)));return 'rgb('+c.join(',')+')';}
function draw(){
 if(!scene)return;
 canvas.width=innerWidth;canvas.height=innerHeight;
 ctx.scale(canvas.width/scene.w,canvas.height/scene.h);
 ctx.fillStyle=rgb(scene.background);ctx.fillRect(0,0,scene.w,scene.h);
 for(const l of scene.layers){
   if(!read(l.visible))continue;
   ctx.save();ctx.translate(l.origin[0],scene.h-l.origin[1]);ctx.rotate(-l.angle*Math.PI/180);
   ctx.scale(...l.scale);ctx.globalAlpha=Math.min(1,Math.max(0,Number(read(l.alpha))));
   const [w,h]=l.size;
   if(l.texture)ctx.drawImage(images.get(l.texture),-w/2,-h/2,w,h);
   else{ctx.fillStyle=rgb(read(l.color));ctx.fillRect(-w/2,-h/2,w,h);}
   ctx.restore();
 }
}
window.wallpaperPropertyListener={applyUserProperties(p){props=p;draw();}};
addEventListener('resize',draw);
(async()=>{const s=await(await fetch('data.json')).json();
 for(const l of s.layers)if(l.texture&&!images.has(l.texture)){
   let img=new Image();img.src='/'+l.texture.split('/').map(encodeURIComponent).join('/');await img.decode();images.set(l.texture,img);
 }
 scene=s;draw();
})();
