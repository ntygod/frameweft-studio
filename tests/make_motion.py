"""Generate independent motion truth. Development only: numpy, opencv-python-headless.
Optionally put the silent CC0 NOAA clip in .ai-work/motion/noaa.webm as documented.
The generator uses no tracking, segmentation or Frameweft code."""
import sys, json
from pathlib import Path
import subprocess as sp
import numpy as np
import cv2 as cv

D=Path(".ai-work/motion")
D.mkdir(parents=True,exist_ok=True)
F=Path(sys.argv[1] if len(sys.argv)>1 else ".ai-work/studio/target/release/bin/ffmpeg.exe")
W,H=960,540
N=96
cv.setNumThreads(2)
def writer(file,w=W,h=H):
    return sp.Popen([str(F),'-v','error','-f','rawvideo','-pix_fmt','bgr24','-s',f'{w}x{h}','-r','24','-i','-','-an','-c:v','libx264','-threads','4','-crf','15','-pix_fmt','yuv420p','-y',str(file)],stdin=sp.PIPE)
def image_file(p,img):cv.imencode('.png',img)[1].tofile(str(p))
def col(s):return tuple(reversed(bytes.fromhex(s)))
def fish():
    # Hand-built geometric copper fish with scale and gill detail and a split tail.
    im=np.zeros((480,840,3),np.uint8)
    def polygon(nodes,fill,edge=None,thick=4):
        x=np.int32([nodes])
        cv.fillPoly(im,x,col(fill),cv.LINE_AA)
        if edge:cv.polylines(im,x,True,col(edge),thick,cv.LINE_AA)
    def ellipse(center,axes,angle,c,size=-1):
        cv.ellipse(im,center,axes,angle,0,360,col(c),size,cv.LINE_AA)
    def line(p,q,c,size=4):cv.line(im,p,q,col(c),size,cv.LINE_AA)
    polygon([(245,186),(375,39),(485,20),(503,61),(572,101),(612,152)],"D54827","7B341E",7)
    for x in range(14):line((335+x*12,166),(396+x*13,45+4*x),"FF9858",4)
    polygon([(285,288),(340,395),(442,444),(472,330),(573,390),(541,315)],"D44B2D","803630",7)
    polygon([(252,240),(82,99),(21,82),(65,194),(106,245),(54,311),(36,402),(122,366),(257,256)],"F66837","8D3925",7)
    for x in range(13):
        a=x/12
        line((207,243),(62+int(72*np.sin(a*np.pi)),int(128+238*a)),"FFC562",4)
    ellipse((494,232),(272,135),-6,'792F29')
    ellipse((494,232),(264,128),-6,'F06B37')
    polygon([(220,238),(360,310),(521,329),(660,301),(718,270),(602,332),(440,362),(320,335)],"FED88C")
    for j in range(6):
        for i in range(10):
            x=273+i*31+15*(j%2);y=150+30*j-int((x-320)*.087)
            if ((x-494)/239)**2+((y-232)/99)**2<1:
                cv.ellipse(im,(x,y),(30,21),-5,-70,60,col("A13323"),5,cv.LINE_AA)
                cv.ellipse(im,(x+4,y),(30,21),-5,-70,60,col("FFB55D"),4,cv.LINE_AA)
    polygon([(493,218),(529,241),(368,291),(405,247)],"CA3729","843521",5)
    line((428,247),(488,233),"FED273",4)
    cv.ellipse(im,(675,220),(81,101),-3,110,245,col("A72D24"),8,cv.LINE_AA)
    cv.ellipse(im,(679,220),(77,100),-3,110,245,col("FFCB7E"),7,cv.LINE_AA)
    for r,c in [(33,"843226"),(28,"FFE295"),(21,"152D35")]:ellipse((662,190),(r,r),0,c)
    ellipse((670,182),(7,7),0,'FFFAE8')
    cv.ellipse(im,(754,217),(57,22),-3,96,180,col("592526"),6,cv.LINE_AA)
    line((257,249),(231,254),'DA4525',22)
    alpha=(im.max(2)>0).astype('uint8')*255
    # Camera texture, or deterministic colored noise when the CC0 clip is absent.
    cap=cv.VideoCapture(str(D/"noaa.webm"))
    ok,tex=cap.read()
    rng=np.random.default_rng(999)
    if ok:
        value=cv.cvtColor(cv.resize(tex[455:890,30:850],(840,480)),cv.COLOR_BGR2GRAY).astype(np.float32)
        value=(value-cv.GaussianBlur(value,(0,0),23))*.013
    else:value=np.zeros(im.shape[:2],np.float32)
    value+=rng.normal(0,.074,im.shape[:2]).astype(np.float32)
    tex=im.astype(np.float32)*np.clip(1+value[:,:,None],.55,1.31)
    return np.dstack((np.clip(tex,0,255),alpha)).astype(np.uint8)
