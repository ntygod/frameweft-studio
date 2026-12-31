"""Build the bundled review fixture via the actual Rust CLI. No media duplication."""
from pathlib import Path
import json,sys,subprocess
fw=Path(sys.argv[1]).resolve()/'fw.exe'
d=Path('sample/逐浪')
base=d/'审阅起点.fw'
proposal=d/'寻潮.fwp'
ops=d/'寻潮修改.json'
def run(*args,request=None):
    v=subprocess.run([str(fw),*map(str,args)],capture_output=True,input=json.dumps(request).encode() if request else None)
    if v.returncode:raise RuntimeError(v.stdout.decode('utf8'))
    return json.loads(v.stdout)
assert not base.exists() and not proposal.exists()
tmp=Path('.ai-work/review14')
tmp.mkdir(exist_ok=True,parents=True)
edits=[dict(op='name',name='逐浪 · 审阅示例'),dict(op='track')]
for pos,line in [(4,'一条鱼在游动。'),(48,'它慢慢游远了。')]:
    edits.extend([dict(op='caption',t=pos,len=42,track=5,text=line),dict(op='set',id='$last',values=dict(size=24,backdrop=False,shadow=True,y=478))])
draft=tmp/'review-start.fw'
run('edit',d/'逐浪.fw','-',draft,request=edits)
v=run('inspect',draft)
v['revision']='review-1-4-v1'
for a in v['assets']:a['path']=Path(a['path']).name
for i,a in enumerate(v['clips'][-2:]):a['id']=f'line{i+1}'
base.write_text(json.dumps(v,ensure_ascii=False,separators=(',',':')),'utf8')
s=run('propose',base,ops,proposal)
assert len(s['groups'])==4
print([(a['id'],a['objects'],a['spans']) for a in s['groups']])
assert run('review',base,proposal)['groups']==s['groups']
run('preview',base,24,tmp/'base.png')
run('review-frame',base,proposal,'all',24,tmp/'candidate.png')
