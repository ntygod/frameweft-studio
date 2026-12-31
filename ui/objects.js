// The project snapshot already carries confirmed identity, kind and source visits.
// Keep only panel state here. Undo, reload and nested timelines all use the engine.
const objectDesk = { epoch:null, key:'', marked:new Set(), query:'', filter:'all', page:0, focused:'', scope:'appearance', pairTicket:0 }
const objectKey = () => JSON.stringify([state.epoch, p.levels?.map(x=>x.content)])
const objectGroup = c => c.objectId || c.id
const objectFamily = c => c.objectKind || c.kind
const isObject = c => c.len > 0 && !['audio','adjustment'].includes(c.kind)
const objectCategory = c => {
  const fam = objectFamily(c)
  if (fam === 'text') return 'text'
  if (['graphic', 'inset'].includes(fam) || c.plane?.decal) return 'graphic'
  if (c.kind === 'cutout' || c.mask === 'subject') return 'subject'
  return 'video'
}
function objectDisplay(c) {
  const raw = objectLabel(c)
  if (c.kind === 'cutout' && !c.slot?.label && !raw.startsWith('主体')) return '主体 · ' + raw
  if ((objectFamily(c) === 'graphic' || objectFamily(c) === 'inset') && !c.slot?.label && c.asset && raw === asset(c.asset)?.name) {
    return '图形 · ' + raw
  }
  return raw
}
function objectMembers(c,scope) {
  if(!c)return []
  if(scope==='appearance')return [c]
  return p.clips.filter(q=>scope==='object' ? objectGroup(q)===objectGroup(c) :
    c.param && c.param===q.param && objectFamily(q)===objectFamily(c))
}
const objectLabel = c => (c.slot?.label || name(c) || c.kind)
function objectVisits(c) {
  return c.observations ?? c.visits ?? [[c.start,end(c)]]
}
function objectRange(c) {
  const spans=objectVisits(c)
  if(!spans.length)return '暂无有效帧'
  return qcRange(spans[0][0],spans.at(-1)[1])+(spans.length>1?' · '+spans.length+' 段':'')
}
function objectReveal(){
  $('#obList .obRow[aria-current=true]')?.scrollIntoView({block:'nearest'})
}
const objectResize=new ResizeObserver(objectReveal)
function objectOpen() {
  document.body.classList.remove('focus','hideBin')
  tab='objects'
  desk.key=''
  library()
}
function objectLoad(el) {
  const d=objectDesk, epoch=objectKey()
  if(d.epoch!==epoch){
    d.query=''
    d.filter='all'
    d.page=0
    d.focused=''
    d.epoch=epoch
  }
  d.marked.clear()
  d.scope='appearance'
  d.key=p.revision
  d.rows=p.clips.filter(isObject).sort((a,b)=>a.start-b.start || b.track-a.track)
  const filters = [['all','全部'],['text','文字'],['graphic','图形'],['subject','主体'],['video','视频']]
  el.innerHTML='<div id="objectPanel"><div class="obHead">'+
    '<input class="binSearch" id="obSearch" type="search" placeholder="查找对象、文字或字段" aria-label="查找对象、文字或字段">'+
    '<div class="obFilters" id="obFilters">'+filters.map(([k,n])=>'<button class="small" data-cat="'+k+'" aria-pressed="'+(d.filter===k)+'">'+n+'</button>').join('')+'</div>'+
    '<div class="row"><button class="small alt" id="obLink">关联</button><button class="small alt" id="obUnlink">拆开</button>'+
    space+'<button class="small" id="obClear">清空</button></div>'+
    '<button class="small alt wide" id="obPair" hidden></button></div>'+
    '<div id="obList" class="scroll"></div><div id="obFoot"></div></div>'
  $('#obSearch').value=d.query
  $('#obSearch').oninput=e=>{d.query=e.target.value;d.page=0;objectRows()}
  $('#obFilters').onclick=e=>{
    const b=e.target.closest('[data-cat]')
    if(!b)return
    d.filter=b.dataset.cat
    d.page=0
    for(const x of $$('#obFilters [data-cat]'))x.setAttribute('aria-pressed',x.dataset.cat===d.filter)
    objectRows()
  }
  $('#obList').onchange=e=>{
    const input=e.target
    if(!input.matches('[data-confirm]'))return
    const key=input.dataset.confirm
    if(input.checked)d.marked.add(key)
    else d.marked.delete(key)
    objectButtons()
  }
  $('#obList').onclick=e=>{
    const b=e.target.closest('button')
    if(!b)return
    if(b.dataset.page){d.page+=Number(b.dataset.page);objectRows();return}
    const c=clip(b.dataset.locate)
    if(!c)return
    select(c.id)
    const [a,z]=objectVisits(c)[0] ?? [c.start,end(c)]
    seek(a+Math.floor((z-a-1)/2))
  }
  $('#obList').onpointerover=e=>{
    const row=e.target.closest('.obRow')
    const id=row?.querySelector('[data-locate]')?.dataset.locate
    for(const n of $$('#sheet .clip.obHover'))n.classList.remove('obHover')
    if(id)$('#sheet .clip[data-id="'+CSS.escape(id)+'"]')?.classList.add('obHover')
  }
  $('#obList').onpointerleave=()=>{
    for(const n of $$('#sheet .clip.obHover'))n.classList.remove('obHover')
  }
  $('#obLink').onclick=()=>objectLink(false).catch(fail)
  $('#obUnlink').onclick=()=>objectLink(true).catch(fail)
  $('#obClear').onclick=()=>{d.marked.clear();objectRows(false)}
  objectRows()
  objectFocus(true)
  objectResize.disconnect()
  objectResize.observe($('#obList'))
}
function objectButtons(){
  const {marked,counts}=objectDesk, rows=[...marked].map(clip)
  const distinct=new Set(rows.map(objectGroup)).size
  $('#obLink').disabled=distinct<2 || new Set(rows.map(objectFamily)).size!==1
  $('#obLink').title=distinct===1 && rows.length>1 ? '所选位置已属于同一对象' : '勾选同类画面层后确认关联'
  $('#obLink').textContent=rows.length?'关联 '+rows.length+' 处':'关联'
  $('#obUnlink').disabled=!rows.some(c=>counts.get(objectGroup(c))>1)
  $('#obClear').disabled=!rows.length
  const pair=$('#obPair'),link=$('#obLink'),base=objectDesk.key,ids=[...marked]
  const ticket=++objectDesk.pairTicket
  pair.hidden=true
  if(rows.length!==2 || link.disabled)return
  link.disabled=true
  rpc('objectPair',{base,ids}).then(result=>{
    if(ticket!==objectDesk.pairTicket || !pair.isConnected || base!==p.revision)return
    link.disabled=result.excluded
    if(result.excluded)link.title='已排除这两个位置，不能关联'
    pair.hidden=false
    pair.textContent=result.excluded?'已排除这两处 · 取消排除':'不是同一对象 · 排除关联'
    pair.classList.toggle('on',result.excluded)
    pair.onclick=()=>objectExclusion(base,ids,!result.excluded).catch(fail)
  }).catch(e=>{if(ticket===objectDesk.pairTicket && pair.isConnected)fail(e)})
}
async function objectExclusion(base,ids,excluded){
  const names=ids.map(id=>objectLabel(clip(id))+'　'+objectRange(clip(id))).join(' / ')
  const msg=excluded?'排除后不能关联，后续切分的位置也会保留此决定。':
    '取消这条排除关系，包括已切分的位置。它们仍各自独立。'
  const res=await modal(excluded?'排除这两个位置的关联':'解除这条排除关系',
    note(names)+note(msg+' 画面及模板字段保持不变。'),
    [['','返回'],['ok',excluded?'确认排除':'解除排除','primary']])
  if(!res)return
  if(p.revision!==base || objectDesk.epoch!==objectKey())throw Error('工程已更新，请重新确认')
  await serial(async()=>accept(await rpc('edit',{base,ops:[{op:'setObjectExclusion',ids,excluded,base}]}),{keep:true}))
  toast(excluded?'已排除这两个位置的关联':'已解除排除，仍需单独确认关联')
}
function objectRows(reset=true){
  const d=objectDesk, host=$('#obList')
  if(!host)return
  const q=d.query.trim().toLowerCase(), counts=new Map()
  for(const c of d.rows)counts.set(objectGroup(c),(counts.get(objectGroup(c))||0)+1)
  d.counts=counts
  const rows=d.rows.filter(c=>(d.filter==='all'||objectCategory(c)===d.filter)&&(!q||[objectLabel(c),objectDisplay(c),c.text,c.param,c.original].some(t=>t?.toLowerCase().includes(q))))
  const total=Math.ceil(rows.length/60)
  d.page=clamp(d.page,0,Math.max(0,total-1))
  const y=host.scrollTop
  const pageRows=rows.slice(d.page*60,d.page*60+60)
  host.innerHTML=pageRows.map(c=>{
    const n=counts.get(objectGroup(c))
    const cat=objectCategory(c)
    const thumb=cat==='text'
      ? '<span class="obThumb obTextThumb" style="--tc:'+esc(c.color||'#e8e9ec')+'">Aa</span>'
      : '<span class="obThumb obMediaThumb" data-thumb-clip="'+esc(c.id)+'">'+icon(['graphic','inset'].includes(objectFamily(c))?'image':kindIcon(c.kind))+'</span>'
    const fieldBadge=c.param?'<span class="obField" title="模板字段 · '+esc(c.param)+'">字段: '+esc(c.param)+'</span>':''
    return '<div class="obRow" aria-current="'+(sel===c.id)+'">'+
      '<input type="checkbox" data-confirm="'+esc(c.id)+'" aria-label="选择 '+esc(objectLabel(c)+' '+objectRange(c))+'" '+(d.marked.has(c.id)?'checked':'')+'>'+
      '<button data-locate="'+esc(c.id)+'" title="'+esc([objectDisplay(c),c.param?'字段 '+c.param:'',objectRange(c)].filter(Boolean).join(' · '))+'">'+
      thumb+
      '<span class="obMeta"><span class="cut obName">'+esc(objectDisplay(c))+'</span>'+
      '<small class="cut">'+objectRange(c)+(c.hidden?' · 隐藏':'')+fieldBadge+'</small></span></button>'+
      (n>1?'<b title="同一对象，共 '+n+' 处">×'+n+'</b>':'')+'</div>'
  }).join('') || '<p>'+esc(q||d.filter!=='all'?'没有符合条件的对象':'导入媒体或创建图层后，可在这里逐处关联。')+'</p>'
  for(const thumb of host.querySelectorAll('[data-thumb-clip]')){
    const c=clip(thumb.dataset.thumbClip)
    const aid=c?.plane?.decal||c?.slot?.replacement||c?.asset||(c?.parent?clip(c.parent)?.asset:'')
    const a=aid?asset(aid):null
    if(a && !state.missing.includes(a.id) && a.kind!=='audio'){
      const sf=a.kind==='image'?0:Math.max(0,tmFrame(c,c.start+Math.floor(c.len/2)))
      queueTile(thumb,a,sf)
    }
  }
  nextTile()
  if(total>1)host.insertAdjacentHTML('beforeend','<div class="between"><button class="small" data-page="-1" '+(!d.page?'disabled':'')+'>上一页</button><small>'+(d.page+1)+' / '+total+'</small><button class="small" data-page="1" '+(d.page+1>=total?'disabled':'')+'>下一页</button></div>')
  host.scrollTop=reset?0:y
  objectButtons()
}
async function objectLink(unlink) {
  const d=objectDesk, base=p.revision
  if(d.key!==base)return toast('正在更新对象，请重新选择')
  const ids=[...d.marked].filter(id=>!unlink || d.counts.get(objectGroup(clip(id)))>1)
  const rows=ids.map(clip)
  if(!ids.length || rows.some(c=>!c))return
  if(!unlink){
    const groups=new Set(rows.map(objectGroup))
    const missing=d.rows.filter(c=>groups.has(objectGroup(c)) && !d.marked.has(c.id))
    if(missing.length){
      await modal('请选全已关联的位置',note('扩展已有对象需要勾选所有成员。还缺 '+missing.length+' 处，若要单独使用所选位置，请先拆开。')+
        '<div class="obConfirm">'+missing.map(c=>'<div><span class="cut">'+esc(objectLabel(c))+'</span><time>'+objectRange(c)+'</time></div>').join('')+'</div>')
      return
    }
  }
  const op=unlink?'unlinkObject':'linkObject', title=unlink?'拆开所选出现位置':'确认为同一对象'
  const msg='修改会保存在工程中，可以撤销。'
  const result=await modal(title,note(msg+' 不改变画面和模板字段。')+
    '<div class="obConfirm">'+rows.map(c=>'<div><span class="cut">'+esc(objectLabel(c))+'</span><time>'+objectRange(c)+'</time></div>').join('')+'</div>',
    [['','取消'],['ok',unlink?'拆开':'确认关联','primary']])
  if(!result)return
  if(base!==p.revision||d.epoch!==objectKey())throw Error('工程已更新，请重新确认')
  await serial(async()=>accept(await rpc('edit',{base,ops:[{op,ids}]}),{keep:true}))
  toast(unlink?'已拆开所选位置':'已关联 '+ids.length+' 处')
}
function objectFocus(force=false){
  const d=objectDesk, footer=$('#obFoot'), c=current()
  if(!footer||d.key!==p.revision||!force&&d.focused===sel)return
  if(d.focused!==sel)d.scope='appearance'
  if(c && !d.query && isObject(c)){
    const index=d.rows.findIndex(row=>row.id===c.id)
    if(index>=0 && Math.floor(index/60)!==d.page){
      d.page=Math.floor(index/60)
      objectRows()
    }
  }
  d.focused=sel
  for(const node of $$('#obList [data-locate]'))node.parentElement.setAttribute('aria-current',node.dataset.locate===sel)
  if(!c || !isObject(c)){footer.innerHTML='<small>点一行定位，勾选后关联。</small>';return}
  const n=objectMembers(c,'object').length, f=objectMembers(c,'field').length
  const edit=['text','graphic','inset'].includes(objectFamily(c))
  footer.innerHTML='<div class="between"><b class="cut">'+esc(objectLabel(c))+'</b>'+
    '<button class="small" id="obFirst">首帧</button><button class="small" id="obLast">末帧</button></div>'+
    '<div class="row obRepair"><button id="obCompare" class="small alt">原片</button>'+
      (['patch','cutout'].includes(c.kind)?'<button id="obFix" class="small alt">修正此处</button>':'')+
      '<span id="obRisk"></span></div>'+
    (edit?'<div class="row"><select aria-label="修改范围" id="obScope">'+option(
      [['appearance','本次出现'],...(objectFamily(c)==='text'?[['visit','一次经过'],['range','指定时段']]:[]),['object','同一对象 · '+n+' 处'],...(f?[['field','同字段 · '+f+' 处']]:[])],d.scope)+
      '</select><button class="small on" id="obChange">试改…</button></div>':'')
  objectReveal()
  if($('#obScope')){
    $('#obScope').onchange=e=>d.scope=e.target.value
    $('#obChange').onclick=()=>objectChange(c,$('#obScope').value).catch(fail)
  }
  const spans=objectVisits(c)
  $('#obFirst').disabled=$('#obLast').disabled=!spans.length
  if($('#obChange'))$('#obChange').disabled=!spans.length
  $('#obFirst').onclick=()=>seek(spans[0][0])
  $('#obLast').onclick=()=>seek(spans.at(-1)[1]-1)
  $('#obCompare').onclick=async e=>{const button=e.currentTarget;await action('compare');button.setAttribute('aria-pressed',original)}
  if($('#obFix'))$('#obFix').onclick=()=>{
    if(!active(c))seek(spans[0]?.[0] ?? c.start)
    if(original)action('compare')
    return action(c.plane?'planeKey':c.rig?'reselect':'region')
  }
  const risk=$('#obRisk')
  let index=-1
  const load=async(offset=0)=>{
    const r=await rpc('objectRisks',{id:c.id,offset})
    if(!risk.isConnected||r.base!==p.revision||!r.total)return
    const update=()=>{
      const x=r.items[(index+1)%r.items.length]
      risk.innerHTML='<button class="small" title="'+esc(x.label+' · '+qcRange(...x.range))+'">'+
        (x.code==='track_gap'?'漏跟':x.code==='track_weak'?'弱跟踪':x.code.startsWith('plate_')?'补底':'待查')+' · 帧 '+x.range[0]+'</button>'
      risk.firstElementChild.onclick=()=>{
        seek(x.range[0])
        if(++index+1<r.items.length)update()
        else {index=-1;load(offset+r.items.length>=r.total?0:offset+r.items.length).catch(fail)}
      }
    }
    update()
  }
  if(c.rig||c.typeTrack||c.plane||c.slot)load().catch(fail)
}

