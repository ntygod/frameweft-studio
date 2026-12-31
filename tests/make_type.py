"""Generate independent H.264 lettering tests with per-frame ground truth.
Pillow / FreeType build the glyphs; no Frameweft code or rendered output is used.
"""
from pathlib import Path
import numpy as np
import cv2, subprocess, math, sys, json
from PIL import Image, ImageDraw, ImageFont
D=Path('.ai-work/type13/fixtures')
W,H,F=960,540,24
fonts=Path('C:/Windows/Fonts')
def font(f,n):return ImageFont.truetype(str(fonts/(f+'.ttf')),n)

def encoder(ff,path):
    return subprocess.Popen([str(ff),'-loglevel','error','-y','-f','rawvideo','-pix_fmt','rgb24','-s',f'{W}x{H}','-r','24','-i','-','-c:v','libx264','-crf','17','-preset','veryfast','-pix_fmt','yuv420p','-threads','4',str(path)],stdin=subprocess.PIPE)

def charts():
    # Original procedural nautical chart with dense depth curves, grid,
    # hand-composed type and a paper grain. Leave room for the moving label.
    w,h=W+160,H+160
    rng=np.random.default_rng(83)
    y,x=np.mgrid[:h,:w].astype('f')
    z=5*np.sin(x/158+y/149)+3*np.sin(y/41-x/160)+1.1*np.cos(x/47+0.7*np.sin(y/54))+np.sin(x/24+y/66)*0.48
    for n,v in [(11,.78),(19,.35),(66,.11),(180,.04)]:
        z+=v*cv2.resize(rng.normal(size=(n,n)).astype('f'),(w,h),interpolation=cv2.INTER_CUBIC)
    base=np.zeros((h,w,3),'f')
    z+=((x-520)**2+(y-418)**2)/57000
    a=np.clip((z+10)/21,0,1)
    base[:]=np.array([15,38,60])+(a[:,:,None]**1.4)*np.array([2,58,64])
    for level in np.arange(-8,21,.38):
        major=abs((level+8)/.38%4)<.01 or (level+8)/.38%4>3.99
        v=np.clip(1-abs(z-level)/(.085 if major else .06),0,1)
        base+=v[:,:,None]*np.array([25,57,58])*(1. if major else .5)
    base+=rng.normal(size=(h,w,1))*5.4
    im=Image.fromarray(np.uint8(np.clip(base,0,255)))
    draw=ImageDraw.Draw(im,'RGBA')
    for u in range(116,w,84):draw.line((u,0,u,h),fill=(186,226,216,32))
    for v in range(110,h,84):draw.line((0,v,w,v),fill=(186,226,216,32))
    for u in range(116,w,84):
        for v in range(110,h,84):
            draw.line((u-2,v,u+2,v),fill=(206,239,224,110))
            draw.line((u,v-2,u,v+2),fill=(206,239,224,110))
    # Instrument bezel and a dotted survey route.
    cx,cy=586,357
    cream=(252,222,163,240)
    for r in [198,204,237,291]:draw.ellipse((cx-r,cy-r,cx+r,cy+r),outline=(248,230,193,69))
    for k in range(180):
        ang=k*math.pi/90
        def at(r):return cx+r*math.cos(ang),cy+r*math.sin(ang)
        draw.line([at(198),at(182 if k%15==0 else 189 if k%5==0 else 194)],fill=(244,235,195,170))
    for u in range(52,w,9):
        v=cy+167*math.cos(u/193+0.3)+.09*(u-500)
        draw.ellipse((u-1,v-1,u+1,v+1),fill=(255,174,87,198))
    for u in [200,584,852]:
        v=cy+167*math.cos(u/193+0.3)+.09*(u-500)
        draw.ellipse((u-7,v-7,u+7,v+7),fill=(240,140,70),outline=cream,width=2)
        draw.ellipse((u-12,v-12,u+12,v+12),outline=(255,172,99,144))
    return np.array(im)
def decorate(im,t):
    pic=Image.fromarray(im)
    d=ImageDraw.Draw(pic,'RGBA')
    d.line((46,48,76,48),fill=(251,164,93),width=4)
    d.text((87,38),'D E P T H    /    0 7',font=font('segoeuib',14),fill='#f3efdc')
    d.text((46,480),'N O R T H   P A C I F I C    •    4 6 °  1 2 ′',font=font('consolab',16),fill='#f1e9cd')
    for k in range(10):
        d.line((819+k*10,483,819+k*10,489+(k%5==0)*6),fill=(238,225,196,205),width=1)
    d.text((818,460),'1  :  50 000',font=font('consolab',14),fill='#fed0a0')
    return np.array(pic)
