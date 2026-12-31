const tileCache=new Map(), requests=[]
let inFlight=0, waveFlight=false
function releaseTile(v) { if(typeof v==='string') URL.revokeObjectURL(v) }
function queueTile(el,a,t,item=null,wave=false,dialog=false) {
  const key=[a.digest||a.path,a.displayRotation||0,wave?'wave':item?'poster':t,t?hz():0].join('|')
  requests.push({el,a,t,item,wave,key,dialog})
}
function nextTile() {
  const modal = $('#dialog').open
  while(inFlight<2 && requests.length) {
    let i=requests.findIndex(r=>modal ? r.dialog : !r.item)
    if(i<0 && !modal)i=requests.findIndex(r=>!r.wave||!waveFlight)
    if(i<0)return
    const [{key,el,a,t,item,wave}]=requests.splice(i,1)
    if(!el?.isConnected)continue
    if(item && !item.near){item.queued=false;continue}
    let pending=tileCache.get(key)
    if(pending) tileCache.delete(key)
    else {
      if(tileCache.size>=224) {
        const first=tileCache.keys().next().value
        tileCache.get(first).then(releaseTile)
        tileCache.delete(first)
      }
      inFlight++
      if(wave) waveFlight=true
      pending=rpc(wave?'wave':'thumb',{id:a.id,t,sourceFrame:true,poster:!!item,digest:a.digest,epoch:state.epoch},true)
        .then(b=>!b.byteLength?null:wave?new Uint8Array(b):URL.createObjectURL(new Blob([b],{type:'image/jpeg'})))
        .catch(()=>null)
      pending.then(data=>{
        if(!data && tileCache.get(key)===pending)tileCache.delete(key)
        if(wave)waveFlight=false
        inFlight--
        nextTile()
      })
    }
    tileCache.set(key,pending)
    pending.then(data=>{
      if(!data||!el.isConnected)return
      if(item)binObserver.unobserve(item)
      if(wave)paintBinWave(el,data)
      else el.style.backgroundImage='url("'+data+'")'
    })
  }
}
function populateStrip(node, c, a, rect) {
  if (!a || state.missing.includes(a.id)) return
  const width = rect.width
  if(!width)return
  const tw = Math.max(58, Math.round(rect.height * 1.85)),
    len = Math.max(1, Math.round(width / tw))
  const cellWidth = width / len
  const start = clamp(Math.floor((-rect.x - 184) / cellWidth), 0, len - 1)
  const stop = clamp(Math.ceil((innerWidth - rect.x + 184) / cellWidth), 0, len)
  for (let i = start; i < stop; i++) {
    const el = document.createElement('div')
    el.className = 'filmCell' + (a.w < a.h ? ' portrait' : '')
    el.style.left = i * cellWidth + 'px'
    el.style.width = cellWidth + 0.5 + 'px'
    node.append(el)
    const at=c.start+Math.min(c.len-1,Math.floor(c.len*(i+0.5)/len))
    queueTile(el,a,a.kind==='image'?0:Math.max(0,tmFrame(c,at)))
  }
}

// Store indices rather than layer objects. A lightweight property update
// replaces one clip without changing the sequence or its time boundaries.
function indexLanes(project) {
  const rows=Array.from({length:project.tracks},()=>({ids:[],ends:[],template:false}))
  project.clips.forEach((c,i)=>{
    const row=rows[c.track]
    row.ids.push(i)
    if(isWindow(c))row.template=true
  })
  for(const row of rows){
    row.first=row.ids[0]
    row.ids.sort((a,b)=>project.clips[a].start-project.clips[b].start)
    let until=0
    for(const i of row.ids){
      until=Math.max(until,end(project.clips[i]))
      row.ends.push(until)
    }
  }
  return rows
}
function visibleClips(row,from,to){
  let i=0, r=row.ends.length
  while(i<r) {
    const m=(i+r)>>>1
    if(row.ends[m]<from)i=m+1
    else r=m
  }
  const out=[]
  let ordered=true
  for(;i<row.ids.length;i++){
    const index=row.ids[i], c=p.clips[index]
    if(c.start>to)break
    if(end(c)<from)continue
    if(index<out.at(-1))ordered=false
    out.push(index)
  }
  // Preserve z-order for overlapping items authored on the same lane.
  if(!ordered)out.sort((a,b)=>a-b)
  return out
}

const gutter = () => parseInt(getComputedStyle(document.documentElement).getPropertyValue('--gutter'))
const rulerH = () => parseInt(getComputedStyle(document.documentElement).getPropertyValue('--ruler'))
let laneH = 48, laneScale = 1, laneIndex = [], paintedLeft = 0,
  dragging = false
