"""Real local stdio client, CLI, closed-file, selective render and conflict checks.
No server installed or registered. Pass a portable directory and a new run tag.
"""
from pathlib import Path
import sys, json, subprocess as sp, hashlib, shutil, base64, itertools, time
import cv2 as cv
import numpy as np
root=Path(sys.argv[1]).resolve()
tag=sys.argv[2];assert tag.isalnum()
d=(Path('.ai-work/review14')/tag).resolve()
d.mkdir(parents=True)
shutil.copytree(root/'sample/逐浪',d/'协作 示例')
base=d/'协作 示例/审阅起点.fw'
proposal=base.with_name('寻潮.fwp')
mod=base.with_name('寻潮修改.json')
exe=root/'fw.exe'
def load(f):return json.loads(f.read_text('utf8'))
def save(f,v):f.write_text(json.dumps(v,ensure_ascii=False),'utf8')
def sha(f):return hashlib.sha256(f.read_bytes()).hexdigest()
def run(*args,ops=None,fail=False):
    p=sp.run([str(exe),*map(str,args)],input=json.dumps(ops).encode() if ops else None,capture_output=True,timeout=90)
    assert bool(p.returncode)==fail,(args,p.stdout.decode('utf8')[:400],p.stderr[-300:])
    return json.loads(p.stdout.decode('utf8'))
def decode(data):return cv.imdecode(np.frombuffer(data,'uint8'),cv.IMREAD_COLOR)
def png(f):return decode(f.read_bytes())
def snap(project,n,label):
    dest=d/(label+str(n)+'.png')
    run('preview',project,n,dest)
    return png(dest)
a=load(base); original={f.name:sha(f) for f in base.parent.iterdir() if f.is_file()}
payload=load(mod)
payload['base']=a['revision']
p=run('propose',base,'-',d/'新提案.fwp',ops=payload)
assert (d/'新提案.fwp').read_bytes()==proposal.read_bytes()
assert not any(str(w) in proposal.read_text('utf8') for w in [d,'http:','file:','C:\\','"path"'])
run('edit',base,'-',d/'候选剪辑.fw',ops=payload)
q=run('diff',base,d/'候选剪辑.fw',d/'版本间.fwp')
assert q['groups']==p['groups'] and len(q['groups'])==4
adopted=d/'部分采纳.fw';complete=d/'全部采纳.fw'
run('adopt',base,proposal,'g1,g2,g3',adopted)
run('adopt',base,proposal,'all',complete)
run('adopt',base,proposal,'all',base,'--overwrite',fail=True)
run('propose',base,'-',proposal,'--overwrite',ops=payload,fail=True)
run('adopt',base,proposal,'g1,g1',d/'拒绝.fw',fail=True)
run('adopt',base,proposal,'g7',d/'拒绝.fw',fail=True)
assert not (d/'拒绝.fw').exists()
assert run('inspect',adopted)['clips'][-1]==a['clips'][-1]
assert run('inspect',complete)['clips']==run('inspect',d/'候选剪辑.fw')['clips']
# Every subset has exactly the selected values and the same clip order.
canonical=run('inspect',base)['clips']
target=run('inspect',complete)['clips']
for bits in itertools.product([0,1],repeat=4):
    if not any(bits):continue
    group=','.join('g'+str(j+1) for j,b in enumerate(bits) if b)
    f=d/(''.join(map(str,bits))+'.fw')
    run('adopt',base,proposal,group,f)
    expect={id for k,b in enumerate(bits) if b for id in q['groups'][k]['objects']}
    for src,dst,prop in zip(canonical,run('inspect',f)['clips'],target,strict=True):
        assert dst==(prop if src['id'] in expect else src)
# Only one caption is accepted. Its presence must be zero outside [4,46).
cap=d/'第一句.fw'
run('adopt',base,proposal,'g3',cap)
delta={}
for n in [0,3,4,24,45,46,48,68,95]:
    before=snap(base,n,'base')
    result=snap(cap,n,'line')
    run('review-frame',base,proposal,'g3',n,d/f'preview{n}.png')
    assert np.array_equal(png(d/f'preview{n}.png'),result)
    mask=(result!=before).any(axis=2)
    assert bool(mask.any())==(4<=n<46) and not mask[:420].any()
    delta[n]=int(mask.sum())
print('selective',delta,flush=True)
for i,(action,values) in enumerate([
    ('import',{'path':'unrelated.mov'}),('csv',{'path':'table.csv'}),('relink',{'path':'unrelated.mp4'}),('export',{'path':'other.mp4'}),
    ('set',{'id':'title','values':{'bogus':7}}),('set',{'id':'title','values':{'asset':'fake'}}),
    ('delete',{'id':'title','path':'fake'}),('set',{'id':'title','values':{'text':'逐 浪'}})]):
    run('propose',base,'-',d/'拒绝.fwp',ops=dict(intent='test',ops=[dict(op=action,**values)]),fail=True)
