"""Reproducible motion test. From repo root, run make_motion.py then
python tests/motion.py <portable app folder> <new alphanumeric run id>.
Both solvers use identical seed mattes. Lost frames count as zero IoU
when the object is present. Never pass private footage as a fixture.
"""
from pathlib import Path
import sys,json,subprocess as sp,cv2 as cv,numpy as np,hashlib
D=Path('.ai-work/motion')
B=Path(sys.argv[1] if len(sys.argv)>1 else '.ai-work/studio/target/release')
import time
tag=sys.argv[2] if len(sys.argv)>2 else 'trial'
R=D/tag
assert tag.isalnum()
R.mkdir(exist_ok=False)
def read(f): return json.loads(f.read_text(encoding='utf-8-sig'))
def sid(f): return read(f)['clips'][-1]['id']
def run(*args):
    r=sp.run([str(B/'fw.exe'),*map(str,args)],capture_output=True)
    if r.returncode:raise RuntimeError(str(args)[:100]+r.stdout.decode('utf-8')[:260]+r.stderr.decode('utf-8',errors='replace')[:260])
    return json.loads(r.stdout)
def sha(file):return hashlib.sha256(file.read_bytes()).hexdigest()
def save(file,data):
    path=D/file
    path.write_text(json.dumps(data,ensure_ascii=False),encoding='utf8')
    return path
def mask(data):
    binary=(data>127).astype('int8')
    ys,xs=np.where(binary);l=max(0,xs.min()-2);r=min(data.shape[1],xs.max()+3)
    u=max(0,ys.min()-2);b=min(data.shape[0],ys.max()+3)
    m=binary[u:b,l:r]
    runs=[]
    for y,row in enumerate(m):
        borders=np.where(np.diff(np.pad(row,1)))[0].tolist()
        for i in range(0,len(borders),2):runs.append([y,borders[i],borders[i+1]])
    return dict(rect=[l/960,u/540,(r-l)/960,(b-u)/540],matte=dict(w=m.shape[1],h=m.shape[0],runs=runs))

cases=['swim','bend','loss']+(['camera'] if (D/'camera.mp4').exists() else [])
def solve(name,kind):
    p=D/f'{name}-{kind}.fw'
    out=D/f'{name}-{tag}{kind}.fw'
    f=46 if name=='camera' else 24
    now=time.perf_counter()
    result=run('follow',p,sid(p),f,out,'--overwrite')
    print(name,kind,result,round(time.perf_counter()-now,2),flush=True)
    return out

hashes={s:sha(s) for s in D.glob("*.mp4")}
for name in cases:
    src=D/(name+'.mp4')
    p=D/(name+'.fw')
    clip=run('new',p,960,540,24,src,'--overwrite')['clips'][0]['id']
    if name=='camera':
        points=[[.545,.47,1],[.552,.208,1],[.566,.152,1]]
        n=46
    else:
        n=24
        points=[[.385,.61,1],[.461,.68,1],[.276,.527,1]]
        m=mask(cv.imread(str(D/name/f'{n:03}.png'),0))
        anchor=dict(op='cutout',id=clip,t=n,mask='subject',**m)
        target=D/(name+'-gt.fw')
        subj=run('edit',p,save(name+'-start.json',anchor),target,'--overwrite')['id']
        print(name,run('track',target,subj,n,D/(name+'-old.fw'),'--overwrite'),flush=True)
    pts=save(name+'-points.json',points)
    masks=run('masks',p,clip,n,pts)
    print(name,[(round(m["score"],3),[round(x,3) for x in m["rect"]]) for m in masks],flush=True)
    save(name+'-masks.json',masks)
    anchor=dict(op='cutout',id=clip,t=n,mask='subject',**masks[0])
    subj=run('edit',p,save(name+'-auto.json',anchor),D/(name+'-seg.fw'),'--overwrite')['id']
    print(name,run('track',D/(name+'-seg.fw'),subj,n,D/(name+'-oldseg.fw'),'--overwrite'),flush=True)
    run('layer',D/(name+'-seg.fw'),subj,n,D/(name+'-alpha.png'),'--overwrite')
