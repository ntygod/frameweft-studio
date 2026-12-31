"""Create an unlabelled video and independent ink extents for development.
CC0 underwater and butterfly excerpts. The application receives the MP4 only."""
from pathlib import Path
from PIL import Image,ImageDraw,ImageFont,ImageFilter
import numpy as np,os,subprocess as sp,json,cv2
root=Path('.ai-work/deep/read7')
w,h=1440,810
rows=[
# start,end,text,font,size,centre,angle,ink,alpha,stroke
(4,69,"渡り鳥の記録","msgothic.ttc",57,(305,119),-9,"#222840",255,0),
(4,69,"JOURNEY  /  04","cambriab.ttf",38,(318,190),-9,"#7c3731",255,0),
(0,38,"35.28 km","trebucbd.ttf",41,(1208,104),0,"#f7f8ec",255,0),
(38,74,"35.26 km","trebucbd.ttf",41,(1208,104),0,"#f7f8ec",255,0),
(10,56,"风向转为东北，时速 18 公里","simhei.ttf",37,(713,681),0,"#fffefa",231,2),
(10,56,"The wind turns northeast.","corbelb.ttf",34,(715,735),0,"#fffefa",231,2),
(58,64,"N 31°","palab.ttf",54,(732,435),0,"#ffdea0",255,2),
(76,135,"沿岸观测","simkai.ttf",82,(277,160),0,"#f2e3a8",255,2),
(86,125,"12:05","consolab.ttf",40,(165,651),0,"#252028",255,0),
(86,111,"12:05","consolab.ttf",40,(1241,651),0,"#252028",255,0),
(111,125,"12:06","consolab.ttf",40,(1241,651),0,"#252028",255,0),
(82,134,"Coastal Drift","cambriai.ttf",49,(311,246),0,"#f9f3f6",255,2),
]
truth=[]
def layer(row):
    l,r,words,f,s,(x,y),ang,ink,alpha,stroke=row
    face=ImageFont.truetype("C:/Windows/Fonts/"+f,s)
    m=Image.new("L",(w,220))
    ImageDraw.Draw(m).text((620,95),words,255,font=face,anchor="mm")
    m=m.crop(m.getbbox())
    out=Image.new('RGBA',(m.width+52,m.height+52))
    a=Image.new("L",out.size)
    a.paste(m,(26,26))
    if stroke:
        rim=a.filter(ImageFilter.MaxFilter(2*stroke+1))
        out.paste((0,0,8,202),(5,6),rim.filter(ImageFilter.GaussianBlur(3.2)))
        out.paste((20,16,32,236),(0,0),rim)
    out.paste(ink,(0,0,*out.size),a)
    if ang:
        out=out.rotate(ang,Image.Resampling.BICUBIC,expand=True)
        a=a.rotate(ang,Image.Resampling.BICUBIC,expand=True)
    if alpha<255:out.putalpha(out.getchannel('A').point(lambda k:k*alpha//255))
    dx=x-out.width//2;dy=y-out.height//2
    u,v,k,j=a.getbbox()
    truth.append(dict(text=words,start=l,end=r,rect=[u+dx,v+dy,k-u,j-v],angle=-ang))
    return out,(dx,dy)
layers=[layer(x) for x in rows]
(root/"voyage-truth.json").write_text(json.dumps(truth,ensure_ascii=False),'utf8')
ff=Path(os.environ["FRAMEWEFT_FFMPEG_DIR"])/"ffmpeg.exe"
pipes=[sp.Popen([ff,"-v","error","-y","-f","rawvideo","-s",f"{w}x{h}","-r","30000/1001","-pix_fmt","rgb24","-i","-","-an","-pix_fmt","yuv420p","-c:v","libx264","-crf","19","-preset","fast","-g","120",root/f"{name}.mp4"],stdin=sp.PIPE) for name in ["voyage","bare"]]
for shot,(path,count) in enumerate([(root.with_name("vos")/"wing.mp4",74),(root.parents[1]/"motion/camera.mp4",64)]):
    cap=cv2.VideoCapture(str(path))
    for i in range(count):
        t=i+74*shot
        ok,raw=cap.read();assert ok
        img=Image.fromarray(cv2.cvtColor(cv2.resize(raw,(w,h),interpolation=cv2.INTER_AREA),cv2.COLOR_BGR2RGB)).convert("RGBA")
        back=Image.new("RGBA",img.size)
        d=ImageDraw.Draw(back)
        if shot==0:
            d.polygon([(53,12),(582,96),(561,268),(30,183)],fill=(253,246,224,238))
            d.rounded_rectangle((1039,60,1385,148),15,(24,34,46,248))
        elif 86<=t<125:
            for x in [165,1241]:d.rounded_rectangle((x-110,612,x+110,690),8,(255,242,225,245))
        img=Image.alpha_composite(img,back)
        pipes[1].stdin.write(img.convert('RGB').tobytes())
        for (l,r,*_),(text,pos) in zip(rows,layers):
            if l<=t<r:img.alpha_composite(text,pos)
        im=img.convert('RGB')
        if t in (25,104):im.resize((960,540)).save(root/f'input{t}.png')
        pipes[0].stdin.write(im.tobytes())
    cap.release()
for q in pipes:q.stdin.close();assert q.wait()==0
