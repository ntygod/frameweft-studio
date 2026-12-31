// Only the tool and dock states live here. The project owns the selection.
const desk = { restore:null, pending:0, filters:{}, key:'', selection:'', expanded:new Set(), collapsed:new Set() }
function viewerTools() {
  const el=$('#tools')
  if(!el.firstChild) {
    el.innerHTML =
      btn('tab-media','slate','<span class="cut"></span>'+icon('down'),'查看素材','mediaLabel') +
      '<small class="sourceFormat"></small>'+space+
      btn('compare','compare','原片 <kbd>O</kbd>','切换原片对照  O')+
      sep+btn('patch','patch','','框选原片文字  R')+btn('toolMenu','more','','更多工具、字幕与导入')
    $('#rail').innerHTML =
      btn('tab-media','media','','素材')+
      btn('tab-layers','batch','','图层')+
      sep+
      btn('select','cursor','','选择与变换  V')+
      btn('pick','pick','','点选画面元素  I')+
      btn('patch','patch','','框选原片文字  R')+
      btn('text','text','','添加文字层  T')+
      btn('graphicMenu','track','','图形替换与表面贴合')+
      btn('subject','cutout','','提取与精修主体')+
      btn('tab-objects','pin','','对象与出现范围')+
      space+btn('tab-inspection','review','','检查工程')+
      btn('addMenu','plus','','添加字幕、文字、视频或图片')
  }
  $('#tools .sourceFormat').textContent=p.width+' × '+p.height+'  ·  '+rateLabel()+' fps'
  const compare=$('#tools [data-do=compare]')
  compare.disabled=!p.clips.length
  compare.classList.toggle('on',original)
  compare.setAttribute('aria-pressed',original)
  syncRail()
  sourceCaption()
}
function sourceCaption() {
  const item=$('#tools .mediaLabel')
  if(!item)return
  const source=target(), file=source?.asset && asset(source.asset)
  const title=file?.name || (source?name(source):p.name)
  if(item.title!==title){
    item.title=title
    item.setAttribute('aria-label','查看素材 · '+title)
    item.querySelector('span').textContent=title
  }
}
function syncRail() {
  const opened=!document.body.matches('.hideBin,.withLanguage')
  for (const b of $$('#rail button')) {
    const k=b.dataset.do, dock=k.startsWith('tab-')
    const active=dock ? opened && tab===k.slice(4) : k===mode
    b.classList.toggle('on',active)
    if(dock) {
      b.setAttribute('aria-expanded',active)
      b.setAttribute('aria-controls','library')
    }else if(['pick','select','patch'].includes(k))b.setAttribute('aria-pressed',active)
    if(k==='pick')b.disabled=!!agentKey() || !!ldPreview()
  }
}
function moreTools(b) {
  const c=current(), src=target(), r=b.getBoundingClientRect()
  menu(r.right-220,r.bottom+5,[
    ...(isType(c) && !c.plane?.decal && !screenArtwork(c)?[['editHere','编辑文字']]:[]),
    ...(c?.plane?[['artOpen','正视编辑']]:[]),
    ['discover','全文查找画面文字','Ctrl+F'],['scan','识别当前帧文字'],
    ['plane','替换图形与表面贴合'],
    ...(isWindow(c)?[['configure','调整替换素材与时长']]:[]),
    ...(src?.kind==='video'?[['cutout','框选图形'],['blueprint','从成片提取模板']]:[]),
    ...(c?.kind==='cutout'&&c.mask==='subject'?[['paintSubject','精修主体边缘']]:[]),
    ...(c?.inside?[['reelEnter',c.inside.uses>1?'编辑共享片段':'进入片段']]:[]),
    null,['language','字幕、翻译与配音'],['reuse','复用编辑步骤…'],
    ...(c?[['rsLayout','复制图层组合'],['rsCopy','复制所选属性']]:[]),
    null,['assistant','创作助手'],['versions','多版本与批量导出'],
  ])
}
// A completed scan should never steal focus or replace an in-progress edit.
// Only a local continuation lives here. The image plan stays in Rust.
function offerReading(id,count,epoch){
  const item=document.createElement('button')
  item.id='readReady'
  item.className='on small'
  item.textContent=count?'查看文字 · '+count+' 行':'查看分析结果'
  item.title=(clip(id)?name(clip(id)):'原片')+' · 回到画面文字'
  $('header').insertBefore(item,$('#project'))
  return new Promise(resolve=>{
    const done=()=>{
      desk.reading=null
      item.remove()
      resolve()
    }
    item.onclick=()=>{
      if(job||dlg.open||typeSession)return toast('请先完成当前操作，再查看文字')
      if(state.epoch===epoch)stop()
      done()
    }
    desk.reading={resume:item.onclick,done}
  })
}
function showLayout(b){
  const r=b.getBoundingClientRect(), has=k=>document.body.classList.contains(k)
  menu(r.left,r.bottom+4,[
    has('withLanguage')?['deskLanguage','返回素材与图层']:['deskBin',has('hideBin')?'显示素材与图层':'收起素材与图层'],
    has('withAgent')?['assistant','收起助手']:['deskProps',has('hideProps')?'显示属性栏':'收起属性栏'],
    ['focus',has('focus')?'退出专注预览':'专注预览','F'],
    null,['deskDefault','恢复默认布局'],
  ])
}
function setLayout(k) {
  const body=document.body
  body.classList.remove('focus')
  if(k==='deskLanguage')return ldClose()
  if(k==='deskDefault'){
    body.classList.add('hideBin')
    body.classList.remove('hideProps')
    for(const v of ['--binSize','--propSize','--seq'])body.style.removeProperty(v)
  }else body.classList.toggle(k==='deskBin'?'hideBin':'hideProps')
  saveLayout()
  resizeDesk()
}