solves={(name,k):solve(name,k) for name in cases for k in (['seg'] if name=='camera' else ['seg','gt'])}
truth=read(D/'truth.json')
def frame(folder,n):
    data=np.fromfile(str(folder/f'{n:06}.png'),dtype='uint8')
    return cv.imdecode(data,cv.IMREAD_UNCHANGED)
def iou(a,b):
    return float(np.sum(a&b))/max(1,float(np.sum(a|b)))
def measure(name,p,prefix):
    dest=R/(name+prefix)
    info=run('sequence',p,sid(p),dest)
    print(name,prefix,end=' ',flush=True)
    assert info['start']==0 and info['pattern']=='%06d.png'
    result={}
    if 'rig' in read(p)['clips'][-1]:
        report=run('motion',p,sid(p))
        result.update({k:v for k,v in report.items() if k not in ['id','frames']})
        poses=report['frames']
        result['localFrames']=sum(x['local'] for x in poses)
        result['edges']=sum(x['refined'] for x in poses)
        if name!='camera':
            a=[abs(x['angle']-truth[str(x['t'])][3]+truth[str(x['reference'])][3]) for x in poses]
            z=[abs(x['scale']*truth[str(x['reference'])][2]/truth[str(x['t'])][2]-1) for x in poses]
            result.update(deg=round(float(np.mean(a)),4),scalePct=round(float(np.mean(z)*100),4))
    pred=[];missing=[];falsePositive=0
    for i in range(info['frames']):
        alpha=frame(dest,i)[:,:,3]>127
        if not alpha.any():missing.append(i)
        if name!='camera':
            gt=cv.imread(str(D/name/f'{i:03}.png'),0)>127
            if gt.any():pred.append(iou(gt,alpha))
            elif alpha.any():falsePositive+=1
    result.update(visible=info['frames']-len(missing))
    if pred:
        result.update(IoU=round(float(np.mean(pred)),5),p05=round(float(np.percentile(pred,5)),5),worst=round(min(pred),5),falsePositive=falsePositive)
    print(result,flush=True)
    return result
scores={}
for name in cases:
    scores[name]={}
    for k in (['seg'] if name=='camera' else ['seg','gt']):
        baseline=D/(name+('-oldseg.fw' if k=='seg' else '-old.fw'))
        for prefix,p in [('old',baseline),('new',D/f'{name}-{tag}{k}.fw')]:
            scores[name][prefix+k]=measure(name,p,prefix+k)
    save(tag+'/benchmark.json',scores)

assert scores['swim']['newseg']['visible']==96 and scores['swim']['newseg']['IoU']>.90
assert scores['swim']['newgt']['deg']<1 and scores['swim']['newgt']['scalePct']<1
assert scores['bend']['newseg']['IoU']>.87 and scores['bend']['newseg']['edges']>30
assert scores['loss']['newseg']['lost']==[[34,96]] and scores['loss']['newseg']['falsePositive']==0

def edit(p,ops,name):
    f=R/(name+'.fw')
    run('edit',p,save(tag+'/'+name+'.json',ops),f)
    return f
def expect_error(*args):
    try:run(*args)
    except RuntimeError:return
    raise AssertionError(str(args))
