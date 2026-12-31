"""Independent pinhole projection / exposure / foreground test scene, no Frameweft imports.
Optional silent NOAA footage, provenance and preparation in tests/README.md."""
from pathlib import Path
import subprocess as sp
import numpy as np, cv2 as cv
from PIL import Image, ImageDraw, ImageFont
import sys, json, math

W,H,N,K = 1280,720,144,25
U,V = 1120,530
box=np.float32([[184,140],[936,140],[936,337],[184,337]])
D=Path('.ai-work/deep/plane')
D.mkdir(exist_ok=True,parents=True)
cv.setNumThreads(2)
rng=np.random.default_rng(5447)
def type_line(b,xy,t,h,col,letter=0,font='arialbd',stroke=0):
    d=ImageDraw.Draw(b)
    f=ImageFont.truetype('C:/Windows/Fonts/'+font+'.ttf',h)
    x=xy[0]-(sum(f.getlength(c) for c in t)+(len(t)-1)*letter)/2
    for c in t:
        d.text((x,xy[1]),c,font=f,fill=col,anchor='ls',stroke_width=stroke)
        x+=f.getlength(c)+letter

def board():
    y,x=np.indices((V,U),np.float32)
    n=6*np.sin(.005*x+.004*y)+rng.normal(0,4,(V,U))
    for sz,sy,k in [(20,20,3),(250,90,4),(30,150,2),(4,170,4)]:
        n+=cv.resize(rng.normal(0,k,(sy,sz)),(U,V),interpolation=cv.INTER_CUBIC)
    p=np.clip([16,73,79]+n[...,None]*[.5,1,.92],0,255).astype('uint8')
    for i in range(19):
        ys=50+23*i+9*np.sin(x[0]/53+i*.1)+6*np.cos(x[0]/23)
        cv.polylines(p,[np.int32(np.array([x[0],ys]).T)],False,(35,91,95),1,cv.LINE_AA)
    for z,col,th in [(6,(8,22,28),12),(18,(63,109,109),3),(38,(174,184,152),2)]:
        cv.rectangle(p,(z,z),(U-z,V-z),col,th)
    for i in (72,U-72):
        for j in (72,V-72):
            for r,co,o in [(16,(5,32,37),3),(14,(177,183,167),0),(11,(117,128,113),-1)]:
                cv.circle(p,(i+o,j+o),r,co,-1,cv.LINE_AA)
            cv.line(p,(i-6,j+5),(i+6,j-5),(31,60,54),4)
    yellow=(251,182,79)
    for i in range(36):
        a=2*math.pi*i/36
        ll=38 if i%3==0 else 34
        for j in (131,U-131):
            pt=lambda r:(int(j+r*math.sin(a)),int(237+r*math.cos(a)))
            cv.line(p,pt(29),pt(ll),yellow,2,cv.LINE_AA)
    for i in (131,U-131):
        cv.fillConvexPoly(p,np.int32([[i-9,254],[i+9,237],[i+14,219],[i-9,234]]),yellow,cv.LINE_AA)
    for i in [130,768]:
        cv.line(p,(i,94),(i+222,94),(159,174,146),2)
    cv.line(p,(135,368),(985,368),(210,205,166),2)
    b=Image.fromarray(p)
    type_line(b,(560,104),'NORTH   /   PIER    07',31,yellow,6)
    type_line(b,(560,443),'O C E A N    O B S E R V A T O R Y',39,(213,218,193),4)
    m=Image.new('L',(U,V))
    type_line(m,(560,301),'TIDE LAB',149,255,2)
    fg=np.array(m)
    rim=cv.dilate(fg,np.ones((5,5),'uint8'))
    sh=cv.GaussianBlur(np.roll(rim,(5,4),axis=(0,1)),(9,9),1.9)
    a=np.array(b,dtype=np.float32)
    def mix(im,c,mask):return im+(c-im)*(mask.astype('float32')[:,:,None]/255)
    ink=mix(mix(mix(a,0,sh*.64),[8,27,29],rim),[243,231,196],fg)
    return np.uint8(a),np.uint8(ink),np.maximum(sh,rim)
def decal():
    b=Image.new('RGBA',(760,195))
    d=ImageDraw.Draw(b)
    d.arc((15,19,169,169),180,359,'#ffb550',15)
    for i in range(3):
        d.line([(x,int(105+18*i+7*np.sin(x/22))) for x in range(12,173)],'#a9e5de',9)
    type_line(b,(470,145),'PACIFIC',137,'#fff0d2',1)
    b.save(D/'pacific.png')