function spanDescription(visit) {
  const direction=visit.direction===0?'定格':visit.direction<0?'倒放':'正放'
  return direction+' · '+workflowFrame(visit.range)+' 帧'
}
async function editTextSpan(c,mode,remembered=null) {
  const base=p.revision
  const {base:revision,coverage}=await rpc('objectVisits',{id:c.id})
  if(base!==revision||base!==p.revision)return toast('工程已变化，请重新选择')
  const visits=coverage.visits
  if(!visits.length)return toast('这段文字没有有效观测')
  const at=visits.findIndex(v=>v.range[0]<=T&&T<v.range[1])
  const index=remembered?.index ?? Math.max(0,at)
  const initial=remembered?.range || visits[index].range
  const field=(id,x)=>'<input id="'+id+'" type="number" step="1" min="'+c.start+'" max="'+(end(c)-1)+'" value="'+x+'">'
  const single=mode==='visit'
  const prompt=modal(single?'只改一次经过':'只改选中时段',
    '<label>时间线经过<select id="obVisit">'+option(visits.map((v,i)=>[String(i),'第 '+(i+1)+' 次 · '+spanDescription(v)]),String(index))+'</select></label>'+
    '<small id="obSource"></small>'+
    (single?'':'<div class="pair"><label>首帧'+field('obFrom',initial[0])+'</label><label>末帧（含）'+field('obTo',initial[1]-1)+'</label></div>')+
    '<label>替换为<textarea rows="2" id="obValue">'+esc(remembered?.text??c.text)+'</textarea></label>'+
    '<small id="obExtent" role="status"></small>'+
    '<small>将按边界拆开当前文字层。其他经过保留原字。同一对象的各段仍可一起修改。</small>',
    [['','取消'],['review','生成核对提案','alt'],['try','预览修改','primary']])
  const review=dlg.querySelector('[data-end=review]')
  const visit=$('#obVisit'), from=$('#obFrom'), to=$('#obTo'), value=$('#obValue')
  const go=dlg.querySelector('[data-end=try]')
  const get=()=>visits[+visit.value]
  const span=()=>single ? get().range : [from.valueAsNumber,to.valueAsNumber+1]
  const update=()=>{
    const item=get(), [a,b]=span()
    $('#obSource').textContent='本次经过的源时间 '+item.firstSource+' → '+item.lastSource+' 帧'+
      (at<0 && !remembered ? ' · 播放头不在有效经过中，请选择':'')
    const valid=Number.isInteger(a)&&Number.isInteger(b)&&a>=c.start&&b<=end(c)&&a<b
    const gaps=coverage.gaps.some(([x,y])=>x<b&&y>a)
    const count=visits.filter(({range:[x,y]})=>x<b&&y>a).length
    go.disabled=!valid || !count || value.value===c.text
    review.disabled=go.disabled || !!agent.draft || agent.busy
    review.title=agent.draft||agent.busy?'请先处理当前助手草稿':'核对修改和保留范围，可保存清单与提案'
    $('#obExtent').textContent=!valid?'请在当前图层的范围内填写首末帧':!count?'该区间没有有效观测':
      '选中 '+workflowFrame([a,b])+' 帧 · '+count+' 次经过'+(gaps?' · 有观测缺口，请检查':'')
  }
  visit.onchange=()=>{
    if(!single){from.value=get().range[0];to.value=get().range[1]-1}
    update()
  }
  if(!single)from.oninput=to.oninput=update
  value.oninput=update
  update()
  value.select()
  const action=await prompt
  if(!action)return
  if(p.revision!==base)throw Error('工程已更新，请重新选择时段')
  const range=span(), [a,b]=range, text=value.value
  const pivot=a<=T&&T<b?T:Math.floor((a+b-1)/2)
  if(action==='review'){
    const scope=a===c.start && b===end(c)?'appearance':'segment'
    const target={id:c.id,scope,range,before:{text:c.text},values:{text}}
    const intent='只改第 '+workflowFrame(range)+' 帧的文字，保留其余时段'
    // A long timeline should not prevent checking an entire short appearance.
    const checkRange = dur()>512 && c.len<=512 ? [c.start,end(c)] : undefined
    return workflowRun(taskFor({base,intent,targets:[target],checks:[{frame:pivot}],scope:checkRange}))
  }
  const cmd={base,op:'setTextSpan',id:c.id,text,...(single?{visit:pivot}:{range})}
  const points=[{label:single?spanDescription(get()):'选中时段',start:a,end:b,at:pivot}]
  if(a>0)points.push({label:'前一帧 · 保留',at:a-1,start:a-1,end:a})
  if(b<dur())points.push({label:'后一帧 · 保留',at:b,start:b,end:b+1})
  const trial=await rpc('trialEdit',{base,ops:[cmd]})
  const result=await trialReview('局部改字 · '+workflowFrame(range)+' 帧',base,[],points,true,trial)
  if(result==='back')return editTextSpan(c,mode,{index:+visit.value,range,text})
  if(result){select(trial.id);seek(pivot)}
}

