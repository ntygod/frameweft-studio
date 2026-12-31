"""Run the production CLI. Only pin.json goes into the edit, never truth.json."""
import subprocess as sp, cv2 as cv, numpy as np, sys,json,time
from pathlib import Path
D=Path('.ai-work/deep/plane')
prog=Path(sys.argv[1]).resolve()
tag=sys.argv[2]
old=tag.startswith('old')
name='arrival' if 'arrival' in tag else 'pier'
def dst(s):return D/(tag+s)
def run(*cmd,ops=None):
    a=sp.run([str(prog),*map(str,cmd),'--overwrite'],input=json.dumps(ops).encode(),capture_output=True)
    if a.returncode:raise RuntimeError((cmd,a.stdout.decode('utf8')[:600],a.stderr.decode('utf8')[-400:]))
    return json.loads(a.stdout)
def edit(src,out,*ops):return run('edit',src,'-',out,ops=ops)['id']
def geom():
    hits=json.loads(dst('-hits.json').read_text())
    truth=np.array(json.loads((D/'truth.json').read_text()))
    errors=[]; idx=[]; lost=hits['lost']
    for hit in hits['frames']:
        f=hit['f']
        if old:
            x,y,w,h=np.array(hit['rect'])*[1280,720,1280,720]
            q=cv.boxPoints(((x+w/2,y+h/2),(w,h),hit['tilt']))[[1,2,3,0]]
        else:q=np.array(hit['q'])*[1280,720]
        idx.append(f)
        errors.append(q-truth[f])
    diff=np.linalg.norm(errors,axis=2).mean(axis=1)
    jit=np.linalg.norm(np.diff(errors,2,axis=0),axis=2).mean(axis=1)
    jit=jit[np.diff(idx,2)==0]
    print(tag,'hits',len(idx),'lost',lost[:12],'corner mean/median/p95/worst',np.round([diff.mean(),*np.percentile(diff,[50,95,100])],3),'jitter',round(jit.mean(),3) if len(jit)>0 else None, 'bad',[(i,round(float(d),2)) for i,d in zip(idx,diff) if d>2.0][:10],flush=True)
def solve():
    pin=json.loads((D/'pin.json').read_text())
    t=pin['t']
    s=D/(name+'.fw')
    c=run('new',s,1280,720,24,D/(name+'.mp4'))['clips'][0]['id']
    q=np.array(pin['quad'])*[1280,720]
    ctr=q.mean(axis=0)
    w,h=np.linalg.norm(np.roll(q,-1,axis=0)-q,axis=1).reshape(2,2).mean(axis=0)
    dx,dy=(q[1]+q[2]-q[3]-q[0])*.5
    tilt=np.rad2deg(np.arctan2(dy,dx))
    opts=dict(id=c,text='BLUE BAY',param='sign',t=t)
    if name=='arrival':opts.update(start=18,end=131)
    if old:
        opts.update(op='patch',rect=[(ctr[0]-.5*w)/1280,(ctr[1]-.5*h)/720,w/1280,h/720],tilt=tilt,repair='detail')
    else:opts.update(op='plane',quad=pin['quad'])
    i=edit(s,dst('-start.fw'),opts,dict(op='set',id='$last',values=dict(font='Arial',color='#ffda83',shadow=False,outline=1)))
    clock=time.perf_counter()
    hits=run('lettering' if old else 'planar',dst('-start.fw'),i,t,dst('.fw'))
    print('solve seconds',round(time.perf_counter()-clock,3), 'info',str({k:v for k,v in hits.items() if k!='frames'})[:360])
    hits=run('motion',dst('.fw'),i)
    dst('-hits.json').write_text(json.dumps(hits))
    geom()
def export():
    c=json.loads(dst('-hits.json').read_text())['id']
    edit(dst('.fw'),dst('-erase.fw'),dict(op='set',id=c,values=dict(text='')))
    for kind in ['','-erase']:
        now=time.perf_counter()
        run('export',dst(kind+'.fw'),dst(kind+'.mp4'),16)
        print(kind,'export seconds',round(time.perf_counter()-now,3))
