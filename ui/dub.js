// The voice desk displays sample ranges and limits measured by the engine.
// A scoped plan is separate from its explicit, potentially billable request.
const db = {
  id: '',
  lang: 'source',
  prefs: new Map(),
  lane: null,
  token: 0,
  assets: '',
  engine: '',
  last: null,
}
const dbLabel = (tag) => (tag === 'source' ? '原文' : langNames[tag] || tag)
const dbOptions = () => [
  ['source', '原文'],
  ...(p.variants || [])
    .filter((r) => r.name && /^[a-z]{2,3}(-[\da-z]{2,8})*$/i.test(r.name))
    .map((r) => [r.name, dbLabel(r.name)]),
]
const dbSource = (k) => ({ api: 'AI 配音', system: '系统朗读', file: '导入录音' })[k] || '未配音'
const dbSec = (n) => (n / 1000).toFixed(2) + ' 秒'
const dbVoiceChoices = [
  'alloy',
  'ash',
  'ballad',
  'coral',
  'echo',
  'fable',
  'nova',
  'onyx',
  'sage',
  'shimmer',
  'verse',
  'marin',
  'cedar',
]
function dbLane(g, left, right) {
  if (!p.dubbed || agentKey()) return ''
  const lang = ldPreview() || p.dubLocale || 'source'
  const key = p.revision + '|' + lang
  if (db.lane?.key !== key) {
    const entry = (db.lane = { key, items: [] })
    rpc('dubLane', { locale: lang })
      .then((rows) => {
        if (db.lane === entry) {
          // Stagger overlapping actors on stable, separate sublanes.
          const ends = []
          for (const item of rows.sort((a, b) => a.start - b.start)) {
            const row = ends.findIndex((t) => t <= item.start)
            item.row = row < 0 ? ends.length : row
            ends[item.row] = item.end
          }
          entry.items = rows
          entry.depth = ends.length
          timeline()
        }
      })
      .catch(fail)
    return ''
  }
  if (!db.lane.items.length) return ''
  const cells = db.lane.items
    .filter((v) => v.start < right && v.end > left)
    .map((v, i) => {
      const s = v.start * ppf
      return (
        '<button class="dbLane ' +
        (v.issue ? 'warn' : v.muted ? 'muted' : '') +
        '" data-dub="' +
        esc(v.id) +
        '" title="' +
        esc(v.issue || v.voice) +
        ' · 拖动微调，单击编辑" style="top:' +
        (2 + v.row * 27) +
        'px;left:' +
        (g + s) +
        'px;width:' +
        Math.max(4, (v.end - v.start) * ppf - 2) +
        'px">' +
        icon(v.muted ? 'mute' : 'volume') +
        '<span class="cut">' +
        esc(v.label) +
        '</span></button>'
      )
    })
  return (
    '<div class="lane voiceLane" style="height:' +
    (3 + db.lane.depth * 27) +
    'px"><div class="trackhead">' +
    icon('volume') +
    '<span class="cut" title="配音 · ' +
    esc(dbLabel(lang)) +
    '">' +
    esc(lang === 'source' ? '原文配音' : lang) +
    '</span></div>' +
    cells.join('') +
    '</div>'
  )
}
function dbMove(ev, node) {
  stop()
  const item = db.lane.items.find((t) => t.id === node.dataset.dub)
  if (!item) return
  const locale = ldPreview() || p.dubLocale || 'source'
  let dx = 0
  drag(
    ev,
    (m) => {
      dx = m.clientX - ev.clientX
      node.style.transform = 'translateX(' + dx + 'px)'
    },
    () => {
      node.style.transform = ''
      if (Math.abs(dx) < 4) return dbOpen(item.id, locale)
      edit(
        {
          op: 'dialogue',
          id: item.id,
          change: {
            kind: 'dub',
            locale,
            adjust: { delayMs: clamp(item.delayMs + Math.round((dx / ppf / hz()) * 1000), -3000, 3000) },
          },
        },
        { keep: true },
      ).catch(fail)
    },
  )
}
function dbStop() {
  ++db.token
  if (db.src) {
    db.src.stop()
    db.src.disconnect()
    db.src = null
  }
  for (const b of $$('#dialog [data-hear]')) {
    b.classList.remove('on')
    b.textContent = b.dataset.label
  }
}
async function dbPlay(button, recut=null) {
  const was = button.classList.contains('on')
  dbStop()
  if (was) return
  const ticket = db.token
  try {
    button.classList.add('on')
    button.textContent = '准备…'
    audioCtx ??= new AudioContext({ sampleRate: 48000 })
    await audioCtx.resume()
    const data = await rpc(
      recut?'recutListen':'dubListen',
      recut||{ locale: db.lang, id: db.id, mode: button.dataset.hear, adjust: dbSettings() },
      true,
    )
    if (ticket !== db.token || !dlg.open) return
    const pcm = new Float32Array(data)
    if (!pcm.length) throw Error('此处没有可听的声音')
    const buf = audioCtx.createBuffer(2, pcm.length / 2, 48000)
    for (let i = 0; i < 2; i++) {
      const ch = buf.getChannelData(i)
      for (let j = 0; j < ch.length; j++) ch[j] = pcm[j * 2 + i]
    }
    const src = (db.src = audioCtx.createBufferSource())
    src.buffer = buf
    src.connect(audioCtx.destination)
    button.textContent = '停止'
    src.onended = () => {
      if (src === db.src) {
        db.src = null
        dbStop()
      }
    }
    src.start()
  } catch (e) {
    if (ticket === db.token) {
      dbStop()
      if(recut)throw e
      dbError(e.message)
    }
  }
}
function dbSettings() {
  if (!$('#dbBed')) return null
  const m = {
    bed: $('#dbBed').value,
    muted: $('#dbMute').checked,
    align: $('#dbAlign').checked,
    sourceTrack: +$('#dbTrack').value,
  }
  for (const el of $$('#dbTune input[type=number]')) {
    if (
      el.value === '' ||
      +el.value < +el.min ||
      +el.value > +el.max ||
      !Number.isFinite(+el.value) ||
      (el.dataset.prop.endsWith('Ms') && !Number.isInteger(+el.value))
    )
      throw Error('请检查数值范围')
    m[el.dataset.prop] = +el.value
  }
  return m
}
function dbError(message) {
  const node = $('#dbError')
  if (node) {
    node.textContent = message
    node.hidden = !message
  } else toast(message)
}
function dbTune(c) {
  dbStop()
  const pane = $('#dbRight')
  const item = c.dub,
    m = item?.mix
  const voice =
    item?.sources
      ?.map((a) => (asset(a.asset)?.name || '待定位录音') + ' · ' + dbSec(a.cut[0]) + '–' + dbSec(a.cut[1]))
      .join(' / ') || item?.voice
  const sources = [
    ...new Set(
      p.clips.filter((q) => asset(q.asset)?.audio && !q.muted && q.kind !== 'cutout').map((q) => q.track),
    ),
  ].sort((a, b) => a - b)
  const play = (mode, name) =>
    '<button class="alt small" data-label="' + name + '" data-hear="' + mode + '">' + name + '</button>'
  pane.innerHTML = `
 <div class="between"><div class="dbAt">${tc(c.start, false)} – ${tc(c.end - 1, false)}</div><button data-end="who" class="alt small cut" style="max-width:38%" title="修改说话人">角色 · ${esc(c.role || '旁白')}</button><button class="alt small" data-end="text">编辑台词</button></div>
 <p class="dbText">${esc(c.text || '还没有这句的译文，请先填写译文。')}</p>
 <div id="dbError" hidden></div>
 ${
   !item
     ? `<div class="dbNoTake">${icon('volume')}<b>这句还没有配音</b><small>可指定一个角色，也可按语言一次分配整条声轨。</small><div class="row">${play('original', '试听原声')}<button data-end="build" class="primary">选择声音</button></div></div>`
     : `
 <div class="dbMeta"><strong>${esc(dbSource(item.kind))}</strong>　${esc(voice)}<br>实长 ${dbSec(item.inputMs)}　→　${dbSec(item.durationMs)}　·　变速 ${item.tempo.toFixed(2)}×${item.alignedPauses ? ` · 对齐 ${item.alignedPauses} 处停顿` : ''}${item.pauseSavedMs ? ' · 压缩停顿 ' + item.pauseSavedMs + ' ms' : ''}</div>
 ${item.issue || item.note ? `<div class="dbWarn">${esc(item.issue || item.note)} ${item.issue.startsWith('文案') ? '<button class="alt small" data-end="keep">确认沿用</button>' : ''}</div>` : ''}
 <div class="row dbListen">${icon('play')}${play('original', '原声')}${play('bed', '底声')}${play('solo', '单句')}${play('mix', '混音')}${space}<button class="small alt" data-end="build">重新配音</button></div>
 <div id="dbTune">
 <div class="dbCols"><label>原声处理<select id="dbBed">${option(
   [
     ['reduce', '减弱中央对白'],
     ['duck', '自动闪避'],
     ['original', '保留原声'],
   ],
   m.bed,
 )}</select></label>
 <label>作用轨道<select id="dbTrack">${option([[-1, '原片混音'], ...sources.map((n) => [n, '轨道 ' + (n + 1) + ' · ' + (p.clips.find((c) => c.track === n && asset(c.asset)?.audio)?.kind === 'audio' ? '音频' : '视频')])], m.sourceTrack)}</select></label></div>
 <div class="dbGrid">${[
   ['reduceDb', '减弱 dB', 0, 36, 1],
   ['db', '增益 dB', -36, 12, 1],
   ['delayMs', '移位 ms', -3000, 3000, 10],
   ['speed', '语速 ×', 0.65, 1.75, 0.05],
   ['pitch', '音高 · 半音', -6, 6, 0.5],
   ['pauseMs', '停顿 ms', -280, 350, 10],
   ['pan', '声像', -1, 1, 0.1],
 ]
   .map(
     ([prop, name, min, max, step]) =>
       `<label>${name}<input type="number" data-prop="${prop}" min="${min}" max="${max}" step="${step}" value="${+m[prop].toFixed(3)}"></label>`,
   )
   .join('')}
 <label class="dbCheck"><input type="checkbox" id="dbMute" ${m.muted ? 'checked' : ''}>静音此句</label></div>
 </div>
 <div class="row dbSave"><label class="dbCheck" title="停顿为 0 时，依据原文词时间调整录音中有把握的停顿"><input type="checkbox" id="dbAlign" ${m.align ? 'checked' : ''}>对齐停顿</label><button data-end="remove" class="alt small">移除录音</button>${space}<button class="alt small" data-end="role">同角色套用</button><button data-end="save" class="on small">保存调整</button></div>
 <small>试听会使用当前调整。原人声与环境混在一起时可能有残留，可改用闪避。停顿为 0 时可根据词时间对齐已有空隙。</small>`
 }
 `
  for (const b of $$('#dbRight [data-hear]')) b.onclick = () => dbPlay(b)
  if ($('#dbTune'))
    $('#dbAlign').onchange = $('#dbTune').oninput = () => {
      dbStop()
      db.dirty = true
      dbError('可先试听，再保存调整')
    }
}
async function dbNew(lines) {
  const original = current()
  const reuse = original && isType(original) && original.kind !== 'caption'
  const start = reuse ? original.start : T
  const stop = reuse ? end(original) : start + Math.max(1, Math.round(hz() * 3))
  const insert = modal(
    '插入旁白',
    `
    <label>台词<textarea id="dbScript" style="height:82px" placeholder="输入需要配音的原文">${esc(reuse ? original.text : '')}</textarea></label>
    <label>角色<input id="dbWho" maxlength="64" list="dbPeople" placeholder="旁白"></label>
    <datalist id="dbPeople">${option([...new Set(lines.map((c) => c.role).filter(Boolean))], '')}</datalist>
    <div class="dbCols"><label>起始帧<input id="dbBegin" type="number" min="0" value="${start}"></label><label>末帧（含）<input id="dbFinish" type="number" min="0" value="${lastFrame(stop)}"></label></div>
    <label class="dbCheck"><input type="checkbox" id="dbOnScreen">同时在画面显示字幕</label>
    <small>先创建可编辑的台词，再选择录音或声音。本步不发送内容。</small>`,
    [
      ['', '取消'],
      ['wave', '系统朗读为 WAV'],
      ['insert', '添加到时间线', 'primary'],
    ],
  )
  const validate = () => {
    const t = +$('#dbBegin').value,
      u = $('#dbFinish').valueAsNumber+1
    $('#dialog [data-end=insert]').disabled =
      !$('#dbScript').value.trim() ||
      !$('#dbBegin').value ||
      !Number.isInteger(t) ||
      !Number.isInteger(u) ||
      t < 0 ||
      t >= u
  }
  $('#form').oninput = validate
  validate()
  const result = await insert
  if (result === 'wave') return voice($('#dbScript').value)
  if (!result) return lines.length ? dbOpen(db.id, db.lang) : undefined
  const t = +$('#dbBegin').value
  await edit(
    {
      op: 'caption',
      t,
      len: $('#dbFinish').valueAsNumber+1 - t,
      text: $('#dbScript').value.trim(),
      speaker: $('#dbWho').value.trim(),
      voiceOnly: !$('#dbOnScreen').checked,
    },
    { seek: true },
  )
  return dbOpen(sel, 'source')
}
async function dbOpen(id = '', lang = '', message = '') {
  stop()
  ldEnd()
  await chain
  if (!langDesk.hidden) ldClean()
  const options = dbOptions()
  const wanted =
    lang || ldPreview() || (ld.state?.version && !langDesk.hidden ? ld.locale : p.dubLocale || 'source')
  db.lang = options.some((x) => x[0] === wanted) ? wanted : 'source'
  const status = await rpc('dubStatus', { locale: db.lang }),
    lines = status.rows
  if (!lines.length) {
    const a = await modal(
      '时间轴配音',
      '<p>可以在播放头插入旁白，或先用字幕与语言导入、转写台词。每句都能单独配音和混音。</p>',
      [
        ['', '关闭'],
        ['language', '字幕与语言'],
        ['new', '插入旁白', 'primary'],
      ],
    )
    if (a === 'new') return dbNew(lines)
    if (a) return ldOpen()
    return
  }
  db.cast = new Map((status.bindings || []).map((b) => [[b.kind, b.locale, b.role].join('|'), b.voice]))
  db.id =
    [id, sel].find((key) => lines.some((c) => c.id === key)) ||
    (lines.find((c) => c.start <= T && T < c.end) || lines[0]).id
  db.dirty = false
  const question = modal(
    '时间轴配音',
    `
 <div class="between dbTop"><div class="row"><select aria-label="配音语言" id="dbLang">${option(options, db.lang)}</select><small>${status.recorded} / ${lines.length} 句有录音</small></div>
 <div class="row"><button data-end="setup" class="small alt">配音服务</button><button class="small alt" data-end="stems">导出音轨</button><button class="small alt" data-end="batch">导出版本</button></div></div>
 ${message ? '<div class="dbToast">' + esc(message) + '</div>' : ''}
 <div id="dbBody"><section id="dbLeft"><div class="row"><input type="search" id="dbSearch" placeholder="查找台词或角色"><select id="dbFilter">${option(
   [
     ['all', '全部'],
     ['empty', '未配'],
     ['issue', '需处理'],
   ],
   'all',
 )}</select></div>
 <div class="scroll" id="dbRows"></div></section><section class="scroll" id="dbRight"></section></div>`,
    [
      ['', '关闭'],
      ['new', '插入旁白'],
      ['view', '定位到画布'],
      ['build', '分配声音与配音', 'primary'],
    ],
    true,
  )
  dlg.classList.add('dbDesk')
  const selected = () => lines.find((c) => c.id === db.id)
  const show = () => {
    const c = selected()
    dbTune(c)
    seek(c.start)
    for (const el of $$('#dbRows button')) el.classList.toggle('current', el.dataset.cue === db.id)
  }
  const list = $('#dbRows')
  function draw() {
    const filter = $('#dbFilter').value,
      query = $('#dbSearch').value.toLowerCase()
    const visible = lines.filter(
      (c) =>
        (filter === 'all' || (filter === 'empty' ? !c.dub : c.dub?.issue || c.dub?.note)) &&
        ((c.role || '') + c.text).toLowerCase().includes(query),
    )
    list.innerHTML =
      visible
        .map(
          (c) => `<button data-cue="${esc(c.id)}" class="${c.id === db.id ? 'current' : ''}">
 <time>${tc(c.start, false)}</time><div><b class="cut">${esc(c.text || '缺译文')}</b><small class="cut ${c.dub?.issue ? 'dbWarn' : ''}">${esc([c.role, c.dub?.issue || c.dub?.note || (c.dub?.mix.muted ? '已静音' : c.dub?.voice || '未配音')].filter(Boolean).join(' · '))}</small></div></button>`,
        )
        .join('') || '<small>没有符合条件的台词</small>'
  }
  $('#dbFilter').onchange = $('#dbSearch').oninput = draw
  list.onclick = (e) => {
    const row = e.target.closest('button')
    if (!row || row.dataset.cue === db.id) return
    if (db.dirty) return dbError('请先保存调整，也可关闭放弃调整')
    db.id = row.dataset.cue
    show()
  }
  $('#dbLang').onchange = () => {
    if (db.dirty) {
      $('#dbLang').value = db.lang
      return dbError('请先保存调整，再切换语言')
    }
    closeModal('switch')
  }
  draw()
  show()
  $('#dbRows button.current')?.scrollIntoView({ block: 'nearest' })
  // Do not let a navigation button silently lose a mix the user just heard.
  const close = dlg.onclick
  dlg.onclick = (e) => {
    const btn = e.target.closest('[data-end]')
    if (btn && db.dirty && btn.dataset.end && !['save', 'role', 'keep', 'remove'].includes(btn.dataset.end)) {
      dbError('调整尚未保存。可先保存，或点关闭放弃调整')
      return
    }
    if (btn && ['save', 'role', 'keep'].includes(btn.dataset.end)) {
      try {
        dbSettings()
      } catch (err) {
        dbError(err.message)
        return
      }
    }
    close(e)
  }
  const answer = await question
  dbStop()
  if (!answer) return
  const c = selected()
  const back = (msg = '') => dbOpen(c.id, db.lang, msg)
  try {
    if (answer === 'who') {
      const go = await modal(
        '设置本句角色',
        `<label>说话人<input id="dbWho" maxlength="64" list="dbPeople" placeholder="旁白" value="${esc(c.role || '')}"></label>
        <datalist id="dbPeople">${option([...new Set(lines.map((c) => c.role).filter(Boolean))], '')}</datalist>
        <small>已有录音保持不变。按角色分配声音时会使用新的分组。</small>`,
        [
          ['', '取消'],
          ['save', '保存', 'primary'],
        ],
      )
      if (go)
        await edit(
          { op: 'dialogue', id: c.id, change: { kind: 'speaker', name: $('#dbWho').value.trim() } },
          { keep: true },
        )
      return back()
    }
    if (answer === 'switch') return dbOpen(c.id, $('#dbLang').value)
    if (answer === 'text' || answer === 'view') {
      select(c.id)
      if (langDesk.hidden) await ldOpen()
      if (db.lang !== 'source') ld.locale = db.lang
      ld.view = db.lang !== 'source'
      ld.id = c.id
      await ldLoad(false)
      await ldFocus(c.id, true)
      if (answer === 'text') $(db.lang === 'source' ? '#ldOriginal' : '#ldValue')?.focus()
      return
    }
    if (answer === 'new') return dbNew(lines)
    if (answer === 'setup') {
      await ldSet('tts')
      return back()
    }
    if (answer === 'build') return dbBuild(lines, c)
    if (answer === 'batch') return dbBatch()
    if (answer === 'stems') {
      const mode = await modal(
        '导出 ' + dbLabel(db.lang) + ' 立体声 WAV',
        note('48 kHz，时长与工程一致。仅输出音频，不会调用外部服务。'),
        [
          ['', '取消'],
          ['original', '原声'],
          ['bed', '处理后的底声'],
          ['solo', '仅配音'],
          ['mix', '最终混音', 'primary'],
        ],
      )
      if (mode) {
        const r = await busy('导出音轨', () => rpc('dubStem', { locale: db.lang, mode }))
        if (r) return back('已保存到 ' + r.path)
      }
      return back()
    }
    const adjust = dbSettings()
    if (answer === 'remove' && !(await ask('移除这一句的配音？', '保留原始素材，可以撤销。', '移除')))
      return back()
    let target = [c]
    if (answer === 'role') {
      target = lines.filter((a) => a.dub && (a.role || '') === (c.role || ''))
      if (
        !(await ask(
          '套用同一组混音参数？',
          '更新 ' + target.length + ' 句的音高、速度、停顿、声像、音量和底声处理，保留各句的移位和静音。',
          '套用',
        ))
      )
        return back()
      delete adjust.delayMs
      delete adjust.muted
    }
    await edit(
      target.map((row) => ({
        op: 'dialogue',
        id: row.id,
        change: {
          kind: 'dub',
          locale: db.lang,
          remove: answer === 'remove',
          keep: answer === 'keep',
          adjust,
        },
      })),
      { keep: true },
    )
    return back()
  } catch (e) {
    return back(e.message)
  }
}