try {
  const savedLane = Number(localStorage.getItem('frameweft.laneScale'))
  if ([0.78, 1, 1.38].includes(savedLane)) laneScale = savedLane
} catch {}
function cycleLaneHeight() {
  const steps = [0.78, 1, 1.38]
  laneScale = steps[(steps.indexOf(laneScale) + 1) % steps.length]
  try { localStorage.setItem('frameweft.laneScale', String(laneScale)) } catch {}
  sheetPaint = null
  timeline()
}
function clipOffline(c) {
  if (!state?.missing?.length) return false
  if (c.asset && state.missing.includes(c.asset)) return true
  if (c.parent) {
    const parent = clip(c.parent)
    if (parent?.asset && state.missing.includes(parent.asset)) return true
  }
  return false
}
function qcRiskStrip(c) {
  if (qc.key !== qcKey() || !qc.rows?.length || !c.len) return ''
  let html = ''
  for (const x of qc.rows) {
    if (x.clip !== c.id || x.l == null) continue
    const a = Math.max(c.start, x.l), b = Math.min(end(c), x.r)
    if (b <= a) continue
    const left = ((a - c.start) * 100) / c.len
    const width = Math.max(1.5, ((b - a) * 100) / c.len)
    const cls = x.level === 'error' || x.level === 'warning' ? 'risk-err' : 'risk-warn'
    html += `<i class="riskBand ${cls}" style="left:${left.toFixed(2)}%;width:${width.toFixed(2)}%" title="${esc(x.msg)}"></i>`
  }
  return html
}
// The lane index survives property edits. A structural edit or a new
// viewport replaces it and refreshes all visible media in one pass.
let sheetPaint
function paintSheet(sheet,head,lanes,key) {
  const prior=sheetPaint
  sheetPaint={index:laneIndex,key,head,lanes}
  const partial=prior?.index===laneIndex && prior.key===key && prior.head===head && lanes.every(({prefix,cells,tail},i)=>{
    const prev=prior.lanes[i]
    return prev.prefix===prefix && prev.tail===tail && prev.cells.length===cells.length
  })
  const pending=[]
  if(partial){
    for(const [i,lane] of lanes.entries()){
      let row
      const prev=prior.lanes[i].cells
      for(let j=0;j<lane.cells.length;j++) {
        if(lane.cells[j]===prev[j])continue
        row??=sheet.querySelector('.lane[data-track="'+lane.track+'"]')
        row.children[j+1].outerHTML=lane.cells[j]
        pending.push(...row.children[j+1].querySelectorAll('.strip,canvas.mxWave'))
      }
    }
    if(!pending.length)return
  } else {
    sheet.innerHTML=head+lanes.map(v=>v.prefix+v.cells.join('')+v.tail).join('')+'<div id="playhead"></div>'
    for(let i=requests.length-1;i>=0;i--)if(!requests[i].item)requests.splice(i,1)
    mxWaveJob.clear()
  }
  // Measure once before changing any media strip. Alternating DOM writes
  // and geometry reads forces a layout pass per visible clip.
  const targets=partial?pending:sheet.querySelectorAll('.strip,canvas.mxWave')
  const mediaNodes=Array.from(targets,node=>{
    const parent=node.parentElement, wave=node.tagName==='CANVAS'
    return {node,wave,c:clip(parent.dataset.id),rect:(wave?parent:node).getBoundingClientRect()}
  })
  for(const {node,wave,c,rect} of mediaNodes){
    if(wave)mxWave(node,c,rect)
    else populateStrip(node,c,asset(c.asset),rect)
  }
  nextTile()
}
function timeline() {
  tmScope=new Set(tmIDs())
  const el = $('#timeline'),
    sheet = $('#sheet'),
    g = gutter(),
    w = el.clientWidth - g - 28
  if (autoFit) ppf = clamp(w / Math.max(1, dur() || hz() * 12), 0.0001, 35)
  // Keep intermediate lanes (and hence the vertical drag distance) intact.
  let low=0, high=p.tracks-1
  if (!desk.allTracks && p.clips.length) {
    const used=(lane,t)=>lane.ids.length || p.manualTracks?.includes(t) || p.console?.[t]?.solo
    low=laneIndex.findIndex(used)
    high=laneIndex.findLastIndex(used)
  }
  // A title above a film needs less room than a row of thumbnails.
  // Shift only their common edge so track centres still sit one laneH apart.
  const paired=high===low+1 && ['text','caption','patch'].includes(p.clips[laneIndex[high]?.first]?.kind) &&
    ['video','image','cutout'].includes(p.clips[laneIndex[low]?.first]?.kind)
  document.documentElement.classList.toggle('pairedTracks',paired)
  const minimum = high-low===2 ? 24 : 30
  const baseLane = Math.max(minimum,Math.floor((el.clientHeight-rulerH()-2) / Math.max(2,high-low+1)))
  laneH = clamp(Math.round(baseLane * laneScale), 24, 92)
  document.documentElement.style.setProperty('--lane', laneH + 'px')
  const width = Math.max(w, ppf * dur()),
    interval =
      [1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 1200, 3600, 7200, 18000, 36000].find(
        (k) => ppf * hz() * k >= 64,
      ) || 36000
  sheet.style.width = width + g + 24 + 'px'
  paintedLeft=autoFit ? 0 : el.scrollLeft
  let ruler = `<div class="trackhead">${rateLabel()} FPS${space}${btn('trackMenu','adjustment','','轨道与时间线设置','miniTrack')}</div>`
  const from = (paintedLeft-320)/ppf, to = (paintedLeft+w+420)/ppf
  const start = Math.max(0, Math.floor(from / hz() / interval) * interval)
  for (let i = start; i <= to / hz(); i += interval) {
    const x = g + i * hz() * ppf
    if (x <= width + g - 21) ruler += `<span style="left:${x}px">${seconds(i)}</span>`
  }
  let head = `<div id="ruler" style="background-image:repeating-linear-gradient(90deg,#383c45 0 1px,transparent 1px ${(interval * hz() * ppf) / 5}px);background-size:auto 4px;background-position:${g}px bottom;background-repeat:repeat-x">${ruler}${qcMarker(g)}</div>`
  head+=dbLane(g,from,to)
  const lanes=[]
  for (let track = high; track >= low; track--) {
    const lane = laneIndex[track], first=p.clips[lane.first]
    const title = first
      ? lane.template ? '模板' : { patch: '改字', cutout: '抠像', compound:'复合' }[first.kind] || kinds[first.kind]
      : ['音频', '画面', '文字', '字幕'][track] || `轨道 ${track + 1}`
    const glyph = first?.kind || ['audio', 'video', 'text', 'caption'][track] || 'batch'
    const prefix=`<div class="lane" data-track="${track}"${paired?' data-row="'+(track===high?'words':'film')+'"':''}><div class="trackhead">${icon(kindIcon(glyph))}<span class="cut">${title}</span>${p.console?.[track]?.mute?'<b class="mxTag">静音</b>':p.console?.[track]?.solo?'<b class="mxTag">独听</b>':''}${trackControls(track,lane)}</div>`
    const cells=[]
    for (const index of visibleClips(lane,from,to)) {
      const c=p.clips[index]
      if (c.len * ppf < 14 && !tmScope.has(c.id)) {
        cells.push(`<div class="clip tick ${c.hidden ? 'hidden' : ''}" title="${esc(name(c))}" style="left:${g + c.start * ppf}px;width:${Math.max(0.7, c.len * ppf - 0.4)}px" data-id="${esc(c.id)}" data-kind="${c.kind}"></div>`)
        continue
      }
      const media = ['video', 'image', 'cutout'].includes(c.kind)
      const isOff = clipOffline(c)
      const [l,r]=tmBounds(c), keys=new Set()
      for(const points of [...Object.values(c.keys),c.strip?.keys||[]])
        for(const [f] of points)if(f>=l&&f<r)keys.add(f)
      cells.push(`<div class="clip ${media || c.kind === 'audio' ? 'media' : ''} ${c.id===sel?'chosen':tmScope.has(c.id)?'tmChosen':''} ${isOff ? 'offline' : ''} ${c.hidden || (c.kind === 'audio' && c.muted) ? 'hidden' : ''}" title="${esc(name(c))}  ${tc(c.start, false)} – ${tc(end(c)-1, false)}${isOff ? ' · 素材离线' : ''}" style="left:${g + c.start * ppf}px;width:${Math.max(4, c.len * ppf - 2)}px" data-id="${esc(c.id)}" data-kind="${c.kind}" data-role="${esc(c.slot?.role||c.kind)}">${media ? '<div class="strip"></div>' : ''}${mxCan(c)&&!c.inside?`<canvas class="mxWave ${media?'mxVideo':''}"></canvas>`:''}<span class="name">${icon(c.muted && mxCan(c) ? 'mute' : kindIcon(c.kind))}${isOff?'<b class="offlineTag">离线</b>':''}${c.manualOnly?'<b class="rsLock" title="仅手工编辑"></b>':''}${tmBadge(c)}<span class="cut">${esc(name(c))}</span></span>${qcRiskStrip(c)}${c.rig || c.typeTrack || c.plane ? motionTrack(c) : ''}${tmStripes(c)}${[...keys].flatMap(k=>tmTimes(c,k)).filter(k=>k>=from&&k<to).map((k) => `<i class="diamond" style="left:${(k-c.start)*ppf}px"></i>`).join('')}${cueDots(c)}${c.len * ppf > 21 ? '<i class="trim l"></i><i class="trim r"></i>' : ''}</div>`)
    }
    lanes.push({track,prefix,cells,tail:assistantTrack(track,g,from,to)+'</div>'})
  }
  paintSheet(sheet,head,lanes,[paintedLeft,w,g,laneH,ppf,low,high].join('|'))
  const c = current()
  const laneLabel = laneScale < 0.9 ? '紧凑' : laneScale > 1.1 ? '宽轨' : '标准'
  $('#edits').innerHTML = reelNav(c)+
    btn('trackMenu','','时间线'+icon('down'),'轨道与时间线显示') + sep +
    btn('split', 'scissors', '', '在播放头分割  Ctrl+B', '', !c) +
    btn('copy', 'copy', '', '复制片段  Ctrl+D', '', !c) +
    btn('delete', 'trash', '', '删除  Delete', '', !c) +
    sep +
    btn('snap', 'snap', '', '吸附  S · 拖动时按住 Alt 暂停吸附', snap ? 'on' : '') +
    btn('tmMenu','link',tmScope.size>1?tmScope.size+' 项':'','编组、波纹剪辑、滑移及转场 · Ctrl 或 Shift 多选 · Alt + ← / → 逐帧微移') +
    btn('key', 'key', '', '添加 / 移除关键帧  K', '', !c) +
    (tmMedia(c)?btn('tmSpeed','speed','','变速、倒放和曲线  Ctrl+R',c?.warp?'on':''):'')+
    (mxActive()?btn('mxOpen','audio','','返回属性','on'):'')+space +
    btn('fit', 'fit', '', '时间线适应窗口  Shift+Z') +
    btn('zo', 'minus', '', '缩小时间线') +
    `<input type="range" id="timeZoom" aria-label="时间线缩放" min="-4" max="5.15" step=".02" value="${Math.log(ppf)}">` +
    btn('zi', 'plus', '', '放大时间线') + sep +
    btn('laneHeight','expandRow','','轨道高度 · '+laneLabel+'，单击切换')
  $('#edits [data-do=snap]').setAttribute('aria-pressed',snap)
  $('#timeZoom').onchange = (e) => zoomTime(Math.exp(+e.target.value))
  syncScopeCommands()
  cursor()
}
function zoomTime(val) {
  const el = $('#timeline'),
    anchor = clamp(T * ppf - el.scrollLeft, 0, el.clientWidth * 0.8)
  ppf = clamp(val, 0.015, 175)
  autoFit = false
  timeline()
  el.scrollLeft = Math.max(0, T * ppf - anchor)
}
function cursor(follow = false) {
  if (!$('#playhead')) return
  const el = $('#timeline'),
    x = T * ppf, g=gutter()
  if (follow && (x < el.scrollLeft || x > el.scrollLeft + el.clientWidth - g - 8))
    el.scrollLeft = Math.max(0, x - 50)
  $('#playhead').style.left = g + x + 'px'
  $('#playhead').style.display = x < el.scrollLeft ? 'none' : ''
  if ($('#now')) $('#now').textContent = tc(T, false)
}
const timelineFrame = (x) =>
  Math.max(0, Math.round((x - $('#sheet').getBoundingClientRect().left - gutter()) / ppf))
