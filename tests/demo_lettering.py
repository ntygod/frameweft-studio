"""Generate an editable chart example from the compressed clip via fw."""
import json,sys,shutil,subprocess
from pathlib import Path
folder=Path(sys.argv[1] if len(sys.argv)>1 else 'sample/潮汐图志')
folder.mkdir(exist_ok=False,parents=True)
fw=Path('.ai-work/studio/target/release/fw.exe').resolve()
tmp=Path('.ai-work/type13')/('demo-'+folder.name)
tmp.mkdir(exist_ok=True)
media=folder/'海图·原片.mp4'
shutil.copyfile('.ai-work/type13/fixtures/chart.mp4',media)
def run(*args,ops=None):
    p=subprocess.run([str(fw),*map(str,args)]+([] if args[0] in ('check','inspect','repair') else ['--overwrite']),capture_output=True,input=json.dumps(ops).encode() if ops else None)
    assert not p.returncode,(p.stdout.decode(),p.stderr)
    return json.loads(p.stdout)
a=tmp/'tmp.fw';b=tmp/'reference.fw';c=tmp/'tracked.fw';d=folder/'潮汐图志.fw'
data=run('new',a,960,540,24,media)
video=data['clips'][0]['id']
n=48
rows=[{'name':'中文','主标题':'潮汐图志'},{'name':'English','主标题':'TIDE MAP'},{'name':'日本語','主标题':'潮の地図'}]
last=run('edit',a,'-',b,ops=[
    dict(op='name',name='潮汐图志'),
    dict(op='variants',rows=rows),
    dict(op='patch',id=video,t=n,start=11,end=107,rect=[0.26,0.365,0.447,0.213],text='潮汐图志',original='TIDAL ATLAS',param='主标题',repair='detail'),
    dict(op='fitLine',t=n,id='$last'),
    dict(op='set',id='$last',values=dict(font='Microsoft YaHei UI',size=58,width=337,shadow=True,halo=4.2,color='#ffe4a1')),
    dict(op='plate',id='$last',t=3)
])
id=last['id']
stat=run('lettering',b,id,n,c)
print(stat)
assert stat['tracked']==96
v=run('inspect',c)
for layer in v['clips']:
    if layer['id']==id:layer['id']='title'
v['assets'][0]['path']=media.name
d.write_text(json.dumps(v,ensure_ascii=False,separators=(',',':')),'utf8')
print(run('check',d))
print(run('repair',d,'title',n))
run('template',d,folder/'多语言.csv')
run('preview',d,n,tmp/'preview.png')
run('preview',d,n,tmp/'original.png','original')
