// Search, inspect, then translate only the selected rows into editable layers.
// The index and the layers are separate. Scrubbing never writes a clip.
// Keep a single in-progress review, scoped to this project revision.
let textDraft = null
async function discoverText(again = false, source=null) {
  stop()
  await chain
  if(desk.reading)return desk.reading.resume()
  const c = source || target()
  if (!c) return toast('先选中画面中的视频或图片')
  if(!again && textDraft?.id===c.id && textDraft.epoch===state.epoch && textDraft.data.base===p.revision) {
    const draft=textDraft
    textDraft=null
    return reviewText(c,draft.data,draft.saved,draft.rows,draft)
  }
  if (c.catalog && !again) {
    try {
      const data = await rpc('textQuery', { id: c.id })
      if (data.ops.length) return reviewText(c, data, true)
    } catch (e) {
      toast(e.message)
    }
  }
  const q = modal(
    '分析画面文字',
    `
    <div class="cut">${esc(name(c))} · ${rateLabel()} fps</div>
    <div class="pair"><label>开始帧<input id="spanStart" type="number" value="${c.start}"></label>
    <label>末帧（含）<input id="spanEnd" type="number" value="${end(c)-1}"></label></div>
    <div class="row"><button id="wholeSpan" class="small alt">整个片段</button><button id="fromHere" class="small alt">从这里起 30 秒</button></div>
    <label>读取方式<select id="textEngine"><option value="visual">视觉 API · 先在本机定位</option><option value="offline">旧版离线扩展 / Windows OCR</option></select></label>
    <label class="useLegacy" hidden>定时检查间隔（帧）<input type="number" id="spanStep" value="${Math.max(1, Math.round(hz() / 2))}"></label>
    <small id="estimate"></small><small id="readGuide">先定位文字和出现时间。确认预览后才发送图片，也可只手动录入。</small>`,
    [
      ['', '取消'],
      ['start', '开始分析', 'primary'],
    ],
  )
  const engine=$('#textEngine')
  engine.onchange=()=>{
    const local=engine.value==='offline'
    $('.useLegacy').hidden=!local
    $('#readGuide').textContent=local?'使用已安装的专业扩展或系统识别，效果取决于语言支持。':'先定位文字和出现时间。确认预览后才发送图片，也可只手动录入。'
    update()
  }
  const read = () => ({
    id: c.id,
    t: T,
    start: $('#spanStart').valueAsNumber,
    end: $('#spanEnd').valueAsNumber+1,
    step: +$('#spanStep').value,
  })
  const update = () => {
    const { start, end: e, step } = read()
    const valid =
      [start, e, step].every(Number.isInteger) &&
      start >= c.start &&
      start < e &&
      e <= end(c) &&
      step >= 1 &&
      step <= Math.round(hz() * 3)
    $('#estimate').textContent = valid
      ? `分析 ${e - start} 帧 · ${((e - start) / hz()).toFixed(1)} 秒画面`
      : '请在片段内选择范围，间隔为 1–' + Math.round(hz() * 3) + ' 帧。'
    dlg.querySelector('[data-end=start]').disabled = !valid
  }
  for (const x of dlg.querySelectorAll('input')) x.oninput = update
  $('#wholeSpan').onclick = () => {
    $('#spanStart').value = c.start
    $('#spanEnd').value = end(c)-1
    update()
  }
  $('#fromHere').onclick = () => {
    $('#spanStart').value = T
    $('#spanEnd').value = Math.min(end(c), T + Math.round(hz() * 30))-1
    update()
  }
  update()
  if (!(await q)) return
  const request = read()
  const data = engine.value==='visual'?await readTracks(c,{...request,refresh:again}):await backgroundTask('分析画面文字', () => rpc('discover', request))
  if(!data)return
  if (!data.ops.length) return modal('未找到清晰的文字', note('可缩短识别间隔，或暂停后按 R 框选一行。'))
  return reviewText(c, data, false)
}