def make():
    rng=np.random.default_rng(888)
    obj=fish()
    image_file(D/'copper.png',obj)
    Y,X=np.mgrid[:H,:W].astype(np.float32)
    tY,tX=np.mgrid[:480,:840].astype(np.float32)
    noise=cv.resize(rng.integers(-30,30,size=(70,110)).astype(np.float32),(W,H),interpolation=cv.INTER_CUBIC)
    specks=rng.random((260,3))
    streams={k:writer(D/(k+'.mp4')) for k in ['swim','bend','loss','water']}
    truth={}
    for k in ['swim','bend','loss']:(D/k).mkdir(exist_ok=True)
    for n in range(N):
        t=n/(N-1)
        x=W*(.26+.48*t)
        y=H*(.5+.118*np.sin(t*2*np.pi-.3))
        scale=.293+.213*np.sin(np.pi*t)
        deg=31*np.sin(t*6.28+.21)-6
        M=cv.getRotationMatrix2D((420,240),-deg,scale)
        M[:,2]+=(x-420,y-240)
        truth[str(n)]=[x,y,scale,deg]
        # Intersecting light shafts, fine water texture, moving bokeh.
        light=(1-Y/H)*86+9*np.sin(X*.021+Y*.007-9*t)+6*np.sin(X*.097+np.sin(.07*Y-5*t)*1.6-4*t)
        light+=np.roll(noise,n*2,axis=1)*.39
        bg=np.clip(np.dstack((74+light*1.02,48+light,12+light*.22)),0,255).astype(np.uint8)
        for i,(u,v,z) in enumerate(specks):
            m=(int((W*u+42*np.sin(i+3*t)+50*t)%W),int((H*v-t*(47+120*z))%H))
            cv.circle(bg,m,1+int(z**3*4),(161+int(55*z),138+int(60*z),60+int(70*z)),1,cv.LINE_AA)
        streams['water'].stdin.write(bg.tobytes())
        for k in ['swim','bend','loss']:
            base=obj
            if k=='bend':
                base=cv.remap(obj,tX,tY+np.float32(90*np.sin(t*6.28))*np.maximum(0,1-tX/295)**2,cv.INTER_LINEAR)
            c=cv.warpAffine(base,M,(W,H),flags=cv.INTER_LINEAR)
            c[:,:,:3]=np.clip(c[:,:,:3].astype(np.float32)*(1+.1*np.sin(t*11+X*.026))[:,:,None],0,255).astype(np.uint8)
            a=c[:,:,3:4].astype(np.float32)/255.
            im=(c[:,:,:3]*a+bg*(1-a)).astype(np.uint8)
            if k=='loss' and 34<=n<53:
                im=bg.copy()
                c[:,:,3]=0
            if k=='loss' and n>=76:
                im=cv.flip(bg,0);im[:,:,2]=210;c[:,:,3]=0
            image_file(D/k/f"{n:03}.png",c[:,:,3])
            streams[k].stdin.write(im.tobytes())
    for pipe in streams.values():
        pipe.stdin.close()
        assert pipe.wait()==0
    (D/"truth.json").write_text(json.dumps(truth),encoding="utf8")
    if (D/'noaa.webm').exists():
        sp.run([str(F),'-v','error','-ss','1.0','-i',str(D/'noaa.webm'),'-an','-vf','scale=960:540,fps=24','-t','5','-c:v','libx264','-crf','14','-y',str(D/'camera.mp4')],check=True)
    print("generated",N)
if __name__=='__main__':make()