function dbLangBoxes(selected) {
  return dbOptions()
    .filter(([l]) => l !== 'source')
    .map(
      ([tag, name]) =>
        `<label class="dbCheck"><input type="checkbox" value="${esc(tag)}" name="dubTag" ${tag === selected ? 'checked' : ''}>${esc(name)}</label>`,
    )
    .join('')
}
async function dbBatch() {
  if (dbOptions().length === 1) {
    await deliver(false)
    return
  }
  const prompt = modal(
    '音画同步导出',
    `<div class="dbTags">${dbLangBoxes(db.lang)}</div><small>每个版本输出一个 MP4，使用该版的画面字、字幕和配音。未配音的句子保留原声，有超时或过期录音会提示处理。</small>`,
    [
      ['', '返回'],
      ['master', '导出原文版'],
      ['render', '导出勾选版本', 'primary'],
    ],
  )
  if (db.lang === 'source') for (const el of $$('[name=dubTag]')) el.checked = true
  const ans = await prompt
  if (!ans) return dbOpen(db.id, db.lang)
  if (ans === 'master') return deliver(false, { language: null })
  const languages = $$('[name=dubTag]:checked').map((el) => el.value)
  if (!languages.length) return dbOpen(db.id, db.lang, '请勾选需要的版本')
  return deliver(true, { languages })
}
async function dbBuild(lines, c, opts = {}) {
  const back = (message = '') => dbOpen(c.id, db.lang, message)
  const services = await rpc('languageInfo'),
    svc = services.tts
  const system = (await rpc('engines')).voices
  const audio = p.assets.filter((a) => a.audio)
  const roles = [...new Set(lines.map((l) => l.role || ''))]
  const me = c.role || ''
  const currentFile = opts.file || (c.dub?.sources?.length === 1 ? c.dub.sources[0] : null)
  const kind = opts.kind || c.dub?.kind || db.engine || (svc.ready ? 'api' : 'file')
  const batches = dbOptions().length > 1
  let view = opts.scope || (!c.dub && lines.length > 1 ? 'fill' : 'one')
  if (!batches && view === 'versions') view = 'fill'
  const q = modal(
    '选择配音来源与台词',
    `
 <div class="dbCols"><label>来源<select id="dbSource">${option(
   [
     ['api', '语音 API · AI 生成'],
     ['file', '已有录音'],
     ['system', 'Windows 系统朗读'],
   ],
   kind,
 )}</select></label>
 <label>范围<select id="dbScope">${option([['one', c.dub ? '重配当前句' : '仅当前句'], ['fill', '缺少或已改动的句子'], ['speaker', (me || '旁白') + ' · 同角色'], ['range', '自定帧区间'], ...(batches ? [['versions', '多语言版本']] : [])], view)}</select></label></div>
 <div id="dbRange" class="dbCols" hidden><label>起始帧<input id="dbFrom" type="number" min="0" value="${c.start}"></label><label>末帧（含）<input id="dbUntil" type="number" max="${lastFrame(dur())}" value="${lastFrame(c.end)}"></label></div>
 <div id="dbTags" class="dbTags" hidden>${dbLangBoxes(db.lang)}</div>
 <div class="row" id="dbApi"><div class="ldServer">${ldService(svc)}</div>${space}<button class="small alt" data-end="setup">设置语音 API</button></div>
 <div class="between" id="dbCast"><small>角色音色 · 优先沿用已有声音</small><button class="alt small" id="dbAuto">分配空缺音色</button></div>
 <div id="dbVoices"></div>
 <datalist id="dbPreset">${option(dbVoiceChoices, '')}</datalist>
 <div id="dbFiles">
 <div class="row"><select id="dbFile">${option([['', '选择素材库录音'], ...audio.map((a) => [a.id, a.name])], currentFile?.asset || db.assets)}</select><button data-end="import" class="alt">导入录音</button></div>
 <div class="dbCols"><label>录音入点 · 秒<input type="number" min="0" step="0.001" value="${currentFile?.range?.[0] / 1000 || 0}" id="dbIn"></label><label>出点 · 秒<input type="number" min="0" step="0.001" value="${currentFile?.range?.[1] / 1000 || ''}" placeholder="末尾" id="dbOut"></label></div>
 <small>一份录音对应当前一句。长录音可指定入点与出点，每段最多 120 秒。</small></div>
 <label class="dbCheck" id="dbRevoice"><input type="checkbox" id="dbReplace">用当前音色替换范围内已有的其他录音</label>
 <p id="dbInfo" class="note"></p><div id="dbError" hidden></div>
 `,
    [
      ['', '返回'],
      ['next', '检查台词与范围', 'primary'],
    ],
  )
  dlg.classList.add('dbMake')
  $('#dbFile').onchange = () => {
    const same = $('#dbFile').value === currentFile?.asset
    $('#dbIn').value = same ? currentFile.range?.[0] / 1000 || 0 : 0
    $('#dbOut').value = same ? currentFile.range?.[1] / 1000 || '' : ''
  }
  const langs = () =>
    $('#dbScope').value === 'versions' ? $$('[name=dubTag]:checked').map((e) => e.value) : [db.lang]
  for (const el of document.querySelectorAll('[name=dubTag]')) {
    if (opts.langs) el.checked = opts.langs.includes(el.value)
    else if (db.lang === 'source') el.checked = true
  }
  if (opts.start != null) $('#dbFrom').value = opts.start
  if (opts.end != null) $('#dbUntil').value = lastFrame(opts.end)
  let fields = []
  function remember() {
    for (const [n, el] of fields.entries()) db.prefs.set(el.key, $('#dbV' + n).value.trim())
  }
  function show() {
    remember()
    const mode = $('#dbSource').value,
      api = mode === 'api',
      file = mode === 'file'
    const wasFile = $('#dbScope').disabled
    if (!wasFile) view = $('#dbScope').value
    $('#dbScope').disabled = file
    $('#dbScope').value = file ? 'one' : view
    const scope = $('#dbScope').value
    $('#dbTags').hidden = scope !== 'versions'
    $('#dbRange').hidden = scope !== 'range'
    $('#dbApi').hidden = !api
    $('#dbFiles').hidden = !file
    $('#dbRevoice').hidden = file || scope === 'one' || scope === 'fill'
    const used = scope === 'one' || scope === 'speaker' ? [me] : roles
    fields = file
      ? []
      : langs().flatMap((locale) =>
          used.map((role) => ({ locale, role, key: [mode, locale, role].join('|') })),
        )
    $('#dbVoices').innerHTML = fields
      .map(({ role, locale, key }, n) => {
        const existing =
          scope === 'one' && c.dub?.kind === mode && !c.dub.spliced ? c.dub.voice : db.cast.get(key)
        const v =
          db.prefs.get(key) ||
          existing ||
          (api
            ? ''
            : system.find((v) => v.toLowerCase().endsWith(locale.toLowerCase())) ||
              (locale === 'source' ? system[0] : '') ||
              '')
        return `<label><span class="cut">${esc(dbLabel(locale))} · ${esc(role || '旁白')}</span>${api ? `<input list="dbPreset" placeholder="音色 ID" id="dbV${n}" value="${esc(v)}">` : `<select id="dbV${n}">${option([['', '选择系统音色'], ...system], v)}</select>`}</label>`
      })
      .join('')
    $('#dbCast').hidden = !api || !fields.length
    $('#dbAuto').onclick = () => {
      const taken = new Set(fields.map((_, i) => $('#dbV' + i).value.trim()).filter(Boolean))
      const next = dbVoiceChoices.filter((v) => !taken.has(v))
      for (const [n, f] of fields.entries()) {
        const el = $('#dbV' + n)
        if (!el.value.trim()) el.value = next.shift() || dbVoiceChoices[n % dbVoiceChoices.length]
      }
      dbError('已填入常用音色 ID，请核对该服务是否支持。尚未发送台词。')
    }
    $('#dbInfo').textContent = api
      ? '仅将确认过的台词、模型和音色发送到语音服务，可能产生费用。推荐列表为常见 ID，以服务的语言与音色支持为准。AI 生成的声音请在发布时标明。'
      : file
        ? '保留录音原文件。本机检测实际发声长度，按句子时间自动适配。'
        : '仅使用系统已安装的朗读音色，请选择与台词语言相符的声音。不会联网。'
    $('#dialog [data-end=next]').disabled = api ? !svc.ready : !file && !system.length
    if (!file && !api && !system.length) dbError('没有可用的系统音色，可切到已有录音或 API。')
    else dbError('')
  }
  $('#dbSource').onchange = $('#dbScope').onchange = $('#dbTags').onchange = show
  show()
  const endWizard = dlg.onclick
  dlg.onclick = (e) => {
    if (e.target.closest('[data-end=next]')) {
      if (!langs().length) return dbError('请先选择一种语言')
      if (
        $('#dbScope').value === 'range' &&
        !(
          +$('#dbFrom').value >= 0 &&
          $('#dbUntil').valueAsNumber+1 > +$('#dbFrom').value &&
          $('#dbUntil').valueAsNumber+1 <= dur()
        )
      )
        return dbError('请检查起止帧')
      if ($('#dbSource').value === 'file' && !$('#dbFile').value) return dbError('请先选择录音')
      if ($('#dbSource').value === 'system' && fields.some((f, i) => !$('#dbV' + i).value))
        return dbError('当前系统可能没有此语言，请逐项确认音色或改用导入录音')
    }
    endWizard(e)
  }
  const a = await q
  remember()
  if (!a) return back()
  const mode = (db.engine = $('#dbSource').value),
    scope = $('#dbScope').value
  const resume = {
    kind: mode,
    scope,
    langs: langs(),
    start: $('#dbFrom').value,
    end: $('#dbUntil').valueAsNumber+1,
    file: { asset: $('#dbFile').value, range: [1000 * $('#dbIn').value, 1000 * $('#dbOut').value] },
  }
  try {
    if (a === 'setup') {
      await ldSet('tts')
      return dbBuild(lines, c, resume)
    }
    if (a === 'import') {
      const s = await rpc('dubImport', { revision: p.revision })
      if (s) {
        db.assets = s.dubReport.asset
        accept(s, { keep: true })
      }
      return dbBuild(lines, c, s ? { kind: 'file', scope: 'one', file: { asset: db.assets } } : resume)
    }
    const jobs = langs().map((locale) => {
      const j = { kind: mode, locale }
      if (scope === 'one') {
        j.ids = [c.id]
        j.force = !!c.dub
      }
      if (scope === 'speaker') j.role = me
      if (scope === 'range') {
        j.start = +$('#dbFrom').value
        j.end = $('#dbUntil').valueAsNumber+1
      }
      if (!$('#dbRevoice').hidden) j.replace = $('#dbReplace').checked
      if (mode === 'file') {
        j.asset = db.assets = $('#dbFile').value
        j.fromMs = Math.round(1000 * $('#dbIn').value)
        j.toMs = Math.round(1000 * $('#dbOut').value)
      } else {
        j.voices = Object.fromEntries(
          fields.filter((f) => f.locale === locale).map((f) => [f.role, db.prefs.get(f.key)]),
        )
      }
      return j
    })
    if (!jobs.length) return back('没有勾选语言')
    let request = { jobs }
    let completed=0, reused=0, calls=0
    while(true){
      const plan = await rpc('dubPlan', { request })
      if (!plan.total)
        return back('没有需要配音的条目 · 已有 ' + plan.skipped + ' 句，缺译文 ' + plan.missing + ' 句')
      const answer = await modal(
        '确认配音 · ' + plan.total + ' 句',
        note(
          request.jobs.map((j) => dbLabel(j.locale)).join('、') +
            '　·　跳过 ' +
            plan.skipped +
            ' 句　·　缺译文 ' +
            plan.missing +
            ' 句',
        ) +
          (plan.requests
            ? `<div class="ldServer">${ldService(svc)}</div><b>最多 ${plan.requests} 次请求 · ${plan.characters} 字符</b><small>费用由所选服务按其规则收取。仅发送以下台词、音色、模型及输出格式，不上传声音、视频或文件。</small>
   <div class="dbSent scroll">${plan.sent.map((x) => '<div><small>' + esc(x.voice) + '</small><br>' + esc(x.input) + '</div>').join('')}</div>`
            : '<small>只处理本机录音、系统朗读或复用已有配音。不会发送任何台词。</small>') +
          (plan.generated
            ? note(plan.folder ? '生成录音保存在 ' + plan.folder : '接下来选择录音文件的长期保存位置。')
            : '') +
          '<small>创建可撤销的工程音轨。撤销不会删除录音文件或退回已发生的服务费用。</small>',
        [
          ['', '返回'],
          ['run', plan.requests ? '确认发送并配音' : '应用配音', 'primary'],
        ],
      )
      if (!answer) return completed ? back('已写入 '+completed+' 句，未继续重试') : dbBuild(lines, c, resume)
      const s = await busy('生成配音', () =>
        rpc('dubBuild', {
          request,
          sent: plan.sent,
          slot: 'tts',
          approved: svc.config,
          revision: plan.revision,
        }),
      )
      if (!s) return back()
      const r = s.dubReport
      accept(s, { keep: true })
      completed+=r.written
      reused+=r.reused
      calls+=r.requests
      if(!r.pending?.length) {
        return back('已写入 '+completed+' 句 · 复用 '+reused+' · 请求 '+calls+' 次'+
          (r.issues.length?' · '+r.issues.length+' 处需处理':''))
      }
      const remaining=request.jobs.map(j=>{
        const ids=r.pending.filter(x=>x.locale===j.locale&&(!j.ids||j.ids.includes(x.id))).map(x=>x.id)
        return {...j,ids}
      }).filter(j=>j.ids.length)
      const retry=await ask('已写入 '+completed+' 句 · '+r.pending.length+' 句待处理',
        r.errors.slice(0,4).join('\n')+'\n重试只包含未完成的台词，下一步会重新列出发送范围。','检查重试范围')
      if(!retry||!remaining.length)return back('已写入 '+completed+' 句 · '+r.pending.length+' 句待处理')
      request={jobs:remaining}
    }
  } catch (e) {
    return back(e.message)
  }
}
