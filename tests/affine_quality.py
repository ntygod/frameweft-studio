"""Measured transform costs include decode, shader upload/readback and x264."""
from pathlib import Path
import os,sys,json,time,subprocess as sp
import cv2 as cv
import numpy as np
dev=Path(sys.argv[1]).resolve()
old=Path(sys.argv[2]).resolve() if len(sys.argv)>2 else None
d=Path('.ai-work/deep').resolve()
def command(app,backend,*args):
    res=sp.run([str(app/'fw.exe'),*map(str,args),'--overwrite'],env=dict(os.environ,FRAMEWEFT_COMPOSITE=backend,FRAMEWEFT_PROFILE='1'),stdout=sp.PIPE,stderr=sp.PIPE)
    if res.returncode:raise ValueError(res.stderr.decode('utf8','replace')[-700:])
    return res.stderr.decode('utf8','replace')
def screen(app,src,b,t):
    path=d/f'{b}.png'
    log=command(app,b,'preview',src,t,path)
    if b=='gpu' and 'shader ready' not in log:raise AssertionError(log)
    return cv.imdecode(np.fromfile(path,dtype=np.uint8),1)
def compare(a,b):
    e=cv.absdiff(a,b)
    return [int(e.max()),round(float(e.mean()),9),int(np.count_nonzero(e>1))]
result={}
for name in ['zoomuhd','zoommix']:
    pr=d/'media'/(name+'.fw')
    r={}
    for t in [0,25,70,93,134]:
        x=screen(dev,pr,'cpu',t);y=screen(dev,pr,'gpu',t)
        r[t]=compare(x,y)
    result[name]=r
    print(name,'RGB',r,flush=True)
if old:
    for name in ['short','zoomuhd']:
        pr=d/'media'/(name+'.fw'); times={}
        for label,app,b in [('1.4',old,'auto'),('CPU',dev,'cpu'),('auto',dev,'auto')]:
            ts=time.perf_counter()
            log=command(app,b,'export',pr,d/f'{name}-{label}.mp4',18)
            times[label]=[round(time.perf_counter()-ts,3),'shader ready' in log]
            print(name,label,times[label],flush=True)
        result[name+'_seconds']=times
        pairs=[cv.VideoCapture(str(d/f'{name}-{label}.mp4')) for label in ['1.4','CPU','auto']]
        differences=[]
        while True:
            group=[v.read() for v in pairs]
            assert len({ret for ret,_ in group})==1
            if not group[0][0]:break
            a,b,c=[im for ret,im in group]
            differences.append([float(cv.absdiff(a,b).mean()),float(cv.absdiff(b,c).mean())])
        for v in pairs:v.release()
        result[name+'_encoded_rgb_mae']=np.array(differences).mean(axis=0).tolist()
        print(name,'encoded',len(differences),result[name+'_encoded_rgb_mae'])
(d/'affine.json').write_text(json.dumps(result,indent=2))