def rail():
    s=D/'express.fw'
    c=run('new',s,1536,960,30,D/'express.mp4')['clips'][0]['id']
    pin=dict(op='plane',id=c,text='37',param='number',t=60,quad=(np.array([[659,555],[728,555],[739,595],[669,595]])/[1536,960]).tolist(),method='all',margin=.72)
    i=edit(s,dst('-rail-start.fw'),pin,dict(op='set',id='$last',values=dict(font='Arial',color='#813549',size=39)))
    print(run('planar',dst('-rail-start.fw'),i,60,dst('-rail.fw')))
    r=run('motion',dst('-rail.fw'),i)
    dst('-rail.json').write_text(json.dumps(r))
    run('export',dst('-rail.fw'),dst('-rail.mp4'),16)
    m=cv.VideoCapture(str(D/'express.mp4'))
    panels=[]
    for t in range(84):
        ok,a=m.read()
        if not ok:break
        if t%7!=4 and t!=60:continue
        h=next((v for v in r['frames'] if v['f']==t),None)
        ref=min(r['frames'],key=lambda v:abs(v['f']-t))
        q=np.int32(np.array(ref['q'])*[1536,960])
        if h:cv.polylines(a,[q],True,(100,245,0),1,cv.LINE_AA)
        x,y=np.clip(q.mean(axis=0).astype(int),[122,66],[1536-122,960-66])
        b=a[y-66:y+66,x-122:x+122]
        cv.putText(b,str(t),(5,18),cv.FONT_HERSHEY_SIMPLEX,.55,(100,236,255),1,cv.LINE_AA)
        panels.append(b)
    while len(panels)%4:panels.append(panels[-1])
    cv.imwrite(str(dst('-rail.png')),np.vstack([np.hstack(panels[i:i+4]) for i in range(0,len(panels),4)]))
def rail_detail():
    # Identical fixed crops from the encoded source and encoded output.
    # Centres are read manually, independent of predicted poses.
    times={4:(186,522,6),11:(218,525,6),25:(292,528,5),60:(699,575,3),74:(1107,659,2)}
    streams=[cv.VideoCapture(str(path)) for path in [D/'express.mp4',dst('-rail.mp4')]]
    rows=[]
    for t in range(max(times)+1):
        pair=[s.read()[1] for s in streams]
        if t in times:
            x,y,z=times[t]
            r,s=240//z,90//z
            strip=np.hstack([cv.resize(im[y-s:y+s,x-r:x+r],(480,180),interpolation=cv.INTER_NEAREST) for im in pair])
            cv.line(strip,(480,0),(480,180),(90,90,90),2)
            cv.putText(strip,f'F{t}  x{z}',(5,20),cv.FONT_HERSHEY_SIMPLEX,.54,(0,0,0),3,cv.LINE_AA)
            cv.putText(strip,f'F{t}  x{z}',(5,20),cv.FONT_HERSHEY_SIMPLEX,.54,(80,235,250),1,cv.LINE_AA)
            rows.append(strip)
    cv.imwrite(str(dst('-detail.png')),np.vstack(rows))

def bakebench():
    # Only total edit wall time, including decode, PNG compression and CLI startup.
    s=D/'pier.fw'
    c=run('inspect',s)['clips'][0]['id']
    q=json.loads((D/'pin.json').read_text())['quad']
    for method,quad in [('all',[[.096,.102],[.913,.157],[.88,.825],[.081,.79]]),('auto',q)]:
        times=[]
        for i in range(4):
            t=time.perf_counter()
            edit(s,dst('-'+method+'.fw'),dict(op='plane',t=25,id=c,quad=quad,method=method,text=''))
            times.append((time.perf_counter()-t)*1000)
        print(tag,method,'edit ms',np.round(times,1),'median',round(float(np.median(times)),1))