// The snap index is immutable for the gesture. Binary searches avoid
// rebuilding and scanning every timeline boundary on every pointer event.
function magnets(members, c, moving) {
  const stops = [0, T]
  let left = c.start, right = end(c), track = c.track
  for (const x of p.clips) {
    if (members.has(x.id)) {
      left = Math.min(left, x.start)
      right = Math.max(right, end(x))
      track = Math.min(track, x.track)
    } else stops.push(x.start,end(x))
  }
  stops.sort((a,b)=>a-b)
  const offsets = moving ? [...new Set([0,c.len,left-c.start,right-c.start])] : [0]
  return {
    minTrack: c.track-track,
    minStart: c.start-left,
    snapped: null,
    at(t,free) {
      this.snapped = null
      if(!snap || free) return Math.max(0,t)
      let best=t,dist=8/ppf,hit=null
      for (const offset of offsets){
        const needle=t+offset
        let l=0,r=stops.length
        while(l<r){
          const mid=(l+r)>>1
          if(stops[mid]<needle)l=mid+1
          else r=mid
        }
        for(let i=Math.max(0,l-1);i<=l&&i<stops.length;i++){
          const d=Math.abs(stops[i]-needle)
          if(d<dist){best=stops[i]-offset;dist=d;hit=stops[i]}
        }
      }
      this.snapped = hit
      return Math.max(0,best)
    }
  }
}
function showSnapGuide(frame) {
  let g = $('#snapGuide')
  if (frame == null) { g?.remove(); return }
  if (!g) {
    g = document.createElement('div')
    g.id = 'snapGuide'
    $('#sheet')?.append(g)
  }
  g.style.left = gutter() + frame * ppf + 'px'
}
function drag(start, move, finish, reversible=false) {
  dragging = true
  const cancel = e => {
    if (e.type==='keydown') {
      if (e.key!=='Escape'||e.isComposing) return
      e.preventDefault()
      e.stopImmediatePropagation()
    }
    end({pointerId:start.pointerId,type:'pointercancel'})
  }
  const track = e => {
    if (e.pointerId === start.pointerId && (e.buttons & start.buttons)) move(e)
  }
  const end = (e) => {
    if (e.pointerId !== start.pointerId) return
    dragging = false
    window.removeEventListener('pointermove', track)
    window.removeEventListener('pointerup', end)
    window.removeEventListener('pointercancel', end)
    window.removeEventListener('keydown',cancel,true)
    window.removeEventListener('blur',cancel)
    $('#moveReadout').hidden=true
    finish?.(e)
    if(!autoFit&&Math.abs($('#timeline').scrollLeft-paintedLeft)>128)timeline()
  }
  window.addEventListener('pointermove', track)
  window.addEventListener('pointerup', end)
  window.addEventListener('pointercancel', end)
  if(reversible){
    window.addEventListener('keydown',cancel,true)
    window.addEventListener('blur',cancel)
  }
}
let reelLast=null
$('#sheet').onpointerdown = (e) => {
  if (e.button !== 0 || e.target.closest('.trackhead')) return
  e.preventDefault()
  stop()
  $('#timeline').focus()
  if (e.target.closest('[data-cue-time]')) return cueTime(e,e.target.closest('[data-cue-time]'))
  if(e.target.closest('[data-dub]'))return dbMove(e,e.target.closest('[data-dub]'))
  const box = e.target.closest('.clip')
  if (!box) {
    const previous=T
    // A ruler pixel is often only a fraction of a frame. Retain the exact
    // image already on screen until the playhead actually crosses a frame.
    const at=timelineFrame(e.clientX)
    let moved=at!==T || mode==='scan' || rendering || pending || +$('#canvas').dataset.frame!==T
    dragging = true
    if(moved) seek(at)
    drag(
      e,
      (m) => {
        const next=clamp(timelineFrame(m.clientX),0,Math.max(0,dur()-1))
        if(next===T) return
        moved=true
        seek(next,false)
        mxSeekSound()
      },
      (m) => {
        if(!moved) return
        if(m.type==='pointercancel')return seek(previous)
        refresh()
        inspector()
      },true,
    )
    return
  }
  const c = clip(box.dataset.id),
    edge = e.target.classList.contains('trim') ? (e.target.classList.contains('l') ? 'left' : 'right') : ''
  if(e.ctrlKey||e.shiftKey){tmPick(c,true);return}
  if(!edge&&c.inside&&reelLast?.id===c.id&&sel===c.id&&performance.now()-reelLast.t<390&&Math.hypot(e.clientX-reelLast.x,e.clientY-reelLast.y)<6){
    reelLast=null
    reelGo(c.id).catch(fail)
    return
  }
  reelLast=null
  const batch=tmIDs(c),linked=!edge&&batch.length>1
  const ids = new Set(edge ? [c.id] : batch)
  const members=new Set(ids)
  for(const layer of p.clips) if(ids.has(layer.parent)||ids.has(layer.binding?.video)) members.add(layer.id)
  const magnet=magnets(members,c,!edge)
  const companions=!edge&&members.size>1?Array.from(document.querySelectorAll('#sheet .clip')).filter(n=>n!==box&&members.has(n.dataset.id)):[]
  let proposed = null
  drag(
    e,
    (m) => {
      if (Math.abs(m.clientX - e.clientX) < 4 && Math.abs(m.clientY - e.clientY) < 5) return
      const dt = Math.round((m.clientX - e.clientX) / ppf),
        dy = Math.round((m.clientY - e.clientY) / laneH)
      let l = c.start,
        r = end(c),
        tr = c.track
      if (edge === 'left') l = clamp(magnet.at(c.start + dt,m.altKey), 0, r - 1)
      else if (edge === 'right') r = Math.max(l + 1, magnet.at(r + dt,m.altKey))
      else {
        l = magnet.at(c.start + dt,m.altKey)
        tr = clamp(c.track - dy, 0, p.tracks - 1)
        r = l + c.len
      }
      if(!edge && members.size>1){
        l=Math.max(l,magnet.minStart)
        r=l+c.len
        if(linked)tr=Math.max(tr,magnet.minTrack)
        for(const n of companions)n.style.transform='translate('+((l-c.start)*ppf)+'px,'+(linked?(c.track-tr)*laneH:0)+'px)'
      }
      sheetPaint=null
      box.style.left = gutter() + l * ppf + 'px'
      box.style.width = Math.max(4, (r - l) * ppf - 2) + 'px'
      box.style.transform = `translateY(${(c.track - tr) * laneH}px)`
      box.style.zIndex = 2
      showSnapGuide(magnet.snapped)
      showDisplacement(m.clientX,m.clientY,tc(l,false)+' → '+tc(r-1,false))
      proposed = edge
        ? { op: 'trim', start: l, end: r, id: c.id }
        : linked?tmSeq('move',{delta:l-c.start,tracks:tr-c.track},batch): { op: 'move', id: c.id, start:l,track:tr }
    },
    (m) => {
      showSnapGuide(null)
      if (m.type==='pointercancel') return timeline()
      if (proposed) {
        sel = c.id
        edit(proposed,{keep:true}).catch((err)=>{timeline();fail(err)})
        return
      }
      if(!edge&&c.inside)reelLast={id:c.id,x:m.clientX,y:m.clientY,t:performance.now()}
      T = clamp(timelineFrame(m.clientX), c.start, end(c) - 1)
      select(c.id)
    },true,
  )
}
$('#sheet').oncontextmenu = (e) => {
  e.preventDefault()
  const id = e.target.closest('.clip')?.dataset.id
  if (!id) {
    const lane=e.target.closest('.lane')
    if(!lane)return
    const track=+lane.dataset.track
    menu(e.clientX,e.clientY,[['protectTrack',p.manualTracks?.includes(track)?'解除轨道保护':'保护轨道 · 仅手工编辑']])
    $('#menu [data-do=protectTrack]').dataset.track=track
    return
  }
  // A context menu may inspect and organise a layer without moving time.
  if (!original && !ldPreview() && !agentKey()) select(id,false,timePicked.has(id))
  else if (id !== sel) return
  menu(e.clientX, e.clientY, [
    ...reelMenu(current()),null,
    ...(tmMedia(current())?[['tmSpeed','速度与时间曲线','Ctrl R'],['tmHold','在此定格']]:[]),['tmMenu','联动与修剪…'],['tmRipple','波纹删除时段','Shift Del'],null,
    ['split', '分割', 'Ctrl+B'],
    ['copy', '复制', 'Ctrl+D'],
    ['rsCopy','复制图层属性'],['rsLayout','复制图层组合'],
    ['reuse','复用编辑…'],
    ['protectLayer',tmIDs().every(x=>clip(x)?.manualOnly)?'解除图层保护':'保护图层 · 仅手工编辑'],
    ['front', '上移一轨'],
    ['back', '下移一轨'],
    ['hide', '显示 / 隐藏'],
    ['delete', '删除', 'Del'],
  ])
}
let tlHoverTimer = 0
function ensureTlHover() {
  let el = $('#tlHover')
  if (!el) {
    el = document.createElement('div')
    el.id = 'tlHover'
    el.hidden = true
    el.innerHTML = '<div class="tlThumb" hidden></div><div class="tlMeta"><b class="tlTime"></b><small class="tlInfo"></small></div>'
    document.body.append(el)
  }
  return el
}
function hideTlHover() {
  clearTimeout(tlHoverTimer)
  const el = $('#tlHover')
  if (el) el.hidden = true
}
$('#sheet').addEventListener('pointerleave', hideTlHover)
$('#sheet').addEventListener('pointerdown', hideTlHover)
$('#sheet').addEventListener('pointermove', (e) => {
  if (!p || dragging || playing || dlg.open || e.target.closest('.trackhead')) {
    hideTlHover()
    return
  }
  const rect = $('#sheet').getBoundingClientRect()
  if (e.clientX - rect.left < gutter()) { hideTlHover(); return }
  const frame = clamp(timelineFrame(e.clientX), 0, Math.max(0, dur() - 1))
  const clipEl = e.target.closest('.clip')
  const c = clipEl ? clip(clipEl.dataset.id) : null
  const el = ensureTlHover()
  const thumb = el.querySelector('.tlThumb')
  el.querySelector('.tlTime').textContent = tc(frame, false) + ' · 第 ' + frame + ' 帧'
  let detailText = c ? name(c) : '时间标尺'
  if (c && clipOffline(c)) detailText += ' · 素材离线'
  else if (c && (c.rig || c.typeTrack || c.plane)) {
    const warn = motionIndex(c).warnings.find((b) => b.start <= frame && frame < b.end)
    if (warn) detailText += warn.kind === 'lost' ? ' · 跟踪缺口' : ' · 建议复核'
  }
  if (c && qc.key === qcKey()) {
    const issue = qc.rows.find((x) => x.clip === c.id && x.l != null && x.l <= frame && frame < x.r)
    if (issue) detailText += ' · ' + issue.msg
  }
  el.querySelector('.tlInfo').textContent = detailText
  const mediaClip = c && ['video', 'image', 'cutout'].includes(c.kind) && !clipOffline(c) ? c : null
  const a = mediaClip ? asset(mediaClip.asset) : null
  if (a) {
    thumb.hidden = false
    const sf = a.kind === 'image' ? 0 : Math.max(0, Math.floor(tmFrame(mediaClip, frame) / 4) * 4)
    const key = [a.digest || a.path, a.displayRotation || 0, sf, sf ? hz() : 0].join('|')
    const cached = tileCache.get(key)
    clearTimeout(tlHoverTimer)
    if (cached) {
      cached.then((url) => { if (typeof url === 'string' && !el.hidden) thumb.style.backgroundImage = 'url("' + url + '")' })
    } else {
      tlHoverTimer = setTimeout(() => {
        if (el.hidden || dragging || playing) return
        queueTile(thumb, a, sf)
        nextTile()
      }, 95)
    }
  } else {
    thumb.hidden = true
    thumb.style.backgroundImage = ''
  }
  el.hidden = false
  const box = el.getBoundingClientRect()
  const left = clamp(e.clientX - box.width / 2, 8, innerWidth - box.width - 8)
  const top = Math.max(8, e.clientY - box.height - 16)
  el.style.left = left + 'px'
  el.style.top = top + 'px'
})
$('#timeline').ondragover = (e) => e.preventDefault()
$('#timeline').ondrop = (e) => {
  e.preventDefault()
  const a = asset(e.dataTransfer.getData('text/plain'))
  if (a) place(a, timelineFrame(e.clientX), +(e.target.closest('.lane')?.dataset.track ?? 1))
}
$('#timeline').onwheel = (e) => {
  if (e.ctrlKey) {
    e.preventDefault()
    zoomTime(ppf * Math.exp(-e.deltaY * 0.002))
  }
}
let scrollTm
$('#timeline').onscroll = () => {
  cursor()
  // Content is buffered beyond the viewport. Keep continuous scrolling
  // populated, but do not rebuild the sheet on every trackpad event.
  if(!autoFit && !scrollTm && Math.abs($('#timeline').scrollLeft-paintedLeft)>128)
    scrollTm=requestAnimationFrame(()=>{
      scrollTm=0
      if(!dragging&&!autoFit)timeline()
    })
}
function layout() {
  const v = $('#viewer'),
    screen = $('#screen')
  const compact = innerWidth<1200 || innerHeight<720
  const margin = compact ? 10 : innerHeight>820 ? 17 : 25
  const scale = Math.min((v.clientWidth - 26) / p.width, (v.clientHeight - margin) / p.height) * zoom
  const w = p.width * scale,
    h = p.height * scale
  const mx = Math.max(0, (w - v.clientWidth) / 2 + 26),
    my = Math.max(0, (h - v.clientHeight) / 2 + 26)
  pan = [clamp(pan[0], -mx, mx), clamp(pan[1], -my, my)]
  Object.assign(screen.style, {
    width: w + 'px',
    height: h + 'px',
    left: (v.clientWidth - w) / 2 + pan[0] + 'px',
    top: (v.clientHeight - h) / 2 + pan[1] + 'px',
  })
  handles()
}
const scaleScreen = () => $('#screen').getBoundingClientRect().width / p.width
const point = (e) => {
  let r = $('#screen').getBoundingClientRect(),
    s = scaleScreen()
  return [(e.clientX - r.left) / s, (e.clientY - r.top) / s]
}
function geom(c) {
  if(c.lift&&!inLift(c))return null
  if (c.plane) return planeGeom(c)
  // An unchanged word is a region of the original film. The fitted
  // replacement font can have different ascenders and a different width.
  const source=c.kind==='patch' && c.usesOriginal && !c.cue && !c.slot?.dock &&
    !clip(c.parent)?.camera && !clip(c.parent)?.cue
  const hit=!source && letterBox(c)
  if(hit)return hit
  const a = asset(c.asset)
  const cue=(c.camera||c.cue&&mode!=='region')&&letterHitKey===p.revision+':'+T?letterBoxes._paths?.[c.id]:null
  let x = cue?.x??keyAt(c, 'x'),
    y = cue?.y??keyAt(c, 'y'),
    w,
    h,
    angle = cue?.angle??keyAt(c, 'angle'),
    scale = cue?.scale??keyAt(c, 'scale')
  if (c.kind === 'patch') {
    const dock = mode !== 'region' && c.slot?.dock,
      parent = dock ? {x:dock.x+dock.size[0]*dock.zoom/2,y:dock.y+dock.size[1]*dock.zoom/2,
        w:dock.size[0]*dock.zoom,h:dock.size[1]*dock.zoom,scale:dock.zoom,angle:0}:geom(clip(c.parent)),
      pose = wordPose(c),
      r = pose.rect,
      tilt = (pose.tilt * Math.PI) / 180
    const factor = parent.scale * pose.zoom
    const originalBounds = source || mode==='region'
    const u =
      (r[0] + r[2] / 2 - 0.5) * parent.w +
      (originalBounds ? 0 : (x * Math.cos(tilt) - y * Math.sin(tilt)) * factor)
    const v =
      (r[1] + r[3] / 2 - 0.5) * parent.h +
      (originalBounds ? 0 : (y * Math.cos(tilt) + x * Math.sin(tilt)) * factor)
    const theta = (parent.angle * Math.PI) / 180
    x = parent.x + u * Math.cos(theta) - v * Math.sin(theta)
    y = parent.y + u * Math.sin(theta) + v * Math.cos(theta)
    w = r[2] * parent.w
    h = r[3] * parent.h
    if (originalBounds) {
      scale = 1
      angle = 0
    } else if(cue?.size){w*=cue.size[0];h*=cue.size[1]}else if (c.text && !isWindow(c)) {
      w = c.width * factor
      h = Math.max(12, c.size * 1.18 * c.text.split('\n').length * factor)
    }
    angle += parent.angle + pose.tilt
  } else if (isType(c)) {
    // While a seek is pending keep only the authored box. The settled
    // hit region comes from the renderer (including alignment and runs).
    w=c.width
    h=c.size
  } else if(c.inside) {
    w=c.inside.w;h=c.inside.h
  } else if (a && a.w) {
    const s = Math.min(p.width / a.w, p.height / a.h)
    w = a.working?.[0]??a.w * s
    h = a.working?.[1]??a.h * s
    if (c.kind === 'cutout') {
      const r = keyAt(c, 'motion')
      const dx = (r[0] - c.rect[0] + (r[2] - c.rect[2]) / 2) * w * scale,
        dy = (r[1] - c.rect[1] + (r[3] - c.rect[3]) / 2) * h * scale
      const theta = (angle * Math.PI) / 180
      x += dx * Math.cos(theta) - dy * Math.sin(theta)
      y += dx * Math.sin(theta) + dy * Math.cos(theta)
      w *= r[2]
      h *= r[3]
    }
  } else return null
  return { x, y, w: w * scale, h: h * scale, angle, scale:cue?keyAt(c,'scale'):scale }
}
const boxStyle = ({ x, y, w, h, angle = 0 }) =>
  `left:${(100 * (x - w / 2)) / p.width}%;top:${(100 * (y - h / 2)) / p.height}%;width:${(100 * w) / p.width}%;height:${(100 * h) / p.height}%;transform:rotate(${angle}deg)`
