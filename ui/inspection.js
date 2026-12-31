// The shelf is session-only. A changed revision invalidates review marks,
// even when the same warning remains at the very same frame.
const qc = {key:'', ticket:0, rows:[], done:new Set(), index:-1, filter:'pending', lang:null, page:0, timer:0}
const qcKey = () => JSON.stringify([state.epoch,p.revision,ldPreview()])
const qcRange = (l,r) => l == null ? '工程' : r === l+1 ? '第 '+l+' 帧' : l+'–'+(r-1)+' 帧'
function qcRows(report) {
  const rows=[]
  for (const f of report.findings) {
    const msg = f.message.replace(/^(未改动|需复核) · (.+)$/,'$2 · $1')
    for(const [l,r] of f.ranges.length?f.ranges:[[null,null]]) rows.push({...f,msg,l,r})
  }
  rows.sort((a,b)=>(a.l??-1)-(b.l??-1))
  return rows
}

function qcLoad(report) {
  const key=qcKey()
  const signature=JSON.stringify(report.findings)
  const changed=qc.key!==key||signature!==qc.signature
  qc.signature=signature
  const prev=qc.rows[qc.index]
  if(changed){
    qc.done.clear()
    qc.filter='pending'
    qc.page=0
  }
  qc.rows=qcRows(report)
  qc.key=key
  qc.lang=ldPreview()
  qc.index=qc.rows.findIndex(x=>x.clip===prev?.clip&&x.code===prev?.code&&x.l===prev.l)
  if(qc.index<0)qc.index=qc.rows.findIndex(x=>x.clip===sel&&x.l<=T&&x.r>T)
  qcRender()
  timeline()
}
function qcOpen(report) {
  document.body.classList.remove('focus','hideBin')
  document.body.classList.toggle('qcLanguage',!langDesk.hidden)
  tab='inspection'
  desk.key=''
  library()
  if(report) {
    clearTimeout(qc.timer)
    ++qc.ticket
    qcLoad(report)
    const i=qc.rows.findIndex((x,j)=>!qc.done.has(j))
    if(i>=0){
      qc.filter='pending'
      qcGo(i)
    }
  }
}
function qcCheck(fresh=false) {
  clearTimeout(qc.timer)
  const key=qcKey(),ticket=++qc.ticket
  if(!fresh&&key===qc.key)return qcRender()
  $('#assets').innerHTML='<div class="qcEmpty" role="status">正在检查工程…</div>'
  qc.timer=setTimeout(async()=>{
    try {
      const report=await rpc('check',{language:ldPreview()})
      if(ticket===qc.ticket && tab==='inspection' && qcKey()===key)qcLoad(report)
    }catch(e){
      if(ticket===qc.ticket&&tab==='inspection')$('#assets').innerHTML='<p>'+esc(e.message)+'</p>'+btn('qcReload','refresh','重试')
    }
  },fresh?0:130)
}
function qcVisible() {
  return qc.rows.map((x,i)=>i).filter(i=>qc.done.has(i)===(qc.filter==='done'))
}
function qcLabel(x) {
  if(qc.lang)return '校对版本'
  return ({plane:'校准四角',motion:'修正轮廓',lift:'查看补底',slot:'调整修复范围',backgroundPlate:'查看借帧底图',unmix:'核对透明图形',shield:'检查前景保护',type:'调整范围',text:'编辑文字',
    caption:'调整字幕',sequence:'进入片段',position:'调整位置',dub:'检查配音',media:'查看素材',versions:'多版本'})[x.action]||'查看图层'
}
function qcRender(reveal=false) {
  if(tab!=='inspection')return
  const el=$('#assets'),scroll=$('#qcList')?.scrollTop||0, ids=qcVisible(), n=qc.rows.length,
    rest=n-qc.done.size, done=qc.filter==='done', current=qc.rows[qc.index], selected=current&&qc.done.has(qc.index)===done,
    limit=80
  if(reveal&&selected)qc.page=Math.floor(ids.indexOf(qc.index)/limit)
  qc.page=clamp(qc.page,0,Math.max(0,Math.ceil(ids.length/limit)-1))
  const list=ids.slice(qc.page*limit,(qc.page+1)*limit).map(i=>{
    const x=qc.rows[i],range=qcRange(x.l,x.r)
    return '<button class="qcItem" data-do="qcGo" data-index="'+i+'" data-level="'+x.level+
      '" aria-pressed="'+(qc.index===i)+'" title="'+esc([x.subject,x.msg,range].filter(Boolean).join(' · '))+
      '"><span><i></i><time>'+range+'</time><small class="cut">'+esc(x.subject)+'</small></span>'+
      '<span class="qcMessage">'+esc(x.msg)+'</span></button>'
  }).join('')
  const empty=!n?'未发现检查项':done?'还没有标记看过的项目':'已看完全部 '+n+' 项'
  const segment=(k,on,label)=>'<button data-do="qc'+k+'" aria-pressed="'+on+'">'+label+'</button>'
  el.innerHTML='<div class="qcShelf"><div class="qcTitle">'+
    (!langDesk.hidden?btn('qcBack','back','','返回字幕与语言','small'):'')+'<b class="cut">'+esc(qc.lang||'工程检查')+'</b>'+
    btn('qcReload','refresh','重查','重新检查素材和图层','small')+'</div>'+
    '<div class="qcFilters">'+segment('Pending',!done,'待看 '+rest)+segment('Done',done,'已看 '+qc.done.size)+'</div>'+
    '<div id="qcList" class="scroll">'+(list||'<div class="qcEmpty">'+icon('check')+'<b>'+empty+'</b><small>'+
       (done?'看完一项后可在这里回看。':'检查涉及跟踪、排版、素材和配音。')+'</small></div>')+'</div>'+
    (ids.length>limit?'<div class="between">'+btn('qcLeft','prev','','上一页','small',!qc.page)+'<small>'+(qc.page+1)+' / '+Math.ceil(ids.length/limit)+'</small>'+btn('qcRight','next','','下一页','small',(qc.page+1)*limit>=ids.length)+'</div>':'')+
    (selected?'<div class="qcActions">'+
      (current.l!=null?'<div>'+btn('qcPlay','play','片段','连同前后画面播放一次','alt')+btn('qcCompare','compare',original?'效果':'原片','原片与修改对比  O',original?'on':'alt')+'</div>':'')+
      (!qc.lang && clip(current.clip)?.kind==='patch' ? '<div>'+btn('qcResult','compare','检查合成','同步对比原字与补底','alt')+
        btn('qcLoop','play','连续核对','检查残字、闪烁与遮挡','alt')+'</div>':'')+
      '<div>'+btn('qcFix','edit',qcLabel(current),'打开对应的调整工具','alt')+
      btn('qcMark',done?'undo':'check',done?'待看':'已看',done?'放回待看':'标记为已看并转到下一项，工程改动后重置','on')+'</div></div>':'')+
    (n&&!rest&&!done?btn('export','export','导出视频','返回导出设置','alt wide',!dur()):'')+'</div>'
  const host=$('#qcList')
  host.scrollTop=scroll
  if(reveal)host.querySelector('[aria-pressed=true]')?.scrollIntoView({block:'nearest'})
}
function qcGo(i) {
  const x=qc.rows[i]
  if(!x)return
  qc.filter=qc.done.has(i)?'done':'pending'
  qc.index=i
  if(x.l!=null)T=x.l
  select(x.clip||'')
  cursor(true)
  qcRender(true)
}
function qcMarker(g) {
  if(tab!=='inspection'||qc.key!==qcKey())return ''
  const x=qc.rows[qc.index]
  if(x?.l==null||qc.done.has(qc.index)!==(qc.filter==='done'))return ''
  return '<i id="qcRange" style="left:'+(g+x.l*ppf)+'px;width:'+Math.max(2,(x.r-x.l)*ppf)+'px"></i>'
}
async function qcAction(k,b) {
  if(k==='qcReload'||qc.key!==qcKey())return qcCheck(true)
  const x=qc.rows[qc.index]
  switch(k){
    case 'qcBack':
      document.body.classList.remove('qcLanguage')
      return drawAll()
    case 'qcPending':case 'qcDone':
      qc.filter=k==='qcDone'?'done':'pending'
      qc.page=0
      qcRender(true)
      return timeline()
    case 'qcLeft':case 'qcRight':
      qc.page+=k==='qcLeft'?-1:1
      qcRender()
      $('#qcList').scrollTop=0
      return
    case 'qcGo':return qcGo(+b.dataset.index)
    case 'qcCompare':
      if(T<x.l||T>=x.r||sel!==x.clip)qcGo(qc.index)
      await action('compare')
      return qcRender()
    case 'qcResult':
      if(sel!==x.clip)qcGo(qc.index)
      return localReview(clip(x.clip),x.l??T)
    case 'qcLoop':return continuity(clip(x.clip),x.l??T)
    case 'qcPlay':
      if(playing)return stop()
      seek(Math.max(0,x.l-Math.round(hz()*.4)))
      return play(Math.min(dur(),x.r+Math.round(hz()*.4)))
    case 'qcMark':{
      const i=qc.index
      if(qc.done.has(i))qc.done.delete(i)
      else qc.done.add(i)
      const list=qcVisible(), next=list.find(j=>j>i)??list[0]
      if(next!=null)return qcGo(next)
      stop()
      qc.index=-1
      qcRender()
      return timeline()
    }
    case 'qcFix':{
      if(sel!==x.clip||original||x.l!=null&&(T<x.l||T>=x.r))qcGo(qc.index)
      if(qc.lang){
        document.body.classList.remove('qcLanguage')
        drawAll()
        if(ld.state?.rows.some(c=>c.id===x.clip))return ldFocus(x.clip)
        if(x.action==='media')return action('tab-media')
        return versions()
      }
      document.body.classList.remove('hideProps','focus')
      if(agent.open&&!agent.draft)await agentToggle()
      switch(x.action){
        case 'plane':return action('planeKey')
        case 'lift':return action('liftOpen')
        case 'slot':return action('configure')
        case 'backgroundPlate':return action('detachInset')
        case 'unmix':return action('unmix')
        case 'shield':return action('shield')
        case 'motion':return action('reselect')
        case 'type':return action('region')
        case 'sequence':return reelGo(x.clip)
        case 'media':return action('tab-media')
        case 'versions':return versions()
        case 'dub':return ldOpen()
        case 'text':case 'caption':{
          const field=$('#controls textarea')
          if(field){field.focus();field.select()}
          else return action('editHere')
          return
        }
        default:$('#controls input')?.focus()
      }
    }
  }
}

function qcVersions(host,reports,rows,grid) {
  host.hidden=false
  host.innerHTML=reports.map((report,i)=>{
    const items=qcRows(report)
    return '<div class="qcVariant"><b>'+esc(rows[i].name)+' · '+(items.length?items.length+' 项':'未发现异常')+'</b>'+
      items.slice(0,120).map(x=>'<button type="button" data-version-index="'+i+'" data-start="'+(x.l??0)+'"><time>'+
        qcRange(x.l,x.r)+'</time><span>'+esc([x.msg,x.subject].filter(Boolean).join(' · '))+'</span></button>').join('')+
        (items.length>120?'<small>仅显示前 120 项</small>':'')+'</div>'
  }).join('')
  host.onclick=e=>{
    const b=e.target.closest('[data-version-index]')
    if(!b)return
    host.querySelector('[aria-current]')?.removeAttribute('aria-current')
    b.setAttribute('aria-current','true')
    grid.show(+b.dataset.versionIndex,+b.dataset.start)
  }
}
