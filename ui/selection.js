// Keep the frame the user actually saw, never a speculative seek or a
// neighbouring pose. A small copy cannot be overwritten by the next paint.
const scopeFrames = new Map()
function rememberScope(frame) {
  const c = current()
  if (!c || !isObject(c) || frame !== T || readOnlyReason(c) || mode !== 'select') return
  const old = scopeFrames.get(c.id)
  if (old?.t === T && old.revision === p.revision) return
  const canvas = document.createElement('canvas')
  canvas.width = 512
  canvas.height = Math.round(512 * p.height / p.width)
  canvas.getContext('2d').drawImage($('#canvas'),0,0,canvas.width,canvas.height)
  scopeFrames.delete(c.id)
  scopeFrames.set(c.id, {t:T, source:tmFrame(c,T), revision:p.revision, canvas})
  if (scopeFrames.size > 8) scopeFrames.delete(scopeFrames.keys().next().value)
}
function scopeDestination(c) {
  const last = scopeFrames.get(c.id)
  if (last && !scopeReason(c,last.t) && tmFrame(c,last.t) === last.source) return last.t
  // The engine has already mapped disjoint observations to the timeline.
  // Include the first frame after a zero-opacity fade and opacity key edges.
  const times = new Set()
  for (const [a,b] of objectVisits(c)) {
    if (a >= b) continue
    times.add(clamp(T,a,b-1))
    times.add(a)
    if (a+1 < b) times.add(a+1)
    times.add(b-1)
  }
  for (const [f] of c.keys.opacity || [])
    for (const t of tmTimes(c,f)) for (const d of [0,1,-1]) times.add(t+d)
  let best
  for (const t of times)
    if ((best == null || Math.abs(T-t) < Math.abs(T-best)) && !scopeReason(c,t)) best=t
  return best
}
function scopeKind(c) {
  if (c.plane && c.text && !c.plane.decal) return '招牌'
  if (c.kind==='text') return '标题'
  return isType(c) && c.text ? (c.kind === 'caption' ? '字幕' : '文字') : '图层'
}
function scopeRange(c) {
  return objectVisits(c).map(([a,b]) => a === b-1 ? String(a) : a+'–'+lastFrame(b)).join('、') || '暂无有效帧'
}
function scopeStopped() {
  const panel = $('#scopePanel')
  if (panel) panel.querySelector('button:not(:disabled)')?.focus()
  else toast('目标或画面已变化，未应用这次操作')
  return false
}
function scopeFocus() {
  const el = $('#controls .selectionBar') || $('#scopePanel button:not(:disabled)') || $('#controls')
  if (el.tagName !== 'BUTTON') el.tabIndex = -1
  el.focus()
}
function scopeChoose(start, choices) {
  if (!sameDirect(start)) return scopeStopped()
  if (!choices.length) return tapBegin()
  function choose(id) {
    if (!sameDirect(start) || !clip(id) || readOnlyReason(clip(id))) return scopeStopped()
    select(id)
    scopeFocus()
  }
  if (choices.length === 1) return choose(choices[0].id)
  const panel = $('#scopePanel')
  panel.innerHTML = '<div class="between"><h3>选择当前画面</h3><button id="scopeBack">取消</button></div>'
  for (const c of choices) panel.append(scopeChoice(c,choose))
  $('#scopeBack').onclick = () => {
    inspector()
    $('#scopeCurrent')?.focus()
  }
  panel.querySelector('.scopeChoice').focus()
  surfaceEnter(panel,'shelf')
  panel.onkeydown=e=>{
    if(e.isComposing || e.ctrlKey || e.metaKey || e.altKey)return
    const list=[...panel.querySelectorAll('.scopeChoice')], i=list.indexOf(e.target)
    if(e.key==='Escape'){
      e.preventDefault()
      e.stopPropagation()
      $('#scopeBack').click()
    }else if(i!==-1 && ['ArrowUp','ArrowDown','Home','End'].includes(e.key)){
      e.preventDefault()
      e.stopPropagation()
      const to=e.key==='Home'?0:e.key==='End'?list.length-1:(i+list.length+(e.key==='ArrowDown'?1:-1))%list.length
      list[to].focus()
    }
  }
}
async function scopeThumbnail(host,c,t) {
  const seen = scopeFrames.get(c.id)
  if (seen && (t == null || (seen.t === t && seen.revision === p.revision))) {
    host.title = '上次可见 · 第 '+seen.t+' 帧'
    host.replaceChildren(seen.canvas)
    return
  }
  if (t == null) return
  const base = p.revision, epoch = state.epoch
  try {
    const thumb=await projectFrameCanvas(t)
    if (!host.isConnected || epoch !== state.epoch || p.revision !== base || sel !== c.id) return
    host.title = '第 '+t+' 帧'
    host.replaceChildren(thumb)
  } catch {
    // Leave the explicit unavailable label. Never show the current frame as a fallback.
  }
}
function scopeDescription(c, why) {
  const kind = scopeKind(c)
  const reasons = {
    outside:['范围外','所选'+kind+'不在当前帧'],
    visit:['范围外','当前时间未经过所选片段'],
    gap:['跟踪缺口','此帧缺少可靠的跟踪位置'],
    hidden:['已隐藏','所选图层已隐藏'],
    parentHidden:['已隐藏','上级图层已隐藏'],
    suppressed:['未显示','此模板槽位已停用'],
    transparent:['全透明','所选图层在此帧完全透明'],
    parentTransparent:['全透明','上级图层在此帧完全透明'],
    absent:['未显示','此帧未显示所选对象'],
    missing:['素材离线','请先重新定位原始素材'],
    original:['对照只读','正在查看原片'],
    preview:['预览只读','请先返回工作版本'],
    playing:['播放中','暂停后再编辑'],
    unknown:['待核实','无法确认此帧的位置'],
  }
  return reasons[why] || reasons.unknown
}
function scopePanel(c, why) {
  const kind = scopeKind(c), title = objectDisplay(c)
  const [badge, message] = scopeDescription(c,why)
  const el = $('#controls'), start = beginDirect()
  $('#info').innerHTML = icon(kindIcon(c.kind))+'<strong>'+kind+'</strong>'+space+
    '<span class="scopeFlag">'+icon('locked')+badge+'</span>'
  if (['playing','original','preview'].includes(why)) {
    el.innerHTML = '<div id="scopePanel"><b class="cut">'+esc(title)+'</b><span>'+message+'</span>'+
      (why === 'playing' ? btn('play','pause','暂停') : why === 'original' ? btn('compare','compare','结束对照','返回合成画面  O','alt') : '')+'</div>'
    return
  }
  const dest = scopeDestination(c), range = scopeRange(c)
  const back = '回到所选'+kind
  const spans=objectVisits(c), frame=spans.length===1?spans[0]:null
  const scopeHint={
    outside:'返回所选'+kind+'，或留在当前时间改选画面中的'+(isType(c)?'文字。':'图层。'),
    visit:'此处未经过所选片段。返回最近可见帧继续编辑。',
    gap:'此处没有可靠位置。可返回已跟踪的帧，或在这里修复。',
    hidden:'显示图层后再编辑内容。',
    unknown:'未找到足够信息。请检查图层或改选当前画面。',
  }[why]
  let repair = ''
  if (why === 'hidden') repair = btn('hide','eye','显示所选图层','仅显示此图层','alt')
  if (why === 'parentHidden' || why === 'parentTransparent') repair = '<button id="scopeParent">查看上级图层</button>'
  if (why === 'gap' && active(c))
    repair = c.plane ? btn('planeKey','edit','校正四角') : c.typeTrack ? btn('typeKey','pin','补参考帧') :
      c.rig ? btn('reselect','pin','补参考帧') : ''
  if (why === 'transparent')
    repair = field('opacity','不透明度 %',keyAt(c,'opacity')*100,0,100)+
      pair(field('fadeIn','淡入',c.fadeIn,0,c.len)+field('fadeOut','淡出',c.fadeOut,0,c.len))
  if (why === 'missing') repair = btn('relinkMissing','file','重新定位素材','查找缺失的媒体','alt')
  el.innerHTML = `<div id="scopePanel" data-reason="${why}" data-id="${esc(c.id)}">
    <div class="between"><b class="cut" title="${esc(title)}">${esc(title)}</b><small>所选图层</small></div>
    <div class="scopeThumb" role="img" aria-label="${esc(title)} 的画面缩略图">暂无可核实画面</div>
    <div class="scopeRange" title="有效帧 · ${range}"><small>${icon('clock')}有效帧</small><span class="cut">${range}</span>
      ${frame?'<time>'+tc(frame[0],false)+icon('timeArrow')+tc(frame[1]-1,false)+'</time>':''}</div>
    <strong role="status">${icon('caution')}${message}</strong>
    ${scopeHint?'<div class="scopeHint">'+scopeHint+'</div>':''}
    ${dest == null ? '' : `<button class="primary" id="scopeReturn" title="${back} · 第 ${dest} 帧">${icon('locate')}${back}<span>${dest} 帧</span></button>`}
    <button id="scopeCurrent">${icon('scan')}选择当前画面${isType(c)?'文字':''}</button>${repair}
  </div>`
  el.scrollTop = 0
  if (why === 'missing') {
    const offline = [c,clip(c.parent)].find(layer=>layer?.asset && state.missing.includes(layer.asset))
    if (offline) el.querySelector('[data-do=relinkMissing]').dataset.asset=offline.asset
  }
  scopeThumbnail($('.scopeThumb'),c,dest)
  surfaceEnter($('#scopePanel'),'inspector')
  if ($('#scopeParent')) $('#scopeParent').onclick = () => select(c.parent)
  if ($('#scopeReturn')) $('#scopeReturn').onclick = () => {
    if (!sameDirect(start) || scopeReason(c,dest)) return scopeStopped()
    seek(dest)
    scopeFocus()
  }
  $('#scopeCurrent').onclick = () => {
    const matches = layers().filter(q => q.id !== sel && isObject(q) && !readOnlyReason(q) &&
      (isType(c) && c.text ? isType(q) && q.text : objectCategory(c) === objectCategory(q)))
    scopeChoose(start,matches)
  }
}

// Crop only the frame currently on the monitor. Identical words can have
// different origins, so keep the track and the effective spans beside it.
function scopeChoice(c, choose) {
  const button = document.createElement('button')
  button.className = 'scopeChoice'
  button.dataset.id = c.id
  button.innerHTML = '<span class="cut">'+esc(objectDisplay(c))+'</span><small>轨道 '+(c.track+1)+' · 第 '+scopeRange(c)+' 帧</small>'
  button.title = objectDisplay(c)+' · '+c.id
  button.onclick = () => choose(c.id)
  const frame = $('#canvas')
  if (+frame.dataset.frame !== T || !active(c)) return button
  const box = geom(c)
  if (!box) return button
  const thumb = document.createElement('canvas')
  thumb.width = 132
  thumb.height = 88
  const w = Math.max(box.w, box.h*1.5) * 1.3
  const h = w/1.5
  const sx = frame.width / p.width, sy = frame.height / p.height
  thumb.getContext('2d').drawImage(frame,(box.x-w/2)*sx,(box.y-h/2)*sy,w*sx,h*sy,0,0,132,88)
  button.prepend(thumb)
  return button
}