def fringe():
    # Intermediate alpha is where compression and motion blur contaminate
    # a foreground silhouette. Assess separately from its opaque interior.
    mats=[cv.VideoCapture(str(p)) for p in [D/'matte.mp4',D/'blank.mp4',dst('-erase.mp4')]]
    errors=[]
    for t in range(144):
        m,clean,erase=[v.read()[1] for v in mats]
        edge=(m[:,:,1]>=8)&(m[:,:,1]<=247)&(m[:,:,2]>148)
        if not edge.any():continue
        err=np.abs(erase[edge].astype('float32')-clean[edge]).mean(axis=1)
        errors.append(err)
    errors=np.concatenate(errors)
    print(tag,'semi-transparent stroke boundary',len(errors),'mean/p95/p99',np.round([errors.mean(),*np.percentile(errors,[95,99])],3),'fraction >32',round(float((errors>32).mean()),4))
def cut():
    # Hard cut at frame 60 to an unrelated shot.
    project=dst('-start.fw')
    meta=json.loads(project.read_text('utf8'))
    a=meta['assets'][0]['id']
    c=next(clip['id'] for clip in meta['clips'] if clip.get('plane'))
    edit(project,dst('-cut-start.fw'),dict(op='relink',id=a,path=str(D/'cut.mp4')))
    run('planar',dst('-cut-start.fw'),c,25,dst('-cut.fw'))
    result=run('motion',dst('-cut.fw'),c)
    print('cut',result['lost'],'false positive frames',[h['f'] for h in result['frames'] if h['f']>=60])
    dst('-cut.json').write_text(json.dumps(result))
