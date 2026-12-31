// Board thumbnails never leave the machine until the user explicitly attaches
// a selection. A selection is consumed by one request.
const reel = {
  rows: [],
  page: 0,
  total: 0,
  chosen: new Set(),
  sent: [],
  budget: 2,
  notes: new Map(),
  tag: '',
  armed: false,
  filter: '',
  near: false,
}
const reelBox = $('#aBoard')
function clearReel() {
  hideBoard()
  reel.rows = []
  reel.sent = []
  reel.armed = false
  reel.filter = ''
  reel.notes.clear()
  reel.chosen.clear()
  reel.base = null
}
function hideBoard() {
  if (reel.tag) rpc('agentScanCancel', { tag: reel.tag }).catch(() => {})
  reel.tag = ''
  reelBox.hidden = true
  aide.classList.remove('finding')
}
function asTile(s) {
  const q = s.region
  return `<span class="aTile"><img src="${s.src}" alt=""><small>${s.n}</small>${q ? `<i style="left:${q[0] * 100}%;top:${q[1] * 100}%;width:${q[2] * 100}%;height:${q[3] * 100}%"></i>` : ''}</span>`
}
function shotButton(row, n) {
  const s = reel.sent.find((a) => a.n === row.shot)
  return `<button class="aMatch" data-ai="pick" data-time="${row.t}" data-index="${n}">${s ? asTile({ ...s, region: row.region }) : ''}<span><b>镜头 ${row.shot} · ${row.start}–${row.end - 1} 帧</b><small>${esc(row.text || '定位画面')}</small></span>${space}${icon('forward')}</button>`
}
function reelStrip() {
  const list = $('#aStrip')
  list.hidden = !reel.armed
  list.innerHTML = reel.armed
    ? `<button data-ai="board" class="aMini">${reel.rows
        .filter((s) => reel.chosen.has(s.n))
        .slice(0, 6)
        .map((s) => asTile(s))
        .join('')}</button>${space}${agentBtn('unboard', 'close', '', '取消分享镜头')}`
    : ''
}
function boardPayload(args) {
  if (!reel.armed) return
  if (!reel.chosen.size) throw Error('请选择分享的镜头')
  args.shots = reel.rows
    .filter((s) => reel.chosen.has(s.n))
    .map(({ src, ...s }) => ({ ...s, note: reel.notes.get(s.start) || '' }))
  args.budget = reel.budget
  args.crop = null
  args.picture = true
  args.neighbors = false
  reel.sent = reel.rows.filter((s) => reel.chosen.has(s.n))
}
function showBoard() {
  if (agent.busy) return
  if (!dur()) return toast('请先导入视频')
  stop()
  agent.picking = false
  $('#aShare').hidden = true
  reel.armed = false
  reelBox.hidden = false
  aide.classList.add('finding')
  const span = Math.round(hz() * 120)
  if (!reel.rows.length || reel.base !== (draftKey() || p.revision)) {
    reel.start = dur() <= span ? 0 : Math.max(0, T - Math.round(span / 4))
    reel.end = Math.min(dur(), reel.start + span)
    reel.page = 0
    reel.near = false
    reel.filter = ''
    return findBoard()
  }
  paintBoard()
}
function shotLines(s) {
  const list = p.clips.filter(
    (c) =>
      !c.hidden &&
      c.start < s.end &&
      c.start + c.len > s.start &&
      ['patch', 'text', 'caption'].includes(c.kind),
  )
  return [reel.notes.get(s.start), ...list.map((c) => c.text)].filter(Boolean).join(' · ')
}
function matchingRows() {
  const query = reel.filter.trim().toLocaleLowerCase()
  return reel.rows.filter(
    (s) => !query || shotLines(s).toLocaleLowerCase().includes(query) || s.n === Number(query),
  )
}
function listBoard() {
  const rows = matchingRows()
  $('#aBoardList').innerHTML =
    rows
      .map(
        (s) => `<section data-shot="${s.n}" class="aBoardShot ${reel.chosen.has(s.n) ? 'marked' : ''}">
 <button data-bd="seek" title="定位到第 ${s.t} 帧">${asTile(s)}</button>
 <div><button data-bd="seek"><b>${tc(s.t, false)}</b></button><small>${s.start}–${s.end - 1} 帧${s.split ? ' · 长镜头' : ''}${s.score != null ? ' · 相似 ' + Math.round(100 * s.score) + '%' : ''}</small>
 <button class="cut" data-bd="note" title="添加或修改会随镜头分享的备注">${esc(shotLines(s) || '＋ 备注')}</button></div>
 <label title="分享镜头 ${s.n}"><input type="checkbox" aria-label="分享镜头 ${s.n}" ${reel.chosen.has(s.n) ? 'checked' : ''}></label></section>`,
      )
      .join('') || '<p>这页没有匹配的字幕或备注。</p>'
}
function boardCount() {
  const n = reel.chosen.size
  const b = $('#aAttach')
  b.disabled = !n || !agent.conn.config.vision
  b.textContent = agent.conn.config.vision ? `附上 ${n} 个镜头` : '当前模型仅文字'
  const shown = matchingRows().length
  $('#aAll').checked = n > 0 && n === shown
  $('#aAll').indeterminate = n > 0 && n < shown
  $('#aAll').disabled = !shown
}
function paintBoard() {
  reelBox.innerHTML = `<div class="row aBoardTitle"><b>查找镜头</b>${space}<small>本机分析 · ${reel.total} 段</small>${agentBtn('hideboard', 'close', '', '返回对话')}</div>
 <div class="row aInterval"><input type="number" aria-label="起始帧" id="aFirst" min="0" value="${reel.start}"><span>–</span><input type="number" id="aEnd" aria-label="结束帧" value="${reel.end - 1}"><small>帧</small>${space}<button data-bd="find">重新分析</button></div>
 <div class="row aBoardFind"><input type="search" id="aFind" placeholder="页内字幕、备注或编号" value="${esc(reel.filter)}">${agent.crop ? `<button data-bd="similar" class="${reel.near ? 'on' : ''}">找相似</button>` : '<button data-bd="mark" title="框一个区域，再查找相似目标">框选查找</button>'}</div>
 <div class="row aPages"><label><input type="checkbox" id="aAll">本页</label>${space}<button class="ico" data-bd="prev" ${!reel.page ? 'disabled' : ''}>${icon('prev')}</button><small>${reel.page + 1} / ${Math.max(1, Math.ceil(reel.total / (reel.near ? 120 : 12)))}</small><button class="ico" data-bd="next" ${(reel.page + 1) * (reel.near ? 120 : 12) >= reel.total ? 'disabled' : ''}>${icon('next')}</button></div>
 <div id="aBoardList" class="scroll"></div>
 <div class="aConsent"><label class="row">允许放大与复核${space}<select id="aBudget" aria-label="补充画面预算">${option(
   [0, 1, 2, 3, 5].map((n) => [n, n ? '至多 ' + n + ' 张' : '不追加']),
   reel.budget,
 )}</select></label>
 <p>发送时分享勾选的整帧缩略图和备注。仅在勾选时段内补充取帧，含局部放大。${agent.crop ? '框选仅用于本机查找。' : ''}</p>
 <button id="aAttach" class="primary" data-bd="attach"></button></div>`
  listBoard()
  boardCount()
  $('#aFind').oninput = (e) => {
    reel.filter = e.target.value
    // Only visible matches can be attached. Changing the filter never opts a
    // previously excluded frame back in without an explicit choice.
    reel.chosen = new Set(
      matchingRows()
        .filter((s) => reel.chosen.has(s.n))
        .map((s) => s.n),
    )
    listBoard()
    boardCount()
  }
  $('#aBudget').onchange = (e) => (reel.budget = +e.target.value)
  $('#aAll').onchange = (e) => {
    reel.chosen = new Set(e.target.checked ? matchingRows().map((s) => s.n) : [])
    listBoard()
    boardCount()
  }
}
async function findBoard() {
  const tag = String(performance.now())
  reel.tag = tag
  reel.armed = false
  reelBox.innerHTML = `<div class="row aBoardTitle"><b>查找镜头</b>${space}<button data-ai="hideboard">停止</button></div><p id="aScanning">分析画面变化…</p>`
  const timer = setInterval(async () => {
    const a = await rpc('agentScanStatus').catch(() => null)
    if (a?.tag === tag && reel.tag === tag)
      $('#aScanning').textContent = `正在本机分析 · ${Math.round(a.progress * 100)}%`
  }, 260)
  try {
    const data = await rpc('agentScenes', {
      tag,
      start: reel.start,
      end: reel.end,
      offset: reel.page * (reel.near ? 120 : 12),
      limit: 12,
      t: T,
      similar: reel.near ? agent.crop : null,
      key: draftKey(),
    })
    if (reel.tag !== tag) return
    reel.base = data.revision
    reel.rows = data.shots
    reel.total = data.total
    reel.ms = data.ms
    reel.cached = data.cached
    reel.chosen = new Set(reel.rows.filter((s) => !reel.near || s.score >= 0.65).map((s) => s.n))
    paintBoard()
  } catch (e) {
    if (reel.tag === tag) {
      hideBoard()
      toast(e.message)
    }
  } finally {
    clearInterval(timer)
    if (reel.tag === tag) reel.tag = ''
  }
}
reelBox.onchange = (e) => {
  const row = e.target.closest('[data-shot]')
  if (!row) return
  const n = +row.dataset.shot
  if (e.target.checked) reel.chosen.add(n)
  else reel.chosen.delete(n)
  row.classList.toggle('marked', e.target.checked)
  boardCount()
}
reelBox.onclick = async (e) => {
  const op = e.target.closest('[data-bd]')?.dataset.bd
  if (!op) return
  const shot = reel.rows.find((s) => s.n === Number(e.target.closest('[data-shot]')?.dataset.shot))
  if (op === 'seek') {
    seek(shot.t)
    return
  }
  if (op === 'note') {
    const r = await modal(
      '备注 · 镜头 ' + shot.n,
      `<input id="aShotNote" style="width:100%" maxlength="88" value="${esc(reel.notes.get(shot.start) || '')}" placeholder="例 · 只看右上角">`,
      [
        ['', '取消'],
        ['ok', '保存', 'primary'],
      ],
    )
    if (r === 'ok') {
      reel.notes.set(shot.start, $('#aShotNote')?.value || '')
      if (!matchingRows().includes(shot)) reel.chosen.delete(shot.n)
      listBoard()
      boardCount()
    }
    return
  }
  if (op === 'mark') {
    hideBoard()
    agentAction('mark')
    return
  }
  if (op === 'attach') {
    reel.armed = true
    agent.picture = 'one'
    agent.crop = null
    hideBoard()
    agentRender()
    $('#aPrompt').focus()
    return
  }
  if (op === 'similar') reel.near = !reel.near
  if (op === 'find' || op === 'similar') {
    reel.start = +$('#aFirst').value
    reel.end = +$('#aEnd').value + 1
    reel.page = 0
    reel.filter = ''
  } else reel.page += op === 'next' ? 1 : -1
  await findBoard()
}