async function objectChange(c,scope){
  if(scope==='visit'||scope==='range')return editTextSpan(c,scope)
  const rows=objectMembers(c,scope).sort((a,b)=>a.start-b.start)
  const text=objectFamily(c)==='text'
  if(!rows.length||rows.some(q=>objectFamily(q)!==objectFamily(c)))return toast('请先核对要修改的对象类型')
  const base=p.revision, label={appearance:'本次出现',object:'同一对象',field:'同模板字段'}[scope]
  const decal=rows.find(q=>q.plane?.decal)
  const assets=text?[]:decal?slotAssets(decal):[['','保留原片'],...slotAssets(c)]
  const prompt=modal('试改 · '+label+' · '+rows.length+' 处',
    '<label>'+(text?'替换为<textarea rows="2" id="obValue">'+esc(c.text)+'</textarea>':
    '替换素材<select id="obValue">'+option(assets,c.plane?.decal || c.slot?.replacement || '')+'</select>')+
    '</label>'+(rows.length>1?'<small id="obCount"></small>':'')+
    '<div class="obConfirm">'+rows.map((q,i)=>'<div><label class="obInclude">'+
      (rows.length>1?'<input type="checkbox" data-include="'+i+'" checked>':'')+
      '<span class="cut">'+esc(objectLabel(q))+'</span></label><time>'+objectRange(q)+'</time></div>').join('')+
    '</div>',[['','取消'],['try',text?'核对所选文字':'预览修改','primary']])
  const value=$('#obValue'), boxes=[...dlg.querySelectorAll('[data-include]')]
  const included=(_,i)=>!boxes.length||boxes[i].checked
  if(boxes.length){
    const update=()=>{
      const n=rows.filter(included).length
      $('#obCount').textContent='本次修改 '+n+' 处 · 排除 '+(rows.length-n)+' 处，保留关联'
      dlg.querySelector('[data-end=try]').disabled=!n
    }
    boxes.forEach(b=>b.onchange=update)
    update()
  }
  if(text)value.select()
  if(!await prompt)return
  if(base!==p.revision)throw Error('工程有变化，请重新选择')
  const selected=rows.filter(included)
  if(text){
    if(agent.draft||agent.busy)return toast('请先完成当前助手草稿')
    const targets=selected.map(q=>({id:q.id,before:{text:q.text},values:{text:value.value}}))
    const task=taskFor({base,intent:label+' · 修改勾选的 '+targets.length+' 处文字，保留未勾选位置',targets})
    task.requirements.exclude=rows.filter((_,i)=>!included(null,i)).map(q=>q.id)
    return workflowRun(task)
  }
  const ops=selected.map(q=>q.plane?.decal ? {op:'planeOptions',id:q.id,decal:value.value}
      : {op:'bind',id:q.id,replacement:value.value})
  const points=selected.flatMap(q=>objectVisits(q).map(([a,b])=>({
    id:q.id,at:Math.floor((a+b-1)/2),label:objectLabel(q),start:a,end:b
  }))).sort((a,b)=>a.start-b.start)
  const accepted=await trialReview(label+' · '+selected.length+' 处',base,ops,points)
  if(accepted)select(selected[0].id)
}

