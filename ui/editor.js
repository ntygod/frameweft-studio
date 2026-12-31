// The project and its direct text edit have independent undo histories.
function markTextDraft(id, changed, text) {
  const segment = $$('#sheet .clip').find(node => node.dataset.id === id)
  segment?.classList.toggle('textDraft',changed)
  $('#project').classList.toggle('hasTextDraft',changed)
  const label = segment?.querySelector('.name .cut')
  if (label) {
    label.textContent = changed ? text || '擦除文字' : name(clip(id))
    segment.setAttribute('aria-label',label.textContent + (changed ? '，文字草稿' : ''))
  }
}

// Position against the actual transformed bounds, including rotated words.
// When neither edge has room, keep the inspector and double-click available.
function nearText(c, node) {
  if (!node || mode!=='select' || !isType(c) || c.plane?.decal || screenArtwork(c) || dragging) return
  const viewer=$('#viewer').getBoundingClientRect(), box=node.getBoundingClientRect()
  if (box.left>=viewer.right || box.right<=viewer.left || box.top>=viewer.bottom || box.bottom<=viewer.top) return
  const shelf=$('#nearby')
  const changed=shelf.dataset.id!==c.id || shelf.dataset.revision!==String(p.revision)
  if (changed) {
    shelf.dataset.id=c.id
    shelf.dataset.revision=p.revision
    shelf.innerHTML =
      btn(c.plane?'artOpen':'editHere','edit',c.plane?'正视编辑':'编辑文字')+
      sep+btn('copy','copy','','复制图层  Ctrl+D')+btn('textMenu','more','','更多文字操作')
  }
  const offset=14, height=40
  const top=box.bottom+offset+height<=viewer.bottom-6 ? box.bottom+offset : box.top-offset-height
  if (top<viewer.top+6 || top+height>viewer.bottom-6) return
  shelf.hidden=false
  if (changed) surfaceEnter(shelf,'shelf')
  const center=(box.left+box.right)/2-viewer.left, w=shelf.offsetWidth
  shelf.style.left=clamp(center-w/2,6,viewer.width-w-6)+'px'
  shelf.style.top=top-viewer.top+'px'
}
// A hint is only offered for a known text layer in the actual frame. Other
// footage is picked explicitly and may have no reliable text recognition.
function clearWordHover(e) {
  if(e?.relatedTarget?.closest?.('#scopePick'))return
  $('#wordHover').hidden=$('#scopePick').hidden=true
}
function offerFrameWord(hint,at) {
  const chip=$('#scopePick')
  const start=beginDirect()
  const box=(hint.querySelector('polygon')||hint).getBoundingClientRect()
  const stage=$('#viewer').getBoundingClientRect()
  chip.innerHTML=icon('scan')+'选择画面文字'
  chip.hidden=false
  const x=(box.left+box.right-chip.offsetWidth)/2-stage.left
  const top=box.bottom+chip.offsetHeight+16<stage.bottom?box.bottom+9:box.top-chip.offsetHeight-9
  if(top<stage.top+2 || top+chip.offsetHeight>stage.bottom-2){chip.hidden=true;return}
  chip.style.left=clamp(x,4,stage.width-chip.offsetWidth-4)+'px'
  chip.style.top=(top-stage.top)+'px'
  chip.onclick=()=>{
    clearWordHover()
    if(!sameDirect(start)||!$('#scopePanel'))return scopeStopped()
    const words=layers().filter(c=>{
      if(!isType(c)||!c.text||scopeReason(c))return false
      const g=geom(c)
      return g && (c.plane?chartMap(g.q).uv(at):localPoint(at,g)).every(k=>k>=0&&k<=1)
    })
    if(words.length)scopeChoose(start,words)
    else scopeStopped()
  }
  surfaceEnter(chip,'shelf')
}
$('#scopePick').addEventListener('pointerleave',clearWordHover)
$('#handles').addEventListener('pointerleave',clearWordHover)
$('#handles').addEventListener('pointermove',e=>{
  const hint=$('#wordHover')
  const previous=hint.hidden?null:hint.dataset.target
  if (dragging || e.buttons || playing || mode!=='select' || original || agentKey() || ldPreview() ||
    +$('#canvas').dataset.frame!==T) return clearWordHover()
  const chip=$('#scopePick')
  if(!chip.hidden){
    const rect=chip.getBoundingClientRect()
    if(e.clientX>=rect.left && e.clientX<=rect.right && e.clientY>=rect.top-11 && e.clientY<=rect.bottom+11)return
  }
  const pt=point(e)
  for (const c of layers()) {
    if (!isType(c) || !c.text || scopeReason(c)) continue
    const g=geom(c)
    if (!g || !(c.plane?chartMap(g.q).uv(pt):localPoint(pt,g)).every(x=>x>=0&&x<=1)) continue
    if (sel===c.id) return clearWordHover()
    if(previous===c.id)return
    chip.hidden=true
    hint.style.cssText=c.plane?'inset:0':boxStyle(g)
    hint.classList.toggle('planar',!!c.plane)
    hint.innerHTML=c.plane?'<svg class="plane-handle" viewBox="0 0 '+p.width+' '+p.height+'"><polygon points="'+g.q.map(p=>p.join(',')).join(' ')+'"/></svg>':''
    hint.hidden=false
    hint.dataset.target=c.id
    surfaceEnter(hint,'hover')
    if($('#scopeCurrent'))offerFrameWord(hint,pt)
    return
  }
  clearWordHover()
})

