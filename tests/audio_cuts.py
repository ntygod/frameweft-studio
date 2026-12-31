"""Random-access audio across command-sized cuts. No third party samples."""
from pathlib import Path
import numpy as np, cv2 as cv, subprocess as sp, sys, wave, json
from fractions import Fraction as F
d=Path('.ai-work/deep/media').resolve()
app=Path(sys.argv[1]).resolve()
fw=app/'fw.exe'; ff=app/'bin/ffmpeg.exe'
pcm=(np.random.default_rng(1515).normal(0,2800,48000*31)).astype('<i2')
# band-limit for AAC, retain a well-defined correlation peak
pcm=np.convolve(pcm,[.25,.5,.25],'same').astype('<i2')
wav=d/'非连续 音轨.wav'
with wave.open(str(wav),'wb') as w:
    w.setnchannels(1);w.setframerate(48000);w.setsampwidth(2);w.writeframes(pcm.tobytes())
pr=d/'错序混音.fw';out=d/'错序混音.mp4'
def run(*args):
    r=sp.run(list(map(str,args)),stdout=sp.PIPE,stderr=sp.PIPE)
    if r.returncode:raise RuntimeError(r.stderr.decode('utf8','replace')[-800:])
    return r.stdout
p=json.loads(run(fw,'new',pr,'256','144','30000/1001',wav,'--overwrite'))
c=p['clips'][0]
p['clips']=[dict(c,id='s'+str(i),start=5*i,offset=i*89%892,len=5) for i in range(148)]
pr.write_text(json.dumps(p,ensure_ascii=False),'utf8')
run(fw,'export',pr,out,'18','--overwrite')
result=np.frombuffer(run(ff,'-loglevel','error','-i',out,'-vn','-f','f32le','-ac','1','-ar','48000','pipe:1'),np.float32)
def smp(f):return round(F(f*48000*1001,30000))
def lags():
    for cut in p['clips']:
        t=smp(cut['start']);s=smp(cut['offset'])
        x=result[t+400:t+7000]
        template=pcm[s+400:s+7000].astype(np.float32)
        block=result[t+100:t+7300]
        corr=cv.matchTemplate(block.reshape(1,-1),template.reshape(1,-1),cv.TM_CCORR_NORMED)
        yield int(corr.argmax())-300,round(float(corr.max()),4)
stats=list(lags())
report={'cuts':len(stats),'maxLag':max(abs(v) for v,q in stats),'minCorr':min(q for v,q in stats),'firstMiss':[(i,s) for i,s in enumerate(stats) if s[0]][:6]}
print(report)
(d.parent/'audio-cuts.json').write_text(json.dumps(report,indent=2))