// Scoped and grouped changes use the same native trial slot as text repair.
// Scrubbing is coalesced; no edit is committed until a draft frame is visible.
async function trialReview(title,base,ops,points,adjust=false,prepared=null,gesture=null){
  if(job||!points.length)return
  stop()
  await chain
  if(p.revision!==base)throw Error('工程已更新，请重新核对')
  const trial=prepared || await rpc('trialEdit',{base,ops})
  const checks=trial.checks||[]
  let nextCheck=0
  const prompt=modal(title,
    '<section id="obReview"><div class="obStage"><canvas></canvas></div>'+
    '<div class="row"><button class="small alt" id="obBefore" aria-pressed="false">修改前</button>'+
    '<input type="range" id="obSeek" min="0" max="'+(dur()-1)+'" aria-label="预览帧"><time></time></div>'+
    '<div id="obStops"></div>'+(checks.length?'<button id="obWarning" class="small alt"></button>':'')+
    '<div class="canvasProof" hidden></div><small role="status"></small></section>',[['','取消'],...(adjust?[['back','返回调整','alt']]:[]),['apply','应用预览','primary']],true)
  const root=$('#obReview'), canvas=root.querySelector('canvas'), go=dlg.querySelector('[data-end=apply]')
  go.insertAdjacentHTML('beforebegin', '<button type="button" id="obBlocker" class="repBlocker" hidden></button>')
  const blocker=$('#obBlocker')
  const syncApply=()=>{
    go.disabled=!seen || rendering || !reviewedCanvas(trial)
    const needReview=!!trial.verify && trial.proof?.status==='review' && !trial.acknowledge
    const msg=!go.disabled?'':!seen?'请先查看预览结果':trial.verify&&!trial.proof?'正在核对相邻帧…':
      trial.proof?.status==='blocked'?'存在阻断项，请查看上方提示':needReview?'需先勾选上方「复核确认」方可应用':''
    blocker.hidden=!msg
    blocker.textContent=msg
    blocker.classList.toggle('actionable',needReview)
  }
  blocker.onclick=()=>{
    const box=root.querySelector('.canvasProof input[type=checkbox]')
    if(box){box.scrollIntoView({behavior:'smooth',block:'center'});box.focus()}
  }
  const status=root.querySelector('[role=status]'), slider=$('#obSeek')
  let frame=points[0].at, before=false, ticket=0, rendering=false, seen=false, closed=false
  async function show(t){
    frame=clamp(t,0,dur()-1)
    slider.value=frame
    root.querySelector('time').textContent=frame+' 帧'
    $('#obBefore').setAttribute('aria-pressed',before)
    for(const b of root.querySelectorAll('[data-stop]')){
      const q=points[b.dataset.stop]
      b.classList.toggle('on',q.start<=frame&&frame<q.end)
    }
    go.disabled=true
    ++ticket
    if(rendering)return
    rendering=true
    let current, painted
    do {
      current=ticket
      try {
        const im=await previewBitmap('appearanceFrame',{...trial,t:frame,before},1160)
        if(!closed&&current===ticket&&root.isConnected){
          canvas.width=im.width
          canvas.height=im.height
          canvas.getContext('2d').drawImage(im,0,0)
          canvas.dataset.frame=frame
          canvas.dataset.view=before?'before':'after'
          seen ||= !before
          if(!before)markGesture(gesture,'paint')
          painted=current
          status.textContent=before?'修改前 · 原工程':'修改后 · 核对相邻帧和未选位置'
        }
        im.close()
      }catch(e){if(current===ticket)status.textContent=e.message}
    }while(!closed&&current!==ticket&&root.isConnected)
    rendering=false
    if(!closed && root.isConnected && painted===ticket)syncApply()
  }
  if(checks.length){
    const warning=$('#obWarning')
    const update=()=>{
      const item=checks[nextCheck]
      warning.textContent='复核 '+(nextCheck+1)+' / '+checks.length+' · 第 '+item.at+' 帧 · '+item.label
      warning.title=warning.textContent
    }
    warning.onclick=()=>{
      show(checks[nextCheck].at)
      nextCheck=(nextCheck+1)%checks.length
      update()
    }
    update()
  }
  $('#obBefore').onclick=()=>{before=!before;show(frame)}
  const stops=$('#obStops')
  function list(offset){
    const page=points.slice(offset,offset+48)
    stops.innerHTML=(offset?'<button class="small" data-offset="'+(offset-48)+'">上一页</button>':'')+
      page.map((q,i)=>'<button class="small '+(q.start<=frame&&frame<q.end?'on':'')+'" data-stop="'+(offset+i)+'">'+
        '<span class="cut">'+esc(q.label)+'</span><small>'+qcRange(q.start,q.end)+'</small></button>').join('')+
      (offset+48<points.length?'<button class="small" data-offset="'+(offset+48)+'">下一页</button>':'')
    stops.scrollLeft=0
  }
  list(0)
  stops.onclick=e=>{
    const b=e.target.closest('button')
    if(b?.hasAttribute('data-offset'))list(+b.dataset.offset)
    else if(b)show(points[b.dataset.stop].at)
  }
  slider.oninput=()=>show(slider.valueAsNumber)
  show(frame)
  if(trial.verify)canvasProof(root.querySelector('.canvasProof'),trial,show,()=>{
    syncApply()
    if(trial.proof)markGesture(gesture,'checked')
  },()=>!closed && root.isConnected)
  const action=await prompt
  closed=true
  ++ticket
  if(action!=='apply'||!seen){
    markGesture(gesture,'cancelled')
    await rpc('appearanceDismiss',trialHandle(trial))
    return action==='back'?'back':false
  }
  return serial(async()=>{
    accept(await commitTrial(trial),{keep:true})
    markGesture(gesture,'committed')
    return true
  })
}
