import json,sys,subprocess as sp,hashlib,time
from pathlib import Path
import numpy as np
from PIL import Image,ImageDraw,ImageFont
b=Path(sys.argv[1]).resolve()
fw=b/'fw.exe'
ff=b/'bin/ffmpeg.exe'
d=Path(".ai-work/studio")/("视觉 "+sys.argv[2])
d.mkdir(exist_ok=False)
d=d.resolve()
def run(*args):
    p=sp.run(list(map(str,[fw,*args])),capture_output=True)
    if p.returncode:raise RuntimeError((p.stdout+p.stderr).decode("utf8",'replace')[:360])
    return json.loads(p.stdout)
def save(name,obj):
    f=d/(name+".json")
    f.write_text(json.dumps(obj,ensure_ascii=False),encoding="utf-8")
    return f
def digest(file):return hashlib.sha256(file.read_bytes()).hexdigest()
def writer(file,w,h):
    return sp.Popen([str(ff),'-v','error','-f','rawvideo','-s',f"{w}x{h}",'-pix_fmt','rgb24','-framerate','25','-i','pipe:0','-c:v','libx264','-pix_fmt','yuv420p','-crf','12',str(file)],stdin=sp.PIPE)
sample=b/'sample/向海而行.fw'
src=b/'sample/岬角·原片.mp4'
sha=digest(src)
clip=run('inspect',sample)['clips'][0]['id']
pts=save("灯塔点",[[.816,.26,1],[.815,.44,1]])
start=time.time()
res=run("masks",sample,clip,0,pts)
print("tower",[(a["area"],a["score"]) for a in res],time.time()-start,flush=True)
which=max(range(len(res)),key=lambda i:res[i]["rect"][3] if res[i]["area"]<.13 else 0)
tower=d/"灯塔分层.fw"
layer=run("segment",sample,clip,0,pts,tower,which)["id"]
file=d/"灯塔.png"
run("layer",tower,layer,0,file)
alpha=np.asarray(Image.open(file))[:,:,3]
print("alpha",alpha.shape,float((alpha>127).mean()),flush=True)
assert alpha.min()==0 and alpha.max()==255 and alpha.shape[0]>130 and (alpha>127).mean()<.91
assert digest(src)==sha
capt=d/"多镜头 原片.mp4"
proc=writer(capt,640,360)
font=ImageFont.truetype("C:/Windows/Fonts/msyhbd.ttc",56)
for i in range(105):
    im=Image.new('RGB',(640,360),(21,65,100) if i<70 else (131,42,29))
    draw=ImageDraw.Draw(im)
    draw.ellipse((360+i,214,480+i,334),fill=(253,179,90))
    draw.polygon([(0,225),(460,317),(640,269),(640,360),(0,360)],fill=(23,102,118))
    if 7<=i<33 or 45<=i<92:
        draw.text((72,82),'夏日来信' if i<33 else '海边车站',font=font,anchor='lt',fill='white')
    proc.stdin.write(im.tobytes())
proc.stdin.close()
assert proc.wait()==0
base=d/"分镜.fw"
cid=run("new",base,640,360,25,capt)["clips"][0]["id"]
start=time.time()
found=run("discover",base,cid,0,105,8)
print("detect",time.time()-start,found['cuts'],[(a['text'],a['start'],a['end'],a['observations']) for a in found['ops']],flush=True)
save("提取结果",found)
# A single "0" from the moving orange disk is a possible OCR false positive.
# Keep uncertain rows for review and never commit them by default.
title=[op for op in found["ops"] if not op["needsReview"] and not op["existing"]]
found["ops"]=title
assert [(a['text'],a['start'],a['end']) for a in title]==[('夏日来信',7,33),('海边车站',45,70),('海边车站',70,92)]
for i,op in enumerate(title):op["text"]=['海岸日记','奔向海洋','下一班车'][i]
project=d/"确认模板.fw"
run('edit',base,save('确认',found),project)
assert len(run('check',project)['params'])==3
run('template',project,d/"数据表.csv")
run('export',project,d/"三段标题.mp4")
source=d/"平移 原片.mp4"
proc=writer(source,640,360)
poly=[(68,3),(122,107),(83,97),(80,145),(61,145),(55,96),(11,109)]
for i in range(50):
    im=Image.new('RGB',(640,360),(35,83,115))
    draw=ImageDraw.Draw(im)
    draw.ellipse((420,80+i,550,210+i),fill=(70,144,159))
    draw.polygon([(0,300-i),(280,240),(640,300),(640,360),(0,360)],fill=(34,149,156))
    draw.polygon([(x+145+2*i,y+86+i) for x,y in poly],fill=(245,168,46),outline=(255,208,124),width=3)
    proc.stdin.write(im.tobytes())
proc.stdin.close()
assert proc.wait()==0
sha=digest(source)
base=d/'平移.fw'
cid=run('new',base,640,360,25,source)['clips'][0]['id']
points=save("箭头点",[[.35,.387,1],[.34,.5,1]])
items=run('masks',base,cid,10,points)
print("arrow",[(a["rect"],a["score"]) for a in items],flush=True)
best=max(range(len(items)),key=lambda i: items[i]['score'] if items[i]['area']<.12 else -99)
subject=d/"分层.fw"
sid=run("segment",base,cid,10,points,subject,best)["id"]
tr=d/'传播.fw'
print(run("track",subject,sid,10,tr))
c=run("inspect",tr)["clips"][-1]
assert len(c["motion"])==50
err=max(abs((r[0]-c["rect"][0])*640-(n-10)*2) for n,r in c["motion"])
print("motion max",err,flush=True)
assert err<=1.2
pinned=d/'校正.fw'
op=dict(id=sid,t=30,rect=c["motion"][30][1],pin=True,op="region")
run('edit',tr,save('锚点',op),pinned)
again=d/"复跟.fw"
run("track",pinned,sid,10,again)
assert len(run("inspect",again)["clips"][-1]["pins"])==2
edit=d/"重构.fw"
run('edit',again,save("重构指令",[dict(op="set",id=cid,values=dict(hidden=True)),dict(op="set",id=sid,values=dict(x=347,saturation=.4))]),edit)
run("export",edit,d/"平移分层.mp4")
for n in [0,24,49]:
    png=d/("重构%d.png"%n)
    run('preview',edit,n,png)
    a=np.array(Image.open(png)).astype(float)[:,:,:3]
    bgr=sp.check_output([str(ff),'-v','error','-i',str(d/'平移分层.mp4'),'-vf',f"select=eq(n\\,{n})",'-frames:v','1','-pix_fmt','rgb24','-f','rawvideo','pipe:1'])
    b=np.frombuffer(bgr,dtype=np.uint8).reshape(360,640,3)
    assert np.abs(a-b).mean()<2
    print(n,float((a[:,:,0]>50).mean()),float(np.nonzero(a[:,:,0]>60)[1].mean()))
assert digest(source)==sha
print("passed")
