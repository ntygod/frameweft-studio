// The cut remains an ordinary selectable layer. Changes to the layout,
// the shadow and source range use a shared plate without rerunning inference.
function liftControls(c) {
  const l = c.lift
  const launch = btn(
    'liftOpen',
    'cutout',
    l ? '查看底图与投影' : '切出并补底',
    '从原片移除主体，再独立移动或换图',
    l ? 'small alt wide' : 'small primary wide',
  )
  if (!l) return '<div class="between"><h3>主体分层</h3><small>当前为复制</small></div>' + launch
  const pct = Math.round((l.seen * 100) / Math.max(l.seen + l.painted, 1))
  return (
    '<div class="between"><h3>主体分层</h3><small class="mint">' +
    (l.mode === 'replace' ? '替换图片' : pct + '% 原片取样') +
    '</small></div>' +
    '<div class="lift-choices">' +
    [
      ['liftCopy', 'copy', '复制'],
      ['liftKeep', 'lift', '切出'],
      ['liftRemove', 'remove', '移除'],
    ]
      .map(([cmd, mode, label]) =>
        btn(
          cmd,
          '',
          label,
          { copy: '保留原片主体，同时显示副本', lift: '清理原位置，独立移动主体', remove: '只留补过的底图' }[
            mode
          ],
          l.mode === mode ? 'small on' : 'small alt',
        ),
      )
      .join('') +
    '</div>' +
    launch +
    (l.lost.length ? '<small>第 ' + l.lost[0][0] + ' 帧缺少定位，保留原画</small>' : '')
  )
}
function inLift(c, t = T) {
  const l = c.lift
  return (
    !l ||
    (l.mode !== 'remove' &&
      t >= l.first &&
      t < l.end &&
      (l.mode === 'copy' || l.available.some(([a, b]) => a <= t && t < b)))
  )
}
async function liftDialog(c, initial = null) {
  stop()
  await chain
  if (!c || c.kind !== 'cutout') return
  const l = c.lift,
    id = c.id,
    base = p.revision
  const engines = await rpc('engines')
  const images = p.assets.filter((a) => a.kind === 'image' && !state.missing.includes(a.id))
  const guards = p.clips
    .filter(
      (a) =>
        (a.matteOrigin || a.id) !== (c.matteOrigin || id) &&
        a.kind === 'cutout' &&
        a.asset === c.asset &&
        tmFrame(a,c.start)===tmFrame(c,c.start),
    )
    .filter((a, i, all) => i === all.findIndex((x) => (x.matteOrigin || x.id) === (a.matteOrigin || a.id)))
  const parent = p.clips.find(
    (a) =>
      ['video', 'image'].includes(a.kind) &&
      a.asset === c.asset &&
      tmFrame(a,c.start)===tmFrame(c,c.start) &&
      (!c.origin || c.origin === (a.origin || a.id)),
  )
  if (!parent) return toast('请恢复原视频层，并让主体层和原片在时间线上对齐')
  const max = end(c) - 1,
    endFrame = clamp((l?.end ?? end(c)) - 1, c.start, max)
  let t = clamp(T, c.start, max)
  const m = initial || l || {}
  const methods = [
    ['texture', '纹理补绘'],
    ...(engines.lama || l?.method === 'lama' ? [['lama', 'LaMa · 本机补绘']] : []),
  ]
  const pct = l ? Math.round((l.seen * 100) / Math.max(l.seen + l.painted, 1)) : 0
  const modes = [
    ['lift', '切出主体，补原位'],
    ['remove', '移除主体，只留底图'],
    ...(images.length ? [['replace', '用图片替换主体']] : []),
    ...(l ? [['copy', '保留原片和副本']] : []),
  ]
  const panes = [
    ['source', '原片'],
    ['clean', '底图'],
    ['evidence', '取样来源'],
    ['shadow', '投影'],
    ['composite', '合成'],
  ]
  const ans = modal(
    l ? '检查底图与投影' : '切出主体并重建底图',
    `
  <div class="mask-layout lift-panel">
    <div class="edge-preview">
      <div class="row lift-views">${panes.map(([v, n]) => '<button class="small" data-lift-view="' + v + '" ' + (!l && v !== 'source' ? 'disabled' : '') + '>' + n + '</button>').join('')}</div>
      <div class="mask-stage" id="liftStage"><img id="liftImage" alt=""><span id="liftWait" role="status">读取画面…</span></div>
      <div class="row edge-time">
        <button class="small alt" id="liftPrev" title="前一帧">‹</button>
        <input type="range" id="liftTime" aria-label="查看帧" min="${c.start}" max="${max}" value="${t}">
        <button class="small alt" id="liftNext" title="后一帧">›</button>
        <span id="liftFrame"></span>
      </div>
      <div id="liftLegend"></div>
    </div>
    <div class="lift-side">
      <label>图层操作<select id="liftMode">${option(modes, m.mode || 'lift')}</select></label>
      <label id="liftTile">替换图 · 沿用动态轮廓<select id="liftReplace">${option(
        images.map((a) => [a.id, a.name]),
        m.replace,
      )}</select></label>
      <div class="pair"><label>首帧<input id="liftFirst" type="number" min="${c.start}" max="${max}" value="${clamp(m.first ?? c.start, c.start, max)}"></label><label>末帧 · 含<input id="liftEnd" type="number" min="${c.start}" max="${max}" value="${initial ? m.end - 1 : endFrame}"></label></div>
      <div class="pair"><label>外扩 · px<input id="liftExpand" type="number" min="0" max="40" value="${m.expand ?? 4}"></label><label><span class="lift-reach">投影半径 · px<button id="liftSuggest" type="button" title="按主体较长一边的一半估算起始半径，可继续修改">估算</button></span><input id="liftShade" type="number" min="0" max="240" value="${m.shade ?? 0}"></label></div>
      <div id="liftShadow"><div class="edge-pair"><label for="liftStrength">随主体移动的投影</label><output id="liftPct"></output></div>
        <input id="liftStrength" type="range" min="0" max="180" step="5" value="${Math.round((m.strength ?? 0.9) * 100)}">
        <div class="pair"><label>水平偏移<input id="liftDX" type="number" min="-8192" max="8192" value="${m.shift?.[0] ?? 0}"></label><label>垂直偏移<input id="liftDY" type="number" min="-8192" max="8192" value="${m.shift?.[1] ?? 0}"></label></div>
      </div>
      <label class="row" title="根据轮廓周围的可见纹理校准底图。背景有轻微错位时可开启。"><input id="liftAlign" type="checkbox" ${(m.localAlign ?? l?.localAlign ?? true) ? 'checked' : ''}>局部对齐底图</label>
      <label>缺少可靠取样时<select id="liftMethod">${option(methods, m.method || methods.at(-1)[0])}</select></label>
      <label>干净帧 · 留空自动寻找<div class="row"><input id="liftRef" placeholder="自动" type="number" value="${m.reference ?? ''}"><button class="small alt" id="liftAt">取此帧</button><button class="small alt" id="liftAuto">自动</button></div></label>
      ${guards.length ? '<label>保护前景蒙版<select id="liftGuard">' + option([['', '不额外指定'], ...guards.map((a) => [a.matteOrigin || a.id, '轨道 ' + (a.track + 1) + ' · ' + name(a)])], m.guard || '') + '</select></label>' : ''}
      ${parent.hidden ? '<label class="row"><input type="checkbox" id="liftRestore" checked>同步显示已隐藏的原片层</label>' : ''}
      <small id="liftAdvice" aria-live="polite"></small>
    </div>
  </div>`,
    [
      ['', '取消'],
      ...(l ? [['redo', '重新分析', 'alt']] : []),
      ['ok', l ? '应用设置' : '生成底图', 'primary'],
    ],
    true,
  )
  const get = (n) => $('#lift' + n),
    pic = get('Image'),
    time = get('Time'),
    submit = dlg.querySelector('[data-end=ok]')
  let currentView = l ? 'clean' : 'source',
    closed = false,
    serial = 0,
    working = false,
    url
  const fields = () => ({
    id,
    mode: get('Mode').value,
    first: +get('First').value,
    end: +get('End').value + 1,
    expand: +get('Expand').value,
    shade: +get('Shade').value,
    localAlign: get('Align').checked,
    strength: +get('Strength').value / 100,
    shift: [+get('DX').value, +get('DY').value],
    method: get('Method').value,
    reference: get('Ref').value === '' ? null : +get('Ref').value,
    guard: get('Guard')?.value || '',
    replace: get('Mode').value === 'replace' ? get('Replace').value : '',
    showBase: get('Restore')?.checked || false,
  })
  const regenerate = (o) =>
    !l ||
    o.guard !== l.guard ||
    o.method !== l.method ||
    o.reference !== l.reference ||
    o.showBase ||
    o.first < (l.analysisFirst ?? l.first) ||
    o.end > (l.analysisEnd ?? l.end) ||
    o.shade > (l.analysisShade ?? l.shade) ||
    o.expand > (l.analysisExpand ?? l.expand) + 4
  function refreshLift() {
    const v = fields(),
      rebuild = regenerate(v)
    get('Tile').hidden = v.mode !== 'replace'
    get('Align').parentElement.hidden = v.mode === 'copy'
    get('Shadow').hidden = !v.shade || !['lift', 'replace'].includes(v.mode)
    get('Suggest').textContent = v.shade ? '关闭' : '估算'
    get('Suggest').title = v.shade ? '保留原片里的投影' : '按主体长边的一半估算初始半径，可继续修改'
    get('Pct').textContent = Math.round(v.strength * 100) + '%'
    const invalid =
      Array.from(dlg.querySelectorAll('input[type=number]')).some(
        (el) => !el.validity.valid || (!el.value && el !== get('Ref')),
      ) || v.end <= v.first
    submit.disabled = invalid
    const redo = dlg.querySelector('[data-end=redo]')
    if (redo) {
      redo.disabled = invalid
      redo.hidden = rebuild
    }
    submit.textContent = rebuild ? (l ? '重新生成' : '生成底图') : '应用设置'
    get('Advice').textContent = invalid
      ? '检查帧区间与数值范围'
      : v.reference !== null
        ? '仅取主体已离开的同镜头画面。请在原片中先核对。'
        : rebuild
          ? '先用其他帧，仅补绘盲区。投影半径为 0 时保留原影。'
          : '可复用底图。改过轮廓请重新分析。'
    get('Frame').textContent = t + ' 帧'
    const outside = t < v.first || t >= v.end
    const gap =
      (l && !l.available.some(([a, b]) => a <= t && t < b)) ||
      (c.rig && !motionIndex(c).hits.has(tmFrame(c,t)))
    const legend = get('Legend')
    legend.textContent = !l
      ? '先检查逐帧轮廓。生成底图后可切换取样来源、投影与合成。'
      : outside
        ? '当前帧在处理区间外，保留原画。'
        : gap
          ? '当前帧缺少可靠定位，保留原画。'
          : rebuild
            ? '此处为上次分析结果。重新生成后更新。'
            : currentView === 'shadow'
              ? '紫色显示估计的阴影。仅移动明暗变化，保留新位置的纹理。'
              : currentView === 'composite'
                ? '主画布合成 · 关闭面板后可直接拖动主体。'
                : '绿色为原片取样（约 ' +
                  pct +
                  '%），橙色为' +
                  (l.engines?.includes('lama') ? '本机补绘' : '纹理补绘') +
                  '，紫色为投影。比例按主体经过的区域统计。'
    if (currentView === 'source' && l)
      legend.textContent =
        '取样帧 ' + l.sources.slice(0, 12).join(' · ') + (l.sources.length > 12 ? ' …' : '')
    for (const el of dlg.querySelectorAll('[data-lift-view]'))
      el.classList.toggle('on', el.dataset.liftView === currentView)
    serial++
    pump()
  }
  async function pump() {
    if (working || closed) return
    working = true
    const stamp = serial,
      v = fields()
    try {
      const settings = l && !regenerate(v) && !submit.disabled ? v : undefined
      const bytes = await rpc('liftView', { id, t, view: currentView, settings }, true)
      if (closed || stamp !== serial) return
      if (url) URL.revokeObjectURL(url)
      pic.src = url = URL.createObjectURL(new Blob([bytes], { type: 'image/jpeg' }))
      pic.dataset.frame = t
      pic.dataset.view = currentView
      get('Wait').textContent = ''
    } catch (e) {
      if (!closed) get('Wait').textContent = e.message
    } finally {
      working = false
      if (stamp !== serial && !closed) pump()
    }
  }
  for (const el of dlg.querySelectorAll('[data-lift-view]'))
    el.onclick = () => {
      currentView = el.dataset.liftView
      refreshLift()
    }
  time.oninput = () => {
    t = +time.value
    refreshLift()
  }
  for (const [id, k] of [
    ['Next', 1],
    ['Prev', -1],
  ])
    get(id).onclick = () => {
      time.value = t + k
      time.oninput()
    }
  get('At').onclick = () => {
    get('Ref').value = t
    currentView = 'source'
    refreshLift()
  }
  get('Suggest').onclick = (e) => {
    e.preventDefault()
    const a = asset(c.asset),
      s = a.working?.[0] / a.w || Math.min(p.width / a.w, p.height / a.h)
    get('Shade').value = +get('Shade').value
      ? 0
      : clamp(Math.round(0.5 * s * Math.max(a.w * c.rect[2], a.h * c.rect[3])), 12, 240)
    refreshLift()
  }
  get('Auto').onclick = () => {
    get('Ref').value = ''
    refreshLift()
  }
  for (const el of dlg.querySelectorAll('.lift-side :is(select,input)'))
    el.oninput = () => {
      if(el.id==='liftAlign' && l && currentView==='source')currentView='clean'
      if (['liftDX', 'liftDY', 'liftStrength', 'liftMode', 'liftReplace'].includes(el.id) && l)
        currentView = 'composite'
      refreshLift()
    }
  if (l && (t < l.first || t >= l.end)) {
    const a = Math.max(c.start, l.first),
      b = Math.min(max, l.end - 1)
    if (a <= b) {
      t = clamp(t, a, b)
      time.value = t
    }
  }
  const initialSettings = fields()
  refreshLift()
  const action = await ans
  closed = true
  if (url) URL.revokeObjectURL(url)
  if (!action) return
  const opts = fields()
  if (action === 'redo' || regenerate(opts)) {
    try {
      const s = await busy('重建主体下方的背景', () => rpc('lift', { ...opts, base }))
      mode = 'select'
      original = false
      accept(s)
      if (current()?.lift) {
        seek(t)
        await liftDialog(current())
      }
    } catch (e) {
      if (e.message.includes('取消')) return toast('已取消，原有图层保持不变')
      const a = await ask('底图未更改', e.message || String(e), '调整设置')
      if (a) return liftDialog(c, opts)
    }
  } else {
    if (JSON.stringify(fields()) !== JSON.stringify(initialSettings))
      await edit({ op: 'liftOptions', ...opts })
    seek(t)
  }
}