assert not (d/'拒绝.fwp').exists()
for field in ['name','assets','width','clips']:
    x=load(d/'候选剪辑.fw')
    if field=='name':x['name']='change'
    if field=='assets':x['assets'][0]['path']='not-opened.mp4'
    if field=='width':x['width']=1200
    if field=='clips':x['clips'].reverse()
    save(d/'不同基准.fw',x)
    run('diff',base,d/'不同基准.fw',d/'拒绝.fwp',fail=True)
for k in ['spans','path','revision','fields','action','document','group']:
    x=load(proposal)
    if k=='spans':x['groups'][0]['spans']=[[24,25]]
    if k=='path':x['path']='unrelated'
    if k=='revision':x['base']['revision']='old'
    if k=='document':x['base']['document']='old'
    if k=='fields':x['groups'][0]['edits'][0]['fields']['asset']='other'
    if k=='action':x['groups'][0]['edits'][0]['action']='export'
    if k=='group':x['groups'][1]['id']='g1'
    save(d/'无效.fwp',x)
    run('review',base,d/'无效.fwp',fail=True)
src=base.parent/a['assets'][0]['path']
raw=src.read_bytes()
src.write_bytes(raw[:-2]+b'xx')
assert '变化' in run('review',base,proposal,fail=True)['error']
src.write_bytes(raw)
different=base.with_name('冲突.fw')
conflict=load(base);conflict['clips'][-1]['text']='手工修改';save(different,conflict)
assert '基准' in run('review',different,proposal,fail=True)['error']
# MCP over real OS pipes. JSON Lines only, no optional external bridge.
seq=itertools.count(1)
class Client:
    def __init__(self,*flags):
        self.proc=sp.Popen([str(exe),'mcp',str(base),*map(str,flags)],stdin=sp.PIPE,stdout=sp.PIPE,stderr=sp.PIPE)
        assert self.rpc('tools/list')['error']['code']==-32002
        i=self.rpc('initialize',dict(protocolVersion='2025-11-25',capabilities={},clientInfo={'name':'Frameweft-test','version':'1'}))
        assert i['result']['protocolVersion']=='2025-11-25'
        self.send('notifications/initialized',{})
        self.names=[t['name'] for t in self.rpc('tools/list')['result']['tools']]
    def send(self,method,params,n=None,flush=True):
        o={'jsonrpc':'2.0','method':method,'params':params}
        if n is not None:o['id']=n
        self.proc.stdin.write(json.dumps(o,ensure_ascii=False).encode()+b'\n')
        if flush:self.proc.stdin.flush()
    def rpc(self,m,params={}):
        n=next(seq); self.send(m,params,n)
        line=self.proc.stdout.readline()
        assert line and line.endswith(b'\n'),line[:300]
        got=json.loads(line);assert got['jsonrpc']=='2.0' and got['id']==n, (n,got.get('id'))
        return got
    def call(self,name,fail=False,**args):
        r=self.rpc('tools/call',{'name':name,'arguments':args})
        assert 'result' in r,r
        body=r['result']
        assert bool(body.get('isError'))==fail,str(body)[:600]
        if fail:return body
        if name=='preview_frame':
            img=body['content'][0]
            assert img['mimeType']=='image/png' and img['type']=='image'
            return decode(base64.b64decode(img['data'],validate=True))
        assert body['structuredContent']==json.loads(body['content'][0]['text'])
        return body['structuredContent']
    def close(self):
        self.proc.stdin.close()
        assert self.proc.wait(timeout=12)==0
        assert self.proc.stdout.read()==b'' and self.proc.stderr.read()==b''