function rowQuad(r, t) {
  if (r.manual || r.t === t || !r.path?.length) return r.quad || rectCorners(r.rect)
  const j = r.path.findIndex(([f]) => f >= t)
  if (j <= 0) return r.path[j === 0 ? 0 : r.path.length - 1][1]
  const [a, l] = r.path[j - 1],
    [b, q] = r.path[j]
  return l.map((v, i) => v.map((x, k) => x + ((q[i][k] - x) * (t - a)) / (b - a)))
}
function rectCorners([x, y, w, h]) {
  return [
    [x, y],
    [x + w, y],
    [x + w, y + h],
    [x, y + h],
  ]
}
function quadBox(q) {
  const xs = q.map((v) => v[0]),
    ys = q.map((v) => v[1]),
    l = clamp(Math.min(...xs), 0, 1),
    t = clamp(Math.min(...ys), 0, 1)
  return [l, t, clamp(Math.max(...xs), 0, 1) - l, clamp(Math.max(...ys), 0, 1) - t]
}
async function reviewText(c, data, saved, prior = null, draft = {}) {
  const rows = prior || data.ops.map((a) => ({ ...a, text:a.currentText??a.text, checked: false, fitStyle: a.fitStyle !== false })),
    lo = data.start,
    hi = data.end
  let batch=draft.batch??!!prior?.some(a=>a.checked), index = draft.index??0,
    frame = null,
    serial = 0,
    disposed = false,
    playhead = lo,
    showing = false,
    visible = []
  const result = modal(
    '画面文字',
    `
 <div class="review-layout glyph-panel">
  <div class="review-side">
   <input type="search" id="textFind" autocomplete="off" placeholder="查找原文或改后的字" aria-label="搜索画面文字">
   <div class="between"><small id="matchCount"></small><div class="row"><button class="small alt" id="nextWeak" title="下一处待校对">待校对</button><button class="small alt" id="batchGlyph">批量</button></div></div>
   <div class="between" hidden><button class="small alt" id="flipAll">勾选结果</button><button class="small alt" id="clearGlyph">清空勾选</button></div>
   <div class="glyph-batch"><input id="manyText" autocomplete="off" placeholder="统一改为…" aria-label="将勾选行改为"><button id="manyApply" class="small alt">替换勾选</button></div>
   <div id="reviewList"></div>
   ${data.pendingRows?.length?'<button class="small on" id="readMore">继续补读 · 余 '+data.pendingRows.length+' 处</button>':''}
   <div class="between"><small>${esc(data.engine || 'Windows OCR')} · ${data.cuts.length + 1} 个镜头</small><button class="small alt" id="reindex">重扫</button></div>
  </div>
  <div class="review-work">
   <div class="mask-stage"><canvas id="spanPreview"></canvas><input id="liveType" aria-label="原位改字" hidden></div>
   <div class="row glyph-transport"><button class="small alt" id="prevGlyph" aria-label="前一帧">‹</button><input type="range" id="glyphTime" min="${lo}" max="${hi - 1}" step="1" aria-label="预览帧"><button class="small alt" id="nextGlyph" aria-label="后一帧">›</button><small id="glyphFrame"></small><button class="small on" id="sampleGlyph">试排本行</button></div>
   <div class="between glyph-info"><small id="spanHint"></small><div class="row"><button class="small alt" id="showReading">下一次读字</button><button id="referenceGlyph" class="small alt">参考帧</button></div></div>
   <div class="pair"><label>原文校对<input id="observed"></label><label>改为（留空只擦除）<input id="replacement"></label></div>
   <div class="span-meta"><label>首帧<input id="fromFrame" type="number"></label><label>末帧（含）<input id="toFrame" type="number"></label><small id="glyphScope"></small><button class="small alt" id="glyphMore" aria-controls="glyphDetail" aria-expanded="false">更多设置</button></div>
   <div id="glyphDetail" class="glyph-opts" hidden><label>模板字段<input id="paramKey"></label><div><label><input type="checkbox" id="fitGlyph">匹配原样式</label><label><input type="checkbox" id="pinGlyph">透视跟踪</label></div></div>
   <div id="glyphConflict" hidden><select id="existingGlyph" aria-label="已有局部修改"></select><button class="small alt" id="goExisting">编辑这一处</button></div>
   <small id="reviewNote" role="status"></small>
  </div>
 </div>`,
    [
      ['', '稍后继续'],
      ['jump', '回到时间线', 'alt'],
      ['keep', saved ? '保存原文校对' : '仅保存识别结果', 'alt'],
      ['apply', '创建改字层', 'primary'],
    ],
    true,
  )
  const preview = $('#spanPreview'),
    ctx = preview.getContext('2d'),
    live = $('#liveType'),
    seekBar = $('#glyphTime')
  const inputs = {
    observed: 'original',
    replacement: 'text',
    paramKey: 'param',
    fromFrame: 'start',
    toFrame: 'end',
  }
  const normalize = (s) => s.normalize('NFKC').toLowerCase().replace(/\s+/g, '')
  const noteRow = (a) => {
    const side=a.rect[0]+a.rect[2]*0.5
    const y=a.rect[1]+a.rect[3]*0.5
    const where=(side<0.36?'左':side>0.64?'右':'')+(y<0.36?'上':y>0.64?'下':'中')
    return [where,partialRow(a)?'局部已改':a.needsReview?'待校对':a.existing?'已建层':a.projected?'透视':a.moving?'移动':''].filter(Boolean).join(' · ')
  }
  const apply = dlg.querySelector('[data-end=apply]'), keep=dlg.querySelector('[data-end=keep]')
  const dirty = new Set()
  const chosen = () => batch ? rows.filter(a=>a.checked) : visible.includes(index) ? [rows[index]] : []
  const partialRow = a => a.existing && !a.targetId
  const pinnedRow = a => a.moving || a.projected || a.manual
  const invalid = (a) =>
    !a.param?.trim() || (a.fitStyle && !a.original.trim()) ||
    !Number.isInteger(a.start) || !Number.isInteger(a.end) || a.start < lo ||
    a.end > hi || a.end <= a.start || (pinnedRow(a) && (a.t < a.start || a.t >= a.end))
  let editable=[]
  function validate() {
    const selected=chosen(), n=selected.length, active=visible.includes(index)
    const hidden=batch ? n-visible.filter(i=>rows[i].checked).length : 0
    const partial=selected.some(partialRow)
    $('#manyApply').disabled=partial||!n||!$('#manyText').value.trim()
    $('#manyApply').textContent='填入 '+n+' 行'
    const bad=selected.some(invalid)
    const create=selected.filter(a=>!a.targetId)
    const fields = new Set()
    const conflict = create.some(a=>{
      const field=a.param.trim()
      if(fields.has(field))return true
      fields.add(field)
      return false
    })
    keep.disabled = rows.some(invalid)
    apply.disabled = bad || conflict || partial || !n
    apply.textContent = batch ? '应用已选 '+n+' 行' : !active?'请选择一行':rows[index].targetId?'更新这一处':rows[index].text===rows[index].original?'转为可编辑文字':rows[index].text?'替换这一处':'擦除这一处'
    $('#reviewNote').textContent = !active && !n ? '请更改搜索条件'
      : bad ? '请检查原文、模板字段及首末帧，跟踪或手选范围需包含参考帧'
      : partial || (active&&partialRow(rows[index])) ? '这一行已有局部修改，请选择对应图层编辑'+(batch?' · 批量时跳过此行':'')
      : conflict ? '已选行的模板字段需不同'
      : batch ? '已选 '+n+' 行'+(hidden?'，其中 '+hidden+' 行在搜索结果外':'')+(active&&!rows[index].checked?' · 当前行未选':'')
      : rows[index]?.targetId ? '保留这一处的样式与动画' : '点字输入 · 拖框重选范围'
    $('#flipAll').textContent = editable.length && editable.every(i=>rows[i].checked) ? '取消勾选结果' : '勾选结果'
    $('#flipAll').disabled = !editable.length
    $('#matchCount').textContent = (visible.length===rows.length ? '' : visible.length+' / ')+rows.length+' 行'+(dirty.size?' · 已编辑 '+dirty.size:'')
    $('#batchGlyph').textContent=batch?'返回单行':'批量'
    $('#batchGlyph').setAttribute('aria-pressed',batch)
    $('.glyph-batch').hidden=$('#flipAll').parentElement.hidden=!batch
    $('.glyph-panel').classList.toggle('empty',!active)
    dlg.querySelector('[data-end=jump]').disabled=!active
    $('#sampleGlyph').disabled = !active || invalid(rows[index]) || (rows[index].existing&&!rows[index].targetId)
    $('#glyphScope').textContent=active&&!invalid(rows[index])?tc(rows[index].start)+' – '+tc(rows[index].end-1):''
    $('#glyphScope').title=active?'生效 '+(rows[index].end-rows[index].start)+' 帧，含首末帧':''
  }
  function dirtyRow(i){
    const a=rows[i], old=data.ops[i]
    const changed=a.text!==(old.currentText??old.text) || a.manual!==old.manual || (a.manual&&a.rect!==old.rect) ||
      a.fitStyle!==(old.fitStyle!==false) || ['param','start','end','original','projected'].some(k=>a[k]!==old[k])
    if(changed)dirty.add(i)
    else dirty.delete(i)
  }
  function rowBody(i){
    const a=rows[i], mark=noteRow(a)
    const label=a.original+(a.text===a.original?'':' → '+(a.text||'擦除'))
    return '<strong class="cut" title="'+esc(label)+'">'+(dirty.has(i)?'<i aria-label="已编辑"></i>':'')+esc(label)+'</strong><small>'+ (invalid(a)?'待调整':a.start+'–'+(a.end - 1)+' 帧')+(mark?' · '+mark:'')+'</small>'
  }
  function list() {
    const s = normalize($('#textFind').value)
    visible = rows.map((_, i) => i)
      .filter(i => [rows[i].original, rows[i].text, rows[i].param].some(x => normalize(x||'').includes(s)))
    editable=visible.filter(i=>!partialRow(rows[i]))
    $('#reviewList').innerHTML = visible.map(i =>
      '<div data-row="'+i+'" class="'+(i===index?'marked':'')+'">'+
      (batch?'<input type="checkbox" aria-label="选择第 '+(i+1)+' 行" '+(partialRow(rows[i])?'disabled title="已有局部修改"':rows[i].checked?'checked':'')+'>':'')+
      '<button>'+rowBody(i)+'</button></div>').join('') || '<small class="glyph-empty">没有匹配的文字</small>'
    validate()
  }
  function draw(custom = null) {
    if (!frame || !visible.includes(index)) return
    const w = (preview.width = frame.width),
      h = (preview.height = frame.height)
    ctx.drawImage(frame, 0, 0)
    if (showing) return
    for (let i = 0; i < rows.length; i++) {
      const a = rows[i],
        focus = i === index
      if (!(custom && focus) && (playhead < a.start || playhead >= a.end)) continue
      const q = focus && custom ? rectCorners(custom) : rowQuad(a, playhead)
      ctx.beginPath()
      q.forEach(([x, y], j) => (j ? ctx.lineTo(x * w, y * h) : ctx.moveTo(x * w, y * h)))
      ctx.closePath()
      ctx.strokeStyle = focus ? '#76f7c9' : '#ffffffad'
      ctx.lineWidth = Math.max(1.4, w / (focus ? 410 : 810))
      ctx.setLineDash(focus ? [] : [6, 5])
      ctx.stroke()
      if (focus) {
        ctx.fillStyle = '#36c99c22'
        ctx.fill()
      }
    }
  }
  function hint() {
    const a = rows[index]
    const val = a.confidence != null ? ' · ' + Math.round(a.confidence * 100) + '% 识别分' : ''
    $('#spanHint').textContent = showing
      ? a.projected && (a.manual || a.verified?.length !== a.end - a.start)
        ? '参考帧试排 · 建层时计算透视运动'
        : '当前帧试排 · 以参考帧估算样式'
      : '镜头 ' + a.shot + ' · ' + a.observations + (data.reader?' 帧定位':' 次读字') + val + (a.needsReview ? ' · 需复核' : '')
    const read = a.evidence?.find((v) => v.frame === playhead)
    $('#showReading').disabled = (a.evidence?.length||0)<2
    $('#showReading').hidden = $('#showReading').disabled
    if (read && !showing)
      $('#spanHint').textContent =
        read.text + (read.score==null?' · 参考帧 '+read.frame:' · ' + Math.round(read.score * 100) + '% 识别分') + (a.needsReview ? ' · 需复核' : '')
    $('#spanHint').title = (a.evidence || [])
      .map((v) => `第 ${v.frame} 帧  ${v.text}  ${v.score==null?'':Math.round(v.score*100)+'%'}`)
      .join('\n')
    $('#sampleGlyph').textContent = showing ? '看原片' : '试排本行'
    seekBar.value = playhead
    $('#glyphFrame').textContent = playhead + ' 帧'
  }
  let rawFrame=null, rawTime=-1, fetching=false, pending=null
  async function view(t, trial = false) {
    if(disposed || !visible.includes(index))return
    const token = ++serial,
      a = rows[index]
    live.hidden = true
    showing = trial
    playhead = clamp(t, lo, hi - 1)
    hint()
    const active = playhead
    try {
      if (trial) $('#spanHint').textContent = '正在匹配字形、颜色和投影…'
      if(!trial && rawTime===active && rawFrame){
        if(frame!==rawFrame)frame?.close()
        frame=rawFrame
      }else{
        if(fetching){pending={t,trial,token};return}
        fetching=true
        try {
          const bm = trial
            ? await previewBitmap('typeSample', { id: c.id, item: a, frame: active }, 4096)
            : await frameSource(c, active)
          if(disposed || token!==serial){bm.close();return}
          if(frame!==rawFrame)frame?.close()
          if(!trial){rawFrame?.close();rawFrame=bm;rawTime=active}
          frame=bm
        } finally {
          fetching=false
          const v=pending
          pending=null
          if(v?.token===serial&&!disposed)void view(v.t,v.trial)
        }
      }
      draw()
      hint()
      preview.dataset.frame = active
      preview.dataset.trial = trial
    } catch (e) {
      if (!disposed && token === serial) {
        showing = false
        hint()
        $('#spanHint').textContent = e.message
      }
    }
  }
  function choose(i, t = null) {
    clearTimeout(timer)
    index = i
    for (const el of $('#reviewList').querySelectorAll('[data-row]'))
      el.classList.toggle('marked', +el.dataset.row === i)
    const a = rows[index]
    for (const [id, name] of Object.entries(inputs)) $('#' + id).value = name==='end'?a.end-1:a[name]
    for(const key of ['observed','paramKey','fromFrame','toFrame','fitGlyph','pinGlyph']){
      $('#'+key).disabled=!!a.targetId
    }
    const overlaps=(a.overlapIds||[]).map(clip).filter(Boolean)
    $('#glyphConflict').hidden=!overlaps.length
    $('#existingGlyph').innerHTML=option(overlaps.map(k=>[k.id,
      (k.text||'擦除')+' · '+k.start+'–'+(end(k)-1)+' 帧'+(k.hidden?' · 隐藏':'')]),
      overlaps.find(k=>active(k,t??a.t))?.id)
    $('#replacement').disabled=!!partialRow(a)
    $('#fitGlyph').checked = a.fitStyle
    $('#pinGlyph').checked = a.projected
    validate()
    return view(t ?? (invalid(a)?a.t:clamp(a.t,a.start,a.end-1)))
  }
  function check(i) {
    dirtyRow(i)
    const el = $('#reviewList [data-row="' + i + '"]')
    if(el)el.querySelector('button').innerHTML=rowBody(i)
    validate()
    if (showing) view(playhead)
  }
  $('#goExisting').onclick=()=>closeModal('jump')
  $('#glyphMore').onclick=()=>{
    const detail=$('#glyphDetail')
    detail.hidden=!detail.hidden
    $('#glyphMore').setAttribute('aria-expanded',!detail.hidden)
  }
  $('#batchGlyph').onclick=()=>{
    batch=!batch
    for(const [i,a] of rows.entries())a.checked=batch && !partialRow(a) && (dirty.size?dirty.has(i):visible.includes(i)&&i===index)
    list()
  }
  $('#clearGlyph').onclick=()=>{rows.forEach(a=>a.checked=false);list()}
  $('#nextWeak').hidden=!rows.some(a=>a.needsReview)
  $('#nextWeak').onclick=()=>{
    for(let k=1;k<=rows.length;k++){
      const i=(index+k)%rows.length
      if(!rows[i].needsReview)continue
      $('#textFind').value=''
      list()
      choose(i)
      $('#reviewList .marked')?.scrollIntoView({block:'nearest'})
      break
    }
  }
  function search(){
    const empty=!visible.length
    list()
    if(!visible.length){serial++;clearTimeout(timer);live.hidden=true}
    else if (empty||!visible.includes(index)) choose(visible[0])
  }
  $('#textFind').oninput = e => {if(!e.isComposing)search()}
  $('#textFind').oncompositionend = search
  $('#textFind').onkeydown = (e) => {
    if (!visible.length || e.isComposing) return
    if(e.key==='Enter'&&!e.shiftKey){e.preventDefault();if($('#replacement').disabled)$('#existingGlyph').focus();else $('#replacement').select();return}
    if (e.key === 'Enter' || e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault()
      const next =
        (visible.indexOf(index) + (e.shiftKey || e.key === 'ArrowUp' ? -1 : 1) + visible.length) %
        visible.length
      choose(visible[next])
      $('#reviewList .marked')?.scrollIntoView({ block: 'nearest' })
    }
  }
  $('#reviewList').onclick = (e) => {
    const r = e.target.closest('[data-row]')
    if (!r) return
    const i = +r.dataset.row
    if (e.target.matches('input')) rows[i].checked = e.target.checked
    choose(i)
  }
  $('#flipAll').onclick = () => {
    const checked = !editable.every((i) => rows[i].checked)
    for (const i of editable) rows[i].checked = checked
    list()
  }
  $('#manyText').oninput=validate
  $('#manyApply').onclick=()=>{
    const replacement=$('#manyText').value
    if(!replacement.trim())return
    rows.forEach((a,i)=>{if(a.checked){a.text=replacement;dirtyRow(i)}})
    list()
    const row=visible.includes(index)&&rows[index].checked?index:visible.find(i=>rows[i].checked)
    if(row!=null)choose(row)
    else if(visible.length&&!visible.includes(index))choose(visible[0])
  }
  if($('#readMore'))$('#readMore').onclick=()=>closeModal('more')
  $('#reindex').onclick = () => closeModal('again')
  $('#showReading').onclick = () => {
    const details = rows[index].evidence || []
    const line = details.find((x) => x.frame > playhead) || details[0]
    if (line) view(line.frame)
  }
  $('#referenceGlyph').onclick = () => view(rows[index].t)
  $('#prevGlyph').onclick = () => view(playhead - 1)
  $('#nextGlyph').onclick = () => view(playhead + 1)
  let timer = 0
  seekBar.oninput = (e) => {
    const t = +e.target.value
    $('#glyphFrame').textContent = t + ' 帧'
    clearTimeout(timer)
    timer = setTimeout(() => view(t), 50)
  }
  seekBar.onchange = (e) => {
    clearTimeout(timer)
    view(+e.target.value)
  }
  $('#sampleGlyph').onclick = () => {
    const a = rows[index]
    // An untracked plane has only one reliable pin until the full solve.
    const pinned = a.projected && (a.manual || a.verified?.length !== a.end - a.start)
    const here = playhead >= a.start && playhead < a.end
    view(clamp(pinned || !here ? a.t : playhead, a.start, a.end - 1), !showing)
  }
  for (const [field, key] of Object.entries(inputs)) {
    const el = $('#' + field)
    el.oninput = () => {
      const a = rows[index]
      if (key === 'original' && a.original === a.text) {
        a.text = el.value
        $('#replacement').value = el.value
      }
      a[key] = el.type === 'number' ? el.valueAsNumber+(key==='end'?1:0) : el.value
      if ((key==='start'||key==='end')&&!pinnedRow(a)&&a.start<a.end)
        a.t=clamp(data.ops[index].t,a.start,a.end-1)
      check(index)
    }
    // Do not replace a clicked row on blur, before its click has fired.
    el.onchange = () => draw()
    el.onkeydown=e=>{
      if (!e.isComposing && e.key==='Enter'){
        e.preventDefault()
        if(e.ctrlKey)apply.click()
        else if(key==='text')$('#sampleGlyph').click()
      }
    }
  }
  $('#pinGlyph').onchange = (e) => {
    const a = rows[index]
    a.projected = e.target.checked
    if (a.projected) {
      a.quad ??= rectCorners(a.rect)
      a.moving = Boolean(a.path?.length)
    }
    check(index)
  }
  $('#fitGlyph').onchange = (e) => {
    const a = rows[index]
    a.fitStyle = e.target.checked
    check(index)
  }
  function inline(a) {
    if(partialRow(a))return $('#existingGlyph').focus()
    const b = preview.getBoundingClientRect(),
      parent = preview.parentElement.getBoundingClientRect()
    const [x, y, w, h] = quadBox(rowQuad(a, playhead))
    const width = Math.min(b.width, Math.max(145, b.width * w + 22)),
      height = clamp(b.height * h, 34, 82)
    Object.assign(live.style, {
      width: width + 'px',
      height: height + 'px',
      fontSize: clamp(height * 0.6, 15, 48) + 'px',
      left: clamp((x + w / 2) * b.width - width / 2, 0, b.width - width) + b.left - parent.left + 'px',
      top: clamp((y + h / 2) * b.height - height / 2, 0, b.height - height) + b.top - parent.top + 'px',
    })
    live.value = a.text
    live.hidden = false
    live.select()
  }
  live.oninput = (e) => {
    $('#replacement').value = e.target.value
    $('#replacement').oninput()
  }
  live.onblur = () => (live.hidden = true)
  live.onkeydown = (e) => {
    if (!e.isComposing && e.key === 'Enter') {
      e.preventDefault()
      live.blur()
      $('#sampleGlyph').click()
    }
  }
  preview.onpointerdown = (e) => {
    if (!frame || e.button !== 0 || +preview.dataset.frame!==playhead || fetching) return
    if (showing) {
      view(playhead)
      return
    }
    const [x, y] = normAt(preview, e)
    let r = null
    drag(
      e,
      (m) => {
        const [u, v] = normAt(preview, m)
        r = [Math.min(u, x), Math.min(v, y), Math.abs(x - u), Math.abs(y - v)]
        draw(r)
      },
      async () => {
        if (r && r[2] * frame.width > 7 && r[3] * frame.height > 6) {
          const a = rows[index]
          if(a.existing){draw();return toast('此行已有改字层，请在时间线上调整原字范围')}
          Object.assign(a, { rect: r, quad: rectCorners(r), t: playhead, manual: true })
          check(index)
          draw()
          return
        }
        const i = rows.findIndex((a) => {
          if (a.start > playhead || a.end <= playhead) return false
          const [l, t, w, h] = quadBox(rowQuad(a, playhead))
          return x >= l && x <= l + w && y >= t && y <= t + h
        })
        if (i >= 0) {
          if (!visible.includes(i)) {
            $('#textFind').value = ''
            list()
          }
          if (i !== index) await choose(i, playhead)
          if (disposed || i !== index) return
          $('#reviewList .marked')?.scrollIntoView({ block: 'nearest' })
          inline(rows[i])
        }
        draw()
      },
    )
  }
  rows.forEach((_,i)=>dirtyRow(i))
  $('#textFind').value=draft.query||''
  list()
  const start = rows.findIndex((a) => a.start <= T && T < a.end)
  if(draft.index!=null)choose(index,draft.playhead)
  else choose(Math.max(0, start), start >= 0 ? T : null)
  $('#reviewList .marked')?.scrollIntoView({block:'nearest'})
  $('#textFind').focus()
  const action = await result
  clearTimeout(timer)
  disposed = true
  if(frame!==rawFrame)frame?.close()
  rawFrame?.close()
  const context={epoch:state.epoch,id:c.id,rows,index,query:$('#textFind').value,playhead,data,saved,batch}
  const resume=()=>reviewText(c,data,saved,rows,context)
  if(!action || action==='jump' || action==='again')textDraft=context
  if (!action) {
    if(dirty.size)toast('已暂存输入，再次查找可继续。工程修改前请应用。')
    return
  }
  if (action === 'again') return discoverText(true,c)
  if (action === 'jump') {
    const layer=clip(rows[index].targetId||$('#existingGlyph').value)||c
    select(layer.id)
    return seek(active(layer,playhead)?playhead:layer.visits?.[0]?.[0]??layer.start)
  }
  if (data.base !== p.revision) return toast('工程已变化，请重开文字轨道')
  const items = action === 'keep' ? [] : chosen()
  const accepted = new Set(items)
  const skipped = [...dirty].filter(i=>!accepted.has(rows[i]) && (action!=='keep'|| rows[i].text!==(data.ops[i].currentText??rows[i].original)))
  if(skipped.length && action!=='more' && !await ask('还有 '+skipped.length+' 行未应用',
    '继续会放弃这些行的替换。取消可返回，点「批量」勾选需要一起应用的行。',action==='keep'?'仅保存原文':'只应用所选'))return resume()
  const rowIndex=new Map(rows.map((a,i)=>[a,i]))
  const metadata=action!=='apply'||!saved||items.some(a=>{
    const old=data.ops[rowIndex.get(a)]
    return ['original','param','start','end','manual','rect','quad','projected','t'].some(k=>a[k]!==old[k])||a.fitStyle!==(old.fitStyle!==false)
  })
  const store = !metadata ? undefined : {
    ...data,
    ops: rows.map((a, i) => action==='apply'&&!accepted.has(a)? data.ops[i] : ({
      ...data.ops[i],
      original: a.original,
      text: a.original,
      param: a.param,
      start: a.start,
      end: a.end,
      rect: a.rect,
      quad: a.quad,
      manual: a.manual,
      projected: a.projected,
      fitStyle: a.fitStyle,
      moving: a.moving,
      t: a.t,
    })),
  }
  if(action==='more'){
    const next=await readProof(c,mergePending(store))
    if(!next)return resume()
    const priorByKey=new Map(rows.map(a=>[a.param,a]))
    return reviewText(c,next,false,next.ops.map(a=>{
      const old=priorByKey.get(a.param)
      return old?{...a,checked:old.checked&&!partialRow(a),text:old.text}:{...a,checked:false}
    }))
  }
  try {
    const state = await busy(items.length ? '生成可编辑文字' : '保存文字索引', () =>
      rpc('typeset', { id: c.id, base: p.revision, items, index: store }),
    )
    textDraft=null
    original = false
    mode = 'select'
    accept(state)
    if (items.length) {
      const a = items.at(-1)
      seek(playhead >= a.start && playhead < a.end ? playhead : clamp(a.t, a.start, a.end - 1))
    }
  } catch (e) {
    if (await ask('文字层未写入', e.message + '。已保留本次输入，可以减少选中行或修改范围。', '继续编辑'))
      return resume()
  }
}
function typographyControls(c) {
  const f = c.finish
  const link =
    c.kind === 'patch'
      ? btn(
          'matchStyle',
          'scan',
          f ? '重新匹配' : '匹配原字样式',
          '从原片中的可见字形估计本机字体和阴影',
          'small alt',
        )
      : ''
  const header = row(
    '<h3>字形与光影</h3>' +
      space +
      (link || btn('useFinish', 'text', '启用精调', '按实际字面宽度排版', 'small alt')),
  )
  if (!f) return section(header)
  return section(
    row('<h3>字形与光影</h3>' + space + '<label><input type="checkbox" data-prop="fx-italic" '+(f.italic?'checked':'')+'> 斜体</label>'+link) +
      (f.samples
        ? `<small>本机近似字体 · ${f.samples} 帧取样${f.similarity < 0.68 ? ' · 建议校对' : ''}</small>`
        : '') +
      pair(
        field('fx-tracking', '字距', f.tracking, -100, 256, 0.5) +
          field('fx-stretch', '宽度 %', f.stretch * 100, 25, 400, 0.5),
      ) +
      pair(
        field('fx-weight', '字重', Math.max(c.bold?700:1,f.weight??400), 1, 999, 1) +
          field('fx-softness', '柔度', f.softness, 0, 12, 0.1),
      ) +
      row('<small>描边色</small>'+shade('fx-strokeColor', f.strokeColor)) +
      (c.shadow
        ? pair(
            field('fx-shadowX', '影 X', f.shadowX, -512, 512, 0.5) +
              field('fx-shadowY', '影 Y', f.shadowY, -512, 512, 0.5),
          ) +
          pair(
            field('fx-shadowBlur', '影模糊', f.shadowBlur, 0, 64, 0.1) +
              field('fx-shadowOpacity', '浓度 %', f.shadowOpacity * 100, 0, 100),
          ) +
          row('<small>阴影颜色</small>' + shade('fx-shadowColor', f.shadowColor))
        : ''),
  )
}

