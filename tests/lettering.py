"""Black-box localization, motion and retouch tests. Uses only public CLI ops.
Usage: python tests/lettering.py path/to/portable run-label [path/to/1.2/fw.exe]
"""
from pathlib import Path
import math,json,sys,time,hashlib,subprocess
import numpy as np, cv2
D=Path('.ai-work/type13/fixtures').resolve()
FW=Path(sys.argv[1]).resolve()/'fw.exe'
label=sys.argv[2]
assert label.isalnum()
out=D.parent/label
out.mkdir()
old=Path(sys.argv[3]).resolve() if len(sys.argv)>3 else FW
def call(*parts,fw=FW,ops=None,fail=False):
    cmd=[str(fw),*map(str,parts)]
    p=subprocess.run(cmd,input=json.dumps(ops).encode() if ops is not None else None,capture_output=True)
    r=p.stdout.decode('utf-8','replace')
    if bool(p.returncode)!=fail:raise AssertionError((cmd,r[:400],p.stderr[-500:]))
    return json.loads(r)
def edit(p,d,*ops,fw=FW):return call('edit',p,'-',d,fw=fw,ops=ops)
def save(path,obj):path.write_text(json.dumps(obj,ensure_ascii=False,indent=1),'utf8')
def sha(path):return hashlib.sha256(path.read_bytes()).hexdigest()
def png(p,n,file,fw=FW):
    call('preview',p,n,file,fw=fw)
    return cv2.imdecode(np.fromfile(file,dtype='uint8'),cv2.IMREAD_COLOR)
def frame(path,t):
    c=cv2.VideoCapture(str(path));c.set(1,t)
    ok,im=c.read();c.release();assert ok
    return im
def box(r):
    l,u,w,h=r['rect'];s=abs(math.sin(math.radians(r['tilt'])));c=abs(math.cos(math.radians(r['tilt'])))
    a=w*c+h*540/960*s;b=h*c+w*960/540*s
    return [l+(w-a)/2,u+(h-b)/2,a,b]
def accuracy(data,rows):
    first,last,base=data['start'],data['end'],data['base']
    same=[];false=[]
    for v in rows:
        t=v['f']
        if t<first or t>=last:false.append(t);continue
        x,y,w,h=v['rect'];real=data['frames'][t]
        same.append([math.hypot((x+w/2)*960-real['x'],(y+h/2)*540-real['y']),abs(v['tilt']-real['tilt']),abs(v['zoom']*data['frames'][base]['zoom']/real['zoom']-1)*100])
    return dict(covered=len(same),visible=last-first,extra=false,mean=np.mean(same,axis=0).tolist(),worst=np.max(same,axis=0).tolist())
def start(name):
    f=out/name;f.mkdir()
    src=D/(name+'.mp4');digest=sha(src)
    data=json.loads((D/(name+'.json')).read_text())
    first,last,t=data['start'],data['end'],data['base']
    seed=data['frames'][t]
    p=call('new',f/'src.fw',960,540,24,src,fw=old)
    parent=p['clips'][0]['id']
    patch=dict(op='patch',id=parent,t=t,original=data['msg'],param='title',text='')
    style=dict(op='set',id='$last',t=t,values=dict(inkColor=data['ink'],halo=1.75 if name=='thin' else 3.5))
    id=edit(f/'src.fw',f/'init.fw',dict(patch,rect=seed['rect'],tilt=seed['tilt'],repair='detail'),style)['id']
    call('lettering',f/'init.fw',id,t,f/'path.fw')
    motion=call('motion',f/'path.fw',id)
    save(f/'motion.json',motion)
    oldid=edit(f/'src.fw',f/'old.fw',dict(patch,rect=box(seed),repair='ink'),dict(op='set',id='$last',values=dict(inkColor=data['ink'])),fw=old)['id']
    call('track',f/'old.fw',oldid,t,f/'flat.fw',fw=old)
    oldpath=call('inspect',f/'flat.fw',fw=old)['clips'][-1]['motion']
    baseline=[dict(f=n,rect=rect,tilt=0,zoom=1) for n,rect in oldpath]
    scores=dict(new=accuracy(data,motion['frames']),old=accuracy(data,baseline),warnings=motion['review'])
    print(name,json.dumps(scores),flush=True)
    # Force the legacy editor to use true per-frame axis-aligned bounds,
    # including at frames which would otherwise have been lost.
    d=json.loads((f/'old.fw').read_text())
    d['clips'][-1]['motion']=[[n,box(data['frames'][n])] for n in range(first,last)]
    d['clips'][-1]['coverage']=[[first,last]]
    save(f/'ideal.fw',d)
    edit(f/'ideal.fw',f/'surface.fw',dict(op='set',id=oldid,values=dict(repair='surface')),fw=old)
    edit(f/'path.fw',f/'plate.fw',dict(op='plate',id=id,t=3))
    return f,src,digest,data,id,scores