function localPoint(pt, g) {
  const x = pt[0] - g.x,
    y = pt[1] - g.y,
    a = (g.angle * Math.PI) / 180
  return [(x * Math.cos(a) + y * Math.sin(a)) / g.w + 0.5, (y * Math.cos(a) - x * Math.sin(a)) / g.h + 0.5]
}
function target() {
  let c = current()
  if (c?.parent) c = clip(c.parent)
  return c && active(c) && ['video', 'image'].includes(c.kind)
    ? c
    : layers().find((c) => ['video', 'image'].includes(c.kind) && active(c) && !c.hidden)
}
function handles() {
  const el = $('#handles'),
    c = current()
  if (!c || c.id!==$('#nearby').dataset.id || playing || original || mode!=='select')
    delete $('#nearby').dataset.id
  el.innerHTML = ''
  $('#nearby').hidden = $('#wordHover').hidden = $('#scopePick').hidden = true
  if(typeSession){typeSession.render();return}
  letterHitRefresh()
  if (playing || original || agentKey() || ldPreview()) return
  if(mode==='pick')return tapOverlay(el)
  if (c && mode === 'select' && readOnlyReason(c)) return
  if(cueActive(c)&&mode==='select'&&active(c)){cueDraw(c,el);return}
  if(gradeActive(c)&&mode==='select'&&active(c)){
    if(gradeDesk.page==='local'&&c.grade?.ellipse)grPaintShape(c,c.grade.ellipse)
    return
  }
  if (mode === 'scan' && target()) {
    el.innerHTML = candidates
      .map(({ text, rect }, i) => {
        const g = geom({
          ...p.clips.find((c) => c.id === target().id),
          kind: 'patch',
          parent: target().id,
          rect,
          x: 0,
          y: 0,
          keys: {},
          scale: 1,
          angle: 0,
          motion: [],
        })
        return `<div class="box candidate" data-i="${i}" style="${boxStyle(g)}"><span>${esc(text)}</span></div>`
      })
      .join('')
    return
  }
  if (!['region', 'select'].includes(mode) || !c || c.hidden || !active(c) || !geom(c)) return
  if (
    mode !== 'region' &&
    ['patch', 'cutout'].includes(c.kind) &&
    c.coverage?.length &&
    !c.coverage.some(([a, b]) => a <= tmFrame(c,T) && tmFrame(c,T) < b)
  )
    return
  if (c.plane) {
    chartHandles(el, c)
    return nearText(c,el.querySelector('polygon'))
  }
  if (mode !== 'region' && c.typeTrack && !wordVisible(c)) return
  const g = geom(c)
  const rim=c.kind==='text' && mode==='select' && !isWindow(c)
  const knobs=[0,1,2,3].map(n=>`<i class="knob" data-n="${n}"></i>`).join('')
  const turn=mode==='region'?'<i class="turn" title="旋转原字范围 · Shift 吸附 5°"></i>':''
  // Give the selection some breathing room without enlarging the target
  // used for picking overlapping text, moving it, or testing adjacent layers.
  el.innerHTML=`<div class="box ${mode==='region'?'region':rim?'titleBox':''}" style="${boxStyle(g)}">${
    rim?'<div class="titleRim">'+knobs+'</div>':knobs+turn}</div>`
  nearText(c,rim?el.querySelector('.titleRim'):el.firstChild)
}
$('#viewer').addEventListener('pointerdown',e=>{
  if(e.target===$('#viewer') && e.button===0 && mode==='select' && !typeSession &&
     !playing && !agentKey() && !ldPreview() && !original && sel)select('')
})
$('#handles').onpointerdown = (e) => {
  e.preventDefault()
  stop()
  if (e.button === 1 || e.altKey) {
    const a = pan
    drag(e, (m) => {
      pan = [a[0] + m.clientX - e.clientX, a[1] + m.clientY - e.clientY]
      layout()
    }, m=>{if(m.type==='pointercancel'){pan=a;layout()}},true)
    return
  }
  if (e.button || original || agentKey() || ldPreview()) return
  let c = current()
  const a = point(e),
    box = e.target.closest('.box')
  if(mode==='pick')return tapDown(e,a)
  if(cueActive(c)&&mode==='select')return cueDown(e,c)
  if(gradeActive(c)&&['grOval','grSample'].includes(mode))return grPick(e,c,a)
  if (mode === 'scan' && box) return replaceDialog(candidates[+box.dataset.i])
  if (['scan', 'patch', 'cutout','cuePick'].includes(mode)) {
    const parent = target()
    if (!parent) return toast('请先选择画面中的视频或图片')
    const g = geom(parent),
      [x, y] = localPoint(a, g)
    if (x < 0 || x > 1 || y < 0 || y > 1) return toast('请在片段画面内框选')
    const picking = mode, key = tapKey(), from = observeScope()
    let rect
    drag(
      e,
      (m) => {
        if (picking !== mode || from !== observeScope()) return
        const b = point(m),
          [u, v] = localPoint(b, g).map((x) => clamp(x, 0, 1))
        rect = [Math.min(u, x), Math.min(v, y), Math.abs(x - u), Math.abs(y - v)]
        $('#handles').innerHTML =
          `<div class="box selection" style="${boxStyle({ x: (a[0] + b[0]) / 2, y: (a[1] + b[1]) / 2, w: Math.abs(a[0] - b[0]), h: Math.abs(a[1] - b[1]) })}"></div>`
      },
      async m => {
        if (m.type === 'pointercancel' || key !== tapKey() || picking !== mode ||
            from !== observeScope() || target()?.id !== parent.id) return handles()
        if (!rect || rect[2] * g.w < 4 || rect[3] * g.h < 4) {
          handles()
          return
        }
        if(picking==='cuePick')return cueDialog(parent,T,rect)
        if (picking === 'cutout') return cutBox(parent, T, rect)
        await replaceDialog({ rect, manualBox:true, evidence:'manual' })
      },true,
    )
    return
  }
  if (!box || (c && ['video', 'image'].includes(c.kind) && !e.target.classList.contains('knob'))) {
    const blocked = !!readOnlyReason(c)
    const hits = layers().filter(
      (k) =>
        active(k) &&
        !k.hidden &&
        !scopeReason(k) &&
        geom(k) &&
        (k.plane ? chartMap(geom(k).q).uv(a) : localPoint(a, geom(k))).every((x) => x >= 0 && x <= 1),
    )
    const words = hits.filter(k => isType(k) && k.text)
    if (blocked && words.length > 1 && $('#scopePanel')) return scopeChoose(beginDirect(),words)
    const hit = hits[0]
    if (hit?.id !== sel) select(hit?.id || '')
    c = current()
    if (blocked) return
  }
  if (!c || !geom(c)||gradeActive(c)) return
  if (readOnlyReason(c)) return scopeStopped()
  if (c.plane) return movePrint(e, c, a)
  const start = beginDirect()
  const g = geom(c),
    knob = e.target.dataset.n
  const region = c.kind === 'patch' && mode === 'region',
    parent = c.parent && geom(clip(c.parent))
  let update = null
  drag(
    e,
    (m) => {
      if (!sameDirect(start)) return
      const b = point(m)
      if (!update && Math.hypot(m.clientX - e.clientX, m.clientY - e.clientY) < 3) return
      $('#nearby').hidden = true
      let dx = b[0] - a[0],
        dy = b[1] - a[1]
      if (m.shiftKey) {
        if (Math.abs(dx) > Math.abs(dy)) dy = 0
        else dx = 0
      }
      const ng = { ...g }
      if (region) {
        const [ax, ay] = localPoint(a, parent),
          [bx, by] = localPoint(b, parent)
        const pose = wordPose(c)
        let [l, u, w, h] = pose.rect,
          tilt = pose.tilt
        if (e.target.classList.contains('turn')) {
          const angle = (q) => Math.atan2(q[1] - g.y, q[0] - g.x)
          tilt += ((angle(b) - angle(a)) * 180) / Math.PI
          if (m.shiftKey) tilt = Math.round(tilt / 5) * 5
          tilt = round((((tilt % 360) + 540) % 360) - 180)
        } else if (knob == null) {
          l = clamp(l + bx - ax, 0, 1 - w)
          u = clamp(u + by - ay, 0, 1 - h)
        } else {
          const [i, j] = localPoint(b, g),
            sx = knob % 2 ? 1 : -1,
            sy = +knob < 2 ? -1 : 1
          const nw = clamp(w * (1 + sx * (i - (sx + 1) / 2)), 0.005, 1)
          const nh = clamp(h * (1 + sy * (j - (sy + 1) / 2)), 0.005, 1)
          const tx = ((nw - w) * parent.w * sx) / 2,
            ty = ((nh - h) * parent.h * sy) / 2,
            r = (tilt * Math.PI) / 180
          l = clamp(l + (w - nw) / 2 + (tx * Math.cos(r) - ty * Math.sin(r)) / parent.w, 0, 1 - nw)
          u = clamp(u + (h - nh) / 2 + (tx * Math.sin(r) + ty * Math.cos(r)) / parent.h, 0, 1 - nh)
          w = nw
          h = nh
        }
        const rect = [l, u, w, h]
        update = { op: 'region', id: c.id, rect, tilt, t: T, pin: c.motion.length > 0 }
        Object.assign(ng, geom({ ...c, rect, tilt, motion: [], typeTrack: null }))
      } else if (knob != null) {
        const ratio = Math.hypot(b[0] - g.x, b[1] - g.y) / Math.max(1, Math.hypot(a[0] - g.x, a[1] - g.y))
        ng.w *= ratio
        ng.h *= ratio

        const newScale = clamp(round(ratio * g.scale), 0.01, 30)
        const values = { scale: newScale }
        if (c.kind === 'cutout') values.pivot = 'subject'
        update = { op: 'set', id: c.id, t: T, values }
      } else {
        ng.x += dx
        ng.y += dy
        update = { op: 'set', id: c.id, t: T, values: { dx, dy } }
      }
      const node = $('#handles .box')
      if (node) node.style.cssText = boxStyle(ng)
      showDisplacement(m.clientX,m.clientY,knob!=null || region ?
        Math.round(ng.w)+' × '+Math.round(ng.h) : 'X '+Math.round(ng.x)+'   Y '+Math.round(ng.y))
      pending = { t:T, original:region, rev:p.revision, id:++renderId, draft:update, gesture:start }
      pump()
    },
    (m) => {
      if (m.type === 'pointercancel' || !sameDirect(start)) return refresh()
      if (update) {
        if (knob == null && !region && !update.values.dx && !update.values.dy) return refresh()
        edit(update,{start}).catch(err=>{refresh();fail(err)})
      }
    },true,
  )
}
$('#viewer').addEventListener(
  'wheel',
  (e) => {
    if (!e.ctrlKey) return
    e.preventDefault()
    const levels = [1, 1.5, 2, 3]
    zoom = levels[clamp(levels.indexOf(zoom) + Math.sign(-e.deltaY), 0, 3)]
    if (zoom === 1) pan = [0, 0]
    layout()
    transport()
  },
  { passive: false },
)
$('#handles').ondblclick = (e) => {
  if(ldPreview())return $('#ldValue')?.focus()
  const c=current()
  if (readOnlyReason(c)) return
  if(c?.inside&&mode==='select'&&active(c)&&!original&&!agentKey()){
    const pt=point(e)
    if(localPoint(pt,geom(c)).every(u=>u>=0&&u<=1))
      return reelGo(c.id,e.altKey,pt).catch(fail)
  }
  if(isType(c)&&mode==='select'){
    const pt=point(e)
    const overlap=layers().some(k=>{
      if(k===c||!isType(k)||scopeReason(k))return false
      const g=geom(k)
      return g && (k.plane ? chartMap(g.q).uv(pt) : localPoint(pt,g)).every(x=>x>=0&&x<=1)
    })
    if(!overlap)return typeStart(e)
    return Promise.resolve(tapBegin()).then(()=>tapQuery(pt,null,true)).catch(fail)
  }
  if(mode==='select'&&!original&&!agentKey()&&['image','video'].includes(c?.kind)&&!gradeActive(c)){
    const pt=point(e)
    Promise.resolve(tapBegin()).then(()=>tapQuery(pt,c.id,true)).catch(fail)
  }
}
// The player and the retouch desk can finish RPCs out of order. Lease
// the shared staging area through putImageData, or use a private response.
let sharedFrame = null, playerBytes = 0, touchStart = null
// The player reserves only a canvas-sized prefix. A source edit may use
// the tail even when a slow seek is still in flight. Keep both leases
// until the consumer has synchronously copied the reply to its canvas.
function claimFrame(touch = false, whole = false) {
  if (!sharedFrame) return null
  const capacity = sharedFrame.byteLength
  if (touch) {
    if (touchStart !== null || playerBytes >= capacity) return null
    touchStart = playerBytes
    return Object.assign(() => { touchStart = null }, { offset: touchStart, limit: capacity - touchStart })
  }
  const limit = Math.min(whole === true ? capacity : whole || 4 * p.width * p.height, touchStart ?? capacity)
  if (playerBytes || !limit) return null
  playerBytes = limit
  return Object.assign(() => { playerBytes = 0 }, { limit })
}
if (window.chrome?.webview && window.ipc) {
  window.chrome.webview.addEventListener('sharedbufferreceived', (e) => {
    if (e.additionalData?.frameweft === 1) sharedFrame = e.getBuffer()
  })
  window.ipc.postMessage('surface')
}
// Still frames from the three bundled projects. The samples open through
// the ordinary document command, including the unsaved-work prompt.
const sampleProjects = {
  pierDemo: {
    image: 'pier', name: '晚风码头', title: '改招牌文字',
    hint: '双击「晚风码头」改第二块招牌',
  },
  coastDemo: {
    image: 'coast', name: '海岸手记', title: '编辑片头',
    hint: '双击「晨 光」改标题，选中标志换图',
  },
  prismDemo: {
    image: 'prism', name: '流光', title: '移动透明图形',
    hint: '拖动彩色图形，看看原来的位置',
  },
}
const projectShelf = { tab:'recent', list:false, sort:'time' }
try {
  projectShelf.list=localStorage.getItem('frameweft.home.layout')==='list'
  if(localStorage.getItem('frameweft.home.sort')==='name')projectShelf.sort='name'
} catch {}
function projectStamp(time) {
  if(!time || !Number.isFinite(+time))return ''
  const date=new Date(time), day=new Date()
  let label='今天'
  if(date.toDateString()!==day.toDateString()){
    day.setDate(day.getDate()-1)
    if(date.toDateString()!==day.toDateString())return date.toLocaleDateString('zh-CN',{
      year:date.getFullYear()===new Date().getFullYear()?undefined:'numeric',month:'long',day:'numeric',
    })
    label='昨天'
  }
  return label+' '+date.toLocaleTimeString('zh-CN',{hour:'2-digit',minute:'2-digit',hour12:false})
}
function startRecent(item,hero) {
  const path=esc(item.path), title=esc(item.name), [name,...version]=item.name.split(' · ')
  const date=projectStamp(item.time)
  const cover=item.image?.startsWith('data:image/jpeg;base64,')?
    `<img alt="" src="${esc(item.image)}">`:icon('file')
  const star=item.favorite?'取消收藏':'收藏工程'
  return `<div class="recentItem ${hero?'resumeLast':''}" data-recent>
      <button class="recentOpen" data-do="openRecent" data-path="${path}" title="${path}" aria-label="打开 ${title}${item.view?'，第 '+Number(item.view.t)+' 帧':''}">
        <span class="recentCover">${cover}${item.duration?'<time>'+esc(item.duration)+'</time>':''}</span>
        <span class="recentDetails">
          ${hero?'<span class="lastEdit">'+icon('refresh')+'上次打开</span>':''}
          <b class="cut">${hero?esc(name):title}</b>
          <small>${hero&&version.length?'<strong class="cut">'+esc(version.join(' · '))+'</strong>':''}${esc(item.format||'')}</small>
          <span class="recentWhen">${hero?'<em>'+icon('play')+'继续编辑</em>':''}${date}</span>
        </span>
      </button>
      <button class="ico starRecent" aria-label="${star} · ${title}" title="${star}" aria-pressed="${!!item.favorite}" data-do="favorite" data-path="${path}">${icon('star')}</button>
      <button class="ico recentMore" data-do="recentMenu" data-path="${path}" title="更多操作" aria-label="${title} · 更多操作" aria-haspopup="menu">${icon('more')}</button>
    </div>`
}
function buildStartScreen() {
  projectShelf.tab='recent'
  const samples=Object.keys(sampleProjects).filter(key=>desk.examples?.[key])
  const recovery=desk.copies?.[0]
  return `<div class="startShell">
    <nav class="startNav" aria-label="项目">
      <div class="brand"><img src="/mark.png" alt="">Frameweft${btn('new','plus','','新建工程  Ctrl+N')}</div>
      <div class="startOpen">${btn('openVideo','film','打开视频','选择本机视频')+btn('openProject','folder','打开工程','打开已有 .fw 工程')}</div>
      <button id="recentFilter" aria-pressed="true">${icon('clock')}最近项目</button>
      <button id="starFilter" aria-pressed="false">${icon('star')}已收藏</button>
      ${btn('copies','refresh','恢复工程'+(recovery?'<span class="copyCount">'+desk.copies.length+'</span>':''),'查看恢复副本')}
      <hr>
      ${samples.length?'<button id="sampleFilter" aria-pressed="false">'+icon('slate')+'示例工程</button>':''}
      ${btn('help','book','使用指南','使用说明  F1')}
      ${space+btn('studioSettings','tune','设置')+btn('shortcuts','keys','键盘快捷键')}
    </nav>
    <div class="projectsBody scroll">
      <div class="projectSearch">
        <h2 id="shelfTitle">最近项目</h2>
        <label>${icon('search')}<input id="recentSearch" type="search" autocomplete="off" aria-label="搜索工程名或路径" placeholder="搜索工程"><kbd>Ctrl F</kbd></label>
        <div class="shelfLayout" role="group" aria-label="显示方式">
          <button class="ico" id="shelfGrid" aria-label="网格视图" title="网格视图">${icon('grid')}</button>
          <button class="ico" id="shelfList" aria-label="列表视图" title="列表视图">${icon('list')}</button>
        </div>
      </div>
      ${recovery?`<button class="startRecovery" data-do="copies">${icon('refresh')}<span><b>有 ${desk.copies.length} 份未保存的副本</b><small class="cut">${esc(recovery.name)} · ${recoveryTime.format(recovery.time)}</small></span><em>查看并恢复</em></button>`:''}
      <div id="recentProjects"></div>
      <div class="startHero">${icon('film')}<h2>把视频或工程拖到这里</h2>
        <div class="row">${btn('open','file','选择文件','打开工程或视频  Ctrl+O','primary')+btn('new','plus','新建工程','设置画幅和帧率  Ctrl+N')}</div>
      </div>
      <div class="exampleShelf"><h3>示例工程</h3><div class="startCards">${samples.map(key=>{
        const {image,title,name,hint}=sampleProjects[key]
        return `<button class="startCard sampleShot" data-do="${key}" title="${esc(hint)}"><img alt="" src="/${image}.png"><b>${esc(name)}</b><small>${esc(title)}</small></button>`
      }).join('')}</div></div>
      <p id="emptyRecent" role="status" hidden></p>
    </div>
  </div>`
}
function filterRecent() {
  const body=$('.projectsBody'), {tab,list,sort}=projectShelf
  const q=$('#recentSearch').value.trim().toLowerCase()
  const all=recentProjects(), samples=tab==='sample', favorites=tab==='star'
  const fresh=!all.length && tab==='recent' && !q
  const which=document.activeElement, button=which?.dataset?.do, path=which?.dataset?.path
  for(const k of ['recent','star','sample'])$('#'+k+'Filter')?.setAttribute('aria-pressed',k===tab)
  $('#shelfTitle').textContent=samples?'示例工程':favorites?'已收藏':'最近项目'
  body.classList.toggle('listLayout',list)
  $('#shelfGrid').setAttribute('aria-pressed',!list)
  $('#shelfList').setAttribute('aria-pressed',list)
  $('.startHero').hidden=!fresh
  const records=all.filter(i=>(!favorites||i.favorite)&&(i.name+' '+i.path).toLowerCase().includes(q))
  const hero=tab==='recent' && !list && !q && records.shift()
  if(sort==='name')records.sort((a,b)=>a.name.localeCompare(b.name,'zh-CN',{numeric:true}))
  const grid=$('#recentProjects')
  grid.hidden=samples||(!hero&&!records.length)
  grid.innerHTML=grid.hidden?'':(hero?startRecent(hero,true):'')+(records.length?
    `<div class="recentHead"><h3>${favorites?'收藏的工程':q?'搜索结果':sort==='name'?'工程':'最近打开'}</h3>
      <label>${icon('sortList')}<select id="recentOrder" aria-label="工程排序">${option([['time','按打开时间'],['name','按工程名称']],sort)}</select>${icon('down')}</label></div>
      <div class="recentGrid">${records.map(r=>startRecent(r,false)).join('')}</div>`:'')
  if($('#recentOrder'))$('#recentOrder').onchange=e=>{
    projectShelf.sort=e.target.value
    try { localStorage.setItem('frameweft.home.sort',projectShelf.sort) } catch {}
    filterRecent()
    $('#recentOrder')?.focus()
  }
  if(path && button && !which.isConnected){
    const target=$$('.recentItem button').find(b=>b.dataset.path===path&&b.dataset.do===button)
    ;(target || $('.recentOpen') || $('#starFilter')).focus({preventScroll:true})
  }
  const showSamples=(samples||fresh) && $$('.sampleShot').filter(b=>{
    b.hidden=!b.textContent.toLowerCase().includes(q)
    return !b.hidden
  }).length
  $('.exampleShelf').hidden=!showSamples
  $('.exampleShelf h3').hidden=samples
  if($('.startRecovery'))$('.startRecovery').hidden=tab!=='recent'||!!q
  $('#emptyRecent').hidden=!grid.hidden||fresh||!!showSamples
  $('#emptyRecent').textContent=favorites&&!q?'还没有收藏。点工程封面上的星标即可收藏。':'没有匹配的工程'
}
function bindProjectShelf() {
  $('#recentSearch').oninput=filterRecent
  for(const key of ['sample','star','recent']){
    const b=$('#'+key+'Filter')
    if(b)b.onclick=()=>{
      projectShelf.tab=key
      $('#recentSearch').value=''
      filterRecent()
      $('.projectsBody').scrollTop=0
      surfaceEnter($('.projectsBody'),'entry')
    }
  }
  for(const layout of ['Grid','List'])$('#shelf'+layout).onclick=()=>{
    projectShelf.list=layout==='List'
    try { localStorage.setItem('frameweft.home.layout',layout.toLowerCase()) } catch {}
    filterRecent()
    surfaceEnter($('#recentProjects'),'shelf')
  }
  filterRecent()
  surfaceEnter($('.projectsBody'),'entry')
}
function missingAtPlayhead() {
  if (!state?.missing?.length || !p?.clips?.length) return []
  const found = new Map()
  const inspect = (c) => {
    if (!c || c.hidden || c.kind === 'audio') return
    if (c.asset && state.missing.includes(c.asset)) {
      const a = asset(c.asset)
      if (a) found.set(a.id, a)
    }
    if (c.parent) inspect(clip(c.parent))
  }
  for (const c of layers()) if (active(c, T)) inspect(c)
  return [...found.values()]
}
function refresh() {
  observeScope()
  if(typeSession)return
  sourceCaption()
  if(agent.open && !playing) agentScope()
  handles()
  cursor(playing)
  const hasVisual = !!p.clips.find((c) => c.kind !== 'audio')
  const blankHome = !p.clips.length && !p.assets.length && !agent.open && !document.body.classList.contains('withLanguage')
  const wasBlank = document.body.classList.contains('blank')
  document.body.classList.toggle('blank', blankHome)
  if (wasBlank !== blankHome) {
    resizeDesk()
  }
  $('#empty').hidden = hasVisual
  if (!hasVisual) {
    const drop = $('#empty')
    const key = [
      blankHome,
      p.clips.length,
      desk.copies?.length || 0,
      Object.keys(desk.examples || {}).filter((k) => desk.examples[k]).join(','),
      recentProjects().map((x) => x.path).join('|'),
    ].join('::')
    if (drop.dataset.blank !== key) {
      drop.dataset.blank = key
      drop.classList.toggle('startHome', blankHome)
      drop.innerHTML = blankHome
        ? buildStartScreen()
        : icon('film') +
          '<b>拖入视频或图片到时间线</b><div class="row">' +
          btn('import', 'plus', '导入并开始编辑', '导入并添加到时间线  Ctrl+I', 'primary') +
          btn('open', 'file', '打开工程', '打开工程  Ctrl+O', 'alt') +
          '</div>'
      if(blankHome)bindProjectShelf()
    }
  }
  const missing = hasVisual ? missingAtPlayhead() : []
  const missEl = $('#missingMedia')
  if (missEl) {
    missEl.hidden = !missing.length
    if (missing.length) {
      const names = missing.map((a) => a.name).join('、')
      const onlyVideo = missing.every((a) => a.kind === 'video')
      const mKey = missing.map((a) => a.id).join(',')
      if (missEl.dataset.key !== mKey) {
        missEl.dataset.key = mKey
        missEl.innerHTML = `<div class="missingCard">
          <div class="missingIcon">${icon('film')}</div>
          <h3>找不到原始${onlyVideo ? '视频' : '素材'}</h3>
          <p><b>${esc(names)}</b> 可能已被移动、重命名或删除。</p>
          <div class="row">
            <button class="primary" data-do="relinkMissing" data-asset="${esc(missing[0].id)}">${icon('file')}重新定位素材</button>
            ${btn('relinkFolder', 'file', '从文件夹查找', '在指定文件夹中批量匹配原素材', 'alt')}
          </div>
        </div>`
      }
    }
  }
  $('#screen').hidden = !$('#empty').hidden
  if (!dur()) return
  pending = {
    t: T,
    original: original || (cueActive()&&cueDesk.tool==='pin'&&!playing) || ['scan', 'patch', 'region','cuePick'].includes(mode),
    rev: p.revision,
    play: playing ? playingId : null,
    assistant:agentKey(),language:ldPreview(),
    scope:gradeActive(),colorBefore:gradeActive()&&!original&&!agentKey()&&!ldPreview()&&gradeDesk.before!=='@mask'?gradeDesk.before:'',
    colorMask:gradeActive()&&!original&&!agentKey()&&!ldPreview()&&gradeDesk.before==='@mask'?sel:'',
    preview: playing ? playbackQuality : dragging ? 'scrub' : 'full',
    id: ++renderId,
  }
  pump()
}
let canvasFlight = null
async function pump() {
  if (!pending) return
  if (rendering) {
    // Keep rendering intermediate samples during a sweep. On reversal,
    // discard a seek which would take the picture past the new pointer.
    const turned = canvasFlight?.preview==='scrub' && pending.preview==='scrub' &&
      (canvasFlight.t-canvasFlight.from)*(pending.t-canvasFlight.t)<0
    if (canvasFlight && !playing && !pending.draft && !canvasFlight.draft &&
        (!dragging || canvasFlight.preview !== 'scrub' || turned) && canvasFlight.t !== pending.t &&
        !canvasFlight.retired) {
      window.ipc?.postMessage('supersede:' + canvasFlight.id)
      canvasFlight.retired = true
    }
    return
  }
  rendering = true
  const req = canvasFlight = pending
  pending = null
  const releaseFrame=claimFrame()
  const last = Number($('#canvas').dataset.frame)
  req.from = last
  const jog = req.preview === 'scrub' && !req.exact && dragging &&
    Number.isSafeInteger(last) && Math.abs(last-req.t)>1 ? last : undefined
  try {
    const buf = await rpc(
      'frame',
      { ticket:req.id,t: req.t,jog,settled:req.play==null && req.preview==='full',scope:!!req.scope,colorBefore:req.colorBefore,colorMask:req.colorMask, assistant:req.assistant, language:req.language, original: req.original, quality: req.preview, shared: !!releaseFrame, capacity: releaseFrame?.limit, draft: req.draft },
      true,
    )
    if (
      !req.retired && req.rev === p.revision &&
      (req.id === renderId ||
        // Keep completed samples moving under the pointer. This identity
        // cannot be shared by two drags, even on the same object and frame.
        (req.gesture && dragging && req.gesture===pending?.gesture && sameDirect(req.gesture)) ||
        (req.draft?.op==='grade'&&pending?.draft?.op==='grade'&&req.draft.id===sel&&req.t===T&&req.colorMask===pending.colorMask) ||
        (playing && req.play === playingId) ||
        (req.preview === 'scrub' && dragging && pending?.preview === 'scrub' && req.original===pending.original &&
          req.language===pending.language && req.assistant===pending.assistant && req.rev===pending.rev))
    ) {
      const [w, h] = new Uint32Array(buf, 0, 2),
        cv = $('#canvas'), header = jog == null ? 8 : 16,
        shown = jog == null ? req.t : Number(new DataView(buf).getBigInt64(8,true))
      if (cv.width !== w || cv.height !== h) {
        cv.width = w
        cv.height = h
      }
      cv.getContext('2d', { alpha: false }).putImageData(
        new ImageData(
          buf.byteLength === header + (req.scope ? 13184:0)
            ? new Uint8ClampedArray(sharedFrame, 0, 4 * w * h)
            : new Uint8ClampedArray(buf,header,w*h*4),
          w,
          h,
        ),
        0,
        0,
      )
      if(req.scope)grShowScope(new Uint8Array(buf,buf.byteLength-13184))
      cv.dataset.frame = shown
      cv.dataset.proposal = req.assistant || ''
      if (!req.original && !req.draft && !req.assistant && !req.language &&
          req.play == null && shown === req.t && req.id === renderId) {
        rememberScope(shown)
        if (desk.cover && !req.colorBefore && !req.colorMask) captureRecentFrame(shown)
      }
      // Keep the actual sample visible while a precise replacement is in flight.
      const hint=$('#seekHint')
      if(req.preview==='scrub'){
        hint.textContent='拖动预览 · 第 '+shown+' 帧'
        hint.hidden=false
      }else if(!hint.hidden)hint.hidden=true
      // Catch up if the user holds the mouse stationary. Pointer-up always
      // makes a separate, full-quality request, even at the same instant.
      if (shown !== req.t && req.id===renderId) setTimeout(()=>{
        if (dragging && req.id===renderId && req.rev===p.revision && T===req.t && !playing) {
          pending={...req,id:++renderId,exact:true}
          pump()
        }
      },55)
    }
  } catch (e) {
    if (req.id !== renderId && !(playing && req.play === playingId)) return
    stop(false)
    fail(e)
  } finally {
    releaseFrame?.()
    canvasFlight = null
    rendering = false
    if (pending) pump()
  }
}
function seek(f, update = true) {
  // This seek issues the only full quality repaint, even during playback.
  stop(false)
  T = clamp(f, 0, Math.max(0, dur() - 1))
  if (mode === 'scan') {
    mode = 'select'
    tools()
  }
  refresh()
  cursor(true)
  if (update || (!playing && !!readOnlyReason() !== !!$('#scopePanel'))) inspector()
}
let scheduleAudio = null
function stop(repaint = true) {
  ldEnd()
  if (!playing) return
  ++playingId
  playing = false
  const stopped = ++renderId
  pending = null
  if (repaint)
    queueMicrotask(() => {
      if (!playing && renderId === stopped) refresh()
    })
  mxKill()
  transport()
  handles()
  inspector()
}
async function play(until = null) {
  ldEnd()
  if (playing) {
    stop()
    return
  }
  if (!dur()) return
  await chain
  const restart = T >= dur() - 1
  if (restart) T = 0
  const leaveTool = mode !== 'select'
  if (leaveTool) {
    mode = 'select'
    tools()
    inspector()
  }
  const id = ++playingId,
    from = T
  playing = true
  inspector()
  transport()
  function display(n) {
    T = n
    const c = current()
    if (c?.rig || c?.typeTrack || c?.plane) updateMotionRead()
    refresh()
  }
  // The first clock tick still equals 'from'. On replay the canvas still
  // contains the previous last frame, so request frame zero immediately.
  if (restart || leaveTool) display(from)
  else handles()
  let origin
  try {
    audioCtx ??= new AudioContext({ sampleRate: 48000 })
    await audioCtx.resume()
    origin=await mxClock(id,from)
  } catch (e) {
    fail(e)
  }
  if (id !== playingId) return
  const wall = performance.now()
  function tick() {
    if (id !== playingId) return
    const dt = origin == null ? (performance.now() - wall) / 1000 : Math.max(0, audioCtx.currentTime - origin)
    if(mxActive())mxLevels()
    const n = from + Math.floor(dt * hz())
    const last=until==null?dur():Math.min(dur(),until)
    if (n >= last) {
      seek(last - 1)
      return
    }
    if (n !== T) display(n)
    requestAnimationFrame(tick)
  }
  tick()
}
