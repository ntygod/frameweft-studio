"""Generate, edit and measure independent non-demo assets against a released binary.
Use the project root as cwd. Requires development-only NumPy and Pillow."""
import os
import hashlib, json, subprocess as sp, sys, time, shutil
from pathlib import Path
import numpy as np
from PIL import Image, ImageDraw, ImageFont

B=Path(sys.argv[1]).resolve()
F=B/"bin/ffmpeg.exe"
if not F.is_file():
    F=Path(os.environ.get("FRAMEWEFT_FFMPEG_DIR", "")) / "ffmpeg.exe"
probe=F.with_name("ffprobe.exe")
here=Path(".ai-work/studio")/("核验 "+(sys.argv[2] if len(sys.argv)>2 else str(time.time_ns())))
here.mkdir(exist_ok=False,parents=True)
folder=here.resolve()
fw=B/"fw.exe"
report={}
def run(*args,code=0):
    result=sp.run([str(x) for x in args],capture_output=True)
    assert result.returncode==code,(args,result.returncode,result.stdout[:500],result.stderr[-500:])
    return result.stdout
def call(*args,code=0):
    return json.loads(run(fw,*args,code=code))
def digest(f):return hashlib.sha256(f.read_bytes()).hexdigest()
def save(name,data):
    p=folder/name
    p.write_text(json.dumps(data,ensure_ascii=False),encoding='utf-8')
    return p
def edit(src,name,ops):
    dst=folder/(name+".fw")
    opfile=save(name+".json",ops)
    res=call("edit",src,opfile,dst)
    return dst,res["id"]
def snap(src,t,label,raw=False):
    file=folder/(label+str(t)+".png")
    call("preview",src,t,file,*(["original"] if raw else []))
    return np.asarray(Image.open(file),dtype=np.int16)[:,:,:3]
def extract(file,n):
    raw=run(F,"-v","error","-i",file,"-vf",f"select=eq(n\\,{n})","-frames:v","1","-pix_fmt","rgb24","-f","rawvideo","pipe:1")
    return np.frombuffer(raw,np.uint8).reshape((640,360,3)).astype(np.int16)
def streams(path):
    return json.loads(run(probe,"-v","error","-show_streams","-of","json",path))["streams"]
def sound(path):
    data=run(F,"-v","error","-i",path,"-ac","1","-ar","48000","-f","f32le","pipe:1")
    return np.frombuffer(data,"<f4")

# 75 frames, piecewise flat area for measured repair, a changing background,
# independent motion, and a flash paired to an audio click at 1.0 second.
src=folder/"移动 标题 · 竖屏.mp4"
x,y=np.meshgrid(np.arange(360),np.arange(640))
rgb=np.zeros((640,360,3),np.uint8)
rgb[:,:,0]=20+x*.14
rgb[:,:,1]=54+y*.21
rgb[:,:,2]=117+x*.25
font=ImageFont.truetype("C:/Windows/Fonts/msyhbd.ttc",38)
small=ImageFont.truetype("C:/Windows/Fonts/bahnschrift.ttf",20)
cmd=[str(F),"-y","-v","error","-f","rawvideo","-pix_fmt","rgb24","-s","360x640","-framerate","25","-i","pipe:0",
     "-f","lavfi","-i","aevalsrc=0.34*sin(2*PI*771*t)*between(t\\,1\\,1.065):s=48000:d=3",
     "-map","0:v:0","-map","1:a:0","-c:v","libx264","-pix_fmt","yuv420p","-crf","12","-c:a","aac",str(src)]
proc=sp.Popen(cmd,stdin=sp.PIPE)
for n in range(75):
    im=Image.fromarray(rgb)
    d=ImageDraw.Draw(im)
    d.ellipse((140+n,340-n,365+n,565-n),fill=(253,166,103))
    d.polygon([(0,380),(110,520-n),(360,455),(360,640),(0,640)],fill=(26,45,63))
    d.polygon([(0,500-n),(240,565),(360,525),(360,640),(0,640)],fill=(31,107,120))
    d.text((23,40),"MOTION STUDY    /    08",font=small,fill=(181,230,229))
    d.text((40+n,161),"海边车站",font=font,anchor="lt",fill="white")
    d.rectangle((20,593,20+n*4,599),fill=(252,210,120))
    d.text((22,550),str(n).zfill(3),font=small,fill="white")
    if n==25:d.rectangle((0,0,359,20),fill="white")
    proc.stdin.write(np.asarray(im).tobytes())