// A small display log, never a second undo stack. A row can label a history
// step only when both revisions match the transition returned by the editor.
const editLog = { rows:[], cursor:0 }
function editSummary(prior, record) {
  const {op,id,values} = record || {}
  const here = id && clip(id)
  const target = here || prior
  const short = s => Array.from((s || '').replace(/\s+/g,' ').trim().slice(0,100)).slice(0,44).join('')
  const word = prior && here && (prior.text !== here.text)
  const kind = target ? scopeKind(target) : '工程'
  let title = {
    move:'移动图层',trim:'裁剪片段',split:'分割片段',track:'添加轨道',delete:'删除图层',
    grade:'调整色彩',mix:'调整声音',keys:'调整关键帧',multiple:'批量修改',import:'导入素材',
    set:'调整'+kind, typeset:record?.repair?'应用文字与修复':'修改'+kind,
  }[op]
  if (values && 'hidden' in values) title = values.hidden?'隐藏图层':'显示图层'
  if (values && 'locked' in values) title = values.locked?'锁定图层':'解锁图层'
  const detail = word ? (short(prior.text)||'空白')+' → '+(short(here.text)||'空白') :
    here ? short(objectDisplay(here)) : short(prior?.text)
  return {title:title || '修改'+kind, detail, id}
}
function observeHistory(previous, reset, record, group, prior) {
  const {rows} = editLog
  function clear() {
    rows.length = editLog.cursor = 0
  }
  if (reset || !previous || previous.epoch !== state.epoch) return clear()
  const base = previous.p.revision, after = p.revision
  if (after === base) return
  const undo = record?.op==='undo'
  if (undo || record?.op==='redo') {
    const row = rows[editLog.cursor-(undo?1:0)]
    if (!row || row.base!==(undo?after:base) || row.after!==(undo?base:after)) return clear()
    editLog.cursor += undo ? -1 : 1
    const label = clip(row.id)?.text
    const suffix = label ? '「'+Array.from(label.slice(0,40).replace(/\s+/g,' ')).slice(0,14).join('')+(Array.from(label.slice(0,40)).length>14?'…':'')+'」' : ''
    return (undo?'已撤销':'已重做')+' · '+row.title+suffix
  }
  if (!state.canUndo) return clear()
  rows.length = editLog.cursor
  const last = rows.at(-1)
  const entry = editSummary(prior, record)
  // Consecutive slider/input gestures share one undo until saved.
  if (group && group===last?.group && last.after===base && previous.dirty && !previous.canRedo) {
    Object.assign(last,entry,{after})
  } else {
    rows.push({...entry,base,after,group})
    if (rows.length>50) rows.shift()
  }
  editLog.cursor = rows.length
}
async function showEditHistory() {
  await chain
  if (dlg.open || typeSession) return
  const {epoch,canUndo,canRedo} = state, revision = p.revision
  const {rows,cursor} = editLog
  const entries = rows.map(({title,detail},i)=>{
    const current = i===cursor-1, undone = i>=cursor
    return `<li class="${undone?'undone':''}" ${current?'aria-current="step"':''}>
      <span>${icon(undone?'redo':current?'check':'history')}</span>
      <div><b>${esc(title)}</b>${detail?`<div class="cut" title="${esc(detail)}">${esc(detail)}</div>`:''}</div>
      <small>${undone?'已撤销':current?'当前':''}</small></li>`
  }).reverse().join('')
  const body = `<div class="editRange"><span>本次打开 · 最近 ${rows.length} 项</span>
    <span>${state.dirty?'尚未保存':state.path?'已保存':''}</span></div>` +
    (entries ? `<ol class="editRecords" tabindex="0" aria-label="按时间倒序排列">${entries}</ol>` :
      note(canUndo || canRedo ? '较早的操作未在这里记录。':'还没有应用修改。'))
  const result = modal('编辑记录',body,[['','关闭'],['undo','撤销一步'],['redo','重做一步']])
  dlg.querySelector('[data-end=undo]').disabled = !canUndo
  dlg.querySelector('[data-end=redo]').disabled = !canRedo
  dlg.querySelector('[aria-current=step]')?.scrollIntoView({block:'nearest'})
  const choice = await result
  if (choice && epoch===state.epoch && revision===p.revision) await action(choice)
  if (!dlg.open) $('#history [data-do=editHistory]')?.focus({preventScroll:true})
}