const recoveryTime = new Intl.DateTimeFormat('zh-CN',{
  year:'numeric',month:'2-digit',day:'2-digit',hour:'2-digit',minute:'2-digit',second:'2-digit',hour12:false,
})
let copyRequest=0
async function refreshCopies(){
  const ticket=++copyRequest
  const copies=await rpc('recoveryList')
  if(ticket!==copyRequest)return
  desk.copies=copies
  let button=$('#openRecovery')
  if(!copies.length){button?.remove();return}
  if(!button){
    button=document.createElement('button')
    button.id='openRecovery'
    button.dataset.do='copies'
    button.className='small'
    $('header').insertBefore(button,$('#project'))
  }
  const last=copies[0]
  button.textContent='恢复'+(copies.length>1?' '+copies.length:'')+' · '+last.name
  button.title='恢复未保存的工程 · '+last.name+' · '+recoveryTime.format(last.time)
  if (document.body.classList.contains('blank')) refresh()
}
async function openCopies(){
  if(job)return toast('请先暂停或完成当前任务')
  for(;;){
    const choice=modal('恢复未保存的工程',
      '<div id="copyList" role="radiogroup" aria-label="选择恢复副本">查找本机副本…</div>'+
      '<small>副本会在独立工程中打开，保存时可另选位置。已保存的文件保持原样。</small>',
      [['','关闭'],['remove','移除副本…','alt'],['restore','打开恢复副本','primary']])
    const list=$('#copyList'), restore=$('[data-end=restore]'), remove=$('[data-end=remove]')
    restore.disabled=remove.disabled=true
    try { await refreshCopies() } catch(e){
      if(list.isConnected)list.textContent=e.message
      return choice
    }
    if(!list.isConnected||!dlg.open)return
    const rows=desk.copies
    list.innerHTML=rows.map((c,i)=>
      '<label><input type="radio" name="savedCopy" value="'+i+'" '+(i?'':'checked')+'><span><b>'+
      esc(c.name)+'</b><small>自动恢复 · '+recoveryTime.format(c.time)+(c.size?' · '+c.size.join(' × '):'')+
      '</small><small>'+(c.originalName?'原工程 · '+esc(c.originalName)+(c.originalTime?' · 上次打开或保存 '+recoveryTime.format(c.originalTime):''):'未记录原工程信息')+
      '</small></span></label>').join('')||'<small>没有待恢复的副本</small>'
    restore.disabled=remove.disabled=!rows.length
    const action=await choice
    if(!action)return
    const selected=rows[list.querySelector('input:checked').value]
    if(action==='remove'){
      const ok=await modal('移除此恢复副本？',note(selected.name+' · '+recoveryTime.format(selected.time))+
        '<small>移除后无法撤销。已保存的工程和原素材不受影响。</small>',
        [['','取消'],['remove','移除此副本','danger']])
      if(ok)await rpc('removeRecovery',{copy:selected.id})
      continue
    }
    if(!await before())return
    return change('recover',{copy:selected.id},{reset:true})
  }
}