def letters(message,size,stroke,ink):
    scale=3
    f=font('verdanab' if size>28 else 'arialbd',size*scale)
    l,t,r,b=f.getbbox(message)
    w,h=math.ceil((r-l)/scale+20),math.ceil((b-t)/scale+16)
    mask=Image.new('L',(w*scale,h*scale))
    d=ImageDraw.Draw(mask)
    d.text((10*scale-l,8*scale-t),message,font=f,fill=255,stroke_width=stroke*scale,stroke_fill=255)
    outline=np.array(mask)
    mask=Image.new('L',(w*scale,h*scale))
    ImageDraw.Draw(mask).text((10*scale-l,8*scale-t),message,font=f,fill=255)
    return w,h,outline,np.array(mask),np.float32(ink)
def make(ff,name,chart):
    camera=name=='reef'
    small=name=='thin'
    dynamic=name=='current'
    N=120 if name=='chart' else 80
    start,end=(11,107) if name=='chart' else (8,70)
    base=48 if name=='chart' else 32
    cap=cv2.VideoCapture('.ai-work/motion/camera.mp4') if camera else None
    msg='TIDAL ATLAS' if name=='chart' else 'DEPTH   046' if camera else 'SOUNDING  /  07.24   NORTH' if small else 'BLUE RIDGE'
    ink=[250,247,232] if not small else [30,38,50]
    w,h,stroke,fill,ink=letters(msg,50 if name=='chart' else 21 if small else 37,0 if small else 2,ink)
    out=encoder(ff,D/(name+'.mp4'))
    clean=encoder(ff,D/(name+'-clean.mp4'))
    data=dict(start=start,end=end,base=base,msg=msg,ink='#'+bytes(ink.astype('uint8')).hex(),frames=[])
    alpha=[]
    y,x=np.mgrid[:H,:W].astype('f')
    for t in range(N):
        s=t/N
        dx=round(41*s)
        dy=round(9*math.sin(s*3.4))
        pic=chart[80+dy:80+dy+H,80+dx:80+dx+W]
        if camera:
            ok,b=cap.read()
            assert ok
            pic=cv2.resize(b,(W,H))[:,:,::-1].copy()
        if small:pic=255-pic
        if name=='gradient':
            level=6*np.sin(t/17.)+x*0.057+y*0.04
            pic=np.uint8(np.stack([21+level,31+level*1.3,84+level],axis=2))
        if dynamic:
            u=x+15*np.cos((y+t*1.8)/35.)
            v=y+8*np.sin((x+t*2.)/28.)
            pic=cv2.remap(pic,u,v,cv2.INTER_CUBIC,borderMode=cv2.BORDER_REFLECT)
        if name=='chart':pic=decorate(pic,t)
        if name!='chart' and t>=end:
            pic=np.ascontiguousarray(255-np.flip(pic,axis=0))
        z=0.84+0.54*s+0.12*math.sin(8*s)
        tilt=-23+39*s+6*math.sin(s*6.28)
        cx=345+274*s+34*math.sin(s*7)
        cy=280+56*math.cos(s*5.1)
        if name=='chart':
            tilt=-19+36*s+2*math.sin(8*s)
            cy=291+42*math.cos(s*6)
        if camera:cy-=96
        if small:cy+=34
        a=cv2.getRotationMatrix2D((w*1.5,h*1.5),-tilt,z/3)
        a[:,2]+=[cx-w*1.5,cy-h*1.5]
        def warp(m):return cv2.warpAffine(m,a,(W,H),flags=cv2.INTER_LINEAR)
        # On the gradient shot the same word persists across the cut.
        m=warp(stroke) if start<=t and (t<end or name=='gradient') else np.zeros((H,W),np.uint8)
        l=warp(fill) if start<=t and (t<end or name=='gradient') else m
        clean.stdin.write(pic.tobytes())
        region=np.where(m>0)
        if len(region[0]):
            pic=pic.copy()
            bg=pic[region].astype('f')
            s1=m[region][:,None]/255.
            s2=l[region][:,None]/255.
            pic[region]=np.uint8(bg*(1.-s1)+np.array([10,20,28])*(s1-s2)+ink*s2)
        out.stdin.write(pic.tobytes())
        alpha.append(m)
        data['frames'].append(dict(rect=[(cx-z*w/2)/W,(cy-z*h/2)/H,z*w/W,z*h/H],tilt=tilt,zoom=z,x=cx,y=cy,dx=dx,dy=dy))
    for stream in [out,clean]:
        stream.stdin.close()
        assert stream.wait()==0
    np.savez_compressed(D/(name+'.npz'),alpha=np.array(alpha))
    (D/(name+'.json')).write_text(json.dumps(data),'utf8')
    print(name,'ready',flush=True)
if __name__=='__main__':
    D.mkdir(parents=True,exist_ok=True)
    img=charts()
    ff=Path(sys.argv[1] if len(sys.argv)>1 else '.ai-work/studio/target/release/bin/ffmpeg.exe')
    for name in ['chart','thin','current','gradient','reef']:
        if name=='reef' and not Path('.ai-work/motion/camera.mp4').exists():continue
        make(ff,name,img)
