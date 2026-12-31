// Rebinding is local. Rust owns discovery, containment, protected fields,
// clock projection and the actual transaction.
let copiedEdits
const reuseNames={text:'文字',font:'字体',size:'字号',bold:'字重',width:'行宽',outline:'描边',color:'颜色',shadow:'投影',align:'对齐',finish:'字形效果',backdrop:'底板',x:'水平位置',y:'垂直位置',scale:'缩放',angle:'旋转',opacity:'不透明度',grade:'调色',mix:'混音',keys:'关键帧',hidden:'可见性',fadeIn:'淡入',fadeOut:'淡出',volume:'音量',muted:'静音',brightness:'亮度',contrast:'对比',saturation:'饱和度'}
async function copyEdits(last=false,layout=false) {
  await chain
  copiedEdits=await rpc('reuseCapture',{base:p.revision,ids:tmIDs(),last,layout})
  if(layout)toast('已复制 '+copiedEdits.layout.layers.length+' 层设计。选择目标视频后使用「复用编辑」。')
  else if(!last)toast('已复制图层属性。选中目标后，从右键菜单复用。')
}
async function reuseEdits(last=false) {
  stop()
  await chain
  if(agent.busy || agent.draft)throw Error('请先处理已有的草稿')
  const ids=tmIDs(),base=p.revision,t=T
  const ctx={ids,base,t}
  if(last)await copyEdits(true)
  let source=copiedEdits?structuredClone(copiedEdits):null
  const open=modal('复用编辑',
    '<div id="rsHost"><div class="row rsBar"><button class="alt" id="rsRecut">从旧版迁移</button><button class="alt" id="rsLast">上次修改</button><button class="alt" id="rsCopy">已复制</button><button class="alt" id="rsExtract">提取所选组合</button><button class="alt" id="rsOpen">'+icon('import')+' 打开步骤</button>'+space+'<button class="alt" id="rsSave">'+icon('export')+' 保存步骤</button></div>'+
    '<div id="rsBody"><div class="row rsFilter"><select aria-label="查找范围" id="rsFind"><option value="sel">所选图层 · '+ids.length+'</option><option value="now">播放头处</option><option value="all">整个时间线</option></select>'+
    '<select id="rsScope" aria-label="编辑范围"><option value="instance">仅此实例</option><option value="pass">仅本次经过</option><option value="shared">共享内容</option></select>'+
    '<label><input id="rsStretch" type="checkbox" checked>关键帧适配时长</label></div>'+
    '<div id="rsSteps"></div><div id="rsLayout" hidden></div>'+(p.variants?.length&&!p.levels?.length?'<details id="rsVersions"><summary>将文字写入版本</summary><small>选中版本后，仅替换对应文字。已锁定或确认的译文受保护。</small><div>'+p.variants.map((v,i)=>'<label><input type="checkbox" value="'+(i+1)+'">'+esc(v.name)+'</label>').join('')+'</div></details>':'')+'</div>'+
    '<div id="rsNote" role="status"></div><div id="rsStorage" class="row"><small></small>'+space+'<button class="small" id="rsClear">清理分析缓存</button></div></div>',
    [['','取消'],['try','预览修改','primary']],true)
  const host=$('#rsHost'),apply=dlg.querySelector('[data-end="try"]')
  const steps=$('#rsSteps'),note=$('#rsNote')
  $('#rsRecut').onclick=()=>{closeModal();openRecut().catch(fail)}
  $('#rsCopy').disabled=!copiedEdits
  $('#rsLast').disabled=!state.canUndo
  if(!ids.length)$('#rsFind').value='now'
  let binder,receiver=ids
  let serialNo=0, targets=[], lastPlan=null, previous, ready=false
  const status=(s,bad=false)=>{note.textContent=s;note.classList.toggle('rsWarn',bad)}
  const storage=async(clear)=>{
    const info=await rpc('analysisStorage',{clear})
    if(host.isConnected)$('#rsStorage small').textContent='本机分析缓存  '+(info.bytes/1048576).toFixed(1)+' / '+Math.round(info.limit/1048576)+' MB  ·  会话命中 '+info.hits+' 次'
  }
  $('#rsClear').onclick=async()=>{
    const b=$('#rsClear')
    if(!b.dataset.confirm){b.dataset.confirm='yes';b.textContent='确认清理';status('已保存的字轨不受影响。未存入工程的识读结果需要重新识别。');return}
    await storage(true)
    b.disabled=true;status('已保存的工程内容不受影响')
  }
  storage(false).catch(()=>{})
  const filtered=()=>{
    if(source.layout)return source
    const recipe=structuredClone(source)
    for(const [i,s] of recipe.steps.entries()){
      const el=steps.children[i]
      s.bind[el.querySelector('select').value]=el.querySelector('.rsMatch').value
      for(const k of ['equals','screen','field'])if(k!==el.querySelector('select').value)s.bind[k]=''
      s.bind.inside=el.querySelector('.rsInner').checked
      if(s.bind.screen){s.bind.inside=false;s.bind.kind='';s.bind.track=null;s.bind.asset=''}
      if(el.querySelector('.rsText'))s.values.text=el.querySelector('.rsText').value
      for(const box of el.querySelectorAll('[data-prop]:not(:checked)')){
        const k=box.dataset.prop
        if(k in s.values)delete s.values[k]
        else s[k]={}
      }
    }
    return recipe
  }
  const select=()=>{
    if(!ready)return
    const bindings={},omit=[]
    let count=0
    for(const [i,list] of targets.entries()){
      const el=steps.children[i],picks=[...el.querySelectorAll('[data-target]:checked')].map(b=>list.targets[+b.dataset.target])
      if(!picks.length||!el.querySelector('[data-prop]:checked'))omit.push(i)
      else {bindings[i]=picks.map(j=>[j.root,j.member]);count+=picks.length}
    }
    apply.disabled=count===0
    status(count?'将试改 '+count+' 处'+(omit.length?' · 跳过 '+omit.length+' 项':'')+'。可逐项比较后采纳。':'未选中目标。可改用播放头处，或调整匹配条件。',!count)
    lastPlan={...previous,recipe:filtered(),bindings,omit}
  }
  const inspect=async()=>{
    clearTimeout(host.retry)
    if(!source||!host.isConnected)return
    lastPlan=null;ready=false
    const round=++serialNo
    const scope=$('#rsScope').value,find=$('#rsFind').value
    const versions=[...host.querySelectorAll('#rsVersions input:checked')].map(b=>+b.value)
    previous={recipe:filtered(),scope,active:find==='now',stretch:$('#rsStretch').checked,versions}
    apply.disabled=true
    try{
      if(find==='sel'&&!ids.length)throw Error('没有选中的图层。可使用播放头处查找。')
      const res=await rpc('reuseInspect',{...ctx,ids:find==='sel'?ids:[],change:previous})
      if(round!==serialNo||!host.isConnected)return
      targets=res.steps;ready=true
      for(const [i,g] of targets.entries()){
        const list=steps.children[i].querySelector('.rsTargets')
        list.innerHTML=g.targets.map((m,k)=>{
          const spans=m.spans.map(([l,r])=>l+'–'+(r-1)).join('、')+' 帧'+(m.protected?.length?' · 保留版本 '+m.protected.join('、'):'')
          return '<label><input type="checkbox" data-target="'+k+'" '+(m.selected?'checked':'')+' '+(m.issue?'disabled':'')+'><span class="cut">'+esc(m.label||kinds[m.kind]||'图层')+'</span><small>'+esc(m.issue||'轨道 '+(m.track+1)+' · '+spans)+'</small></label>'
        }).join('')+(g.issue?'<small class="rsWarn">'+esc(g.issue)+'</small>':'')
      }
      select()
    }catch(e){if(round===serialNo)status(e.message,true)}
  }
  function render(){
    ++serialNo;clearTimeout(host.retry)
    binder?.dispose();binder=null;receiver=ids;lastPlan=null
    host.classList.toggle('rsDesign',!!source?.layout)
    $('#rsBody').hidden=!source
    $('#rsLayout').hidden=!source?.layout
    $('#rsLayout').replaceChildren()
    $('#rsExtract').disabled=!ctx.ids.length
    $('#rsSave').disabled=apply.disabled=true
    if(!source){status('先在时间线右键复制属性，或打开已保存的步骤。');return}
    $('#rsSave').disabled=false
    if(source.layout){
      binder=layoutBinder({host,root:$('#rsLayout'),ctx,recipe:source,status,apply,plan:(v,r=ids)=>{lastPlan=v;receiver=r}})
      return
    }
    steps.innerHTML=source.steps.map((s,i)=>{
      const prop=Object.keys(s.values).concat(['grade','mix','keys'].filter(k=>Object.keys(s[k]).length))
      const match=s.bind.field?'field':s.bind.screen?'screen':'equals'
      return '<section><div class="row"><strong>'+esc(kinds[s.bind.kind]||'可编辑图层')+'</strong><select aria-label="匹配方式">'+option([['equals','文字等于'],['field','模板字段'],['screen','画面原字']],match)+'</select>'+
      '<input class="rsMatch" value="'+esc(s.bind[match])+'" placeholder="不限" aria-label="匹配内容"><label><input type="checkbox" class="rsInner" '+(s.bind.inside?'checked':'')+'>查找内部</label></div>'+
      (s.values.text!=null?'<textarea aria-label="替换为" rows="2" class="rsText">'+esc(s.values.text)+'</textarea>':'')+
      '<div class="rsProps">'+prop.map(k=>'<label><input type="checkbox" checked data-prop="'+esc(k)+'">'+esc(reuseNames[k]||k)+'</label>').join('')+'</div>'+
      '<div class="rsTargets"></div></section>'
    }).join('')
    inspect()
  }
  host.onchange=e=>{if(source?.layout){if(e.target.closest('#rsVersions'))binder?.reload();return}if(!e.target.matches('.rsText,.rsMatch'))return e.target.matches('[data-target],[data-prop]')?select():inspect()}
  host.oninput=e=>{if(source?.layout)return;if(e.target.matches('.rsText'))select();if(e.target.matches('.rsMatch')){++serialNo;ready=false;lastPlan=null;apply.disabled=true;clearTimeout(host.retry);host.retry=setTimeout(inspect,170)}}
  const load=async fn=>{try{const v=await fn();if(v){source=v;render()}}catch(e){status(e.message,true)}}
  $('#rsOpen').onclick=()=>load(()=>rpc('reuseLoad'))
  $('#rsSave').onclick=async()=>{try{const recipe=filtered();if(!recipe.layout){recipe.steps=recipe.steps.filter(s=>['values','mix','grade','keys'].some(k=>Object.keys(s[k]).length));if(!recipe.steps.length)throw Error('请先勾选要保存的属性')}if(await rpc('reuseSave',{recipe}))status('已保存步骤。目标会在使用时重新匹配。')}catch(e){status(e.message,true)}}
  $('#rsExtract').onclick=()=>load(async()=>{const result=await rpc('reuseCapture',{...ctx,layout:true});copiedEdits=result;$('#rsCopy').disabled=false;return result})
  $('#rsCopy').onclick=()=>{source=copiedEdits;render()}
  const recent=()=>load(()=>rpc('reuseCapture',{...ctx,last:true}))
  $('#rsLast').onclick=recent
  render()
  if(!source&&state.canUndo)recent()
  const action=await open
  binder?.dispose()
  if(action==='attach'){
    copiedEdits=source
    if(!agent.open)await agentToggle()
    agentRender();$('#aPrompt')?.focus();return
  }
  if(action!=='try'||!lastPlan)return
  const r=await backgroundTask('准备本机预览',()=>rpc('reuseTry',{...ctx,ids:receiver,change:lastPlan}))
  if(!r)return
  copiedEdits=lastPlan.recipe
  if(!agent.open)await agentToggle()
  agent.history.push({notice:'本机复用 · 没有发送画面或调用模型'})
  agent.draft=r;agent.after=true;agent.last=null
  r.preview=r.versions?.[0]?.number
  if(r.changes[0])seek(r.changes[0].t)
  agentRender();drawAll();refresh()
}// Layer relationships are inspected and projected by Rust. The UI holds
// only a short list of references, user choices and one local source frame.
function layoutBinder({host,root,ctx,recipe,status,apply,plan}){
  Object.assign(reuseNames,{crop:'画面裁剪',guard:'遮挡',asset:'所选素材',timing:'时段',plate:'原位补底',animation:'动效',groups:'字段与分组',typeset:'文字排版',paths:'蒙版路径'})
  const names={print:'画面文字',mark:'图标',inset:'画中画',decal:'贴图',shot:'镜头',subject:'主体',caption:'字幕',text:'标题',adjustment:'调整层',image:'图片',audio:'声音',video:'插镜',compound:'复合片段'}
  const items=recipe.layout.layers
  const pin={},regions={},words={},files={},skip=new Set(),cursor={}
  let data,focus=0,nonce=0,picture=0,discover=false,loading=false,busyTimer,serial=false
  let start=0,stop=0,frame=0,drag=null,scrub
  const choice=(k,n,v)=>'<option value="'+esc(String(k))+'" '+(k===v?'selected':'')+'>'+esc(n)+'</option>'
  const tag=(x)=>x.referenceOnly?'仅引用蒙版':names[x.role]||'图层'
  const interval=([a,b])=>a+'–'+(b-1)+' 帧'
  const sources=p.clips.filter(v=>['video','image'].includes(v.kind))
  const primary=ctx.ids.map(clip).filter(Boolean).map(c=>c.parent||c.binding?.video||c.id).find(k=>sources.some(s=>s.id===k))||sources.find(v=>!v.hidden&&v.start<=ctx.t&&ctx.t<end(v))?.id||sources[0]?.id
  const attached=()=>root.isConnected&&root.querySelector('.rsBoard')===board
  const label=c=>(p.assets.find(a=>a.id===c.asset)?.name||'画面')+' · '+interval([c.start,end(c)])
  root.innerHTML='<div class="row rsAim"><span>目标</span><select id="rsMovie" aria-label="目标原片">'+sources.map(c=>choice(c.id,label(c),primary)).join('')+'</select>'+
    '<select id="rsClock" aria-label="应用范围"><option value="instance">所选片段</option><option value="pass">仅本次经过</option><option value="range">指定帧段</option></select>'+
    '<button id="rsLocate" class="alt">从原片查找</button><button id="rsAttach" title="把候选交给助手，不会自动发送" class="alt">交给助手</button></div>'+
    '<div class="rsPeriod row" hidden>首帧 <input type="number" min="0" id="rsLo">末帧 <input type="number" min="0" id="rsHi"><label><input type="checkbox" id="rsFit" checked>适配展示时长</label></div>'+
    '<div class="rsSplit"><div class="rsList"></div><div class="rsWork"><div class="rsBoard"><canvas></canvas><div class="rsBoxes"></div></div>'+
    '<div class="rsSeek row"></div><div class="rsOptions"></div></div></div>'+
    '<details class="rsDetail"><summary>保留与重算</summary><div class="rsPolicy"></div>'+
    '<div class="row rsKeep">'+[['style','字体样式'],['animation','动效'],['keys','关键帧'],['grade','调色'],['mix','混音'],['plate','原位补底']].map(([k,s])=>'<label><input type="checkbox" data-keep="'+k+'">保留目标'+s+'</label>').join('')+'</div></details>'
  const movie=$('#rsMovie'),clock=$('#rsClock'),scan=$('#rsLocate'),board=root.querySelector('.rsBoard')
  const boxes=board.lastElementChild,canvas=board.firstElementChild,options=root.querySelector('.rsOptions'),list=root.querySelector('.rsList')
  const policy=root.querySelector('.rsPolicy')
  const reset=()=>{
    const c=clip(movie.value)
    start=c?.start||0;stop=c?end(c):0
    $('#rsLo').value=start;$('#rsHi').value=stop-1
    for(const bag of [cursor,pin,regions])for(const i in bag)delete bag[i]
    discover=false;data=null
  }
  reset()
  const changes=(run=false)=>{
    const anchors={...pin},omit=[...skip]
    if(run)for(const row of data.steps){
      if(row.issue||skip.has(row.n)){if(!skip.has(row.n))omit.push(row.n);delete anchors[row.n]}
      else if(row.matched) anchors[row.n]=row.matched
    }
    const versions=[...host.querySelectorAll('#rsVersions input:checked')].map(b=>+b.value)
    return {recipe,discover,words:{...words},media:{...files},regions:{...regions},anchors,omit,versions,
      scope:clock.value==='pass'?'pass':'instance',stretch:$('#rsFit').checked,
      range:clock.value==='range'?[+$('#rsLo').value,+$('#rsHi').value+1]:undefined,
      protect:[...root.querySelectorAll('[data-keep]:checked')].map(b=>b.dataset.keep)}
  }
  function ready(){
    if(!data||loading)return
    $('#rsAttach').disabled=!!data.issue
    const spec=changes(true),count=items.filter((m,i)=>!m.referenceOnly&&!spec.omit.includes(i)).length
    apply.disabled=!count||!!data.issue
    plan(apply.disabled?null:spec,[movie.value])
    const need=data.steps.filter(r=>r.issue&&!skip.has(r.n)).length
    status(data.issue||('可试改 '+count+' 层'+(need?' · '+need+' 项待确认，本次跳过':'')+(skip.size?' · 已排除 '+skip.size+' 项':'')+'。仅在本机生成可撤销草稿。'),need>0||!!data.issue)
  }
  const position=([x,y,w,h])=>{
    x+=w/2;y+=h/2
    const side=x<.37?'左':x>.63?'右':''
    const band=y<.36?'上':y>.64?'下':''
    return (side+band)||'居中'
  }
  const place=c=>position(c.rect)+' · '+interval(c.span)
  const nameOf=(m,i)=>{
    const from=m.hint||m.field||tag(m)
    const value=words[i]??m.replacement
    return value!=null&&value!==from?from+' → '+(value||'清除'):from
  }
  const closeCrop=()=>{
    drag=null;board.classList.remove('boxing')
    board.querySelector('.rsDraw')?.remove()
    const btn=$('#rsDraw')
    if(btn){btn.textContent='补框';btn.setAttribute('aria-pressed','false')}
  }
  const xy=e=>{
    const b=board.getBoundingClientRect()
    return [Math.max(0,Math.min(1,(e.clientX-b.left)/b.width)),Math.max(0,Math.min(1,(e.clientY-b.top)/b.height))]
  }
  board.onpointerdown=e=>{
    if(!board.classList.contains('boxing')||loading||e.button||board.dataset.wait==='1'||canvas.style.visibility==='hidden')return
    e.preventDefault()
    board.setPointerCapture(e.pointerId)
    const node=document.createElement('div');node.className='rsDraw';board.appendChild(node)
    drag={node,at:xy(e),id:e.pointerId}
  }
  board.onpointermove=e=>{
    if(e.pointerId!==drag?.id)return
    const [x,y]=xy(e),[a,b]=drag.at
    const r=[Math.min(x,a),Math.min(y,b),Math.abs(x-a),Math.abs(y-b)]
    drag.rect=r
    Object.assign(drag.node.style,{left:r[0]*100+'%',top:r[1]*100+'%',width:r[2]*100+'%',height:r[3]*100+'%'})
  }
  board.onpointerup=e=>{
    if(e.pointerId!==drag?.id)return
    board.onpointermove(e)
    const rect=drag.rect;closeCrop()
    if(rect[2]*canvas.width<4||rect[3]*canvas.height<4)return
    regions[focus]={t:frame,rect}
    delete pin[focus];delete cursor[focus];skip.delete(focus)
    look()
  }
  board.onpointercancel=closeCrop
  function mountSeek(t,manual){
    closeCrop()
    const ctl=root.querySelector('.rsSeek')
    const [a,b]=data.range
    t=Math.max(a,Math.min(b-1,t))
    ctl.innerHTML='<input type="range" aria-label="查看原片帧" min="'+a+'" max="'+(b-1)+'" value="'+t+'">'+
      '<output>'+t+' 帧</output>'+(manual?'<button type="button" class="small" id="rsDraw" aria-pressed="false" title="在上方原片中拖出区域，自动判断持续时间">补框</button>':'')
    const btn=$('#rsDraw')
    if(btn)btn.onclick=()=>{
      if(board.classList.contains('boxing')){closeCrop();return}
      board.classList.add('boxing')
      btn.setAttribute('aria-pressed','true');btn.textContent='取消补框'
    }
    ctl.firstElementChild.oninput=e=>{
      closeCrop();clearTimeout(scrub)
      const at=+e.target.value
      ctl.querySelector('output').textContent=at+' 帧'
      board.dataset.wait='1';++picture
      scrub=setTimeout(()=>showFrame(at),70)
    }
    showFrame(t)
  }
  async function showFrame(t){
    clearTimeout(scrub);board.dataset.wait='1'
    const seq=++picture
    const id=movie.value
    if(!id)return
    const key=id+'@'+t
    if(canvas.dataset.key!==key||canvas.style.visibility==='hidden'){
      boxes.replaceChildren()
      try{
        const im=await frameSource({id},t)
        if(!attached()||picture!==seq){im.close();return}
        canvas.width=im.width;canvas.height=im.height
        canvas.getContext('2d').drawImage(im,0,0);im.close()
        canvas.dataset.key=key
        canvas.style.visibility='visible'
      }catch(e){if(seq===picture){canvas.style.visibility='hidden';status(e.message,true)}return}
    }
    if(!attached()||!data)return
    frame=t;board.dataset.wait='0'
    const row=data.steps[focus]
    const hits=row.choices.filter(c=>c.span[0]<=t&&t<c.span[1])
    boxes.replaceChildren()
    for(const c of hits){
      const [x,y,w,h]=c.rect
      const button=document.createElement('button')
      button.className='rsBox'+(c.key===row.matched?' bound':'')+(c.key===cursor[focus]?' chosen':'')
      button.title=(c.name||tag(items[focus]))+' · '+place(c)+(c.locked?' · '+c.locked:'')
      button.setAttribute('aria-label',button.title)
      button.setAttribute('aria-pressed',String(c.key===row.matched))
      button.disabled=!!c.locked
      Object.assign(button.style,{left:x*100+'%',top:y*100+'%',width:w*100+'%',height:h*100+'%'})
      button.onclick=()=>bind(c.key)
      boxes.appendChild(button)
    }
  }
  function bind(key){
    if(loading)return
    delete regions[focus]
    if(key)pin[focus]=cursor[focus]=key
    else {delete pin[focus];delete cursor[focus]}
    skip.delete(focus);look()
  }
  function fileSelect(port,kind,file,required=false,number=''){
    const accept=a=>kind==='audio'?(a.kind==='audio'||a.audio):kind==='subject'?a.kind==='image':['mark','inset','shot','decal'].includes(kind)?['image','video'].includes(a.kind):a.kind===kind
    const entries=p.assets.filter(accept)
    return '<label class="rsValue">'+esc(names[kind]+number)+'<select data-file="'+port+'">'+
      choice('',required?'选择已导入素材':'沿用目标画面',files[port]||'')+
      entries.map(a=>choice(a.id,(file?.digest&&a.digest===file.digest?'同内容 · ':'')+a.name,files[port])).join('')+
      '</select></label>'
  }
  function reason(r,i,m){
    if(skip.has(i))return '已排除。勾选左侧图层可重新匹配。'
    if(r.issue)return r.issue
    if(m.referenceOnly)return '只借用这层的蒙版，保留原有图层'
    if(r.kept.length)return '保留手调 · '+r.kept.map(k=>reuseNames[k]||k).join('、')
    if(m.plate&&!root.querySelector('[data-keep="plate"]').checked){
      if(files[i])return '换上所选图片，原位用这段视频补底'
      return {copy:'复制主体',lift:'切出主体并补底',remove:'移除主体并补底',replace:'替换主体并补底'}[m.plate.mode]||'使用新片的底图'
    }
    if(regions[i])return '已按补框位置确定时段，请核对首尾帧'
    if(r.rebuild)return '将根据这段视频重新计算位置或补底'
    if(r.existing)return r.matched?'保留这段视频里的位置和运动':'更新已放置的图层，保留手动修改'
    return r.matched?'点选画面中的框可换位置':'保留设计和层级，按目标时长放置'
  }
  function inspectRow(){
    const i=focus,m=items[i],r=data.steps[i],hits=r.choices
    const cand=hits.find(c=>c.key===cursor[i])||hits.find(c=>c.key===r.matched)||hits[0]
    const at=cand?.t??Math.floor((r.span[0]+r.span[1]-1)/2)
    const title=cand?.name||m.hint||tag(m)
    options.innerHTML='<div class="row"><strong class="cut">'+esc(title)+'</strong>'+space+'<small>'+esc(cand?place(cand):interval(r.span))+'</small></div>'+
        (hits.length?'<div class="row rsPick"><select aria-label="对应位置" id="rsHits">'+hits.map((c,j)=>choice(c.key,place(c)+' · '+(c.name||tag(m))+(c.locked?' · 保护':''),cand?.key)).join('')+
          '</select><button id="rsBind" class="alt" '+(cand.locked?'disabled':'')+'>选定此处</button>'+(pin[i]||regions[i]?'<button class="small" id="rsUnpin">自动</button>':'')+'</div>':'')+
        (['text','caption','print'].includes(m.role)?'<label class="rsValue">改为<input id="rsValue" placeholder="保留目标原字" value="'+esc(words[i]??m.replacement??'')+'"></label>':'')+
        (m.file||m.plate||['inset','mark','shot','decal'].includes(m.role)?fileSelect(i,m.role,m.file,!r.existing&&['video','image','audio'].includes(m.role)):'')+
        (!r.existing?r.files.map((f,n)=>fileSelect(f.port,f.kind,f.file,true,' '+(n+1))).join(''):'')+
        (r.titles?.length?'<details class="rsNest"><summary>内部文字 · '+r.titles.length+' 处'+(r.shared?' · 修改时会分离此实例':'')+'</summary>'+r.titles.map((field,n)=>'<label class="rsValue">第 '+(n+1)+' 处<input data-child="'+field.port+'" value="'+esc(words[field.port]??field.text??'')+'"></label>').join('')+'</details>':'')+
        '<small class="'+(r.issue?'rsWarn':'')+'">'+esc(reason(r,i,m))+'</small>'
    if($('#rsHits')){
      $('#rsHits').onchange=e=>{
        const v=hits.find(x=>x.key===e.target.value)
        if(v&&!v.locked)bind(v.key)
        else {cursor[i]=e.target.value;inspectRow();status('此处已受保护，只能查看，仍保留原来的对应位置。',true)}
      }
      $('#rsBind').onclick=()=>bind(cand.key)
      if($('#rsUnpin'))$('#rsUnpin').onclick=()=>bind('')
    }
    if($('#rsValue')){
      $('#rsValue').oninput=e=>{words[i]=e.target.value;const el=list.querySelector('.rsItem.on .cut');if(el)el.textContent=el.title=nameOf(m,i);ready()}
      $('#rsValue').onchange=()=>{if(r.issue||!cand?.name)look()}
    }
    for(const box of options.querySelectorAll('[data-child]'))box.oninput=()=>{words[box.dataset.child]=box.value;ready()}
    for(const box of options.querySelectorAll('[data-file]'))box.onchange=()=>{
      if(box.value)files[box.dataset.file]=box.value;else delete files[box.dataset.file];look()
    }
    mountSeek(at,['print','inset','mark'].includes(m.role))
  }
  function draw(){
    const top=list.scrollTop
    list.innerHTML=data.steps.map((r,i)=>{
      const m=items[i],state=skip.has(i)?'排除':r.issue?'待确认':r.fixed?'已绑定':r.matched?'匹配':r.existing?'更新':'新增'
      const hit=r.choices.find(c=>c.key===r.matched)||r.choices[0]
      const title=esc(nameOf(m,i)), where=esc(hit?place(hit):interval(r.span))
      return '<div class="rsItem'+(i===focus?' on':'')+'"><input aria-label="包含 '+title+' '+where+'" type="checkbox" data-take="'+i+'" '+(skip.has(i)?'':'checked')+'>'+
        '<button aria-pressed="'+(focus===i)+'" data-item="'+i+'"><span class="cut" title="'+title+'">'+title+'</span><small>'+where+'</small><small class="'+(r.issue?'rsWarn':'')+'">'+esc(tag(m)+' · '+state)+'</small></button></div>'
    }).join('')
    list.scrollTop=top
    for(const b of list.querySelectorAll('[data-item]'))b.onclick=()=>{focus=+b.dataset.item;draw()}
    for(const b of list.querySelectorAll('[data-take]'))b.onchange=()=>{const i=+b.dataset.take;b.checked?skip.delete(i):skip.add(i);look()}
    policy.textContent=['位置、原字和遮挡以这段视频为准。补底会重新计算，图片和插镜从当前工程选择。',...data.notes].join(' ')
    inspectRow();ready()
  }
  async function look(){
    if(!attached()||serial)return
    closeCrop();clearTimeout(scrub);++picture
    const n=++nonce
    apply.disabled=true;plan(null)
    $('#rsAttach').disabled=true
    if(!movie.value){status('请先添加目标视频或图片，当前组合仍可保存。',true);return}
    const ids=[movie.value,...ctx.ids.filter(k=>clip(k)?.parent===movie.value)]
    loading=true
    try{
      if(discover||Object.keys(regions).length){
        serial=true;movie.disabled=clock.disabled=true;root.querySelector('.rsPeriod').inert=true;scan.textContent='停止查找'
        root.querySelector('.rsSplit').inert=true
        busyTimer=setInterval(async()=>{try{
          const [f,s]=await rpc('status')
          if(attached()&&n===nonce&&loading)status((s||'匹配图层')+' · '+Math.round(f*100)+'%')
        }catch{}},350)
      }
      status('正在匹配图层…')
      const next=await rpc('reuseInspect',{...ctx,ids,change:changes()})
      if(!attached()||n!==nonce)return
      data=next;loading=false;draw()
    }catch(e){
      if(n!==nonce||!attached())return
      status(e.message,true);data=null;discover=false
      list.replaceChildren();options.replaceChildren();boxes.replaceChildren()
      if(Object.keys(pin).length||Object.keys(regions).length){
        const b=document.createElement('button');b.textContent='重新自动匹配'
        b.onclick=()=>{reset();look()};options.appendChild(b)
      }
    }finally{
      if(n===nonce){movie.disabled=clock.disabled=false;root.querySelector('.rsPeriod').inert=false;clearInterval(busyTimer);serial=loading=false
        root.querySelector('.rsSplit').inert=false;scan.textContent=discover?'重新查找':'从原片查找'
      }
    }
  }
  $('#rsAttach').onclick=()=>{
    if(!data||loading)return
    agent.layout={id:movie.value,t:ctx.t,base:ctx.base,change:changes()}
    closeModal('attach')
  }
  scan.onclick=()=>{if(serial){rpc('cancel').catch(fail);return}discover=true;look()}
  movie.onchange=()=>{reset();look()}
  clock.onchange=()=>{root.querySelector('.rsPeriod').hidden=clock.value!=='range';reset();look()}
  for(const c of root.querySelectorAll('.rsPeriod input'))c.onchange=()=>{for(const bag of [pin,regions])for(const i in bag)delete bag[i];look()}
  root.onchange=e=>{if(e.target.matches('[data-keep]'))e.target.dataset.keep==='plate'?look():ready()}
  look()
  return {reload:look,dispose(){++nonce;clearTimeout(scrub);clearInterval(busyTimer);if(serial)rpc('cancel').catch(()=>{});++picture}}
}