proc.stdin.close()
assert proc.wait()==0
sha=digest(src)
p0=folder/"主 工程.fw"
base=call("new",p0,360,640,25,src)
id=base["clips"][0]["id"]
rect=[31/360,151/640,170/360,58/640]
patch=dict(op="patch",id=id,rect=rect,t=0,text="",original="海边车站")
one,oid=edit(p0,"单帧",[dict(patch,t=8,start=8,end=9,rect=[39/360,*rect[1:]])])
for n in [7,8,9]:
    before=snap(one,n,"原",True)
    after=snap(one,n,"擦")
    delta=np.abs(after-before)
    report[f"single_{n}"]=int((delta>0).sum())
    if n!=8:assert np.array_equal(after,before)
    else:
        assert not np.any(delta[:151]) and not np.any(delta[:,209:])
        assert delta.mean()>.1
erase,eid=edit(p0,"去字",patch)
tracked=folder/"跟踪工程.fw"
call("track",erase,eid,0,tracked)
obj=call("inspect",tracked)["clips"][-1]
motion=obj["motion"]
report["tracked_frames"]=len(motion)
report["motion_max_error_px"]=max(abs(r[0]*360-(31+n)) for n,r in motion)
assert len(motion)==75 and report["motion_max_error_px"]<2,report
for n in [0,30,74]:
    a=snap(tracked,n,"修复")
    mask=a[157:203,37+n:195+n]
    report["max_luma_"+str(n)]=float(mask.mean(2).max())
    assert mask.mean(2).max()<145
# New text color must not alter what the inpainting selects.
ink,_=edit(tracked,"改色回归",dict(op="set",id=eid,values={"text":"黄字","size":36,"color":"#ffdd00","repair":"ink","tolerance":110}))
ink_frame=snap(ink,15,"黄色")
roi=ink_frame[154:206,49:211]
white=int((roi.min(2)>225).sum())
yellow=int(((roi[:,:,0]>200)&(roi[:,:,1]>160)&(roi[:,:,2]<60)).sum())
report["ink_white_remaining"]=white
report["yellow_pixels"]=yellow
assert white<8 and yellow>100,(white,yellow)
# Disappear at frame 50. Track from frame 24 in both directions, pin a correction
# at 32, then run again. No patch may remain after the cut.
cut_src=folder/"镜头消失.mp4"
run(F,"-v","error","-i",src,"-an","-vf",r"drawbox=x=0:y=126:w=360:h=128:color=0x23507c:t=fill:enable=gte(n\,50)","-c:v","libx264","-crf","13",cut_src)
scene=folder/"空镜.fw"
doc=call("new",scene,360,640,25,cut_src)
target,pid=edit(scene,"标记",dict(patch,id=doc["clips"][0]["id"],text="暂时出现",rect=[55/360,*rect[1:]],t=24))
first_track=folder/"双向.fw"
call("track",target,pid,24,first_track)
pin=[63.45/360,*rect[1:]]
corrected,_=edit(first_track,"人工校正",dict(op="region",id=pid,t=32,rect=pin,pin=True))
again_track=folder/"复跟.fw"
message=call("track",corrected,pid,22,again_track)
obj=call("inspect",again_track)["clips"][-1]
report["coverage"]=obj["coverage"]
report["loss_message"]=message["message"]
assert obj["coverage"]==[[0,50]],(obj["coverage"],message)
assert np.allclose(dict(obj["pins"])[32],pin) and np.allclose(dict(obj["motion"])[32],pin)
assert np.array_equal(snap(again_track,60,"断"),snap(again_track,60,"未改",True))
assert not np.array_equal(snap(again_track,5,"现"),snap(again_track,5,"出现",True))
replaced,_=edit(tracked,"译名",dict(op="set",id=eid,values={"text":"山海之间","size":38,"param":"title","color":"#ffedbd"}))
# Cut, move the second half, trim 3 frames at the head. Child patches must follow.
cut,rid=edit(replaced,"分割",dict(op="split",id=id,t=37))
moved,_=edit(cut,"剪辑保存",[
    dict(op="move",id=rid,start=43,track=1),dict(op="trim",id=rid,start=46,end=78),
    dict(op="set",id=rid,t=46,key=True,values={"scale":1.0}),dict(op="set",id=rid,t=73,key=True,values={"scale":1.08}),
    dict(op="set",id=id,t=1,values={"volume":0.7})])