function saveLayout(){
  const b=document.body
  try{localStorage.setItem('frameweft.layout',JSON.stringify({
    bin:b.classList.contains('hideBin'),props:b.classList.contains('hideProps'),
    widths:['--binSize','--propSize','--seq'].map(k=>parseInt(b.style.getPropertyValue(k))||null)
  }))}catch{}
}
function resizeDesk(){
  if(!p||desk.pending)return
  desk.pending=requestAnimationFrame(()=>{
    desk.pending=0
    syncRail()
    layout()
    const h=$('#resize')
    h.setAttribute('aria-valuenow',$('#sequence').offsetHeight)
    for(const el of $$('.deskEdge'))el.setAttribute('aria-valuenow',Math.round($(el.dataset.pane).offsetWidth))
    // Only the timeline's height, not the side docks, affects visible lanes.
    if(desk.seq!==$('#sequence').offsetHeight){desk.seq=$('#sequence').offsetHeight;timeline()}
  })
}
function setupLayout(){
  const body=document.body
  try {
    const last=JSON.parse(localStorage.getItem('frameweft.layout'))
    if(last?.bin ?? true)body.classList.add('hideBin')
    if(last?.props)body.classList.add('hideProps')
    ;['--binSize','--propSize','--seq'].forEach((k,i)=>{
      const v=last?.widths?.[i]
      if(Number.isInteger(v)&&v>=132&&v<=2048)body.style.setProperty(k,v+'px')
    })
  }catch{}
  const studio=$('#studio')
  for(const [name,pane,key,min,max,dir] of [
    ['素材栏宽度','#library','--binSize',182,420,1],
    ['属性栏宽度','#inspector','--propSize',244,462,-1],
    ['时间线高度','#sequence','--seq',132,2048,-1]
  ]){
    const vertical=pane!=='#sequence'
    const grip=vertical?document.createElement('div'):$('#resize')
    if(vertical){
      grip.className='deskEdge '+(dir===1?'binEdge':'propEdge')
      grip.dataset.pane=pane
      studio.append(grip)
    }
    grip.setAttribute('role','separator')
    grip.setAttribute('aria-orientation',vertical?'vertical':'horizontal')
    grip.setAttribute('aria-label',name)
    grip.setAttribute('aria-valuemin',min)
    grip.setAttribute('aria-valuemax',max)
    grip.title='拖动或用方向键调节'+name+' · 双击还原'
    grip.tabIndex=0
    const value=()=>vertical?$(pane).offsetWidth:$(pane).offsetHeight
    const change=v=>{
      const cap=vertical?Math.min(max,value()+$('main').offsetWidth-397):innerHeight-338
      body.style.setProperty(key,clamp(Math.round(v),min,cap)+'px')
      resizeDesk()
    }
    grip.onpointerdown=e=>{
      if(e.button)return
      e.preventDefault()
      const start=value(),axis=vertical?'clientX':'clientY'
      drag(e,m=>change(start+dir*(m[axis]-e[axis])),saveLayout)
    }
    grip.ondblclick=()=>{body.style.removeProperty(key);resizeDesk();saveLayout()}
    grip.onkeydown=e=>{
      const delta=(vertical?{ArrowLeft:-1,ArrowRight:1}:{ArrowUp:-1,ArrowDown:1})[e.key]
      if(!delta&&e.key!=='Enter')return
      e.stopPropagation()
      e.preventDefault()
      if(delta){change(value()+dir*delta*(e.shiftKey?32:8));saveLayout()}
      else grip.ondblclick()
    }
  }
  new ResizeObserver(resizeDesk).observe($('main'))
}
setupLayout()