def quality(case):
    f,src,digest,data,id,scores=case
    first,last,t=data['start'],data['end'],data['base']
    masks=np.load(D/(f.name+'.npz'))['alpha']
    audit=call('audit',f/'plate.fw',id)
    scores['audit']=audit['counts']
    save(f/'audit.json',audit)
    # Raw pixel checks on independently decoded samples, before re-encoding.
    errors={};align=[]
    for n in sorted(set([first,first+9,t-5,t,t+13,last-5,last-1])):
        mask=masks[n]>8
        exterior=cv2.dilate(mask.astype('uint8'),np.ones((13,13),'uint8'))==0
        orig=frame(src,n);clean=frame(D/(f.name+'-clean.mp4'),n)
        for key in ['orig','ideal','surface','path','plate']:
            im=orig if key=='orig' else png(f/(key+'.fw'),n,f/(key+str(n)+'.png'),old if key in ('ideal','surface') else FW)
            diff=cv2.absdiff(im,clean)
            err=diff.mean(axis=2)
            residual=((err>40)&mask).sum()/mask.sum()
            changed=(np.any(im!=orig,axis=2)&exterior).sum()
            errors.setdefault(key,[]).append([float(err[mask].mean()),float(residual),int(changed)])
        if first<=n<last and any(h['f']==n for h in json.loads((f/'motion.json').read_text())['frames']):
            align.append(call('repair',f/'plate.fw',id,n))
    scores['samples']={k:np.mean(v,axis=0).tolist() for k,v in errors.items()}
    scores['plateUse']=sum(1 for a in align if a['method']=='plate')
    save(f/'alignment.json',align)
    print(f.name,scores['samples'],'plates',scores['plateUse'],flush=True)
    # H.264 delivery includes an additional encode pass.
    for key in ['ideal','surface','path','plate']:
        tm=time.perf_counter()
        call('export',f/(key+'.fw'),f/(key+'.mp4'),17,fw=old if key in ('ideal','surface') else FW)
        dur=time.perf_counter()-tm
        a=cv2.VideoCapture(str(f/(key+'.mp4')));b=cv2.VideoCapture(str(D/(f.name+'-clean.mp4')))
        values=[]
        for n,m in enumerate(masks):
            ok,im=a.read();ok2,ref=b.read();assert ok and ok2
            if n<first or n>=last:continue
            err=cv2.absdiff(im,ref)[m>8].mean(axis=1)
            values.append([err.mean(),(err>40).mean()])
        a.release();b.release()
        scores[key+'Video']=np.mean(values,axis=0).tolist()+[dur]
    # No changes, including the replacement, on blank frames or on the
    # new shot with the same word. Verify all protected pixels in samples.
    for n in [first-1,last+1]:
        base=png(f/'src.fw',n,f/('before'+str(n)+'.png'))
        edited=png(f/'path.fw',n,f/('after'+str(n)+'.png'))
        assert np.array_equal(base,edited)
    assert scores['new']['covered']==scores['new']['visible']
    assert scores['new']['extra']==[]
    assert scores['new']['worst'][0]<1. and scores['new']['worst'][1]<0.3
    if f.name=='chart':
        assert scores['plateVideo'][0]<scores['surfaceVideo'][0]*0.45
        assert scores['pathVideo'][0]<scores['surfaceVideo'][0]*0.9
    if f.name=='chart':scores['fit']=fit_checks(f)
    assert digest==sha(src)
    save(f/'scores.json',scores)
    print(f.name,'encoded', {k:v for k,v in scores.items() if k.endswith('Video')},flush=True)
    return scores
def fit_checks(folder):
    """Use default ink, margin and style on the same footage as the UI;
    include the narrower selection that used to clip the left outline.
    """
    masks=np.load(D/'chart.npz')['alpha']
    scores={}
    for label,rect in [('default',[.26,.365,.447,.213]),('tight',[.29,.35,.4,.22])]:
        parent=call('inspect',folder/'src.fw')['clips'][0]['id']
        patch=dict(op='patch',id=parent,t=48,rect=rect,text='',repair='detail',start=11,end=107)
        id=edit(folder/'src.fw',folder/(label+'-base.fw'),patch,dict(op='fitLine',id='$last',t=48,initialStyle=True),dict(op='plate',id='$last',t=3))['id']
        fw=folder/(label+'.fw')
        stat=call('lettering',folder/(label+'-base.fw'),id,48,fw)
        assert stat['tracked']==96
        movie=folder/(label+'.mp4')
        call('export',fw,movie,16)
        a=cv2.VideoCapture(str(movie));b=cv2.VideoCapture(str(D/'chart-clean.mp4'))
        values=[]
        for n,m in enumerate(masks):
            ok,im=a.read();ok2,ref=b.read();assert ok and ok2
            if m.max()<=8:continue
            err=cv2.absdiff(im,ref)[m>8].mean(axis=1)
            values.append([err.mean(),(err>40).sum(),err.max()])
        a.release();b.release()
        scores[label]=dict(mean=np.mean(values,axis=0).tolist(),worst=np.max(values,axis=0).tolist())
        print(label,scores[label],flush=True)
        assert scores[label]['mean'][0]<3 and scores[label]['mean'][1]<1
    return scores
if __name__=='__main__':
    cases=[start(key) for key in ['chart','thin','current','gradient','reef'] if (D/(key+'.json')).exists()]
    save(out/'report.json',{q[0].name:quality(q) for q in cases})