video=folder/"竖屏 导出.mp4"
call("export",moved,video,16)
s=streams(video)
assert s[0]["width"]==360 and s[0]["height"]==640 and int(s[0]["nb_frames"])==78
report["vertical"]=[(v["codec_name"],v["duration"]) for v in s]
for i in [74,0,37,25,41,46,60,3]:
    a=snap(moved,i,"比对")
    b=extract(video,i)
    mae=float(np.abs(a-b).mean())
    report["mae_"+str(i)]=round(mae,4)
    assert mae<4.0,(i,mae)
audio=sound(video)
test=sound(src)
report["audio_offset_ms"]=float(np.flatnonzero(np.abs(audio)>.045)[0]/48-1000)
report["audio_correlation"]=float(np.corrcoef(audio[47400:52000],test[47400:52000])[0,1])
assert abs(report["audio_offset_ms"])<=2 and report["audio_correlation"]>.985
assert np.abs(audio[int(1.52*48000):int(1.81*48000)]).max()<.002
# Mask + PNG, static image library, subtitle export.
cutout,cid=edit(p0,"抠像",dict(op="cutout",id=id,t=10,rect=[.4,.5,.45,.33],mask="ellipse"))
isolated,_=edit(cutout,"重排",[dict(op="set",id=id,values={"hidden":True}),dict(op="set",id=cid,values={"x":180,"y":260})])
mask=snap(isolated,12,"图层")
assert not mask[0,0].any() and mask[260,180].mean()>10
noaudio=folder/"无声 片段.mp4"
run(F,"-v","error","-i",src,"-an","-c:v","copy",noaudio)
silent=folder/"无声.fw"
call("new",silent,360,640,25,noaudio)
silent_mp4=folder/"无声输出.mp4"
call("export",silent,silent_mp4)
assert len(streams(silent_mp4))==1
# No collision with source even when explicit replacement is requested.
call("export",p0,src,"--overwrite",code=1)
assert digest(src)==sha
report["source_sha256_unchanged"]=sha
# Missing and relocated input. Failure must leave no output.
lost=folder/"暂时找不到.mp4"
manifest={"schema":1,"jobs":[{"name":"任务一","input":src.name,"patches":[dict(patch,id=None,text="城市之旅",track=True)]},{"name":"任务二","input":lost.name},{"name":"任务三","input":noaudio.name}]}
jobfile=save("queue.json",manifest)
folder_out=folder/"批量 结果"
results=call("queue",jobfile,folder_out,code=2)
assert [bool(v.get("error")) for v in results]==[False,True,False],results
hash1=digest(folder_out/"任务一"/"video.mp4")
shutil.copyfile(noaudio,lost)
again=call("queue",jobfile,folder_out)
report["queue_retry"]=[bool(v.get("skipped")) for v in again]
assert report["queue_retry"]==[True,False,True] and digest(folder_out/"任务一"/"video.mp4")==hash1
missing=call("inspect",silent)
missing["assets"][0]["path"]="缺失.mp4"
m=save("失联.fw",missing)
call("export",m,folder/"失联导出.mp4",code=1)
assert not (folder/"失联导出.mp4").exists()
fixed,_=edit(m,"重连",dict(op="relink",id=missing["assets"][0]["id"],path=str(noaudio)))
assert not call("check",fixed)["warnings"]
save("report.json",report)
print(json.dumps(report,ensure_ascii=False))
