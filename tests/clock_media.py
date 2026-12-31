"""Frame IDs embedded *before* encoding vs presentation timestamps and impulses.
Run from repository root with the directory containing fw.exe as argument.
Set FRAMEWEFT_CHART_FFMPEG to a test FFmpeg with lavfi and Matroska muxing."""
from fractions import Fraction as F
from pathlib import Path
from bisect import bisect_right
import json, os, sys, subprocess as sp
import cv2 as cv, numpy as np
dev=Path(sys.argv[1]).resolve()
ff=dev/'bin/ffmpeg.exe';fp=dev/'bin/ffprobe.exe';fw=dev/'fw.exe'
chart=os.environ.get('FRAMEWEFT_CHART_FFMPEG',ff)
d=Path(os.environ.get('FRAMEWEFT_PERF_ROOT','.ai-work/deep')).resolve()/'media'
d.mkdir(parents=True,exist_ok=True)
def run(*args):
    p=sp.run(list(map(str,args)),stdout=sp.PIPE,stderr=sp.PIPE)
    if p.returncode:raise RuntimeError(str(args[:4])+p.stderr.decode('utf8','replace')[-600:])
    return p.stdout
def call(*args):return json.loads(run(fw,*args,'--overwrite'))
def probe(f):
    return json.loads(run(fp,'-loglevel','error','-print_format','json','-show_streams',f))['streams']
def number(frame,bits=12):
    return sum(1<<i for i in range(bits) if frame[30,34+39*i].mean()>140)
def readpcm(f):
    return np.frombuffer(run(ff,'-loglevel','error','-i',f,'-vn','-f','f32le','-ar','48000','-ac','1','pipe:1'),np.float32)
def export(p,name):
    f=d/(name+'.fw'); f.write_text(json.dumps(p,ensure_ascii=False),'utf8')
    mp=d/(name+'-out.mp4');call('export',f,mp,18)
    return mp
def ids(mp):
    cap=cv.VideoCapture(str(mp))
    res=[]
    while True:
        ok,img=cap.read()
        if not ok:break
        res.append(number(img))
    cap.release()
    return res
report={}
src=d/'采样 偏移.mp4'
draw='drawbox=0:0:510:68:black:t=fill,'+','.join(f"drawbox={18+i*39}:10:32:46:color=white:t=fill:enable='bitand(n,{2**i})'" for i in range(12))
if not src.exists():
    run(chart,'-loglevel','error','-f','lavfi','-i','testsrc2=size=512x288:rate=60:duration=8',
        '-itsoffset','0.343','-f','lavfi','-i',r'aevalsrc=0.75*sin(2*PI*1360*t)*lt(mod(t+0.75\,1)\,0.04):s=48000:d=7.6',
        '-vf',draw+r",select='if(lt(t,2.5),not(mod(n,3)),if(lt(t,5.5),not(mod(n,5)),not(mod(n,2))))'",
        '-fps_mode','vfr','-vcodec','libx264','-preset','veryfast','-crf','16','-g','43','-bf','3','-c:a','aac',src)
if 'FRAMEWEFT_CHART_FFMPEG' in os.environ:
    # Rebasing [33,67,100,...] ms must retain every display picture.
    off=d/'tick.mkv'
    run(chart,'-v','error','-y','-f','lavfi','-i','testsrc2=size=512x288:rate=30000/1001',
        '-frames:v',90,'-vf',draw+',setpts=PTS+1','-fps_mode','passthrough',
        '-c:v','libx264','-preset','veryfast','-crf','16','-g',21,off)
    assert probe(off)[0]['start_pts']==33
    project=d/'tick.fw'
    assert call('from-video',off,project)['frames']==90
    for decoder in ('cpu','pipe'):
        movie=d/f'tick-{decoder}.mp4'
        sp.run([fw,'export',project,movie,'18','--overwrite'],check=True,stdout=sp.DEVNULL,
               env=dict(os.environ,FRAMEWEFT_VIDEO=decoder))
        assert ids(movie)==list(range(90)),decoder
        print('Nonzero origin',decoder,'90/90',flush=True)
st=probe(src)
frame_pts=json.loads(run(fp,'-loglevel','error','-print_format','json','-select_streams','v:0','-show_frames','-show_entries','frame=pts',src))['frames']
timestamps=[F(f['pts'])*F(st[0]['time_base']) for f in frame_pts]
inp=ids(src)
audio=readpcm(src)
initial=round(F(st[1]['start_time'])*48000)
def onset(samples):
    return np.flatnonzero(abs(samples)>.12)[0].item()
pulse=onset(audio)+initial
for rate in ('24000/1001','30000/1001','60000/1001','30'):
    name='vfr'+rate.split('/')[0]
    p=call('new',d/(name+'.fw'),512,288,rate,src)
    c=p['clips'][0];r=F(rate)
    p['clips']=[dict(c,id=f's{j}',start=t,len=n,offset=off) for j,(t,n,off) in enumerate([(0,int(r*3),0),(int(r*3),int(r*2),int(r*4)),(int(r*5),int(r*2),int(r*1.13))])]
    p['clips'][1]['len']=p['clips'][2]['start']-p['clips'][1]['start']
    mp=export(p,name)
    actual=ids(mp);snd=readpcm(mp)
    wanted=[];errors=[]
    for i,c in enumerate(p['clips']):
        for t in range(c['offset'],c['offset']+c['len']):
            j=bisect_right(timestamps,t/r)-1;wanted.append(inp[max(j,0)])
        start=round(c['start']/r*48000); local=round(c['offset']/r*48000)
        expected=(pulse-local)%48000
        errors.append(onset(snd[start:start+50000])-expected)
    wrong=[(t,x,y) for t,(x,y) in enumerate(zip(actual,wanted)) if x!=y]
    random=[]
    for t in [len(wanted)-1,p['clips'][2]['start'],1,int(r*3)+1]:
        path=d/'check.png'
        call('preview',d/(name+'.fw'),t,path)
        random.append(number(cv.imdecode(np.fromfile(path,dtype=np.uint8),1))-wanted[t])
    info=probe(mp)
    report[name]={'fps':info[0]['avg_frame_rate'],'length':[len(actual),len(wanted)],'id_errors':len(wrong),'examples':wrong[:6],'audio_samples':errors,'random':random}
    print(name,report[name],flush=True)
long=d/'hour.mp4'
if long.is_file():
    p=call('new',d/'长片.fw',480,270,'30000/1001',long)
    c=p['clips'][0]
    p['clips']=[dict(c,len=64,offset=53936)]
    mp=export(p,'末端')
    snd=readpcm(mp)
    cap=cv.VideoCapture(str(mp));res=[]
    for t in range(64):
        ok,img=cap.read()
        if not ok or number(img,11)!=(53936+t)%2048:res.append(t)
    cap.release()
    goal=(12000-round(F(53936*48000*1001,30000)))%48000
    report['long']={'length':c['len'],'errors':res,'pulse_samples':onset(snd)-goal}
    print('long',report['long'])
(d.parent/('timing'+(sys.argv[2] if len(sys.argv)>2 else '')+'.json')).write_text(json.dumps(report,indent=2))
for key,row in report.items():
    if key=='long':
        assert row['length']==54000 and not row['errors'] and abs(row['pulse_samples'])<=2
    else:
        assert row['length'][0]==row['length'][1] and not row['id_errors']
        assert not any(row['random']) and max(map(abs,row['audio_samples']))<=2
