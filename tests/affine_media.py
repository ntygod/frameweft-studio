"""4K full-canvas zoom, rotation and an independently graded second shot."""
from pathlib import Path
import json
root=Path('.ai-work/deep/media')
def get(label):
    return json.loads((root/(label+'.fw')).read_text('utf8'))
def save(name,p):
    p.update(name=name,revision=name)
    (root/(name+'.fw')).write_text(json.dumps(p,ensure_ascii=False),'utf8')
for name in ['uhd','mix']:
    p=get(name)
    p['clips'][0].update(scale=1.12,angle=7.5,keys={'scale':[[0,1.09],[140,1.39]],'angle':[[0,-4.75],[140,8.5]]})
    p['clips']=[c for c in p['clips'] if c['start']<135]
    for c in p['clips']:
        c['len']=min(c['len'],135-c['start'])
    save('zoom'+name,p)
