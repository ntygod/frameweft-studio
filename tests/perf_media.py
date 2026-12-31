"""Generate offline timeline stress media. The optional camera input is credited in THIRD_PARTY.md."""
import os,sys,json,subprocess as sp,math
from pathlib import Path
from copy import deepcopy
fw=Path(sys.argv[1]).resolve()/'fw.exe'
chart_only=sys.argv[2:3]==['--chart']
ff=Path(sys.argv[3]) if chart_only and len(sys.argv)>3 else fw.parent/'bin/ffmpeg.exe'
d=Path(os.environ.get('FRAMEWEFT_PERF_ROOT','.ai-work/deep')).resolve()/'media'
d.mkdir(parents=True,exist_ok=True)
camera=Path('.ai-work/motion/camera.mp4').resolve()
def run(cmd):
    sp.run([str(x) for x in cmd],check=True)
def encode(file,args,tail):
    if not (d/file).exists():
        run([ff,'-loglevel','error','-filter_threads','3','-y',*args,*tail,d/file])
def call(*args):
    return json.loads(sp.check_output(list(map(str,[fw,*args]))))
def project(name,files,w,h,fps):
    return call('new',d/(name+'.fw'),w,h,fps,*[d/f for f in files],'--overwrite')
def chart():
    encode('uhd.mp4',pattern('3840x2160','30000/1001')+tone(912),['-vf',draw(),'-t','8.008',*v,'-c:a','aac'])
    project('uhd',['uhd.mp4'],3840,2160,30)
def save(label,v):
    v['revision']=label;v['name']=label
    (d/(label+'.fw')).write_text(json.dumps(v,ensure_ascii=False),'utf8')
def pattern(size,fps):
    return ['-f','lavfi','-i',f'testsrc2=size={size}:rate={fps}']
def draw():
    # 12-bit frame numbers readable even after lossy encode
    return 'drawbox=0:0:500:68:black:t=fill,'+','.join(f"drawbox={18+i*39}:10:32:46:color=white:t=fill:enable='bitand(n,{2**i})'" for i in range(12))
v=['-c:v','libx264','-preset','veryfast','-crf','18','-pix_fmt','yuv420p','-threads','8','-g','150','-keyint_min','150','-sc_threshold','0','-bf','3']
tone=lambda f:['-f','lavfi','-i',f"aevalsrc=0.14*sin(2*PI*{f}*t)*lt(mod(t+0.75\\,1)\\,0.04):s=48000"]
if chart_only:
    chart()
    sys.exit(0)
encode('长 GOP.mp4',pattern('1920x1080','30')+tone(720),['-vf',draw(),'-t','20',*v,'-c:a','aac','-b:a','160k'])
encode('实拍 竖幅.mp4',(['-stream_loop','-1','-i',camera] if camera.exists() else pattern('960x540','24'))+tone(320),['-vf','scale=-2:1080,crop=608:1080','-t','20',*v,'-c:a','aac','-b:a','128k'])
encode('标点.wav',tone(820),['-t','20','-c:a','pcm_s16le'])
p=project('导入',['长 GOP.mp4','实拍 竖幅.mp4','标点.wav'],1920,1080,30)
for i,c in enumerate(p['clips']):c['id']='src'+str(i)
a,b,voice=p['clips'];p['tracks']=6
b.update(track=2,start=0,x=1545,y=545,angle=-5,scale=.61,opacity=.94,volume=.17,keys={'angle':[[0,-5],[290,6],[599,-5]]})
a.update(volume=.81,saturation=1.11,contrast=1.05)
voice.update(volume=.45,fadeIn=9,fadeOut=12)
tx=dict(id='name',kind='text',text='海底观察  /  07',x=438,y=248,start=0,len=600,track=3,size=74,width=680,color='#fdefca',shadow=True,keys={'scale':[[0,.96],[460,1.12],[599,1.]]})
p['clips'].append(tx)
for i in range(10):
    p['clips'].append(dict(id='s'+str(i),kind='caption',track=4,text='这里，洋流带来了新的访客  '+str(i+1),x=960,y=941,size=56,width=1350,start=i*60,len=58,backdrop=True))
save('mix',p)
short=deepcopy(p)
def subset(p,n):
    p['clips']=[c for c in p['clips'] if c['start']<n]
    for c in p['clips']:c['len']=min(c['len'],n-c['start'])
subset(short,150);save('short',short)
print('ready 1080',flush=True)
chart()
encode('hour.mp4',pattern('480x270','30000/1001')+tone(735),['-vf',draw(),'-t','1801.8',*v,'-c:a','aac','-b:a','96k'])
p=project('longSource',['hour.mp4'],960,540,30);p['tracks']=5
c=p['clips'][0];p['clips']=[]
for i in range(360):
    p['clips'].append(dict(c,id='v'+str(i),start=i*150,offset=i*150,len=150))
for i in range(1200):
    p['clips'].append(dict(id='cap'+str(i),kind='caption',text='在拍摄位置观察海流与游鱼  '+str(i+1),x=480,y=456,width=792,size=28,start=i*45,len=43,track=3))
save('long',p)
print('ready',d,flush=True)