function auditText(o) {
  const list = o.samples || []
  if (!list.length) return ''
  const notes = []
  for (const s of list) {
    if (s.layout?.offscreen_ink) notes.push(`有 ${s.layout.offscreen_ink} 个字形像素越界`)
    if (s.layout?.tight) notes.push(`已缩到 ${s.layout.fit_px}px`)
    if (s.delta?.outside) notes.push(`预估字框附近之外有 ${s.delta.outside} 像素变化`)
    if (s.delta && s.delta.pixels === 0) notes.push(`第 ${s.delta.frame} 帧无可见变化`)
    if (s.neighbors?.some(([, n]) => n > 0)) notes.push('相邻帧也有变化')
  }
  return `${notes.length ? `<small class="aWarn">${esc(notes.join(' · '))}</small>` : ''}<details class="aProof"><summary>本机抽帧核对 · ${list.filter((s) => s.delta).length} 项</summary>${list
    .map((s) => {
      const d = s.delta
      if (s.neighbors)
        return `<small>切点外 · ${s.neighbors.map(([t, n]) => `第 ${t} 帧 ${n} px`).join(' / ')}</small>`
      if (!d) return ''
      return `<button data-ai="sample" data-time="${d.frame}">${s.ref} · 第 ${d.frame} 帧 · ${d.pixels} px 变化</button><small>${d.rect ? '范围 ' + d.rect.join(' / ') : ''}${d.outside != null ? ' · 框外 ' + d.outside + ' px' : ''}</small>`
    })
    .join('')}</details>`
}

