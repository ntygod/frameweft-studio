// The transcript is a view on Rust dialogue actions and existing version
// rows. Only the selected cue's timing evidence is brought into the WebView.
const langDesk = document.createElement('aside')
langDesk.id = 'langDesk'
langDesk.hidden = true
$('#library').after(langDesk)
const langNames = {
  'en-US': '英语 · 美国',
  'zh-CN': '简体中文',
  'zh-Hant-TW': '繁體中文 · 臺灣',
  'ja-JP': '日语',
  'ko-KR': '韩语',
  'en-GB': '英语 · 英国',
  'fr-FR': '法语',
  'es-ES': '西班牙语',
  'de-DE': '德语',
}
const ld = {
  locale: 'en-US',
  state: null,
  view: false,
  search: '',
  filter: 'all',
  id: '',
  tag: 0,
  words: [],
  a: 0,
  b: 0,
  src: null,
  serial: 0,
  slot: '',
  lang: '',
  drafts: new Map(),
}
function ldDetailOnly(on) {
  langDesk.classList.toggle('oneCue', on)
  $('#ldBack').hidden = !on
}
function ldFollow() {
  if (!langDesk.hidden && ld.state && ld.id !== sel && ld.state.rows.some((c) => c.id === sel)) {
    ldFocus(sel, false).catch(fail)
  }
}
function ldProof() {
  if (!ld.filtered.length) return
  return ldTranslate('proof')
}
async function ldReview(proposals, base) {
  if (!proposals.length) return toast('服务未提出原文修改')
  const answer = await modal(
    '校对原文 · ' + proposals.length + ' 处建议',
    `<small>只改变勾选字幕的文字。不剪音频，未修改的词沿用原时间，改写处估时。应用后可撤销。</small><div class="ldProof">${proposals.map((c, i) => `<label><input name="proof" type="checkbox" value="${i}"><div><small>${tc(c.start)}　${esc(c.source)}</small><br>${esc(c.proposed)}</div></label>`).join('')}</div>`,
    [
      ['', '取消'],
      ['apply', '应用所选', 'primary'],
    ],
  )
  if (!answer) return
  if (p.revision !== base) throw Error('工程已有调整，请重新校对')
  const ops = $$('input[name=proof]:checked')
    .map((e) => proposals[+e.value])
    .map((row) => ({ op: 'set', id: row.id, values: { text: row.proposed } }))
  if (ops.length) await ldCommit(ops)
}
async function ldMemory() {
  ldClean()
  const data = await rpc('languageMemory', { locale: ld.locale })
  if (!data) return
  accept(data, { keep: true })
  const report = data.languageReport
  toast(
    `从 ${report.available} 条已校对译文中复用 ${report.matched} 条 · 仅填充相同地区、原文和术语的缺项`,
    5500,
  )
}
function ldEnd() {
  ++ld.serial
  if (ld.src) {
    ld.src.stop()
    ld.src.disconnect()
    ld.src = null
  }
  const b = $('#ldLoop')
  if (b) b.innerHTML = icon('play') + '循环'
}
function ldClose(reset = false) {
  ldEnd()
  ld.view = false
  langDesk.hidden = true
  langDesk.replaceChildren()
  langDesk.classList.remove('oneCue')
  document.body.classList.remove('withLanguage','qcLanguage')
  $('#ldBadge').hidden = true
  if (reset) {
    db.lane = null
    db.prefs.clear()
    db.assets = ''
    db.engine = ''
    dbStop()
  }
  ld.tag++
  if (reset) {
    ld.id = ''
    ld.state = null
    ld.search = ''
    ld.filter = 'all'
    ld.drafts.clear()
    ld.prompt = null
    ld.resume = null
  }
  if (!reset) drawAll()
}
function ldChanged(reset) {
  if (reset) return ldClose(true)
  if (!langDesk.hidden) {
    ldEnd()
    clearTimeout(ld.timer)
    ld.timer = setTimeout(() => ldLoad(false).catch(fail), 70)
  }
}
function ldPreview() {
  return !langDesk.hidden && ld.view && ld.state?.version && !agentKey() ? ld.locale : null
}
function ldView() {
  if(tab==='inspection')library()
  const lang = ldPreview(),
    tag = $('#ldBadge')
  if (p.dubbed) timeline()
  tag.hidden = !lang
  tag.textContent = lang ? '语言预览 · ' + lang : ''
  const b = $('#ldView')
  if (b) {
    b.disabled = !ld.state?.version
    b.classList.toggle('on', !!lang)
    b.innerHTML = icon('eye') + (lang ? '看原文' : '看译版')
  }
  refresh()
}
const ldRow = () => ld.state?.rows.find((c) => c.id === ld.id)
const ldAction = (kind, data) => ({ op: 'dialogue', id: ld.id, change: { kind, ...data } })
const ldDraftKey = () => ld.id + '|' + ld.locale
function ldStore() {
  if (!ldRow() || !$('#ldOriginal')) return
  ld.drafts.set(ldDraftKey(), {
    base: ldRow().text,
    target: ldRow().target.text,
    text: $('#ldOriginal').value,
    value: $('#ldValue').value,
    locked: $('#ldLock').checked,
    speaker: $('#ldRole')?.value,
  })
}
async function ldCommit(ops, remove = true) {
  const key = ldDraftKey()
  await edit(ops, { keep: true })
  if (remove) ld.drafts.delete(key)
  clearTimeout(ld.timer)
  await ldLoad(false)
}
const ldKind = (c) =>
  c.linked ? '对白记录' : { caption: '字幕', patch: '画面字', text: '标题' }[c.kind] || '文字'
