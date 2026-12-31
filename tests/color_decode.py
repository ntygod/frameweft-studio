"""Use emitted RGB, not matrix labels alone, to compare video backends."""
from pathlib import Path
import os, sys, subprocess as sp, json, cv2 as cv, numpy as np
d=Path('.ai-work/deep').resolve()
dev=Path(sys.argv[1]).resolve();old=Path(sys.argv[2]).resolve()
def frame(pr,app,mode):
    out=d/'matrix-color.png'
    proc=sp.run([app/'fw.exe','preview',pr,'7',out,'--overwrite'],env=dict(os.environ,FRAMEWEFT_VIDEO=mode,FRAMEWEFT_PROFILE='1'),capture_output=True,check=True)
    return cv.imdecode(np.fromfile(out,dtype=np.uint8),1),proc.stderr.decode('utf8','replace').strip()
report={}
for matrix,rng in [('bt709','tv'),('smpte170m','tv'),('bt709','pc')]:
    label=matrix+rng
    src=d/'media'/(label+'.mp4')
    p=src.with_suffix('.fw')
    if not src.exists():
        sp.run([dev/'bin/ffmpeg.exe','-loglevel','error','-f','lavfi','-i','testsrc2=s=1920x1080:r=24:d=1','-colorspace',matrix,'-color_range',rng,'-c:v','libx264',src],check=True)
    sp.check_output([old/'fw.exe','new',p,'1920','1080','24',src,'--overwrite'])
    base,_=frame(p,old,'pipe')
    report[label]={}
    for mode in ('cpu','nvdec'):
        result,log=frame(p,dev,mode)
        diff=cv.absdiff(base,result)
        report[label][mode]=[float(diff.mean()),int(diff.max()),log[:100]]
    print(label,report[label])
(d/'matrices.json').write_text(json.dumps(report,indent=2))
