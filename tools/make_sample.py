"""Development-only generator. From the repo root: python tools/make_sample.py [path to ffmpeg].
Artwork is kept intact. Motion and sounds are deterministic and original."""
from pathlib import Path
import math, subprocess, sys, wave
import numpy as np
from PIL import Image, ImageDraw, ImageFont
F=sys.argv[1] if len(sys.argv)>1 else "ffmpeg"
base=Path("sample")
base.mkdir(exist_ok=True)
rng=np.random.default_rng(92)
def surf(path,duration,wind):
    hz=48000
    t=np.arange(duration*hz,dtype=np.float64)/hz
    def noise(f):
        return np.interp(t,np.arange(duration*f+1)/f,rng.normal(size=duration*f+1))
    waves=np.sin(t*1.87+0.3*np.sin(t*2.24))*.5+.5
    a=(noise(90)*.015+noise(1200)*.015+noise(9700)*.008)*(0.4+waves)
    if wind:
        a=.022*noise(175)+.014*noise(470)*waves+.003*noise(1800)
    else:
        a+=.055*np.exp(-((t-1.0)*21)**2)*np.sin(2*np.pi*720*t)
    a*=np.minimum(1,np.minimum(t,duration-t)*7)
    with wave.open(str(path),"wb") as file:
        file.setparams((2,2,hz,0,"NONE",""))
        file.writeframes((np.stack((a,np.roll(a,132)),1)*32767).astype("<i2").tobytes())
surf(base/"潮声.wav",12,True)
surf(Path(".ai-work/studio/surf.wav"),5,False)
W,H=1280,720
font=ImageFont.truetype("C:/Windows/Fonts/msyhbd.ttc",96)
small=ImageFont.truetype("C:/Windows/Fonts/bahnschrift.ttf",19)
def film(index,seconds,name):
    src="art/headland.png" if not index else "art/journey.png"
    crop=["","crop=iw:664:0:0,","crop=iw:664:0:666,"][index]
    args=[F,"-y","-v","error","-loop","1","-framerate","24","-i",src,"-f","rawvideo","-pix_fmt","rgba","-s","1280x720","-r","24","-i","pipe:0"]
    if index==0:args+=["-i",".ai-work/studio/surf.wav"]
    args+=["-filter_complex","[0:v]"+crop+"scale=1280:720:flags=lanczos,setsar=1[plate];[plate][1:v]overlay=shortest=1:format=auto,format=yuv420p[v]","-map","[v]"]
    if index==0:args+=["-map","2:a","-c:a","aac","-b:a","192k"]
    args+=["-c:v","libx264","-crf","15","-preset","fast","-g","24","-t",str(seconds),str(base/name)]
    proc=subprocess.Popen(args,stdin=subprocess.PIPE)
    dots=rng.uniform(size=(370,4))
    for n in range(seconds*24):
        t=n/24
        layer=Image.new("RGBA",(W,H)); d=ImageDraw.Draw(layer)
        if index==0:
            d.text((106,138),"夏日来信",font=font,anchor="lt",fill=(255,255,250))
            d.line((112,273,157,273),fill=(255,220,129),width=4)
            d.text((173,265),"P O S T C A R D S    /    0 1",font=small,anchor="lt",fill="white")
        if index!=1:
            for u,v,f,g in dots:
                x,y=(u*490,478+v*162) if index==0 else (930+u*168,355+v*175)
                a=max(0,math.sin(24*f+t*6+g*3))
                d.ellipse((x-t*1.7,y,x-t*1.7+g*7,y+1.4),fill=(255,255,224,int(a*a*184)))
            for i in range(5):
                x=(920-51*t+math.sin(i*2)*86) if index==0 else (360+t*71+i*46)
                y=(141 if index==0 else 214)+math.sin(t*1.17+i*.9)*13-i*16
                r=10+i*1.55
                dy=r*(math.sin(t*5+i)*.28-.28)
                d.line(((x-r,y+dy),(x-r*.4,y-2),(x,y+1),(x+r*.5,y-2),(x+r,y+dy*.7)),fill=(34,56,75,230),width=2,joint="curve")
        else:
            for u,v,f,g in dots[:18]:
                x=(u*1240+31*t)%1280;y=(v*680+t*44+math.sin(t*3+f*42)*12)%720
                d.ellipse((x,y,x+5*g+1,y+2),fill=(255,251,184,175))
        proc.stdin.write(layer.tobytes())
    proc.stdin.close()
    assert proc.wait()==0
film(0,5,"岬角·原片.mp4")
film(1,3,"海边车站.mp4")
film(2,4,"日落港湾.mp4")
im=Image.new("RGBA",(512,512))
d=ImageDraw.Draw(im)
d.rounded_rectangle((0,0,511,511),radius=114,fill="#10151a")
for p,color in [([(91,125),(210,125),(146,385),(27,385)],"#6ce7c4"), ([(239,125),(447,125),(426,212),(217,212)],"#a1ffde"), ([(205,255),(354,255),(333,341),(184,341)],"#56cdb4")]:
    d.polygon([(x*.89+43,y) for x,y in p],fill=color)
im.save("art/Frameweft.ico",sizes=[(s,s) for s in (16,24,32,48,64,128,256)])
im.resize((128,128),Image.Resampling.LANCZOS).save("art/mark.png")