const splitNames = {
  volume: '音量',
  muted: '静音',
  brightness: '亮度',
  saturation: '饱和度',
  contrast: '对比度',
  size: '字号',
  font: '字体',
  color: '颜色',
  text: '文字',
  opacity: '不透明度',
  x: '横向位置',
  y: '纵向位置',
  scale: '缩放',
  angle: '旋转',
}
function draftItem(d, row, i, html) {
  const groups = d.groups.filter((g) => g.objects.includes(row.id))
  if (!groups.length) return html
  return groups
    .map((g) => {
      const first = g.objects.length === 1 || d.changes.find((r) => g.objects.includes(r.id)) === d.changes[i]
      const bad = g.conflicts.length || g.blocked
      const caption = g.fields
        .filter((v) => v.id === row.id && splitNames[v.key])
        .map((f) => `${splitNames[f.key]} ${f.current} → ${f.after}`)
        .join('，')
      const item =
        caption && groups.length > 1
          ? `<button class="aItem" data-ai="jump" data-index="${i}" title="${esc(caption)}"><span class="cut">${esc(caption)}</span>${space}<small>${row.start}–${row.end - 1} 帧</small>${icon('forward')}</button>`
          : html
      return `<div class="aGroup ${g.selected ? '' : 'excluded'}">
  <div class="row">${first ? `<input type="checkbox" aria-label="采纳修改 ${esc(row.ref)}" data-group="${esc(g.id)}" ${g.selected ? 'checked' : ''} ${g.blocked || agent.busy ? 'disabled' : ''} title="${g.objects.length > 1 ? '联动 ' + g.objects.length + ' 个对象' : '采纳此项'}">` : '<span>↳</span>'}${item}</div>
  ${first && bad ? `<small class="aConflict">${esc(conflictText(g))}</small>` : ''}</div>`
    })
    .join('')
}
function conflictText(g) {
  if (g.blocked) return g.blocked
  const f = g.fields?.find((r) => g.conflicts.includes(r.key))
  const what = f ? `${splitNames[f.key] || f.key} ${f.current} → ${f.after}` : g.conflicts.join('、')
  return (g.selected ? '将替换手动修改 · ' : '保留手动修改 · ') + what
}
let resync = Promise.resolve()
function rescope(wanted = null) {
  const mark = agent.draft
  if (!mark) return
  resync = resync
    .then(async () => {
      if (mark !== agent.draft || (!wanted && mark.base === p.revision)) return
      stop()
      const revision = p.revision
      const s = await rpc('agentSubset', { key: mark.key, revision, groups: wanted })
      if (mark !== agent.draft) return
      Object.assign(mark, s)
      if (s.base !== p.revision) return
      mark.backupVersions ??= mark.versions
      mark.versions = mark.backupVersions?.filter((v) => s.enabledVersions.includes(v.number))
      if (!mark.versions?.length) mark.preview = null
      else mark.preview = mark.versions[0].number
      mark.rebasing = false
      if (!wanted)
        agent.history.push({
          notice: s.groups.some((g) => g.blocked || g.conflicts.length)
            ? '有重叠的手动修改，已保留你的版本。勾选可改用草稿。'
            : '已合并手动调整 · 草稿未应用',
        })
      else agent.after = true
      reel.armed = false
      agentRender()
      timeline()
      refresh()
    })
    .catch((e) => {
      if (agent.draft === mark) {
        mark.rebasing = false
        agent.error = e.message
        agentRender()
      }
    })
  return resync
}
$('#aReview').onchange = (e) => {
  if (!e.target.dataset.group) return
  const set = new Set(agent.draft.groups.filter((g) => g.selected).map((g) => g.id))
  if (e.target.checked) set.add(e.target.dataset.group)
  else set.delete(e.target.dataset.group)
  rescope([...set])
}