const ldNote = (c) => c.target.issues?.join(' · ') || c.reason || ''
async function ldOpen() {
  document.body.classList.remove('qcLanguage')
  if (agent.open && matchMedia('(max-width:1090px)').matches) await agentToggle()
  if (!langDesk.hidden) return
  stop()
  document.body.classList.remove('focus', 'blank')
  document.body.classList.add('withLanguage')
  langDesk.hidden = false
  langDesk.innerHTML = `<div class="bar">
  <button class="ico" id="ldBack" title="返回全部条目" hidden>${icon('back')}</button><b>字幕与语言</b>${space}
  <button class="small alt" id="ldSpeech" title="从声音转写字幕">${icon('audio')}转写</button>
  <button class="small alt" id="ldDub" title="时间轴配音与混音">${icon('volume')}配音</button>
  <button class="small alt" id="ldImport" title="导入 SRT / VTT">${icon('import')}<span>导入</span></button>
  <button class="ico" title="返回素材" id="ldClose">${icon('close')}</button>
 </div>
 <div class="ldToolbar">
  <div class="row"><select id="ldLocale" title="目标语言与地区"></select>
  <button class="small alt" id="ldTerms">术语</button>
  <button class="small alt" id="ldView"></button>
  <button class="ico" title="服务设置与导出" id="ldMore">${icon('more')}</button></div>
  <div class="row ldSearch"><input type="search" id="ldSearch" placeholder="查原文、译文与对白" value="${esc(ld.search)}">
  <select id="ldFilter">${option(
    [
      ['all', '全部'],
      ['caption', '字幕'],
      ['screen', '画面字'],
      ['issue', '待检查'],
      ['empty', '待翻译'],
      ['mark', '已标记'],
    ],
    ld.filter,
  )}</select></div>
 </div>
 <div id="ldIndex" hidden></div><div id="ldCards" class="scroll"></div>
 <section id="ldDetail" class="scroll" hidden></section>
 <div id="ldFoot" class="row"><small id="ldCount"></small>${space}<button class="small alt" id="ldCheck">审阅</button><button class="primary small" id="ldRun">翻译缺项</button></div>`
  $('#ldBack').onclick = () => {
    ldDetailOnly(false)
    ldRender()
  }
  $('#ldClose').onclick = () => ldClose()
  $('#ldImport').onclick = () => action('captions')
  $('#ldSpeech').onclick = () => ldSpeech()
  $('#ldDub').onclick = () => dbOpen(ld.id)
  $('#ldMore').onclick = ldMore
  $('#ldTerms').onclick = ldTerms
  $('#ldView').onclick = () => {
    ld.view = !ld.view
    ldView()
    inspector()
  }
  $('#ldSearch').oninput = (e) => {
    ld.search = e.target.value
    ldRender()
  }
  $('#ldFilter').onchange = (e) => {
    ld.filter = e.target.value
    ldRender()
  }
  $('#ldCheck').onclick = () => versionReview().catch(fail)
  $('#ldRun').onclick = () => ldTranslate('missing')
  $('#ldLocale').onchange = async (e) => {
    let name = e.target.value
    if (name === '+') {
      const choice = await modal(
        '添加语言与地区',
        '<label>语言代码<input id="ldCustom" placeholder="例如 pt-BR、zh-Hant-HK"></label>',
        [
          ['', '取消'],
          ['set', '添加', 'primary'],
        ],
      )
      name = choice ? $('#ldCustom').value.trim() : ld.locale
    }
    const prev = ld.locale
    ld.locale = name
    ld.view = false
    try {
      await ldLoad(false)
    } catch (e) {
      ld.locale = prev
      $('#ldLocale').value = prev
      fail(e)
    }
  }
  ld.id = isType(current()) ? sel : ''
  await ldLoad(true)
  drawAll()
}
async function ldLoad(first) {
  const tag = ++ld.tag
  const data = await rpc('dialogueRows', { locale: ld.locale, indexed: true })
  if (tag !== ld.tag || langDesk.hidden) return
  ld.state = data
  ld.locale = data.locale
  const choices = [...new Set([ld.locale, ...data.languages, ...Object.keys(langNames)])].map((s) => [
    s,
    langNames[s] || s,
  ])
  $('#ldLocale').innerHTML = option([...choices, ['+', '其他地区…']], ld.locale)
  const ix = $('#ldIndex')
  ix.hidden = !data.indexed.length
  if (!ix.hidden) {
    ix.innerHTML = `<span>字轨中另有 ${data.indexed.length} 处</span><button class="small on">选择画面字</button>`
    ix.querySelector('button').onclick = ldIndex
  }
  if (!data.version) ld.view = false
  if (!ldRow()) ld.id = (data.rows.find((r) => r.start <= T && T < r.end) || data.rows[0])?.id || ''
  ldRender()
  await ldFocus(ld.id, false, true)
  if (!langDesk.hidden) ldView()
}
function ldRender() {
  const list = $('#ldCards'),
    data = ld.state
  if (!list || !data) return
  const q = ld.search.toLowerCase()
  const visible = data.rows.filter(
    (c) =>
      (ld.filter === 'all' ||
        ld.filter === c.kind ||
        (ld.filter === 'mark' && c.marked) ||
        (ld.filter === 'screen' && c.kind !== 'caption') ||
        (ld.filter === 'empty' && c.target.status === 'new') ||
        (ld.filter === 'issue' && !c.target.approved && (c.target.status !== 'new' || !!c.reason))) &&
      [c.text, c.original, c.target.text, c.speaker].some((v) => v?.toLowerCase().includes(q)),
  )
  ld.filtered = visible
  const top = list.scrollTop
  const missing = data.rows.filter(
    (c) => !c.target.locked && !c.target.approved && (c.target.stale || c.target.status === 'new'),
  ).length
  $('#ldCount').textContent = visible.length + ' / ' + data.rows.length + ' 条 · ' + missing + ' 待译'
  $('#ldRun').disabled = !data.rows.length
  $('#ldRun').textContent = missing ? '翻译缺项' : '翻译选项'
  list.onscroll = null
  list.onclick = null
  if (!visible.length) {
    list.innerHTML = data.rows.length
      ? '<p>没有匹配的条目</p>'
      : '<div class="ldEmpty"><b>开始编辑对白和画面文字</b><p>导入字幕、转写声音，或从画面读取文字。</p>' +
        btn('caption', 'plus', '添加字幕', '手工添加字幕', 'small alt') +
        '</div>'
    return
  }
  list.replaceChildren()
  const cards = document.createElement('div')
  list.append(cards)
  const paint = () => {
    const l = Math.max(0, Math.floor(list.scrollTop / 65) - 3),
      r = Math.min(visible.length, l + Math.ceil(list.clientHeight / 65) + 7)
    cards.style.paddingTop = l * 65 + 'px'
    cards.style.paddingBottom = (visible.length - r) * 65 + 'px'
    cards.innerHTML = visible
      .slice(l, r)
      .map((c, i) => {
        const t = c.target
        const state = t.stale ? '源已改' : t.approved ? '已校对' : t.locked ? '锁定' : ldNote(c) ? '检查' : ''
        return `<button class="ldCard ${c.id === ld.id ? 'selected' : ''}" data-line="${l + i}" title="${esc(ldNote(c) || c.text)}"><span><time>${tc(c.start, false)}</time><small>${ldKind(c)}${c.marked ? ' · ◆' : ''}</small></span><span><b class="cut">${esc(c.text)}</b><small class="cut">${esc(t.text || '待翻译')}</small></span><em class="${t.stale || (!t.approved && ldNote(c)) ? 'warn' : ''}">${state}</em></button>`
      })
      .join('')
  }
  list.onscroll = paint
  list.onclick = (e) => {
    const b = e.target.closest('[data-line]')
    if (b) ldFocus(visible[+b.dataset.line].id, true)
  }
  list.scrollTop = top
  paint()
  if (top && Math.abs(list.scrollTop - top) > 2) {
    list.scrollTop = top
    paint()
  }
}
async function ldFocus(id, jump = false, preserve = false) {
  ldEnd()
  ld.id = id
  const c = ldRow(),
    box = $('#ldDetail')
  if (!box) return
  if (!c) {
    ldDetailOnly(false)
    box.hidden = true
    box.replaceChildren()
    return
  }
  if (jump) {
    ldDetailOnly(true)
    select(id)
    seek(c.start)
  }
  $$('#ldCards [data-line]').forEach((el) =>
    el.classList.toggle('selected', ld.filtered[+el.dataset.line]?.id === id),
  )
  const token = ld.tag
  box.inert = true
  let words
  try {
    words = c.kind === 'caption' ? await rpc('dialogueWords', { id }) : []
  } catch (e) {
    if (token === ld.tag && ld.id === id) {
      box.replaceChildren()
      fail(e)
    }
    return
  }
  if (token !== ld.tag || ld.id !== id) return
  box.inert = false
  ld.words = words
  if (!preserve || ld.a >= words.length) {
    ld.a = 0
    ld.b = 0
  }
  ld.b = Math.min(ld.b, words.length - 1)
  const draft = ld.drafts.get(ldDraftKey())
  const t = c.target
  box.hidden = false
  const scroll = box.scrollTop
  box.innerHTML = `<div class="row ldRange">
 <b>${ldKind(c)}</b><button class="small alt" id="ldBounds" title="调整字幕的起止帧">${tc(c.start, false)} – ${tc(c.end - 1, false)}</button>
 ${space}${words.length && !c.linked ? '<button class="small alt" id="ldClear" title="按画面文字和细节位置调整本句高度">避让</button>' : ''}<button class="small alt" id="ldRetry" title="仅处理这一条">${t.text ? '重译' : '翻译'}</button></div>
 ${
   words.length
     ? `<div id="ldWords" title="点一个词定位，拖动选择多个词">${words.map((w, i) => `<span data-word="${i}" class="${w.mark ? 'marked' : ''}" title="${w.start} – ${w.end} ms${w.probability != null ? ' · ' + Math.round(w.probability * 100) + '%' : ''}">${esc(w.text)}</span>`).join('')}</div>
 <div class="row ldWordBar"><button class="small alt" id="ldLoop">${icon('play')}循环</button>
 <button class="small alt" id="ldBreak" title="在选词前切分">分句</button>
 <button class="small alt" id="ldJoin" title="与下一条同轨字幕合并">合并</button>
 <button class="small alt" id="ldMark">标记</button><button class="small alt" id="ldRipple" title="保留或波纹删除所选词对应的音画">剪音画</button>
 <button class="small alt" id="ldClock" title="调整一个词的起止毫秒"></button></div>`
     : ''
 }
 <div class="ldText"><label><span>原文</span><textarea id="ldOriginal" rows="2" aria-label="原文">${esc(draft?.text ?? c.text)}</textarea></label>
 <label><span>${esc(ld.locale)}</span><textarea id="ldValue" rows="2" aria-label="译文" placeholder="输入译文或使用翻译">${esc(draft?.value ?? t.text)}</textarea></label></div>
 ${ldNote(c) || c.linked ? `<div class="ldWarn">${esc([c.linked ? '仅作对白记录，画面不叠字' : '', ldNote(c)].filter(Boolean).join(' · '))}</div>` : ''}
 <div class="row ldCommit">
 <label class="row"><input type="checkbox" id="ldLock" ${(draft?.locked ?? t.locked) ? 'checked' : ''}>锁译文</label>
 ${space}<button class="small alt" id="ldOK">${icon('check')}校对通过</button><button class="small on" id="ldSave">保存修改</button></div>`
  box.scrollTop = preserve ? scroll : 0
  $('#ldOriginal').oninput = ldStore
  $('#ldValue').oninput = () => {
    $('#ldLock').checked = true
    ldStore()
  }
  $('#ldLock').onchange = ldStore
  if ($('#ldClear'))
    $('#ldClear').onclick = () => ldCommit(ldAction('clearance', { locale: ld.locale }), false)
  $('#ldRetry').disabled = t.locked || t.approved
  $('#ldRetry').onclick = () => ldTranslate('one')
  $('#ldBounds').onclick = () => ldBounds(c)
  $('#ldSave').onclick = () => ldSave(false)
  $('#ldOK').onclick = () => ldSave(true)
  if (words.length) ldWordHooks(c)
}
function ldWordPaint() {
  const w = ld.words[ld.a]
  if (!w) return
  $$('#ldWords span').forEach((v, i) => v.classList.toggle('chosen', i >= ld.a && i <= ld.b))
  $('#ldBreak').disabled = ld.a === 0
  $('#ldClock').textContent =
    ld.a === ld.b
      ? { word: '词时间', segment: '段内估时', manual: '手调', estimated: '估时' }[w.timing]
      : ld.b - ld.a + 1 + ' 词'
  $('#ldMark').textContent = w.mark ? '取消标记' : '标记'
}
function ldWordHooks(c) {
  let root = $('#ldWords'),
    start = null
  root.onpointerdown = (e) => {
    const span = e.target.closest('[data-word]')
    if (!span) return
    ld.a = ld.b = start = +span.dataset.word
    root.setPointerCapture(e.pointerId)
    ldWordPaint()
    select(ld.id)
    seek(ld.words[start].frame)
  }
  root.onpointermove = (e) => {
    if (start == null) return
    const v = document.elementFromPoint(e.clientX, e.clientY)?.closest('[data-word]')
    if (!v) return
    ld.a = Math.min(+v.dataset.word, start)
    ld.b = Math.max(+v.dataset.word, start)
    ldWordPaint()
  }
  root.onlostpointercapture = () => (start = null)
  $('#ldLoop').onclick = ldLoop
  $('#ldRipple').onclick=async()=>{ldClean();ldEnd();const words=ld.words.slice(ld.a,ld.b+1);await tmRange('rippleDelete',{id:c.id,from:ld.a,to:ld.b+1,text:words.map(w=>w.text).join(''),start:words[0].frame})}
  $('#ldBreak').onclick = async () => {
    ldClean()
    await ldCommit(ldAction('split', { index: ld.a }))
  }
  $('#ldMark').onclick = () =>
    ldCommit(ldAction('mark', { from: ld.a, to: ld.b + 1, on: !ld.words[ld.a].mark }), false)
  const next = ld.state.rows.find((v) => v.kind === 'caption' && v.track === c.track && v.start >= c.end)
  $('#ldJoin').disabled = !next
  $('#ldJoin').onclick = () => {
    ldClean()
    return ldCommit(ldAction('merge', { next: next.id }))
  }
  $('#ldClock').onclick = ldWordTime
  ldWordPaint()
}
async function ldSave(approved) {
  const row = ldRow(),
    draft = ld.drafts.get(ldDraftKey())
  if (
    draft &&
    (draft.base !== row.text || draft.target !== row.target.text) &&
    !(await ask('原文或译文已更改', '保留输入并覆盖这条文字的最新内容？', '保留输入'))
  ) {
    ld.drafts.delete(ldDraftKey())
    return ldFocus(ld.id)
  }
  const source = $('#ldOriginal').value.trim(),
    text = $('#ldValue').value.trim(),
    locked = $('#ldLock').checked
  if (!source || (!text && (approved || row.target.text || locked))) throw Error('请补齐原文或译文')
  const ops = []
  if (source !== row.text) ops.push({ op: 'set', id: row.id, values: { text: source } })
  if (
    text &&
    (approved ||
      text !== row.target.text ||
      locked !== row.target.locked ||
      row.target.approved ||
      (row.target.stale && !ops.length))
  )
    ops.push(ldAction('translation', { locale: ld.locale, text, locked, approved }))
  if (ops.length) await ldCommit(ops)
  else ld.drafts.delete(ldDraftKey())
}
function ldClean() {
  if (ld.drafts.has(ldDraftKey())) throw Error('请先保存这一句的手工修改')
}
async function ldWordTime() {
  const w = ld.words[ld.a]
  const a = await modal(
    '校准词时间',
    `<b>${esc(w.text)}</b><div class="pair"><label>词起点 · 毫秒<input id="ldIn" type="number" value="${w.start}"></label><label>词终点 · 毫秒<input id="ldOut" type="number" value="${w.end}"></label></div><small>使用工程绝对时间。调整交界时会同步收窄相邻的词。</small>`,
    [
      ['', '取消'],
      ['yes', '校准', 'primary'],
    ],
  )
  if (a)
    await ldCommit(
      ldAction('word', { index: ld.a, start: +$('#ldIn').value, end: +$('#ldOut').value }),
      false,
    )
}
async function ldBounds(c) {
  const a = await modal(
    '调整时间范围',
    `<div class="pair"><label>起始帧<input id="ldIn" type="number" value="${c.start}"></label><label>末帧（含）<input id="ldOut" type="number" value="${lastFrame(c.end)}"></label></div>
 ${c.kind === 'caption' ? `<label>说话人<input id="ldRole" placeholder="可选" value="${esc(c.speaker)}"></label>` : ''}
 ${c.original !== c.text ? note('最初原文　' + c.original) : ''}`,
    [
      ['', '取消'],
      ['yes', '保存', 'primary'],
    ],
  )
  if (!a) return
  const ops = [{ op: 'trim', id: c.id, start: +$('#ldIn').value, end: frameEnd($('#ldOut')) }]
  if (c.kind === 'caption' && $('#ldRole').value !== (c.speaker || ''))
    ops.push(ldAction('speaker', { name: $('#ldRole').value }))
  await ldCommit(ops, false)
}
async function ldLoop() {
  if (ld.src) return ldEnd()
  stop()
  const first = ld.words[ld.a],
    last = ld.words[ld.b]
  const from = first.start,
    until = last.end
  const n = ++ld.serial
  audioCtx ??= new AudioContext({ sampleRate: 48000 })
  await audioCtx.resume()
  const pcm = new Float32Array(await rpc('listenRange', { from, until }, true))
  if (n !== ld.serial) return
  if (!pcm.length) throw Error('这一段没有声音')
  const buf = audioCtx.createBuffer(2, pcm.length / 2, 48000)
  for (let k = 0; k < 2; k++) {
    const dst = buf.getChannelData(k)
    for (let j = 0; j < dst.length; j++) dst[j] = pcm[2 * j + k]
  }
  const src = (ld.src = audioCtx.createBufferSource())
  src.buffer = buf
  src.loop = true
  src.connect(audioCtx.destination)
  const origin = audioCtx.currentTime
  src.start()
  $('#ldLoop').innerHTML = icon('pause') + '停止'
  const step = () => {
    if (n !== ld.serial) return
    const ms = from + ((audioCtx.currentTime - origin) % buf.duration) * 1000
    const f = clamp(Math.floor((ms * hz()) / 1000), 0, dur() - 1)
    if (T !== f) {
      T = f
      refresh()
      cursor(true)
    }
    requestAnimationFrame(step)
  }
  step()
}
async function ldMore() {
  const a = await modal(
    '字幕与语言',
    `<div class="ldChoices">
 <button class="alt" data-end="tts">${icon('volume')}设置配音服务</button>
 <button class="alt" data-end="proof">${icon('check')}校对列表中的原文字幕</button>
 <button class="alt" data-end="memory">${icon('copy')}复用其他工程中已校对的译文</button>
 <button class="alt" data-end="text">${icon('text')}设置翻译服务</button>
 <button class="alt" data-end="speech">${icon('audio')}设置语音转写服务</button>
 <button class="alt" data-end="export">${icon('export')}导出 ${esc(ld.locale)} 字幕</button>
 <button class="alt" data-end="source">${icon('export')}导出原文字幕</button>
 <button class="alt" data-end="matrix">${icon('batch')}多版本与批量导出</button>
 <button class="alt" data-end="legacy">已安装的转写扩展</button></div><small>未翻译的字幕导出时沿用原文。预览只在此面板生效，单片导出跟随当前语言预览。</small>`,
    [['', '关闭']],
  )
  if (a === 'export' || a === 'source')
    return saveMedia('subtitles', a === 'export' ? { locale: ld.locale } : {})
  if (a === 'matrix') return versions()
  if (a === 'proof') return ldProof()
  if (a === 'memory') return ldMemory()
  if (a === 'legacy') return speech()
  if (a) return ldSet(a)
}
async function ldSet(slot) {
  const tts = slot === 'tts'
  const speech = slot === 'speech' || tts
  const serv = (await rpc('languageInfo'))[slot],
    cfg = serv.config
  const r = await modal(
    tts ? '设置配音服务' : speech ? '设置语音转写' : '设置独立翻译',
    `<label>API 地址<input id="ldBase" value="${esc(cfg.base)}" placeholder="https://…/v1" autocomplete="off"></label>
 ${
   tts
     ? '<small>独立的兼容 /audio/speech 服务，需支持所选声音和 WAV 输出。不要填写聊天或转写模型。</small>'
     : speech
       ? '<small>使用兼容 /audio/transcriptions 的服务，独立于助手。</small>'
       : `<label>协议<select id="ldProtocol">${option(
           [
             ['chat', 'Chat Completions'],
             ['responses', 'Responses'],
           ],
           cfg.protocol,
         )}</select></label>`
 }
 <label>模型 ID<input id="ldModel" value="${esc(cfg.model)}" placeholder="服务商提供的模型名"></label>
 <label>API Key<input id="ldKey" type="password" autocomplete="off" spellcheck="false" placeholder="${serv.ready ? '留空保留当前密钥' : '输入服务商的 API Key'}"></label>
 <label class="row"><input id="ldKeep" type="checkbox" ${cfg.remember ? 'checked' : ''}>使用 Windows 当前账户加密记住密钥</label>
 <small>服务地址和模型保存在本机，未勾选时密钥仅在本次运行内有效。不会修改助手连接。</small>`,
    [
      ...(cfg.model ? [['forget', '断开并移除', 'danger']] : []),
      ['', '取消'],
      ['save', '保存设置', 'primary'],
    ],
  )
  const key = $('#ldKey').value
  $('#ldKey').value = ''
  if (!r) return
  const config = {
    base: $('#ldBase').value,
    model: $('#ldModel').value,
    protocol: speech ? 'chat' : $('#ldProtocol').value,
    vision: false,
    stream: false,
    remember: $('#ldKeep').checked,
  }
  await rpc('languageInfo', r === 'forget' ? { slot, forget: true } : { config, slot, secret: key })
  if (!speech) ld.slot = r === 'forget' ? '' : 'text'
  toast(r === 'forget' ? '已移除连接' : '设置已保存，尚未发送内容')
}
async function ldTerms() {
  const data = ld.state
  const r = await modal(
    '语言与术语 · ' + ld.locale,
    `<label>原文地区<input id="ldFrom" value="${esc(data.source)}" placeholder="自动辨认，也可填 zh-CN"></label>
 <label>语气与风格<input id="ldTone" value="${esc(data.style.tone)}" placeholder="例如 简洁自然，保留人名拼写"></label>
 <label>固定译法 · 每行一组<textarea id="ldTermsBody" rows="6" placeholder="原文=译文">${esc(
   Object.entries(data.style.terms)
     .map(([a, b]) => a + '=' + b)
     .join('\n'),
 )}</textarea></label>
 <small>原文地区对所有版本生效。术语与语气按目标地区保存在工程中。仅发送原文命中的词条。</small>`,
    [
      ['', '取消'],
      ['go', '保存到工程', 'primary'],
    ],
  )
  if (!r) return
  const terms = []
  for (const line of $('#ldTermsBody')
    .value.split('\n')
    .map((v) => v.trim())
    .filter(Boolean)) {
    const i = line.indexOf('=')
    if (i < 1) throw Error('每行请用等号分隔原文和译文')
    terms.push([line.slice(0, i).trim(), line.slice(i + 1).trim()])
  }
  await ldCommit(
    {
      op: 'languageSettings',
      source: $('#ldFrom').value.trim(),
      locale: ld.locale,
      style: { terms: Object.fromEntries(terms), tone: $('#ldTone').value.trim() },
    },
    false,
  )
}
async function ldIndex(selected) {
  const rows = selected?.role==='index'?ld.state.indexed.filter(r=>r.id===selected.id&&r.param===selected.field&&r.start===selected.range[0]):ld.state.indexed
  if(!rows.length)return toast('字轨已更新，请重新选择')
  const prompt = modal(
    '从字轨加入画面文字',
    `<small>沿用已保存的识别结果。先在本机匹配原字风格，原版保持原画，译版才显示修改。</small>
 <label class="row"><input type="checkbox" id="ldAll" checked>全选 ${rows.length} 处</label>
 <div class="ldPick">${rows.map((x, i) => `<label><input type="checkbox" name="screenText" value="${i}" checked><small>${tc(x.start, false)}</small><span>${esc(x.text)}</span></label>`).join('')}</div>`,
    [
      ['', '取消'],
      ['go', '添加到语言列表', 'primary'],
    ],
  )
  $('#ldAll').onchange = (e) => $$('input[name=screenText]').forEach((el) => (el.checked = e.target.checked))
  if (!(await prompt)) return
  const items = $$('input[name=screenText]:checked')
    .map((x) => rows[+x.value])
    .map(({ id, param, text }) => ({ op: 'reading', id, param, text, versionOnly: true }))
  if (items.length) {
    const data = await busy('匹配原字和底图', () => rpc('bindDialogue', { ops: items, base: p.revision }))
    accept(data, { keep: true })
  }
}
function ldService(serv) {
  return serv.ready ? esc(serv.config.model) + '<small>' + esc(serv.config.base) + '</small>' : '未连接'
}
async function ldTranslate(mode = 'missing', pending = []) {
  ldClean()
  const info = await rpc('languageInfo')
  const chosen = ld.slot || (info.text.config.model ? 'text' : 'agent')
  const id = ld.id
  const proof = mode === 'proof'
  if (proof && !ld.filtered.some((c) => c.kind === 'caption')) throw Error('请先选择含字幕的列表')
  const requests = {
    proof: { proof: true, context: true, ids: ld.filtered.map((c) => c.id) },
    pending: { ids:pending, retry:true },
    missing: {},
    issues: { review: true },
    one: { ids: [id], retry: true, context: true },
    shown: { ids: ld.filtered.map((v) => v.id) },
    all: { retry: true },
  }
  let preview = null,
    seq = 0
  const a = modal(
    proof ? '校对原文字幕' : '翻译成 ' + (langNames[ld.locale] || ld.locale),
    `<div class="pair"><label>条目<select id="ldScope">${option(proof ? [['proof', '列表内字幕']] : [...(pending.length?[['pending','仅列表内待处理的 '+pending.length+' 条']]:[]), ['missing', '缺项与源变更'], ['issues', '缺项与有风险的译文'], ...(id ? [['one', '仅重译当前条目']] : []), ...(ld.filtered.length ? [['shown', '列表内缺项']] : []), ['all', '重译全部未锁定项']], mode)}</select></label>
 <label>文字服务<select id="ldSlot">${option(
   [
     ['agent', '当前助手'],
     ['text', '独立翻译'],
   ],
   chosen,
 )}</select></label></div>
 <div class="row"><div class="ldServer" id="ldServer"></div>${space}<button class="small alt" data-end="setup">配置</button></div>
 <div id="ldEstimate" class="note"></div><details><summary>将发送的文字、术语与相邻语境</summary><pre id="ldPackets"></pre></details>
 <small>仅发送下列文字，不上传画面、声音或文件。${proof ? '一并参考同时出现的画面字。返回修改建议后，勾选采纳。' : '共用模板字段会联动。已锁定和校对通过的条目跳过，结果写入地区版本。'}</small>`,
    [
      ['', '取消'],
      ['go', '开始翻译', 'primary'],
    ],
  )
  const go = $('#dialog [data-end=go]')
  const inspect = async () => {
    const turn = ++seq
    go.disabled = true
    const slot = $('#ldSlot').value,
      request = { locale: ld.locale, ...requests[$('#ldScope').value] }
    $('#ldServer').innerHTML = ldService(info[slot])
    let data
    try {
      data = await rpc('translationPlan', { request })
    } catch (e) {
      if (turn === seq && $('#ldEstimate')) $('#ldEstimate').textContent = e.message
      return
    }
    if (turn !== seq || !$('#ldEstimate')) return
    preview = { request, slot, approved: info[slot].config, revision: data.revision }
    $('#ldEstimate').textContent =
      `${data.total} 项 · 本地复用 ${data.local} · 发送 ${data.sent} 条 · ${data.batches} 次请求` +
      (data.batches && !info[slot].ready ? '，请先配置服务' : '')
    $('#ldPackets').textContent =
      data.packets.map((p) => JSON.stringify(p, null, 2)).join('\n') || '不发送任何内容'
    go.disabled = !data.total || (!info[slot].ready && !!data.batches)
    go.textContent = data.batches ? '确认发送' : '仅在本机应用'
  }
  $('#ldSlot').onchange = $('#ldScope').onchange = inspect
  inspect().catch(fail)
  const res = await a
  seq++
  const slot = $('#ldSlot').value
  if (!res) return
  if (res === 'setup') {
    if (slot === 'text') return ldSet('text')
    agent.conn = info.agent
    return agentSettings()
  }
  if (!preview) return
  ld.slot = slot
  let s
  try{ s = await busy(proof ? '校对原文' : '正在翻译', () => rpc('translateApi', preview)) }
  catch(e){
    if(p.revision===preview.revision&&await ask('本次没有写入译文',e.message,'重新检查范围'))
      return ldTranslate(mode,pending)
    if(p.revision!==preview.revision)throw e
    return
  }
  if(!s)return
  const r = s.languageReport
  if (proof) {
    toast(r.requests + ' 次请求 · ' + (r.input + r.output) + ' token ' + (r.errors[0] || ''), 5500)
    return ldReview(r.suggestions, preview.revision)
  }
  ld.view = true
  accept(s, { keep: true })
  if(r.pending?.length){
    const next=await modal('已写入 '+r.written+' 条 · '+r.pending.length+' 条未完成',
      note(r.errors.slice(0,5).join('\n'))+note('重试时只重新准备未完成的条目。发送前仍会列出全部待发文字。'),
      [['','稍后'],['check','查看版本'],['again','检查重试范围','primary']])
    if(next==='again')return ldTranslate('pending',r.pending)
    if(next==='check')return versionReview(r.locale)
    return
  }
  toast(
    `${r.locale} · 更新 ${r.written} 条　${r.requests} 次请求 · ${r.input + r.output} token` +
      (r.errors.length ? '　' + r.errors[0] : ''),
    6000,
  )
}
async function ldSpeech(sourceId = '') {
  if (job) return toast('当前任务完成后即可继续')
  if (langDesk.hidden) await ldOpen()
  const srv = (await rpc('languageInfo')).speech
  const sources = p.clips.filter((c) => c.kind !== 'cutout' && asset(c.asset)?.audio && !c.muted)
  const opts = [
    ['', '时间线混音'],
    ...sources.map((c) => [c.id, tc(c.start, false) + ' · ' + asset(c.asset).name]),
  ]
  if (sourceId && !sources.some((c) => c.id === sourceId)) throw Error('此片段已静音或没有声音，请重新选择')
  const cursor=sourceId?null:await rpc('speechCursor')
  const pendingSource=cursor?.request
  const saved = sourceId ? null : ld.prompt || (pendingSource&&opts.some(([k])=>k===pendingSource.clip)?pendingSource:null)
  const selected =
    sourceId ||
    (opts.some(([id]) => id === saved?.clip) ? saved.clip : sources.find((c) => c.id === sel)?.id || '')
  const screen = ld.state.rows
    .filter((c) => c.kind !== 'caption')
    .map((c) => c.text)
    .filter((s) => s.length < 22)
  const hints = [...new Set([...Object.keys(ld.state.style.terms), ...screen])].slice(0, 18)
  const m = modal(
    '从声音转写字幕',
    `${cursor&&saved?note('工程中有 '+cursor.count+' 段待转写。分析后请核对勾选范围。'):''}<div class="row"><div class="ldServer">${ldService(srv)}</div>${space}<button class="small alt" data-end="setup">设置转写服务</button></div>
 <label>声音来源<select id="ldClip">${option(opts, selected)}</select></label>
 <div class="pair"><label>起始帧<input type="number" min="0" id="ldStart"></label><label>末帧（含）<input type="number" id="ldEnd"></label></div>
 <label>口语语言<input id="ldSpoken" placeholder="中英混讲可留空，例如 zh 或 en" value="${esc(saved?.language || '')}"></label>
 <label>专名提示 · 可选<input id="ldHints" value="${esc(saved?.prompt || '')}" placeholder="仅传入需要识别的专名"></label>
 <div class="ldHints">${hints.map((h) => `<button class="small alt" data-hint="${esc(h)}">${esc(h)}</button>`).join('')}</div>
 <label class="row"><input type="checkbox" id="ldWord" ${saved?.words ? 'checked' : ''}>请求精确词时间 · 需支持 verbose_json</label>
 <label class="row"><input type="checkbox" id="ldQuiet" ${saved?.includeQuiet ? 'checked' : ''}>包括弱音及持续底噪段</label>
 <small>先在本机检测波形，不发送声音。长片自动在停顿处分段，可暂停校对。未完成的范围与专名提示随工程保存。仅返回整段文字时按发声能量估算词时间。</small>`,
    [
      ['', '取消'],
      ['go', '本机分析', 'primary'],
    ],
  )
  const range = () => {
    const c = clip($('#ldClip').value)
    $('#ldStart').value = c?.start ?? 0
    $('#ldEnd').value = lastFrame(c ? end(c) : dur())
  }
  $('#ldClip').onchange = range
  range()
  if (saved) {
    $('#ldStart').value = saved.start
    $('#ldEnd').value = lastFrame(saved.end)
  }
  for (const el of $$('#dialog [data-hint]'))
    el.onclick = () =>
      ($('#ldHints').value = [$('#ldHints').value, el.dataset.hint].filter(Boolean).join('，'))
  const result = await m
  if (!result) return
  const request = (ld.prompt = {
    clip: $('#ldClip').value,
    start: +$('#ldStart').value,
    end: frameEnd($('#ldEnd')),
    language: $('#ldSpoken').value.trim(),
    prompt: $('#ldHints').value.trim(),
    words: $('#ldWord').checked,
    includeQuiet: $('#ldQuiet').checked,
  })
  if (result === 'setup') {
    await ldSet('speech')
    return ldSpeech()
  }
  const info = await backgroundTask('分析语音间隙', () => rpc('speechPlan', { request }))
  if (request !== ld.prompt || dlg.open) return
  const until = info.request.end
  const local = new Set(info.local)
  const chosen = new Set(info.resume ?? (ld.resume?.ticket === info.ticket ? ld.resume.packets : info.spans.keys()))
  const wave = info.waveform.map((v, i) => `M${i} ${128 - v / 2}v${Math.max(2, v)}`).join('')
  const pending = modal(
    '确认转写范围',
    `<div class="ldServer">${ldService(srv)}</div>
 <svg id="ldWave" viewBox="0 0 ${info.waveform.length} 256" preserveAspectRatio="none"><path stroke="currentColor" d="${wave}"/></svg>
 <div class="between"><small>${tc(request.start)}</small><small>整段范围</small><small>${tc(until)}</small></div>
 ${info.resume?note(info.resume.length?'已选中尚未完成的 '+info.resume.length+' 段，已写入的字幕保持不变。':'声音或切片已变化，请重新勾选范围。'):''}
 <b id="ldBytes"></b>
 <div class="row"><button class="small alt" id="ldAll">全选</button><button class="small alt" id="ldNone">清空</button>${space}<button class="small alt" id="ldPrev">上一页</button><small id="ldPage"></small><button class="small alt" id="ldNext">下一页</button></div>
 <div class="ldPick" id="ldPacketsAudio"></div>
 <small>已缓存的转写留在本机。只上传勾选的单声道切片、语言及提示词，可能含背景声与少量重叠。先试听可排除无对白段。不会上传画面，也不会改写已有字幕。</small>
 ${note(request.prompt || '没有专名提示')}`,
    [
      ['', '取消'],
      ['back', '调整范围'],
      ...(!srv.ready?[['setup','设置服务']]:[]),['go','确认发送','primary'],
    ],
  )
  const selection = () => [...chosen].sort((a, b) => a - b)
  const size = 40, pages = Math.ceil(info.spans.length / size)
  let page = Math.floor((selection().find(i => !local.has(i)) || 0) / size)
  function summarize() {
    const ix = selection(), send = ix.filter(i => !local.has(i))
    const bytes = send.reduce((n, i) => n + info.bytesByPacket[i], 0)
    $('#ldBytes').textContent = `已选 ${ix.length} / ${info.spans.length} 段 · 复用 ${ix.length - send.length} · 发送 ${send.length} 段，最多 ${(bytes / 1048576).toFixed(2)} MB`
    const go = $('#dialog [data-end=go]')
    if (go) { go.disabled = !ix.length || (!srv.ready && !!send.length); go.textContent = send.length ? '确认发送' : '使用缓存' }
  }
  const list = $('#ldPacketsAudio')
  function renderPage() {
    ldEnd()
    list.innerHTML = info.spans.slice(page * size, (page + 1) * size).map(([a, b], j) => {
      const i = j + page * size
      return `<div class="row"><input type="checkbox" name="slice" value="${i}" ${chosen.has(i) ? 'checked' : ''} aria-label="发送第 ${i+1} 段">
      <small>${(a / 1000).toFixed(2)} – ${(b / 1000).toFixed(2)} 秒</small>
      ${local.has(i) ? '<small>已缓存</small>' : info.uncertain[i] ? '<small class="ldWarn">持续背景声？</small>' : ''}${space}
      <button class="small alt" data-listen="${i}">试听</button></div>`
    }).join('')
    list.scrollTop = 0
    $('#ldPage').textContent = (page + 1) + ' / ' + pages
    $('#ldPrev').disabled = !page
    $('#ldNext').disabled = page + 1 >= pages
    summarize()
  }
  $('#ldAll').onclick = () => { for (const i of info.spans.keys()) chosen.add(i); renderPage() }
  $('#ldNone').onclick = () => { chosen.clear(); renderPage() }
  $('#ldPrev').onclick = () => { --page; renderPage() }
  $('#ldNext').onclick = () => { ++page; renderPage() }
  list.onchange = ({target: el}) => { if (el.checked) chosen.add(+el.value); else chosen.delete(+el.value); summarize() }
  renderPage()
  list.onclick = async e => {
      const button = e.target.closest('[data-listen]')
      if (!button) return
      const listening = button.textContent === '停止'
      ldEnd()
      for (const b of document.querySelectorAll('#ldPacketsAudio [data-listen]')) b.textContent = '试听'
      if (listening) return
      const n = ++ld.serial
      audioCtx ??= new AudioContext({ sampleRate: 48000 })
      await audioCtx.resume()
      const data = await rpc('speechSample', { ticket: info.ticket, index: +button.dataset.listen }, true)
      const buf = await audioCtx.decodeAudioData(data)
      if (n !== ld.serial) return
      const src = (ld.src = audioCtx.createBufferSource())
      src.buffer = buf
      src.connect(audioCtx.destination)
      button.textContent = '停止'
      src.onended = () => {
        button.textContent = '试听'
        if (src === ld.src) ld.src = null
      }
      src.start()
  }
  const a = await pending
  ldEnd()
  const packets = selection()
  if (!a) return
  if (a === 'setup') await ldSet('speech')
  if (a !== 'go') return ldSpeech()
  ld.resume = { ticket: info.ticket, packets }
  const s = await backgroundTask('转写语音', () =>
    rpc('transcribeApi', { slot: 'speech', approved: srv.config, ticket: info.ticket, packets, local: info.local, cachedOnly:packets.every(i=>local.has(i)) }), true)
  if (ld.prompt !== request) return
  const r = s.languageReport
  ld.id = r.id || ld.id
  accept(s, { keep: true })
  toast(
    `新增 ${r.created} 句 · 校准 ${r.anchored} · 重复 ${r.duplicates} · 服务返回词时间 ${r.exact}/${r.words} · 复用 ${r.reused} 段`,
    5500,
  )
  if (!r.remaining) ld.resume = null
  if (r.remaining || r.checkFrames.length) {
    const msg = r.remaining ? r.pause + ' · 待处理 ' + r.remaining + ' 段，从 ' + (r.pendingMs / 1000).toFixed(1) + ' 秒继续。再次点转写可复用已完成切片。' : ''
    const warning = r.checkFrames.length ? '有 ' + r.checkFrames.length + ' 处交界需要核对，已标在对应字幕。' : ''
    if (dlg.open) return toast(msg + warning, 8500)
    const action = await modal('已写入 ' + r.created + ' 句', note(msg + warning), [
      ['', '关闭'], ...(r.checkFrames.length ? [['check','定位交界']] : []), ...(r.remaining ? [['go', '继续转写', 'primary']] : []),
    ])
    if (action === 'go') return ldSpeech()
    if (action === 'check') seek(r.checkFrames[0])
  }
}
const ldBadge = document.createElement('span')
ldBadge.id = 'ldBadge'
ldBadge.hidden = true
$('#viewer').append(ldBadge)