// Prepare locally, display the actual JPEG from Rust, and only submit
// after the operator has chosen the service, scope and page limit.
async function readTracks(c, request, template = false) {
  if(desk.reading){desk.reading.resume();return}
  const plan = await backgroundTask('定位画面文字', () => rpc('readPrepare', request),false,c.id)
  if (plan.pending === 0 && plan.count) {
    if(plan.reusedReads){
      const result=await rpc('readFill',{id:c.id,plan:{handle:plan.handle},rows:[]})
      toast('已在本机复用 '+plan.reusedReads+' 处识读，无需发送画面')
      return result.catalog
    }
    const existing = await rpc('textQuery',{id:c.id})
    return existing
  }
  return readProof(c,plan,template)
}
async function readProof(c, plan, template = false, prefs = {}) {
  if(desk.reading){desk.reading.resume();return}
  const numbers = plan.numbers ?? Array.from(new Set(plan.ops.filter(a=>!a.done && a.readId).map(a=>a.readId))).sort((a,b)=>a-b)
  const todo = numbers.length
  const done = plan.done ?? plan.ops.filter(a=>a.done && a.original).length
  const reference = () => plan.handle ? { handle: plan.handle } : plan
  agent.conn = await rpc('agentConfig')
  const conn = agent.conn, cfg = conn.config, ready = conn.ready && cfg.vision
  const single=!!plan.single && todo===1
  let page = 0, proof, serial=0, closed=false
  const prompt = modal(
    todo ? '确认读字范围' : '未定位到清晰字行',
    `<div id="readProof" class="${single?'oneLine':''}">
      <div class="proofLeft">
        <div class="between"><b id="readCount"></b><div class="row" ${single?"hidden":""}><button id="readPrev" class="small alt" aria-label="上一页">‹</button><span id="readIndex"></span><button id="readNext" class="small alt" aria-label="下一页">›</button></div></div>
        <div class="proofStage"><img hidden alt="本次识读的实际图片"><div id="readWait">正在提取原片像素…</div></div>
        <small id="readFrames"></small>
        ${single?'<label>手动输入原文<input id="oneLineInput" placeholder="只在本机使用，不发送图片" autocomplete="off" value="'+esc(prefs.typed||'')+'"></label>':''}
      </div>
      <aside>
        <div class="between"><b>接收服务</b><button class="small alt" data-end="settings">${ready ? '更换' : '设置连接'}</button></div>
        <div class="proofModel" ${ready?'':'hidden'}><strong>${esc(new URL(cfg.base).host)}</strong><small>${esc(cfg.model || '未选择模型')}</small></div>
        <small>${!ready?'尚未连接视觉服务。可手动录入，或在设置中连接。':single?'仅发送左侧这一行的截图，按服务商计费。':'每页一张原片拼图，不发送音频、路径或工程文件。'}</small>
        <div class="proofOptions" ${single?"hidden":""}>
          <label><input type="checkbox" id="readDetail" ${prefs.detail?'checked':''}> 放大小字 · 每页最多 8 行</label>
          <label ${plan.single?"hidden":""}><input type="checkbox" id="readOverview" ${prefs.overview?'checked':''}> 附前 3 个镜头缩略图查漏</label>
          <label>发送范围<select id="readLimit"></select></label>
        </div>
        <small id="readCost" ${single||!ready?'hidden':''}></small>
        <div class="proofStatus" aria-live="polite"></div>
      </aside>
    </div>`,
    [['','取消'],...(template?[['geometric','只提取图形和镜头','alt']]:[]),...(done?[['resume','看已读结果','alt']]:[]),...(todo?[['manual',single?'使用手输原文':'手动录入',ready?'alt':'primary']]:[]),['send','发送并识读','primary']],true)
  const send=$('[data-end=send]'), prev=$('#readPrev'), next=$('#readNext'),
    detail=$('#readDetail'), overview=$('#readOverview'), limit=$('#readLimit'),
    board=$('.proofStage img'), status=$('.proofStatus'), wait=$('#readWait')
  const range = () => ({id:c.id, plan:reference(), page, detail:detail.checked, overview:overview.checked && page===0})
  const manualInput=$('#oneLineInput'),manualButton=$('[data-end=manual]')
  if(single && manualInput){
    manualInput.oninput=()=>{manualButton.disabled=!proof||!manualInput.value.trim()}
    manualInput.onkeydown=e=>{if(e.key==='Enter'&&!e.isComposing){e.preventDefault();manualButton.click()}}
    if(!ready)manualInput.focus()
  }
  send.hidden=!ready
  function cost() {
    send.disabled = !proof || !ready || agent.busy
    const n=+limit.value
    send.textContent = single?'发送这一行并识读':n>1?'发送 '+n+' 页并识读':'发送此页并识读'
    $('#readCost').textContent = `最多 ${n} 次请求 · 按服务商计费。已完成的页可保留，余下的可继续补读。`
  }
  async function loadPage() {
    const n=++serial
    const pages=Math.max(1,Math.ceil(todo/(detail.checked?8:16)))
    page=clamp(page,0,pages-1)
    status.textContent = ''
    const manual=$('[data-end=manual]')
    const loading=busy=>{
      detail.disabled=busy
      overview.disabled=busy
      prev.disabled=busy||page===0
      next.disabled=busy||page===pages-1
      if(manual)manual.disabled=busy||!proof||!!(single&&!manualInput.value.trim())
    }
    proof=null
    loading(true)
    $('#readIndex').textContent=(page+1)+' / '+pages
    $('#readCount').textContent=single?'取自第 '+plan.t+' 帧 · 仅此框':todo+' 张字行裁图 · '+(plan.single?'仅第 '+plan.t:'第 '+plan.start+'–'+(plan.end-1))+' 帧'
    limit.innerHTML='<option value="1">仅当前页</option>'
    if(page===0 && pages>1) for(const i of [...new Set([2,4,8,16,32,64,pages])].filter(i=>i<=pages)){
      limit.add(new Option((i===pages?'全部 ':'从首页起 ')+i+' 页',i))
    }
    cost()
    board.hidden=true
    board.classList.remove('zoom')
    wait.hidden=false
    $('#readFrames').textContent=''
    if(!todo && !overview.checked){
      loading(false)
      wait.textContent='可勾选镜头缩略图查漏，或回到画布按 R 框选一行。'
      return
    }
    wait.textContent='正在提取原片像素…'
    try{
      const v=await rpc('readSheet',range())
      if(n!==serial||closed)return
      proof=v.proof
      plan.handle=v.handle
      board.src=v.image
      board.hidden=false
      wait.hidden=true
      $('#readFrames').textContent=single?(prefs.span?'修改生效 '+prefs.span.join('–'):'建议生效 '+plan.start+'–'+(plan.end-1))+' 帧 · 返回后可调整':'点图放大 · '+v.size.join(' × ')+' · 取自帧 '+[...new Set([...v.frames,...v.context])].sort((a,b)=>a-b).join('、')
      cost()
      if(agent.busy)status.textContent='请先停止助手的上一项请求'
    }catch(e){if(n===serial)wait.textContent=e.message}
    finally{if(n===serial&&!closed)loading(false)}
  }
  board.onclick=()=>board.classList.toggle('zoom')
  prev.onclick=()=>{page--;loadPage()}
  next.onclick=()=>{page++;loadPage()}
  detail.onchange=overview.onchange=()=>{page=0;loadPage()}
  limit.onchange=cost
  status.textContent=prefs.message||''
  await loadPage()
  if(prefs.message)status.textContent=prefs.message
  const act=await prompt
  closed=true
  if(!act)return
  const payload=range(), remember={span:prefs.span,typed:manualInput?.value,detail:payload.detail,overview:payload.overview}
  if(act==='settings'){
    const dia=$('#aiSettings')
    agentSettings()
    if(dia.open)await new Promise(r=>dia.addEventListener('close',r,{once:true}))
    return readProof(c,plan,template,remember)
  }
  let result
  if(act==='manual'&&single){
    result=await busy('校准原片字行',()=>rpc('readFill',{id:c.id,plan:reference(),rows:[[numbers[0],manualInput.value]]}))
  }else if(act==='manual'){
    const ids=numbers
    const cap=payload.detail?8:16
    const subset=ids.slice(page*cap,(page+1)*cap)
    if(!proof) return readProof(c,plan,template,remember)
    const confirm=await modal('手动录入 · 只保存在本机',`<div id="readManual"><img src="${board.src}" alt="原片编号局部"><div>${subset.map(n=>'<label>'+n+'<input data-num="'+n+'" placeholder="按编号录入原文"></label>').join('')}</div></div>`,[['','返回'],['accept','录入','primary']],true)
    if(!confirm)return readProof(c,plan,template,remember)
    const inputs=[...dlg.querySelectorAll('[data-num]')]
    const rows=inputs.filter(i=>i.value.trim()).map(i=>[+i.dataset.num,i.value])
    if(!rows.length)return readProof(c,plan,template,remember)
    result=await busy('校准原片字行',()=>rpc('readFill',{id:c.id,plan:reference(),rows}))
  }else if(act==='send'){
    result=await backgroundTask('识读画面文字',async()=>({
      ...await rpc('readSend',{...payload,proof,approved:cfg,limit:+limit.value}),handle:plan.handle
    }),+limit.value>1?'pages':false,c.id)
  }else{
    result=await rpc('readFill',{id:c.id,plan:reference(),rows:[]})
  }
  const {catalog,usage,issue}=result
  if(usage.length){
    const val=k=>usage.reduce((n,turn)=>n+turn[k],0)
    toast(`完成 ${usage.length} 页 · ${(val('ms')/1000).toFixed(1)} 秒 · ${val('input')+val('output') || '用量未返回'} tokens`)
  }
  if(issue&&!catalog.ops.length)return readProof(c,plan,template,{...remember,message:issue})
  if(issue)await modal('已保留完成的字行',note(issue+'。可以先校对或保存索引，再继续补读。'))
  if(!catalog.ops.length&&!template){
    if(catalog.pendingRows.length)return readProof(c,mergePending(catalog),template,{...remember,message:'本页没有可辨认文字，可以继续下一页。'})
    await modal('没有可用的文字',note('可直接在画布按 R，框选一行后手动填写原文。'))
    return
  }
  return catalog
}
function mergePending(data) {
  const {pendingRows=[],handle,...rest}=data
  return {...rest,ops:[...data.ops,...pendingRows]}
}
// One manually drawn region still goes through the same sharing preview.
// Nothing is sent until that preview is confirmed. Geometry always refers
// to the original, independent of layer scale and the preview resolution.
async function readRegion(c,r,t,quad,span) {
  if(desk.reading||job)throw Error('请先查看进行中的文字分析，当前也能手动输入原文')
  const request={id:c.id,t,rect:r,quad:quad||rectCorners(r)}
  const plan=await rpc('readRegion',request)
  const cat=await readProof(c,plan,false,{detail:true,span})
  const row=cat?.ops[0]
  if(!row)return null
  return row
}