# One positive click, default ranked candidate, no manual corrections.
p=D/'bend.fw'
one=R/'one.fw'
i=run('segment',p,sid(p),24,save(tag+'/one.json',[[.385,.61,1]]),one)['id']
run('follow',one,i,24,R/'one-track.fw')
scores['single']=measure('bend',R/'one-track.fw','single')
assert scores['single']['IoU']>.90
# Second automatic segmentation after reappearance must not cross either gap.
p=solves['loss','seg']
i=sid(p)
x,y,_,_=truth['60']
pts=save(tag+'/prompt60.json',[[x/960,y/540,1]])
r=R/'reset.fw'
run('anchor',p,i,60,pts,r)
z=R/'reacquired.fw'
res=run('follow',r,i,60,z)
assert res['lost']==[[34,53],[76,96]],res
scores['reacquired']=measure('loss',z,'recovered')
assert scores['reacquired']['falsePositive']==0 and scores['reacquired']['IoU']>.85
# Bake the visible outline, then use independent masks at two manual anchors.
p=solves['bend','seg']
i=sid(p)
m=run('mask-at',p,i,50)
assert len(m['matte']['runs'])>90
ops=[dict(op='anchor',id=i,t=t,**mask(cv.imread(str(D/'bend'/f'{t:03}.png'),0))) for t in (50,79)]
r=edit(p,ops,'anchors')
assert run('motion',r,i)['anchors']==[24,50,79]
z=R/'local.fw'
res=run('follow',r,i,68,z,'--between')
def frames(p):
    return {h['f']:h for h in read(p)['clips'][-1]['rig']['frames']}
a,b=frames(r),frames(z)
assert all(a[t]==b[t] for t in a if t<=50 or t>=79)
assert all(b[t]['key'] in [b[50]['key'],b[79]['key']] for t in range(51,79))
assert res['anchors']==[24,50,79]
scores['anchors']=measure('bend',z,'anchored')
r=edit(z,dict(op='dropAnchor',id=i,t=50),'drop')
assert run('motion',r,i)['anchors']==[24,79]
expect_error('follow',r,i,4,R/'bad.fw','--between')
expect_error('sequence',r,i,R)
expect_error('track',r,i,60,R/'bad.fw')
expect_error('follow',r,i,60,D/'bend.mp4','--overwrite')
# Verify re-opening, a transform and a split produce a pixel-identical cut.
split=edit(z,dict(op='split',id=i,t=68),'split')
for f,n in [(split,'left'),(z,'unsplit')]:
    run('preview',f,77,R/f'{n}.png')
assert sha(R/'left.png')==sha(R/'unsplit.png')
mv=edit(z,[dict(op='trim',id=i,start=20,end=90),dict(op='move',id=i,start=37)],'moved')
assert run('motion',mv,i)['anchors']==[41,67,96]
run('sequence',mv,i,R/'offset',94,95)
assert np.array_equal(frame(R/'offset',94),frame(R/'bendanchored',77))
# Compare colour inside the recovered mask with the real, independently decoded video frame.
for t in [0,22,41,68,95]:
    name=R/f'src-{t}.png'
    run('preview',p,t,name,'original')
    im=cv.imdecode(np.fromfile(name,dtype='uint8'),cv.IMREAD_COLOR)
    fg=frame(R/'bendnewseg',t)
    solid=fg[:,:,3]==255
    assert solid.sum()>2000
    assert np.abs(im[solid].astype('int16')-fg[solid,:3]).mean()<1.5
grade=edit(z,[dict(op='delete',id=read(z)['clips'][0]['id']),dict(op='set',id=i,values=dict(x=397,y=330,angle=14,scale=.85,opacity=.67,contrast=1.2))],'graded')
run('sequence',grade,i,R/'grade',62,65)
run('preview',grade,63,R/'grade.png')
im=cv.imdecode(np.fromfile(R/'grade.png',dtype='uint8'),cv.IMREAD_COLOR)
fg=frame(R/'grade',63)
assert 169<=int(fg[:,:,3].max())<=172
assert np.max(np.abs(fg[:,:,:3].astype('float32')*fg[:,:,3:]/255.-im))<1.1
for s,h in hashes.items():assert sha(s)==h
save(tag+'/benchmark.json',scores)
print('PASS: source pixels, hashes, anchor spans, failed track, split, trim, transforms, PNG, live resegment')