// Scope here follows the same source visits used by timeline handles and rendering.
function selectionBar(c, el){
  const range=c.visits?.find(([a,b])=>T>=a&&T<b)||c.visits?.[0]||[c.start,end(c)]
  const [l,r]=range
  const reach=(t,label)=>'<button class="small" data-do="motionJump" data-frame="'+t+'" title="'+label+' · '+tc(t)+'">'+t+'</button>'
  const bar=document.createElement('div')
  bar.className='selectionBar'
  const tools=document.createElement('div')
  tools.className='quickTools'
  if(c.plane)tools.insertAdjacentHTML('beforeend',btn('artOpen','grid','正视编辑','展开平面，编辑图层和排版','small on',!active(c)))
  frameEntry(c,tools)
  cueEntry(c,el.querySelector('details[data-fold="动画"]>section')||tools)
  if(['video','image','cutout'].includes(c.kind)||c.plane)
    tools.insertAdjacentHTML('beforeend',btn('touchOpen','edit','修复','路径蒙版、仿制与局部修复','small alt'))
  if(c.slot?.group&&c.parent&&p.clips.some(q=>q.id!==c.id&&q.parent===c.parent&&q.slot?.group===c.slot.group))
    tools.insertAdjacentHTML('beforeend',btn('layoutGroup','batch','整组重排','一起调整标题、说明和图形，保留动画','small alt'))
  if(c.kind==='video')tools.insertAdjacentHTML('beforeend',btn('blueprint','batch','提模板','从成片提取模板','small alt'))
  let status=''
  if(c.rig||c.plane||c.typeTrack){
    const t=nextMotionIssue(c,T)
    if(t!=null){
      status='<button class="small review" data-do="motionJump" data-frame="'+t+'" title="定位跟踪不稳的画面 · '+tc(t)+'">待校对 '+t+'</button>'
    }
  }
  if(!status&&c.finish?.samples&&c.finish.similarity<0.68&&!c.plane?.decal&&c.kind==='patch'&&active(c))
    status=btn('matchStyle','scan','重配样式','当前拟合较弱，重新匹配会更新字体、颜色、阴影和位置，可撤销','small review')
  if(!status&&c.visits?.length>1)status=btn('nextVisit','','第 '+(c.visits.indexOf(range)+1)+' / '+c.visits.length+' 次','定位下一次出现','small alt')
  bar.innerHTML=c.kind==='text' && !status ? typeRange(c,l,r-1) :
    '<div class="bounds"><small>生效帧</small>'+reach(l,'首帧')+'–'+reach(r-1,'末帧（含）')+space+status+'</div>'
  if(tools.children.length)bar.append(tools)
  el.prepend(bar)
  const visit=bar.querySelector('[data-do=nextVisit]')
  if(visit){
    visit.removeAttribute('data-do')
    visit.onclick=()=>seek(c.visits[(c.visits.indexOf(range)+1)%c.visits.length][0])
  }
}
function foldSection(c, title, content, opts = {}) {
  if(!content)return ''
  const key=c.kind+title
  const alert=opts.alert||''
  const autoOpen=!!alert && !desk.collapsed.has(c.id+':'+title)
  const opened=desk.expanded.has(key) || autoOpen || (!!opts.open && !desk.collapsed.has(key))
  const banner=alert?'<div class="foldAlert">'+esc(alert)+'</div>':''
  const hint=opts.summary?'<small class="cut">'+esc(opts.summary)+'</small>':''
  return '<details class="controlGroup'+(alert?' hasAlert':'')+'" data-fold="'+esc(title)+'" '+(opened?'open':'')+'><summary><span>'+esc(title)+'</span>'+(alert?'<em class="foldTag">待处理</em>':hint)+'</summary>'+banner+content+'</details>'
}
function bindGroups(c, el) {
  for(const group of el.querySelectorAll('.controlGroup')){
    const title=group.dataset.fold, key=c.kind+title
    group.ontoggle=()=>{
      if(group.open){desk.expanded.add(key);desk.collapsed.delete(key);desk.collapsed.delete(c.id+':'+title)}
      else {desk.expanded.delete(key);desk.collapsed.add(key);desk.collapsed.add(c.id+':'+title)}
    }
  }
}