function textFeedback(message, command) {
  toast(message,2600,p.revision)
  const button = document.createElement('button')
  button.dataset.do = command
  button.textContent = command === 'undo' ? '撤销' : '重做'
  const node=$('#toast')
  node.dataset.feedback=command
  node.insertAdjacentHTML('afterbegin',icon(message.startsWith('已撤销')?'undo':message.startsWith('已重做')?'redo':'check'))
  node.append(button)
}

async function resolveTextDraft(task) {
  const draft = typeSession
  if (!draft) return true
  if (draft.busy || draft.composing || dlg.open) return false
  if (!draft.changed) return draft.cancel()
  const answer = await modal('保留文字草稿？', note('要'+task+'，请先处理当前改动。'), [
    ['', '继续编辑'], ['drop', '放弃草稿', 'danger'], ['apply', '应用草稿', 'primary'],
  ])
  if (typeSession !== draft) return false
  if (answer === 'apply') return draft.apply()
  if (answer === 'drop') return draft.cancel()
  draft.focus()
  return false
}

// Redrawn means the renderer paints that cluster over the source. It
// doesn't prove a pixel changed compared with the previous approval.
function showGlyphs(c, draft, layout) {
  const fonts=$('#tyFonts'), runs=layout.fonts || []
  resolvedHanFont(draft.text,runs)
  const families=[...new Set(runs.map(r=>r.family || '未确认'))]
  fonts.textContent=families.length?'实际绘制 · '+families.join('、'):''
  fonts.title=runs.map(r=>draft.text.slice(r.start,r.end)+' · '+(r.family||'字体未确认')).join('\n')
  const missing=runs.some(r=>r.missing)
  if(missing)fonts.textContent+=' · 有缺字'
  fonts.classList.toggle('missing',missing)
  const han=$('#tyHan')
  fonts.classList.toggle('resolved',!!han && !han.hidden && !missing &&
    families.length===1 && han.querySelector('select').value===families[0])
  const impact=$('#tyImpact')
  if(!impact)return ''
  const glyph=draft.typeset.restore==='glyph'
  const textAt=k=>draft.text.slice(k.start,k.end)
  const redraw=layout.cells.filter(k=>k.redrawn)
  const same=k=>glyph && c.text.length===draft.text.length && textAt(k)===c.text.slice(k.start,k.end)
  const cells=layout.cells.slice().sort((a,b)=>a.start-b.start)
  const kinds=k=>k.redrawn?(same(k)?'prior':'redraw'):'kept'
  const names={redraw:'会重绘',prior:'同上稿文字，仍会重绘',kept:'保留原片'}
  const summary=glyph?'按原字位':draft.typeset.restore==='line'?'整行重排':layout.local?'局部修复':''
  const sources=(layout.numerals||[]).map(k=>{
    const ref=tmTimes(c,k.reference).find(f=>active(c,f))
    const sample=ref==null?'图层内第 '+k.reference+' 帧':'第 '+ref+' 帧'
    const position=k.from==null?'字体拟合':'采用原文第 '+(Array.from(c.original.slice(0,k.from)).length+1)+' 位 · '+sample
    return '「'+textAt(k)+'」'+position
  })
  impact.innerHTML=`${sources.length?'<small id="tySamples">'+sources.map(esc).join('<br>')+'</small>':''}
    <div class="tyCells">${cells.map(k=>
    `<button class="${kinds(k)}" data-start="${k.start}" data-end="${k.end}" title="${names[kinds(k)]}">${esc(textAt(k))}</button>`
  ).join('')}</div><small>${summary?summary+' · ':''}${redraw.length?'重绘 '+redraw.length+' 处':'保留原字'}${redraw.some(same)?' · 虚线为上稿同字':''}</small>`
  return redraw.map(k=>`<polygon class="tyOutline ${kinds(k)}" points="${k.q.map(x=>x.join(',')).join(' ')}"/>`).join('')
}