def measure():
    def openvideo(f):
        cap=cv.VideoCapture(str(f));assert cap.isOpened(),f
        return cap
    movies=[openvideo(D/(name+'.mp4')),openvideo(D/'blank.mp4'),openvideo(D/'matte.mp4'),openvideo(dst('-erase.mp4')),openvideo(dst('.mp4'))]
    cv.setNumThreads(2)
    q=np.array(json.loads((D/'truth.json').read_text()),np.float32)
    observations=json.loads(dst('-hits.json').read_text())
    seen=set(h['f'] for h in observations['frames'])
    rows=[]
    strips=[]
    output=cv.VideoWriter(str(dst('-compare.avi')),cv.VideoWriter_fourcc(*'MJPG'),24,(920,660))
    for t,corners in enumerate(q):
        old,clean,matte,erase,final=[m.read()[1] for m in movies]
        box=np.zeros(old.shape[:2],np.uint8)
        cv.fillConvexPoly(box,np.int32(corners),1)
        x,y,w,h=cv.boundingRect(corners)
        x0,y0=np.maximum([0,0],[x-18,y-18])
        a=np.s_[y0:y+h+18,x0:x+w+18]
        old,clean,matte,erase,final,box=[v[a] for v in [old,clean,matte,erase,final,box]]
        delta=lambda a,b:np.abs(a.astype('float32')-b).mean(axis=2)
        visible=(matte[:,:,1]<4)&(box==1)
        strokes=visible&(matte[:,:,2]>148)
        hidden=(matte[:,:,1]>247)&(box==1)
        background=visible&(matte[:,:,2]<8)
        outside=cv.dilate(box,np.ones((13,13),'uint8'))==0
        residual=delta(erase,clean)
        inc=delta(final,old)
        residual0=delta(old,clean)
        if observations['start']<=t<observations['end']:
            mean=lambda x,m:float(x[m].mean()) if m.any() else 0
            rows.append(dict(t=t,hit=t in seen,count=int(strokes.sum()),hidden=int(hidden.sum()),pre=mean(residual0,strokes),mae=mean(residual,strokes),
                halo=mean(residual,background),ghost=mean(residual>32,strokes),occlusion=mean(inc,hidden),bad=mean(inc>18,hidden),outside=mean(inc>18,outside)))
        def panel(a):
            b=np.zeros((330,920,3),np.uint8)
            y,x=a.shape[:2]
            scale=min(920/x,330/y,1.18)
            a=cv.resize(a,(round(x*scale),round(y*scale)))
            y,x=a.shape[:2]
            b[(330-y)//2:(330-y)//2+y,(920-x)//2:(920-x)//2+x]=a
            return b
        tile=np.vstack([panel(old),panel(final)])
        output.write(tile)
        if t in [1,25,34,40,62,92,96,104,111,114,128,143]:
            cv.imwrite(str(dst(f'-frame{t}.png')),np.vstack((old,erase,final)))
        if t in [3,25,40,90,112,136]:
            strips.append(cv.resize(tile,(510,366)))
    output.release()
    cv.imwrite(str(dst('-sheet.png')),np.vstack([np.hstack(strips[i:i+2]) for i in range(0,6,2)]))
    dst('-metrics.json').write_text(json.dumps(rows,indent=1))
    stats(rows)
def stats(rows=None):
    if rows is None:rows=json.loads(dst('-metrics.json').read_text())
    for name,group in [('all',rows),('common',[v for v in rows if 9<=v['t']<=36])]:
        out={}
        for k in ['pre','mae','ghost','halo','occlusion','bad','outside']:
            wt='count' if k in ['pre','mae','ghost'] else 'hidden' if k in ['occlusion','bad'] else None
            out[k]=round(float(np.average([v[k] for v in group],weights=[v[wt] if wt else 1 for v in group])),7)
        print(name,out)
    for k in ['mae','bad']:
        print(k,'worst',[(v['t'],round(v[k],4)) for v in sorted([v for v in rows if (v['count'] if k=='mae' else v['hidden'])>150],key=lambda v:-v[k])[:7]])
def snap():
    s=D/'pier.fw'
    c=run('inspect',s)['clips'][0]['id']
    pin=json.loads((D/'pin.json').read_text())
    geom=np.array(pin['quad'])
    u,v=geom.min(axis=0);w,h=geom.max(axis=0)-[u,v]
    i=edit(s,dst('-snap.fw'),dict(op='plane',t=pin['t'],id=c,rect=[u,v,w,h],text='珊瑚海'))
    hit=run('motion',dst('-snap.fw'),i)['frames'][0]
    q=np.array(hit['q'])*[1280,720]
    print("approx. box → fit",np.round(q,1).tolist(),"reference",np.round(geom*[1280,720]).tolist())
    run('preview',dst('-snap.fw'),pin['t'],dst('-snap.png'))
def decal():
    c=json.loads(dst('-hits.json').read_text())['id']
    i=edit(dst('.fw'),dst('-library.fw'),dict(op='import',path=str(D/'pacific.png'),append=False))
    print('imported',i)
    edit(dst('-library.fw'),dst('-decal.fw'),dict(op='planeOptions',id=c,decal=i),dict(op='set',id=c,values=dict(param="badge")))
    run('preview',dst('-decal.fw'),40,dst('-decal.png'))
    run('export',dst('-decal.fw'),dst('-decal.mp4'),16)
    run('template',dst('-decal.fw'),dst('-decal.csv'))
    print(dst('-decal.csv').read_text('utf8')[:120])
def local():
    hits=json.loads(dst('-hits.json').read_text())
    c=hits['id']
    s=dst('.fw')
    row=next(v for v in hits['frames'] if v['f']==64)
    q=np.array(row['q']);q[0,0]+=.0012
    edit(s,dst('-pin.fw'),dict(op='planeKey',t=64,id=c,quad=q.tolist()))
    run('planar',dst('-pin.fw'),c,43,dst('-segment.fw'),'--between')
    result=run('motion',dst('-segment.fw'),c)
    assert [v for v in hits['frames'] if not 25<=v['f']<=64]==[v for v in result['frames'] if not 25<=v['f']<=64]
    assert 64 in result['anchors']
    print('verified local re-solve',result['anchors'])
    run('preview',dst('-segment.fw'),64,dst('-corrected.png'))
def auto():
    s=D/'pier.fw'
    c=run('inspect',s)['clips'][0]['id']
    pin=json.loads((D/'pin.json').read_text())
    # Single coarse drag with integer screen coordinates; no corners.
    i=edit(s,dst('-start.fw'),dict(op='plane',t=pin['t'],id=c,rect=[350/1280,251/720,626/1280,212/720],text='珊瑚海',param='sign'))
    run('planar',dst('-start.fw'),i,pin['t'],dst('.fw'))
    hits=run('motion',dst('.fw'),i)
    dst('-hits.json').write_text(json.dumps(hits))
    print('auto',hits['tracked'],hits['lost'],hits['review'])
    ref=np.array(json.loads((D/'truth.json').read_text()),np.float32)
    base=next(v for v in hits['frames'] if v['key'])
    q=np.float32(base['q'])*np.float32([1280,720])
    print('fitted',q.tolist())
    err=[]
    for a in hits['frames']:
        target=cv.perspectiveTransform(q[None],cv.getPerspectiveTransform(ref[pin['t']],ref[a['f']]))[0]
        err.append(np.linalg.norm(target-np.array(a['q'])*[1280,720],axis=1).mean())
    print('auto propagation', np.round([np.mean(err),*np.percentile(err,[50,95,100])],3))
def showcase():
    versions=D/'versions.csv'
    versions.write_text('name,sign\n中文,珊瑚海\nEnglish,BLUE BAY\nFrançais,LA MER\n',encoding='utf-8-sig')
    out=D/'board.fw'
    edit(dst('.fw'),out,dict(op='csv',path=str(versions)))
    run('preview',out,40,D/'board.png')
    results=run('batch',out,'-',D/'board-versions')
    print(json.dumps(results,ensure_ascii=False))
    assert len(results)==3 and all(not v.get('error') for v in results)
def temporal():
    f=json.loads(dst('-hits.json').read_text())
    truth=np.array(json.loads((D/'truth.json').read_text()),np.float32)
    mats=[cv.VideoCapture(str(p)) for p in [D/'matte.mp4',D/'blank.mp4',dst('-erase.mp4'),dst('.mp4')]]
    grid=np.float32([[0,0],[440,0],[440,108],[0,108]])
    obs=[]
    for n,q in enumerate(truth):
        h=cv.getPerspectiveTransform(q,grid)
        m,clean,erase,video=[cv.warpPerspective(v.read()[1],h,(440,108)) for v in mats]
        fg=video.astype(np.float32)-erase
        obs.append((m[:,:,1]<5,m[:,:,2]>120,erase.astype(np.float32)-clean,fg.max(axis=2)>76))
    flicker=[];glyph=[];edge=[]
    for i in range(1,len(truth)):
        if not f['start']<i<f['end']:continue
        visible,stroke,diff,shape=obs[i]
        last,_,prev,_=obs[i-1]
        both=visible&last&stroke
        if both.sum()>100:flicker.append((i,float(np.abs(diff-prev)[both].mean())))
        if visible.mean()>.10:
            q=obs[25][3]
            union=(shape|q)&visible
            if union.any():glyph.append((i,float((shape&q&visible).sum()/union.sum())))
    for k,seq in [('flicker',flicker),('glyph',glyph)]:
        print(k,'mean/p05/p95', np.round([np.mean([v for n,v in seq]),*np.percentile([v for n,v in seq],[5,95])],4),'common',round(np.mean([v for n,v in seq if 9<n<=36]),4))
    dst('-time.json').write_text(json.dumps(dict(temporal=flicker,print_mask=glyph)))
if __name__=='__main__':
    for op in sys.argv[3:]:globals()[op]()