def geom(t):
    y,p,r=np.deg2rad([-46+99*np.sin(t*.013)+12*np.sin(t*.043),-15+30*np.sin(.056*t),-8+16*np.sin(t*.036+.2)])
    c,s=np.cos,np.sin
    R=np.array([[c(y),0,s(y)],[0,1,0],[-s(y),0,c(y)]])@np.array([[1,0,0],[0,c(p),-s(p)],[0,s(p),c(p)]])
    R=np.array([[c(r),-s(r),0],[s(r),c(r),0],[0,0,1]])@R
    z=1440-178*np.sin(t*.052-.7)
    K=np.array([[1060.,0,640],[0,1060,360],[0,0,1]])
    T=np.array([115*np.sin(.038*t-.65),58*np.cos(t*.043),z])
    return K@np.column_stack([R[:,:2],T-R[:,:2]@[U/2,V/2]])
def xy(g,q=box):return cv.perspectiveTransform(q[None],g)[0]
def pipe():
    a=rng.normal(0,6,(H,W)).astype('float32')
    return cv.GaussianBlur(a,(7,7),2)
def run(ff):
    decal()
    def out(name):
        return sp.Popen([str(ff),'-loglevel','error','-y','-f','rawvideo','-pix_fmt','rgb24','-s',f'{W}x{H}','-r','24','-i','-','-an','-c:v','libx264','-crf','17','-g','72','-pix_fmt','yuv420p',str(D/(name+'.mp4'))],stdin=sp.PIPE)
    streams=[out(f) for f in ['pier','blank','arrival','matte']]
    a,b,m=board()
    src=cv.VideoCapture('.ai-work/motion/camera.mp4')
    noise=pipe()
    ys,xs=np.indices((H,W),np.float32)
    truth=[]
    for t in range(N):
        g=geom(t)
        truth.append(xy(g).tolist())
        ok,shot=src.read()
        if not ok:
            src.set(1,0)
            ok,shot=src.read()
        bg=cv.resize(cv.GaussianBlur(shot[:,:,::-1],(19,19),5),(W,H)) if ok else np.uint8(np.stack([xs*.04,ys*.08+50,ys*.09+60],axis=2))
        # Independently moving, glossy out-of-focus cylindrical post and near column.
        half=(54 if t<76 else 390)
        u=(xs-((t-14)*24 if t<76 else 640-(t-104)*39)+.085*(ys-360))/half
        alpha=cv.GaussianBlur(np.float32(abs(u)<1),(21,21),3)
        shine=np.exp(-((u+.49)/.17)**2)*.56+.38*np.cos(u*1.4+.6)+.25+noise*.025
        rail=np.uint8(np.clip([29,24,20]+shine[...,None]*([190,121,51] if t<76 else [32,53,71]),0,255))
        # Specular stripe traverses part of the painted surface.
        light=0.85+.16*np.sin(.081*t)+.1*xs/W+.033*np.sin(ys/127+t*.055)
        flare=47*np.exp(-((xs-7.4*t-.25*ys)/85)**2)
        mat=cv.warpPerspective(np.dstack([m,m,np.full_like(m,255)]),g,(W,H))
        blur=.52+1.13*(.5+.5*np.sin(t*.19))**5
        def shot(im):
            obj=cv.warpPerspective(im,g,(W,H))
            obj=cv.GaussianBlur(obj,(11,5),blur*1.43,0,sigmaY=blur*.6)
            obj=np.where(mat[:,:,2:,]>0,np.clip(obj*light[...,None]+flare[...,None],0,255),bg)
            return np.uint8(obj+(rail-obj)*alpha[...,None])
        old,clean=shot(b),shot(a)
        mat[:,:,1]=alpha*255
        for s,v in zip(streams,[old,clean,old if 18<=t<131 else clean,mat]):
            s.stdin.write(v.tobytes())
        if t in [0,K,40,60,90,104,117,140]:cv.imwrite(str(D/f'raw{t}.png'),old[:,:,::-1])
    for s in streams:
        s.stdin.close()
        assert s.wait()==0
    (D/'truth.json').write_text(json.dumps(truth))
    # Only this one manually pinned (integer pixel) observation goes to a tracker.
    (D/'pin.json').write_text(json.dumps(dict(t=K,quad=(np.round(truth[K])/[W,H]).tolist())))
if __name__=='__main__':run(sys.argv[1])
