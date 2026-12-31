"""One edited boundary through the real scoped MCP session and disk proxy."""
from pathlib import Path
import sys, os, subprocess as sp, base64, json, numpy as np, cv2 as cv
root=Path('.ai-work/deep').resolve()
fw=Path(sys.argv[1]).resolve()/'fw.exe'
p=root/'media/vfr30000.fw'
env=dict(os.environ,FRAMEWEFT_DATA=str(root/'agent-cache'))
doc=json.loads(p.read_text('utf8'))
sub=sp.Popen([fw,'mcp',p],stdin=sp.PIPE,stdout=sp.PIPE,env=env)
def rpc(method,params,seq=None):
    msg={'jsonrpc':'2.0','method':method,'params':params}
    if seq:msg['id']=seq
    sub.stdin.write(json.dumps(msg).encode()+b'\n');sub.stdin.flush()
    if seq:return json.loads(sub.stdout.readline())['result']
rpc('initialize',dict(protocolVersion='2025-11-25',capabilities={},clientInfo={'name':'Frameweft-timing','version':'1'}),1)
rpc('notifications/initialized',{})
def get(tool,t):return rpc('tools/call',dict(name=tool,arguments={'frame':t}),t*2+(tool=='at_frame'))
def read(im):
    return sum(1<<i for i in range(12) if im[30,34+39*i].mean()>140)
def frame(t,proxy=False):
    out=root/'clock-agent.png'
    cmd='proxy-frame' if proxy else 'preview'
    result=json.loads(sp.check_output([fw,cmd,p,str(t),out,'--overwrite'],env=env))
    if proxy:assert result['proxy']
    return read(cv.imdecode(np.fromfile(out,dtype=np.uint8),1))
sp.check_output([fw,'proxy',p,'all'],env=env)
rows=[]
for t in [88,89,148,149,207]:
    desc=get('at_frame',t)['structuredContent']
    assert desc['frameRate']=={'num':30000,'den':1001}
    img=get('preview_frame',t)['content'][0]
    pixels=cv.imdecode(np.frombuffer(base64.b64decode(img['data']),np.uint8),1)
    row=[t,desc['clips'][0]['id'],read(pixels),frame(t),frame(t,True)]
    rows.append(row)
    print(row)
    assert row[-3]==row[-2]==row[-1]
sub.stdin.close();assert sub.wait(timeout=8)==0
(root/'agent-clock.json').write_text(json.dumps(rows,indent=2))
