"""Conservative unpacked orthographic Scene compatibility profile. No project code."""
import json
import math
from pathlib import Path, PurePosixPath
from assets import LIMIT, read, relative

def unsafe_features(node):
    if isinstance(node, dict):
        for k,v in node.items():
            if k.lower() in {"script","animation","effects","particle","sound","model","text","light","puppet","parent","mesh","combos","constantshadervalues"} and v:
                raise ValueError(f"Unsupported Scene feature: {k}")
            unsafe_features(v)
    elif isinstance(node,list):
        for v in node: unsafe_features(v)

def vector(v, n):
    if not isinstance(v,str):raise ValueError("Invalid Scene vector")
    parts=v.split()
    if len(parts)!=n or any(not math.isfinite(float(x)) or abs(float(x))>100000 for x in parts):
        raise ValueError("Invalid Scene vector")
    return [float(x) for x in parts]

def prepare(root, entry, meta, body):
    if not entry.lower().endswith(".json"): raise ValueError("Packed Scene projects are not supported")
    s=json.loads(read(root,entry,1024*1024).decode("utf-8-sig"))
    unsafe_features(s)
    g=s["general"]
    if any(g.get(k) for k in ("bloom","hdr","cameraparallax","camerashake","perspective")) or g.get("zoom",1)!=1:
        raise ValueError("Scene requires non-orthographic rendering or postprocessing")
    projection=g["orthogonalprojection"]
    w,h=projection["width"],projection["height"]
    if not all(isinstance(n,int) and 1<=n<=16384 for n in (w,h)):raise ValueError("Invalid projection dimensions")
    objects=s["objects"]
    if not isinstance(objects,list) or len(objects)>64:raise ValueError("Unsupported Scene layer count")
    assets={}; objects_out=[];used=0
    def load_ref(name):
        name=relative(name)
        if not name or not name.endswith(".json"):raise ValueError("Unsupported Scene model/material")
        data=json.loads(read(root,name,256*1024).decode("utf-8-sig"));unsafe_features(data);return data
    for o in objects:
        if o.get("perspective") or o.get("alignment","center")!="center" or o.get("colorBlendMode",0)!=0 or o.get("brightness",1)!=1:
            raise ValueError("Unsupported Scene layer transform or blend")
        angle=vector(o.get("angles","0 0 0"),3)
        if angle[:2]!=[0,0]:raise ValueError("3D Scene rotation is not supported")
        origin=vector(o["origin"],3); size=vector(o["size"],2); scale=vector(o.get("scale","1 1 1"),3)
        if min(size)<=0 or min(scale[:2])<=0:raise ValueError("Invalid layer dimensions")
        model=o["image"]
        texture=None
        if model not in ("models/util/solidlayer.json","models/util/white.json"):
            model=load_ref(model);mat=load_ref(model["material"]);passes=mat["passes"]
            if len(passes)!=1 or passes[0].get("shader","genericimage2") not in ("genericimage","genericimage2") or passes[0].get("blending","translucent") not in ("normal","translucent","opaque"):
                raise ValueError("Unsupported material shader or blending")
            refs=passes[0].get("textures") or []
            if len(refs)!=1:raise ValueError("Only one unpacked image texture per layer is supported")
            texture=relative(refs[0])
            if not texture or PurePosixPath(texture).suffix.lower() not in (".png",".jpg",".jpeg",".webp",".gif"):
                raise ValueError("Packed Scene textures are not supported")
            if texture not in assets:
                assets[texture]=read(root,texture,LIMIT-used);used+=len(assets[texture])
            if o.get("color","1 1 1")!="1 1 1" and (isinstance(o.get("color"),dict) or vector(o["color"],3)!=[1,1,1]):
                raise ValueError("Tinted raster textures are not supported")
        def binding(key,default):
            v=o.get(key,default)
            if isinstance(v,dict):
                if not set(v)<= {"user","value"} or not isinstance(v.get("user"),str):
                    raise ValueError("Unsupported Scene binding")
                return {"user":v["user"],"value":v.get("value",default)}
            return {"value":v}
        objects_out.append({"origin":origin[:2],"size":size,"scale":scale[:2],"angle":angle[2],
            "texture":texture,"visible":binding("visible",True),"alpha":binding("alpha",1),"color":binding("color","1 1 1")})
    data={"w":w,"h":h,"background":vector(g.get("clearcolor","0 0 0"),3),"layers":objects_out}
    # All executable bytes come from the packaged renderer, never scene metadata.
    assets["mosaic-internal/index.html"]=b'<!doctype html><meta charset=utf-8><style>*{margin:0}canvas{display:block;width:100vw;height:100vh}</style><canvas></canvas><script src="render.js"></script>'
    assets["mosaic-internal/render.js"]=Path(__file__).with_name("scene-client.js").read_bytes()
    assets["mosaic-internal/data.json"]=json.dumps(data,allow_nan=False).encode()
    return "scene","mosaic-internal/index.html",assets
