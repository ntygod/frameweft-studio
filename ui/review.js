// Data-only change review. The preview always uses the exact checked subset.
const reviewNames = {
  strip:'声道处理',alignment:'同步录音',
  x: '水平位置',
  y: '垂直位置',
  size: '字号',
  width: '文字宽度',
  text: '文案',
  color: '文字颜色',
  font: '字体',
  bold: '粗体',
  outline: '描边',
  shadow: '阴影',
  align: '对齐方式',
  backdrop: '衬底',
  hidden: '隐藏画面',
  muted: '静音',
  opacity: '不透明度',
  scale: '缩放',
  angle: '旋转',
  volume: '音量',
  start: '起始帧',
  len: '时长',warp:'时间曲线',binding:'源片有效范围',group:'片段编组',mixOut:'交接淡出',
  offset: '源帧偏移',
  track: '轨道编号',
  fadeIn: '淡入',
  fadeOut: '淡出',
  keys: '关键帧（源帧）',
  reference: '人工参考',
  param: '参数名',
  variants: '多版本',
  tracks: '轨道数',
  parent: '关联片段',
  asset: '素材编号',
  original: '原文',
  fill: '修复底色',
  repair: '修复方法',
  mask: '蒙版',
  rig: '主体运动',
  typeset: '局部排版',
  camera: '智能取景',
  canvas: '工程画幅',
  cue: '动画路径',
  content:'复合内容',reel:'内容引用',swaps:'本处替换',reels:'复合片段',
  touch: '路径与修复',
  tilt: '原字角度',
  rect: '原字或蒙版范围',
  typeTrack: '文字运动',
  matte: '主体轮廓',
  tolerance: '色差',
  inkColor: '原字色',
  keyColor: '抠像色',
  halo: '笔画扩边',
  cleanFrame: '背景源帧',
  cleanOther: '另一端背景帧',
  inkTail: '原字投影范围',
  finish: '文字外观',
  grade:'精细调色',cube:'3D LUT',brightness: '亮度',
  contrast: '对比度',
  saturation: '饱和度',
  rawMotion: '固定轮廓',
  pins: '手工校正',
  motion: '平移跟踪',
  coverage: '有效区间',
  lift: '主体补底',
  slot: '模板槽位',
  catalog: '字轨',
  script: '对白与翻译',
  plane: '透视平面',
  origin: '来源',
  placed: '复用组合',
}
const reviewKind = (v) => ({ tracks: '轨道', variants: '版本', ...kinds, cutout: '主体' })[v.kind] || '对象'
const reviewRange = (span) => (span[0] === span[1] - 1 ? `第 ${span[0]} 帧` : `${span[0]}–${span[1] - 1} 帧`)
function reviewValue(k, v) {
  if (v == null) return '<span class="dim">无</span>'
  if (typeof v === 'boolean') return v ? '开' : '关'
  if(k==='warp'||k==='swaps')return esc(v)
  if(k==='binding')return '源片 '+Number(v.first.toFixed(3))+' – '+Number(v.last.toFixed(3))+' 帧'
  if(k==='len'&&v===0)return '已超出范围 · 保留在原片上'
  if(k==='group')return '已编组'
  if(k==='script')return esc([v.speaker,(v.words||[]).length+' 个词',...Object.entries(v.takes||{}).map(([l,t])=>l+' '+t.voice+' · '+(t.mix.muted?'静音':t.mix.db+' dB · '+t.mix.speed+'× · '+t.mix.delayMs+' ms · 音高 '+t.mix.pitch+' · 停顿 '+t.mix.pauseMs+' ms'+(t.mix.align?'（自动对齐）':'')+' · 声像 '+t.mix.pan+' · '+(t.mix.bed==='original'?'':t.mix.reduceDb+' dB ')+({reduce:'减弱对白',duck:'闪避',original:'原声'})[t.mix.bed])),...(v.words||[]).filter(w=>w.mark||w.timing==='manual').map(w=>w.text+(w.mark?' ◆':'')+' '+w.start+'–'+w.end+' ms'),...Object.entries(v.cells||{}).map(([name,c])=>name+' '+c.rendered+(c.locked?'（已锁）':''))].filter(Boolean).join(' · '))
  if (k === 'variants')
    return (
      Object.entries(v)
        .map(([a, b]) => `<div><span class="dim">${esc(a === 'name' ? '名称' : a)}　</span>${esc(b)}</div>`)
        .join('') || '空行'
    )
  if(k==='strip')return esc(mxSummary(v))
  if(k==='alignment')return esc((asset(v.asset)?.name||'录音')+' · '+v.anchors.length+' 个同步点 · '+(v.bypass?'听原声':'听外录')+(v.support?' · '+v.support+' 处匹配':' · 手动校准'))
  if(k==='grade')return gradeTitle(v)
  if(k==='cube')return esc(v?.name||'无')
  if (k === 'keys')
    return (
      Object.entries(v)
        .map(
          ([prop, list]) =>
            `<div>${esc(reviewNames[prop]||gradeKnobs[prop.replace('grade.','')]?.[0]||prop)}　${list.map(([n, val]) => `${n} 帧 / ${round(val)}`).join('，')}</div>`,
        )
        .join('') || '无'
    )
  if (k === 'rect' && Array.isArray(v))
    return v.map((x, i) => ['左', '上', '宽', '高'][i] + ' ' + round(x * 100) + '%').join(' · ')

  if (k === 'finish' && typeof v === 'object')
    return (
      `字距 ${round(v.tracking)} px · 宽度 ${round(100 * v.stretch)}%` +
      (v.samples ? `<br>取样 ${v.samples} 帧 · 拟合 ${round(v.similarity * 100)}%` : '')
    )
  if (k === 'inkTail' && Array.isArray(v))
    return v.every((n) => !n)
      ? '无'
      : `水平 ${round(v[0])} px · 垂直 ${round(v[1])} px · 柔度 ${round(v[2])} px`
  if (k === 'slot' && typeof v === 'object') return esc(v.label || v.role || '参数槽')
  if (typeof v === 'object')
    return Array.isArray(v) ? `${v.length} 条记录` : `${Object.keys(v).length} 个属性`

  if (typeof v === 'number') {
    if (['scale', 'opacity', 'volume', 'saturation', 'contrast', 'brightness'].includes(k))
      return round(v * 100) + '%'
    if (['angle', 'tilt'].includes(k)) return round(v) + '°'
    if (['size', 'width', 'halo', 'outline', 'x', 'y'].includes(k)) return round(v) + ' px'
    if (['len', 'fadeIn', 'fadeOut', 'start', 'cleanFrame'].includes(k)) return v + ' 帧'
  }
  if (['inkColor', 'keyColor', 'fill', 'color'].includes(k) && /^#[\da-f]{6}$/i.test(v))
    return `<i class="rv-color" style="background:${v}"></i>${esc(v)}`
  if (k === 'align') return { left: '居左', center: '居中', right: '居右' }[v] || esc(v)
  if (k === 'repair' || k === 'mask')
    return (
      {
        detail: '笔画修复',
        surface: '四边融合',
        vertical: '上下插值',
        horizontal: '左右插值',
        ink: '按字色',
        flat: '纯色',
        blur: '模糊',
        chroma: '色度',
        subject: '主体',
        rect: '矩形',
        ellipse: '椭圆',
      }[v] || esc(v)
    )
  return v === '' ? '<span class="dim">空白</span>' : esc(v)
}
async function openReview(source, drop) {
  await chain
  if ($('#review').open || dlg.open || job) return
  stop()
  if (agent.busy || agent.draft) return toast('请先应用或放弃助手草稿')
  const demo = source === 'demo' || source === 'coast'
  if (
    (state.dirty && (demo || !state.path)) ||
    (!state.demo && !state.path && !demo)
  ) {
    const msg = state.dirty
      ? '有未保存的修改。请先另存当前进度，避免基准与提案不一致。'
      : '请打开生成提案时使用的基准工程。'
    const a = await modal(
      '审阅前先保留当前进度',
      note(msg),
      state.dirty
        ? [
            ['', '返回编辑'],
            ['copy', '另存为…', 'primary'],
          ]
        : [
            ['', '返回'],
            ['open', '打开工程…', 'primary'],
          ],
    )
    if (a === 'copy' && (await change('saveAs'))) return openReview(source, drop)
    if (a === 'open' && (await change('open', {}, { reset: true }))) return openReview(source, drop)
    return
  }
  let result
  try {
    result = await busy('核对基准与素材', () => rpc('reviewStart', { source, drop }))
    if (result) showReview(result)
  } catch (e) {
    if (result) await rpc('reviewClose', { token: result.token })
    if (String(e.message).includes('已取消')) return
    const a = await modal(
      '无法审阅这份修改',
      note(e.message) + `<small>当前工程没有改动。打开提案前，请确认所用的工程版本和原片一致。</small>`,
      [
        ['', '返回编辑'],
        ['open', '打开基准工程…'],
        ['again', '重新选择…', 'primary'],
      ],
    )
    if (a === 'open') return change('open', {}, { reset: true })
    if (a === 'again') return openReview(source)
  }
}
function showReview(data) {
  const box = $('#review'),
    { groups, token, duration } = data
  for (const g of groups) {
    const m = data.merged?.find((x) => x.id === g.id)
    if (!m) continue
    g.merge = m
    if (m.spans.length) g.spans = m.spans
    for (const v of g.items)
      for (const f of v.fields) {
        const p = m.fields.find((x) => x.id === v.id && x.key === f.key)
        if (p && p.current !== p.base && p.current !== '多项') {
          f.before = p.current
        }
      }
  }

  // A patch is a newly created layer, but has visible original text.
  for (const g of groups)
    for (const item of g.items) {
      if (item.action === 'add' && item.kind === 'patch') {
        const old = item.fields.find((f) => f.key === 'original')?.after
        const next = item.fields.find((f) => f.key === 'text')
        if (old && next) {
          item.fromPrint = old
          item.label = old + ' → ' + next.after
          next.before = old
          item.fields = item.fields.filter((f) => f.key !== 'original')
        }
      }
      const order = [
        'text',
        'rect',
        'font',
        'size',
        'color',
        'volume',
        'muted',
        'x',
        'y',
        'angle',
        'opacity',
        'scale',
        'start',
        'len',
        'finish',
        'repair',
        'keys',
      ]
      const rank = (f) => (order.includes(f.key) ? order.indexOf(f.key) : 999)
      item.fields.sort((a, b) => rank(a) - rank(b))
    }

  let included = new Set(groups.filter((g) => g.merge?.selected !== false).map((g) => g.id)),
    index = 0,
    t = 0,
    mode = 'paired'
  let request = 0,
    drawing = false,
    lastReady = -1,
    closing = false,
    blocked = false,
    timer
  const voiceVersions=[...new Set(groups.flatMap(g=>g.voices||[]))]
  let auditionLocale=voiceVersions[0]||'source'
  if(voiceVersions.length&&!voiceVersions.includes('source'))voiceVersions.push('source')
  const currentGroup = () => groups[index]
  const title = (g) => {
    const v = g.items[0]
    return (
      (v.fromPrint ? '' : v.action === 'remove' ? '删除 · ' : v.action === 'add' ? '新增 · ' : '') +
      (v.label || v.id || reviewKind(v)) +
      (g.items.length > 1 ? ` 等 ${g.items.length} 项` : '')
    )
  }
  const shortRange = (g) =>
    g.spans.length
      ? reviewRange(g.spans[0]) + (g.spans.length > 1 ? ` 等 ${g.spans.length} 段` : '')
      : '工程设置'
  box.className = ''
  box.innerHTML = `
    <div class="rv-heading">
      ${icon('review')}<h2>审阅修改</h2>${data.demo ? '<span class="chip">示例</span>' : ''}
      <span class="rv-project cut" title="基准版本 ${esc(data.base)} · ${esc(data.source)}">${esc(data.project)}</span>
      ${space}${voiceVersions.length?`<select id="rvVersion" style="width:128px" aria-label="试听版本" title="同时切换画面与配音">${option(voiceVersions.map(l=>[l,dbLabel(l)]),auditionLocale)}</select>`:""}<div class="rv-switch"><button data-view="paired" class="on">并排对照</button><button data-view="wipe">滑动对照</button><button data-view="delta" title="高亮当前帧中像素变化的位置">变化区域</button></div>
      <button class="ico" id="rvClose" aria-label="关闭审阅" title="返回编辑  Esc">${icon('close')}</button>
    </div>
    <div class="rv-intent"><b>修改说明</b><span tabindex="0">${esc(data.intent)}</span></div>
    <div id="rvNames"><span>原工程</span><span id="rvCandidate">勾选后</span></div>
    <div class="rv-stage" id="rvStage">
      <div><canvas id="rvFrom"></canvas></div>
      <div><canvas id="rvTo"></canvas></div>
      <input id="rvSplit" type="range" min="0" max="100" value="50" aria-label="左右对比位置">
      <div id="rvDivider"></div>
      <em id="rvLoading" hidden>正在预览…</em>
    </div>
    <div class="rv-transport">
      <button id="rvPlay" class="ico" title="试听并播放 · 空格" aria-label="播放对比">${icon('play')}</button>
      <button id="rvAudition" title="切换试听当前工程和勾选后的声音"></button>
      <button id="rvBack" class="ico" title="上一帧  ←" aria-label="上一帧">${icon('prev')}</button>
      <button id="rvNext" class="ico" title="下一帧  →" aria-label="下一帧">${icon('next')}</button>
      <input id="rvFrame" type="number" min="0" max="${duration - 1}" aria-label="帧号"><small>帧</small>
      <div class="rv-seek"><div id="rvMarks"></div><input id="rvTime" type="range" min="0" max="${Math.max(duration - 1, 1)}" step="1" aria-label="同帧对照定位"></div>
      <small id="rvCounter"></small><button id="rvLocate" class="small" title="跳到当前修改所在时段">定位修改</button>
    </div>
    <section id="rvBody">
      <div id="rvNav">
        <div class="rv-nav-head"><label><input type="checkbox" id="rvAll" checked>全部修改</label>${space}<small id="rvCount"></small><button id="rvOnly" class="small" title="仅勾选当前修改组">只选此组</button></div>
        <div id="rvList" class="scroll">${groups
          .map(
            (g, i) => `
        <div class="rv-entry ${g.merge?.conflicts.length || g.merge?.blocked ? 'collide' : ''}" data-idx="${i}"><input type="checkbox" ${g.merge?.blocked ? 'disabled' : ''} data-tick="${i}" aria-label="采纳 ${esc(title(g))}" checked>
        <button data-focus="${i}"><span class="rv-kind">${icon(kindIcon(g.items[0].kind))}${esc(reviewKind(g.items[0]))}</span>
        <span class="cut">${g.merge?.blocked ? '已阻止 · ' : g.merge?.conflicts.length ? '有冲突 · ' : ''}${esc(title(g))}</span><small>${shortRange(g)}</small></button></div>`,
          )
          .join('')}</div>
      </div>
      <div id="rvDetails"><div class="rv-headrow"><b>修改项</b><span>原值</span><span>提议值</span></div><div id="rvFields" class="scroll"></div></div>
    </section>
    <footer><span id="rvHint" role="status"></span>${space}<button id="rvDismiss" class="pill">全部拒绝</button><button id="rvApply" class="primary"></button></footer>`
  box.showModal()

  // Start both mixes on the same clock. Switching gain never restarts a
  // decoder or shifts the transport. Decode the next pair ahead of the cut.
  let audition = null,
    listenAfter = true
  function toggleGain() {
    $('#rvAudition').textContent = listenAfter ? '听 B · 勾选后' : '听 A · 当前'
    if (!audition) return
    audition.gains.forEach((gain, i) => {
      const t = audioCtx.currentTime
      gain.gain.cancelScheduledValues(t)
      gain.gain.setTargetAtTime(i === Number(listenAfter) ? 1 : 0, t, 0.005)
    })
  }
  function pauseReview() {
    if (!audition) return
    const a = audition
    audition = null
    cancelAnimationFrame(a.raf)
    clearTimeout(a.timer)
    for (const s of a.sources) {
      s.stop()
      s.disconnect()
    }
    a.gains.forEach((g) => g.disconnect())
    $('#rvPlay').innerHTML = icon('play')
  }
  async function playReview() {
    if (audition) {
      pauseReview()
      return
    }
    if (blocked || closing) return
    if (t >= duration - 1) locate(0)
    audioCtx ??= new AudioContext({ sampleRate: 48000 })
    const a = (audition = {
      start: t,
      sources: new Set(),
      gains: [audioCtx.createGain(), audioCtx.createGain()],
    })
    a.gains.forEach((g, i) => {
      g.gain.value = Number(i === Number(listenAfter))
      g.connect(audioCtx.destination)
    })
    const groups = [...included],
      rate = hz(data)
    $('#rvPlay').innerHTML = icon('pause')
    const at = (n) => (Math.round((n * 48000) / rate) - Math.round((a.start * 48000) / rate)) / 48000
    function trouble(e) {
      if (audition === a) {
        pauseReview()
        $('#rvHint').textContent = '试听暂停 · ' + e.message
      }
    }
    async function loadPair(n) {
      const buffers = await Promise.all(
        [false, true].map((after) => rpc('reviewSound', { after, t: n, groups, token,locale:auditionLocale }, true)),
      )
      if (audition !== a) return
      a.clock ??= audioCtx.currentTime + 0.045
      const when = a.clock + at(n)
      for (const [i, buf] of buffers.entries()) {
        const pcm = new Float32Array(buf)
        if (!pcm.length) continue
        const b = audioCtx.createBuffer(2, pcm.length / 2, 48000)
        for (let ch = 0; ch < 2; ch++) {
          const data = b.getChannelData(ch)
          for (let k = 0; k < data.length; k++) data[k] = pcm[k * 2 + ch]
        }
        const src = audioCtx.createBufferSource()
        src.buffer = b
        src.connect(a.gains[i])
        src.onended = () => a.sources.delete(src)
        a.sources.add(src)
        const late = Math.max(0, audioCtx.currentTime - when)
        if (late < b.duration) src.start(when + late, late)
      }
      const next = n + Math.round(5 * rate)
      if (next < duration)
        a.timer = setTimeout(
          () => loadPair(next).catch(trouble),
          Math.max(0, (a.clock + at(next) - audioCtx.currentTime - 2) * 1000),
        )
    }
    function pump() {
      if (audition !== a) return
      const n = a.start + Math.floor(Math.max(0, audioCtx.currentTime - a.clock) * rate)
      if (n >= duration) {
        pauseReview()
        locate(duration - 1)
        return
      }
      if (!drawing && n !== t) {
        t = n
        $('#rvTime').value = t
        $('#rvFrame').value = t
        $('#rvCounter').textContent = tc(t, false, data)
        request++
        buttons()
        clearTimeout(timer)
        draw()
      }
      a.raf = requestAnimationFrame(pump)
    }
    try {
      await audioCtx.resume()
      await loadPair(a.start)
      pump()
    } catch (e) {
      trouble(e)
    }
  }
  if($('#rvVersion'))$('#rvVersion').onchange=e=>{
    auditionLocale=e.target.value
    locate(t)
  }
  $('#rvPlay').onclick = playReview
  $('#rvAudition').onclick = () => {
    listenAfter = !listenAfter
    toggleGain()
  }
  toggleGain()

  const tick = (i) => included.has(groups[i].id)
  function buttons() {
    const n = included.size
    $('#rvCount').textContent = `已选 ${n} / ${groups.length} 组`
    $('#rvAll').indeterminate = n > 0 && n < groups.length
    $('#rvAll').checked = n === groups.length
    $('#rvCandidate').textContent = n ? `勾选后 · ${n} 组` : '未勾选修改'
    $('#rvApply').textContent = `采纳 ${n} 组修改`
    $('#rvApply').disabled = blocked || closing || !n || lastReady !== request
    $('#rvOnly').disabled = !!currentGroup().merge?.blocked
    $('#rvBack').disabled = t <= 0
    $('#rvNext').disabled = t >= duration - 1
    if (!blocked && !closing)
      $('#rvHint').textContent = !n
        ? '请勾选要保留的修改。'
        : !tick(index)
          ? '当前组已排除。重新勾选可加入右侧预览。'
          : '只采纳勾选项，可一次撤销。首次保存需另存。'
    $$('#rvList .rv-entry').forEach((b, i) => {
      b.classList.toggle('active', i === index)
      b.classList.toggle('excluded', !tick(i))
      b.querySelector('input').checked = tick(i)
    })
  }

  function focusGroup(i, jump = true) {
    index = i
    const g = groups[i],
      rows = []
    if (g.merge && (g.merge.blocked || g.merge.conflicts.length)) {
      rows.push(`<div class="rv-linked">${esc(conflictText({ ...g.merge, selected: tick(i) }))}</div>`)
    }
    if (g.items.length > 1)
      rows.push(`<div class="rv-linked">这 ${g.items.length} 项共享对象或剪辑关系，需一起采纳。</div>`)
    if (g.items.some((v) => v.kind === 'variants'))
      rows.push(
        '<div class="rv-linked">版本表会影响绑定的文字或配音。采纳后在“多版本”中选择一行，检查套用效果。</div>',
      )
    else if (!g.spans.length)
      rows.push('<div class="rv-linked">此组影响工程设置或多版本数据，当前画面可能不变。</div>')
    if (g.spans.length > 1)
      rows.push(
        `<div class="rv-linked">${g.spans
          .slice(0, 50)
          .map(([l, r]) => `<button data-jump="${l}" class="small">${reviewRange([l, r])}</button>`)
          .join('')}${g.spans.length > 50 ? '…' : ''}</div>`,
      )
    for (const v of g.items) {
      if (g.items.length > 1 || v.action === 'add' || v.action === 'remove')
        rows.push(
          `<div class="rv-linked">${v.fromPrint ? '原位改字 · ' : v.action === 'remove' ? '删除 ' : v.action === 'add' ? '新增 ' : ''}${esc(v.label || v.id || reviewKind(v))}</div>`,
        )
      for (const { key, before, after, row, detail } of v.fields) {
        rows.push(
          `<div class="rv-field"><b>${esc(v.fromPrint && key === 'text' ? '画面文字' : reviewNames[key] || key)}${row ? ' ' + row : ''}</b><div>${reviewValue(key, before)}</div><div>${reviewValue(key, after)}</div></div>`,
        )
        if (detail) {
          const values = (record) =>
            record
              ? Object.entries(record)
                  .map(
                    ([k, val]) =>
                      `<div><span class="dim">${esc(k === 'rect' ? '区域' : reviewNames[k] || k)}　</span>${reviewValue(k, val)}</div>`,
                  )
                  .join('')
              : '<span class="dim">无</span>'
          rows.push(
            `<div class="rv-linked">时间线上 ${detail.count} 帧的记录发生变化${detail.rows.length < detail.count ? '，列出其中 ' + detail.rows.length + ' 帧' : ''}。点击帧号查看。</div>`,
          )
          for (const point of detail.rows)
            rows.push(
              `<div class="rv-field"><button class="small" data-jump="${point.frame}">第 ${point.frame} 帧 ↗</button><div>${values(point.before)}</div><div>${values(point.after)}</div></div>`,
            )
        }
      }
    }
    $('#rvFields').innerHTML = rows.join('')
    $('#rvFields').scrollTop = 0
    $('#rvMarks').innerHTML = g.spans
      .slice(0, 2500)
      .map(([l, r]) => `<i style="left:${(100 * l) / duration}%;width:${(100 * (r - l)) / duration}%"></i>`)
      .join('')
    $('#rvLocate').disabled = !g.spans.length
    if (jump) {
      if(g.voices?.length&&!g.voices.includes(auditionLocale)){
        auditionLocale=g.voices[0]
        $('#rvVersion').value=auditionLocale
      }
      const [a, b] = g.spans[0] || [0, 1]
      const inCurrent = g.spans.some(([l, r]) => t >= l && t < r)
      const mark = g.items.flatMap((item) => item.fields).find((f) => f.detail)?.detail.rows[0]?.frame
      locate(mark ?? (inCurrent && lastReady >= 0 ? t : Math.floor((a + b - 1) / 2)))
    } else buttons()
  }
  function locate(n) {
    if (closing) return
    pauseReview()
    t = clamp(Math.round(n), 0, duration - 1)
    $('#rvTime').value = t
    $('#rvFrame').value = t
    $('#rvCounter').textContent = tc(t, false, data)
    $('#rvStage').removeAttribute('data-ready')
    request++
    buttons()
    clearTimeout(timer)
    timer = setTimeout(draw, 28)
  }
  function problem(e) {
    pauseReview()
    blocked = true
    $('#rvLoading').hidden = true
    $('#rvHint').textContent = e.message
    $('#rvHint').classList.add('error')
    $('#rvDismiss').textContent = '返回编辑'
    buttons()
  }
  async function draw() {
    if (drawing || !box.open || closing) return
    drawing = true
    const seq = request,
      frame = t
    const delay = setTimeout(() => {
      if (!closing && box.open) $('#rvLoading').hidden = false
    }, 150)
    const lease = claimFrame(false, true)
    try {
      const buffer = await rpc(
        'reviewFrame',
        { token, t: frame, groups: [...included],locale:auditionLocale, detail: mode === 'wipe', capacity: lease?.limit },
        true,
      )
      if (!box.open || seq !== request || closing) return
      const [w, h] = new Uint32Array(buffer, 0, 2)
      const pixels = i => new Uint8ClampedArray(buffer.byteLength === 8 ? sharedFrame : buffer,
        (buffer.byteLength === 8 ? 0 : 8) + i * w * h * 4, w * h * 4)
      for (const [i, cv] of [$('#rvFrom'), $('#rvTo')].entries()) {
        if (cv.width !== w) cv.width = w
        if (cv.height !== h) cv.height = h
        if (i === 1 && mode === 'delta') continue
        cv.getContext('2d').putImageData(
          new ImageData(pixels(i), w, h),
          0,
          0,
        )
      }
      if (mode === 'delta') {
        const before = pixels(0)
        // The WebView buffer is mapped read-only. Decorate only a private copy.
        const after = buffer.byteLength === 8 ? pixels(1).slice() : pixels(1)
        let hits = 0
        for (let i = 0; i < after.length; i += 4) {
          const d = Math.max(
            Math.abs(before[i] - after[i]),
            Math.abs(before[i + 1] - after[i + 1]),
            Math.abs(before[i + 2] - after[i + 2]),
          )
          if (d > 0) {
            hits++
            const tint = 0.38 + Math.min(0.44, d / 190)
            after[i] = after[i] * (1 - tint) + 255 * tint
            after[i + 1] = after[i + 1] * (1 - tint) + 141 * tint
            after[i + 2] = after[i + 2] * (1 - tint) + 47 * tint
          } else {
            for (let j = i; j < i + 3; j++) after[j] *= 0.38
          }
        }
        $('#rvTo')
          .getContext('2d')
          .putImageData(new ImageData(after, w, h), 0, 0)
        $('#rvNames').firstElementChild.textContent = hits
          ? '橙色为预览画面中发生变化的像素'
          : '这一帧没有可见像素变化'
      } else $('#rvNames').firstElementChild.textContent = data.modified ? '当前工程 · 含手调' : '原工程'
      lastReady = seq
      $('#rvStage').dataset.ready = String(frame)
      buttons()
    } catch (e) {
      if (seq === request && !closing) problem(e)
    } finally {
      lease?.()
      clearTimeout(delay)
      drawing = false
      if (!closing && box.open) {
        $('#rvLoading').hidden = true
        if (seq !== request) draw()
      }
    }
  }
  function finish() {
    pauseReview()
    clearTimeout(timer)
    closing = true
    box.close()
    box.innerHTML = ''
    box.onkeydown = box.oncancel = box.onclick = box.onchange = null
  }
  async function reject() {
    if (closing) return
    closing = true
    try {
      await rpc('reviewClose', { token })
    } finally {
      finish()
    }
  }
  async function apply() {
    if (!included.size || closing || lastReady !== request || blocked) return
    pauseReview()
    closing = true
    box.querySelectorAll('button,input').forEach((el) => (el.disabled = true))
    buttons()
    $('#rvHint').textContent = '正在核对素材并采纳…'
    const stopCheck = setTimeout(() => {
      const button = $('#rvDismiss')
      if (!button || !closing) return
      button.disabled = false
      button.textContent = '取消核对'
      button.onclick = async () => {
        button.disabled = true
        await rpc('cancel')
      }
    }, 450)
    const focus = (tick(index) ? currentGroup() : groups.find((g) => included.has(g.id))).objects[0]
    try {
      const s = await rpc('reviewAdopt', { token, groups: [...included], focus })
      agentReset(true)
      finish()
      accept(s, { reset: data.demo })
      modeRestore(focus)
      toast(`已采纳 ${included.size} 组修改 · Ctrl+Z 撤销 · Ctrl+S 另存`)
    } catch (e) {
      closing = false
      $('#rvDismiss').disabled = $('#rvClose').disabled = false
      $('#rvDismiss').onclick = reject
      problem(e)
    } finally {
      clearTimeout(stopCheck)
    }
  }
  function modeRestore(focus) {
    seek(t)
    select(clip(focus) ? focus : '')
  }
  box.oncancel = (e) => {
    e.preventDefault()
    reject()
  }
  box.onkeydown = (e) => {
    if (e.target.matches('input[type=range],input[type=number]')) return
    if (e.code === 'Space') {
      e.preventDefault()
      return playReview()
    }
    if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') {
      e.preventDefault()
      locate(t + (e.key === 'ArrowLeft' ? -1 : 1))
    }
  }
  $('#rvList').onclick = (e) => {
    const btn = e.target.closest('[data-focus]')
    if (btn && !closing) focusGroup(+btn.dataset.focus)
  }
  $('#rvFields').onclick = (e) => {
    if (e.target.dataset.jump) locate(+e.target.dataset.jump)
  }
  $('#rvTime').oninput = (e) => locate(+e.target.value)
  $('#rvFrame').onchange = (e) => locate(+e.target.value)
  $('#rvFrame').onkeydown = (e) => {
    if (e.key === 'Enter') {
      e.preventDefault()
      e.target.blur()
    }
  }
  $('#rvSplit').oninput = (e) => $('#rvStage').style.setProperty('--wipe', e.target.value + '%')
  $('#rvBack').onclick = () => locate(t - 1)
  $('#rvNext').onclick = () => locate(t + 1)
  $('#rvLocate').onclick = () => {
    const r = currentGroup().spans
    locate((r.find(([a]) => a > t) || r[0])[0])
  }
  box.onchange = (e) => {
    if (closing) return
    const i = e.target.dataset.tick
    if (i != null) {
      const id = groups[+i].id
      if (e.target.checked) included.add(id)
      else included.delete(id)
      focusGroup(+i)
    } else if (e.target.id === 'rvAll') {
      included = new Set(
        e.target.checked
          ? groups.filter((g) => !g.merge?.blocked && !g.merge?.conflicts.length).map((g) => g.id)
          : [],
      )
      locate(t)
    }
  }
  $$('#review [data-view]').forEach(
    (b) =>
      (b.onclick = () => {
        if (closing) return
        mode = b.dataset.view
        $('#rvStage').classList.toggle('wipe', mode === 'wipe')
        $('#rvStage').classList.toggle('delta', mode === 'delta')
        $$('#review [data-view]').forEach((c) => c.classList.toggle('on', c === b))
        locate(t)
      }),
  )
  $('#rvOnly').onclick = () => {
    if (!closing) {
      if (currentGroup().merge?.blocked) return
      included = new Set([currentGroup().id])
      focusGroup(index)
    }
  }
  $('#rvClose').onclick = $('#rvDismiss').onclick = reject
  $('#rvApply').onclick = apply
  if (data.demo) {
    t = data.demoFrame
    focusGroup(0, false)
    locate(t)
  } else focusGroup(0)
}