client=Client()
assert 'submit_proposal' not in client.names
assert client.rpc('tools/call',dict(name='not_a_tool',arguments={}))['error']['code']==-32602
client.close()
outbox=d/'收件';outbox.mkdir()
client=Client('--outbox',outbox)
info=client.call('project_info')
assert info['base']==a['revision'] and len(info['clips'])==7 and not 'path' in str(info)
assert 'line1' in [c['id'] for c in client.call('at_frame',frame=24)['clips']]
client.call('preview_frame',frame=24,path='other',fail=True)
assert np.array_equal(client.call('preview_frame',frame=24),png(d/'base24.png'))
s=client.call('draft_proposal',**payload)
assert s['groups']==p['groups']
token=s['draft']
assert np.array_equal(client.call('preview_frame',frame=24,draft=token,groups=['g3']),png(d/'line24.png'))
client.call('submit_proposal',draft=token,path='base.fw',fail=True)
assert not list(outbox.iterdir())
sent=client.call('submit_proposal',draft=token)
client.call('submit_proposal',draft=token,fail=True)
assert len(list(outbox.iterdir()))==1 and (outbox/sent['submitted']).read_bytes()==proposal.read_bytes()
# Cancel immediately, then ping and check that a later call succeeds.
n=next(seq)
client.send('tools/call',dict(name='preview_frame',arguments=dict(frame=71)),n,False)
client.send('notifications/cancelled',dict(requestId=n,reason='change selection'))
assert client.rpc('ping')['result']=={}
client.call('at_frame',frame=72)
client.close()
client=Client('--range',4,46)
assert all(c['id']!='line2' and 4<=c['start']<c['end']<=46 for c in client.call('project_info')['clips'])
client.call('at_frame',frame=3,fail=True)
client.call('preview_frame',frame=46,fail=True)
client.call('draft_proposal',**payload,fail=True)
client.call('draft_proposal',intent='区间',base=a['revision'],ops=[payload['ops'][2]])
client.call('draft_proposal',intent='区间',base=a['revision'],ops=[dict(op='set',id='line1',values={'text':'OK'},t=90)],fail=True)
client.call('draft_proposal',intent='区间',base=a['revision'],ops=[dict(op='delete',id='line1')],fail=True)
client.close()
print('MCP',sent['status'],'no bridge, cancellation, scopes and previews passed',flush=True)
run('export',adopted,d/'部分采纳.mp4',16)
run('export',base,d/'原工程.mp4',16)
run('export',complete,d/'全部采纳.mp4',16)
mae={}
for name,project in [('原工程',base),('部分采纳',adopted),('全部采纳',complete)]:
    c=cv.VideoCapture(str(d/(name+'.mp4')))
    assert c.isOpened() and c.get(7)==96
    errors={}
    for n in range(96):
        ok,im=c.read();assert ok
        if n in [0,3,4,12,24,45,46,47,48,68,89,90,95]:
            result=snap(project,n,name)
            errors[n]=round(float(cv.absdiff(im,result).mean()),4)
            assert errors[n]<6
            if name!='原工程':
                pngfile=d/(name+'候选'+str(n)+'.png')
                run('review-frame',base,proposal,'all' if name=='全部采纳' else 'g1,g2,g3',n,pngfile)
                assert np.array_equal(png(pngfile),result)
    c.release()
    mae[name]=errors
# Real 1.3 lettering + template proposal and explicit anchor.
tbase=root/'sample/潮汐图志/潮汐图志.fw'
tbytes=tbase.read_bytes();old=load(tbase)
rows=old['variants'];rows[0]['主标题']='海流图册';rows[1]['主标题']='SEA MAP'
req=dict(base=old['revision'],intent='修改主标题与版本表，并为运动文字校正一个参考帧。',ops=[
    dict(op='set',id='title',values={'text':'海流图册','color':'#ffdf87'}),
    dict(op='typeKey',id='title',t=77,tilt=round(old['clips'][1]['typeTrack'][66]['tilt'],1)),
    dict(op='variants',rows=rows)])
post=d/'校正与版本.fwp'
overview=run('propose',tbase,'-',post,ops=req)
assert len(overview['groups'])==1 and len(overview['groups'][0]['items'])==2
assert overview['groups'][0]['spans']==[[11,107]]
sample=next(k for k in overview['groups'][0]['items'][0]['fields'] if k['key']=='typeTrack')
assert sample['detail']['rows'][0]['frame']==77
run('adopt',tbase,post,'all',d/'海流图册.fw')
t=load(d/'海流图册.fw')
assert t['variants']==rows
assert t['clips'][1]['typeTrack'][66]['key']
assert t['clips'][1]['typeTrack'][37]['key']
assert t['clips'][1]['cleanFrame']==old['clips'][1]['cleanFrame']==3
for n in [0,10,11,48,77,106,107,119]:
    before=snap(tbase,n,'textbefore')
    new=snap(d/'海流图册.fw',n,'textafter')
    run('review-frame',tbase,post,'all',n,d/f'textproposal{n}.png')
    assert np.array_equal(png(d/f'textproposal{n}.png'),new)
    assert bool(np.any(before!=new))==(11<=n<107)
    if n==77:
        # A large wrong rotation at this anchor can uncover a white outer stroke.
        change=cv.absdiff(before,new).max(axis=2)
        y,x=np.mgrid[0:change.shape[0],0:change.shape[1]]
        outer=(abs(y-260)<55)&(abs(x-488)>152)
        assert int(np.sum((change>105)&outer))==0
run('check',d/'海流图册.fw')
run('batch',d/'海流图册.fw','-',d/'新版本')
versions=sorted((d/'新版本').glob('*.mp4'))
assert len(versions)==3
for f in versions:
    movie=cv.VideoCapture(str(f));assert movie.isOpened() and movie.get(7)==120
    assert all(movie.read()[0] for _ in range(120));movie.release()
assert sha(tbase)==hashlib.sha256(tbytes).hexdigest()
print('TRACKED TEXT + VERSION TABLE',len(versions),'x 120 frames',flush=True)
for key in original:assert sha(base.parent/key)==original[key],key
results={'subsetCount':15,'captionDifference':delta,'imageError':mae,'proposalBytes':proposal.stat().st_size,'hashes':original,'scope':[4,46],'mcp':'passed'}
save(d/'review.json',results)
print('PASS desktop fixture, CLI, decoded frames',max(max(v.values()) for v in mae.values()),flush=True)
