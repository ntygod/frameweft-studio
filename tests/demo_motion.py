"""Build the editable 逐浪 sample from a test video, using the installed CLI.
Run after tests/make_motion.py. Outputs go into a new folder only.
"""
import sys, math, json, shutil, subprocess as sp
from pathlib import Path
import cv2 as cv
import numpy as np
import make_motion
from make_motion import D,W,H,N,writer,col
B=Path(sys.argv[2] if len(sys.argv)>2 else ".ai-work/studio/target/release")
make_motion.F=B/"bin/ffmpeg.exe"
dest=Path(sys.argv[1])
dest.mkdir(parents=True,exist_ok=False)
def background(out):
    pipe=writer(out)
    y,x=np.mgrid[:H,:W].astype('float32')
    rng=np.random.default_rng(18)
    noise=rng.normal(0,3.9,(H,W)).astype('float32')
    stars=rng.random((65,4))
    phases=rng.random(12)
    def rgb(v):return np.array(col(v),dtype='float32')
    for f in range(N):
        t=f/24.
        d=np.sqrt((x-764+t*5)**2+(y-145-t*2)**2)
        v=np.exp(-d/432)
        sky=rgb('102646')+(rgb('427083')-rgb('102646'))*v[:,:,None]
        sky+=np.maximum(0,1-d/250)[:,:,None]*rgb('64492c')
        sky+=np.sin(0.014*x+0.006*y+t*.5)[:,:,None]*4
        im=sky.astype('uint8')
        sun=(round(764-t*5),round(145+t*2))
        for r,c in [(112,'998469'),(100,'d0ab76'),(93,'ddba85')]:
            cv.circle(im,sun,r,col(c),1,cv.LINE_AA)
        for r in range(84,0,-1):
            color=rgb('ffe5ae')-rgb('112a32')*r*r/7100
            cv.circle(im,sun,r,tuple(map(int,color)),-1,cv.LINE_AA)
        for i,(a,b,c,k) in enumerate(stars):
            u=int((a*W+6*math.sin(i+t*.5))%W);v=int((b*(H-19)-t*8*c)%H)
            if (u<270 and v<182)or (u-sun[0])**2+(v-sun[1])**2<89**2:continue
            cv.circle(im,(u,v),1+int(c>.94),col('c4be9c' if k>.65 else '6698a3'),-1,cv.LINE_AA)
        xx=np.arange(-5,W+6)
        for j,(base,shade,rim) in enumerate([(360,'295666','789893'),(400,'1b465d','598588'),(437,'103953','79aaa1'),(485,'0a2a45','458893'),(534,'081d35','305a78')]):
            wave=base+40*np.cos(xx*.009+t*.33+phases[j]*5)+12*np.sin(xx*.017-t*.52+phases[j+2]*6)+17*np.sin(xx*.006+t*.71+phases[j+3]*7)
            wave-=.00033*(xx-480)**2
            points=np.column_stack((xx,wave)).astype('int32')
            cv.fillPoly(im,[np.vstack((points,[W+5,H],[-5,H])).astype('int32')],col(shade),cv.LINE_AA)
            for offset in [0,6,14,24]:
                cv.polylines(im,[points+(0,offset)],False,tuple(int(c) for c in rgb(shade)+(rgb(rim)-rgb(shade))*(1 if not offset else .52-offset*.014)),1,cv.LINE_AA)
        # Quiet accents stay in the plate. Both text elements are editable.
        cv.line(im,(52,46),(83,46),col('efd7ae'),2,cv.LINE_AA)
        cv.line(im,(87,46),(131,46),col('618c9c'),1,cv.LINE_AA)
        im=np.clip(im.astype('float32')+noise[:,:,None],0,255).astype('uint8')
        pipe.stdin.write(im.tobytes())
    pipe.stdin.close()
    assert pipe.wait()==0
def run(*args):
    r=sp.run([str(B/'fw.exe'),*map(str,args)],capture_output=True)
    if r.returncode:raise RuntimeError(r.stdout.decode('utf8')[:450])
    return json.loads(r.stdout)
def save(path,x):path.write_text(json.dumps(x,ensure_ascii=False),encoding="utf8");return path
def build():
    bg=dest/'潮汐.mp4';src=dest/'游鱼·原片.mp4'
    background(bg)
    shutil.copyfile(D/'bend.mp4',src)
    base=D/'demo-plate.fw'
    p=run('new',base,W,H,24,src,bg,'--overwrite')
    p['name']='逐浪'
    p['assets'][0]['path']=str(src.resolve())
    p['assets'][1]['path']=str(bg.resolve())
    a,b=p['clips']
    b.update(track=1,start=0)
    a.update(track=0)
    ref=save(D/'base-reef.fw',p)
    pts=save(dest/'选点.json',[[.385,.61,1]])
    uid=run('segment',ref,a['id'],24,pts,D/'reef.fw','--overwrite')['id']
    result=run('follow',D/'reef.fw',uid,24,D/'tracked.fw','--overwrite')
    assert result['tracked']==96
    doc=json.loads((D/'tracked.fw').read_text(encoding='utf8'))
    doc['tracks']=5
    doc['clips'][-1].update(saturation=1.1,brightness=.012,id='fish')
    uid='fish'
    def title(uid,value,track,size,font,x,y,w,color,param,bold):
        return dict(id=uid,kind='text',track=track,text=value,size=size,font=font,x=x,y=y,width=w,color=color,bold=bold,start=0,len=96,param=param)
    doc['clips']+=[title('title','逐 浪',3,58,'Microsoft YaHei UI',125,94,190,'#fff1d8','标题',True),
                 title('kicker','T I D A L   /   S T U D Y',4,14,'Segoe UI',126,145,220,'#a4d8ce','副题',True)]
    doc['variants']=[{'name':'中文','标题':'逐 浪','副题':'T I D A L   /   S T U D Y'},{'name':'English','标题':'Tide','副题':'S T U D Y    0 1'}]
    sample=dest/'逐浪.fw'
    run('edit',save(D/'constructed.fw',doc),save(D/'grade.json',dict(op='set',id=uid,values={'contrast':1.03})),sample)
    for t in [0,24,50,70,94]:run('preview',sample,t,D/f'demo{t}.png','--overwrite')
    print(sample,uid,result)
if __name__=='__main__':build()
