// The modal holds one Rust draft. Mouse moves only draw source-space guides.
// A released pin re-solves the shot from cached evidence; one commit = one undo.
function frameMain(c = current()) {
  if (c?.parent) c = clip(c.parent)
  if (c?.kind === 'cutout')
    c =
      clip(c.binding?.video) ||
      clip(c.origin) ||
      p.clips.find((v) => v.asset === c.asset && v.kind === 'video' && active(v))
  const ok = (v) => v && !v.hidden && ['video', 'image'].includes(v.kind)
  return ok(c) ? c : p.clips.find((v) => ok(v) && active(v)) || p.clips.find(ok)
}
function frameEntry(c, el) {
  if (
    !c ||
    !['video', 'image', 'cutout', 'patch'].includes(c.kind) ||
    (c.kind === 'patch' &&
      ((!c.plane && !c.typeTrack && !c.cue) || mode === 'region' || c.slot?.role === 'shot'))
  )
    return
  const base = frameMain(c)
  if (!base || base.hidden) return
  const follow = c.kind === 'cutout' || c.kind === 'patch'
  const title = follow ? '跟随此对象取景' : base.camera ? '调整智能取景' : '智能取景与多画幅'
  el.insertAdjacentHTML('beforeend',cueBtn('camOpen','fit','取景',title+' · 框选目标、校正运镜或生成多个尺寸','small '+(base.camera?'on':'alt')))
  el.querySelector('#camOpen').onclick = () => frameDialog(base, follow ? c.id : '').catch((e) => toast(e.message))
}
const framePresets = [
  ['720,1280', '竖屏  9∶16 · 720p'],
  ['1080,1920', '竖屏  9∶16 · 1080p'],
  ['1080,1080', '方形  1∶1'],
  ['1080,1350', '竖屏  4∶5'],
  ['1280,720', '横屏  16∶9 · 720p'],
  ['1920,1080', '横屏  16∶9 · 1080p'],
  ['3840,2160', '横屏  16∶9 · 4K'],
]
async function frameDialog(base, targetId = '') {
  stop()
  await chain
  const c = clip(base.id),
    a = asset(c.asset)
  const session = 'cam-' + Date.now(),
    scope = { id: c.id, base: p.revision, session }
  const q = c.camera || {}
  const labels = p.clips.filter(
    (v) =>
      !v.hidden &&
      ((v.kind === 'cutout' && (v.origin === c.id || v.binding?.video === c.id)) ||
        (v.parent === c.id && v.slot?.role !== 'shot')),
  )
  const hasArt = labels.some((v) => v.kind === 'patch')
  const size = p.width + ',' + p.height
  const presets = [
    [size, '当前画幅 · ' + p.width + ' × ' + p.height],
    ...framePresets.filter((v) => v[0] !== size),
  ]
  let t = clamp(T, c.start, end(c) - 1),
    tool = 'focus',
    draft = false,
    running = false,
    closed = false,
    dirty = !!targetId || !c.camera
  let info = null,
    seq = 0,
    timer,
    bar,
    origin = null,
    mark = null,
    provisional = null,
    request = null
  const check = (id, txt, v) =>
    '<label class="camCheck"><input id="' +
    id +
    '" type="checkbox" ' +
    (v ? 'checked' : '') +
    '>' +
    esc(txt) +
    '</label>'
  const slider = (id, txt, max, val) =>
    '<label class="camRange">' +
    txt +
    '<input type="range" id="' +
    id +
    '" min="0" max="' +
    max +
    '" value="' +
    val +
    '"><output>' +
    val +
    '%</output></label>'
  const open = modal(
    '智能取景',
    `
      <div class="camArea">
        <div class="camLeft">
        <div class="camTab"><div role="group" aria-label="原片操作"><button id="camFocus" class="on">框选跟随</button><button id="camPin">固定构图</button></div>
        <span id="camTip">点选主体，或在原片上框住它</span></div>
        <div class="camScreens">
          <div class="camWell"><canvas id="camSource" aria-label="原片，点按或拖动框选"></canvas><span>原片</span></div>
          <div class="camWell"><canvas id="camResult" aria-label="实际取景结果"></canvas><span id="camLabel">当前画面</span></div>
        </div>
        <div class="camRuler"><button id="camPrev" class="ico" title="上一帧">${icon('prev')}</button><input aria-label="预览帧" type="range" id="camAt" min="${c.start}" max="${end(c) - 1}" value="${t}"><button id="camNext" class="ico" title="下一帧">${icon('next')}</button><output id="camTime"></output></div>
        <div id="camPins"></div>
        </div>
        <div class="camOptions">
        <label>目标画幅<select id="camSize">${option(presets, c.camera ? size : p.width >= p.height ? '720,1280' : '1280,720')}</select></label>
        ${labels.length ? '<details id="camLayers" ' + (targetId ? 'open' : '') + '><summary>优先保留的图层</summary><div>' + labels.map((v) => '<label class="camCheck"><input type="checkbox" value="' + esc(v.id) + '" ' + ((targetId ? [targetId] : q.priority || []).includes(v.id) ? 'checked' : '') + '><span class="cut">' + esc(name(v)) + '</span></label>').join('') + '</div></details>' : ''}
        ${slider('camSafe', '安全边距', 20, Math.round((q.safe ?? 0.065) * 100))}
        ${slider('camSmooth', '运镜平稳', 100, Math.round((q.smooth ?? 0.62) * 100))}
        ${check('camSeparate', '移开图文与画中画', q.separate !== false)}
        ${c.kind === 'video' ? check('camRecover', '从成片分离固定图文', !hasArt && !c.camera) : ''}
        <div class="camHelp" id="camHelp"></div>
        <details id="camMore"><summary>更多选项</summary>
        ${check('camSteady', '减轻平移抖动，预留 5% 余量', q.steady)}
        ${check('camAll', '沿用设置到全部主镜头', false)}
        <button class="small alt wide" id="camClear">清除本片段构图锚点</button>
        </details>
        <label class="camRange" hidden id="camZoomField">取景倍率<input type="range" id="camZoom" min="32" max="200" value="100"><output>100%</output></label>
        <button id="camTry" class="alt wide">预览取景</button>
        <div class="camState" role="status" id="camStatus"></div>
        </div>
      </div>
    `,
    [
      ['multi', '多画幅导出', 'alt'],
      ['', '取消'],
      ['ok', '应用到工程', 'primary'],
    ],
    true,
  )
  const source = $('#camSource'),
    result = $('#camResult'),
    status = $('#camStatus'),
    hint = $('#camTip'),
    scrub = $('#camAt'),
    tryBtn = $('#camTry')
  const panel = $('.camArea'),
    confirmBtn = dlg.querySelector('[data-end="ok"]')
  function params() {
    const [w, h] = $('#camSize').value.split(',').map(Number)
    return {
      w,
      h,
      all: $('#camAll').checked,
      safe: +$('#camSafe').value / 100,
      smooth: +$('#camSmooth').value / 100,
      steady: $('#camSteady').checked,
      separate: $('#camSeparate').checked,
      discover: !!$('#camRecover')?.checked && $('#camSeparate').checked,
      priority: $$('#camLayers input:checked').map((x) => x.value),
    }
  }
  function guides() {
    if (!origin) return
    let g = source.getContext('2d'),
      w = source.width,
      h = source.height
    g.drawImage(origin, 0, 0, w, h)
    const line = Math.max(1, w / 450)
    if (info?.view) {
      const [l, u, r, b] = info.view
      g.save()
      g.scale(w, h)
      g.fillStyle = '#090c1188'
      g.beginPath()
      g.rect(0, 0, 1, 1)
      g.rect(l, u, r, b)
      g.fill('evenodd')
      g.restore()
      g.lineWidth = line
      g.strokeStyle = '#78e5c2'
      g.strokeRect(l * w, u * h, r * w, b * h)
      g.lineWidth = line * 0.55
      g.setLineDash([line * 2, line * 2])
      g.strokeStyle = '#ffffffbc'
      const pad = info.safe || 0
      g.strokeRect((l + r * pad) * w, (u + b * pad) * h, (r - 2 * r * pad) * w, (b - 2 * b * pad) * h)
      g.setLineDash([])
    }
    const pin = info?.pins?.find((x) => x.t === t)
    const rect = mark || pin?.track
    g.strokeStyle = '#ffcd79'
    g.lineWidth = line
    if (rect) {
      const [x, y, r, b] = rect
      g.strokeRect(x * w, y * h, r * w, b * h)
    }
    const dot = provisional || pin?.at
    if (dot) {
      g.beginPath()
      g.arc(dot[0] * w, dot[1] * h, line * 4, 0, 2 * Math.PI)
      g.stroke()
    }
  }
  function fitImages() {
    for (const cv of [source, result]) {
      if (!cv.width) continue
      const host = cv.parentElement,
        k = Math.min(host.clientWidth / cv.width, host.clientHeight / cv.height)
      cv.style.width = Math.floor(cv.width * k) + 'px'
      cv.style.height = Math.floor(cv.height * k) + 'px'
    }
  }
  const observer = new ResizeObserver(fitImages)
  observer.observe($('.camScreens'))
  function showInfo() {
    const pins = [...(info?.pins || []).map((x) => [x.t, x.track ? '跟随' : '构图']), ...(info?.review || [])]
    pins.sort((a, b) => a[0] - b[0])
    const current = info?.pins?.find((x) => x.t === t)
    $('#camPins').innerHTML =
      (current ? '<button id="camDrop" class="alt small">删除本帧锚点</button>' : '') +
      (pins.length
        ? pins
            .map(
              ([f, text]) =>
                '<button class="alt small ' +
                (f === t ? 'on' : '') +
                '" data-at="' +
                f +
                '">' +
                esc(text) +
                ' · ' +
                f +
                '</button>',
            )
            .join('')
        : '<small>在不同帧补点，镜头切换处会断开跟随</small>')
    $('#camLabel').textContent = draft ? '取景预览' : '当前画面'
    if (tool === 'pin' && info?.zoom) {
      $('#camZoom').value = Math.round(info.zoom * 100)
      $('#camZoom').nextSibling.textContent = $('#camZoom').value + '%'
    }
    confirmBtn.disabled = running || (!dirty && !draft)
  }
  async function loadFrame(cached = false) {
    let stamp = ++seq
    scrub.value = t
    $('#camTime').textContent = t + ' 帧'
    const req = { ...scope, t }
    const newer = () => closed || stamp !== seq
    try {
      let [shot, view, img] = await Promise.all([
        cached && origin ? null : frameSource(c, t),
        rpc('framingView', req),
        previewBitmap('cameraFrame', req, 1160),
      ])
      if (newer()) {
        shot?.close()
        img.close()
        return
      }
      if (shot) {
        origin?.close()
        origin = shot
        source.width = shot.width
        source.height = shot.height
      }
      info = view
      mark = provisional = null
      result.width = img.width
      result.height = img.height
      result.getContext('2d').drawImage(img, 0, 0)
      img.close()
      guides()
      fitImages()
      showInfo()
    } catch (e) {
      if (!newer()) status.textContent = e.message
    }
  }
  function go(n) {
    if (running) return
    t = clamp(n, c.start, end(c) - 1)
    ++seq
    scrub.value = t
    $('#camTime').textContent = t + ' 帧'
    source.style.pointerEvents = 'none'
    clearTimeout(timer)
    timer = setTimeout(async () => {
      await loadFrame()
      source.style.pointerEvents = ''
    }, 68)
  }
  async function preview(action = { mode: 'auto' }) {
    if (closed || running) return
    const change = { ...params(), ...action }
    running = true
    confirmBtn.disabled = true
    panel.classList.add('isBusy')
    tryBtn.textContent = '停止计算'
    status.textContent = '正在分析画面…'
    bar = setInterval(async () => {
      let [ratio, text] = await rpc('status')
      if (!closed && running && text) status.textContent = text + ' · ' + Math.round(100 * ratio) + '%'
    }, 250)
    try {
      const q = await rpc('cameraDraft', { ...scope, t, change, unchanged: draft && !dirty })
      if (closed) return
      draft = true
      dirty = false
      if ($('#camRecover') && change.discover) $('#camRecover').checked = false
      status.textContent =
        q.shots +
        ' 个镜头 · ' +
        (q.local ? '仅更新本镜头' : q.reused ? '已复用分析' : '已生成轨迹') +
        (q.review?.length ? ' · ' + q.review.length + ' 处提示' : '')
      await loadFrame(true)
    } catch (e) {
      status.textContent = e.message
      mark = provisional = null
      guides()
    } finally {
      clearInterval(bar)
      running = false
      panel.classList.remove('isBusy')
      tryBtn.textContent = '预览取景'
      if (!closed) showInfo()
      else rpc('cameraDismiss', scope)
    }
  }
  function switchTool(next) {
    tool = next
    $('#camFocus').classList.toggle('on', tool === 'focus')
    $('#camPin').classList.toggle('on', tool === 'pin')
    $('#camZoomField').hidden = tool !== 'pin'
    hint.textContent = tool === 'focus' ? '点选主体，或在原片上框住它' : '拖动取景中心，在此帧锁定位置'
    showInfo()
  }
  $('#camFocus').onclick = () => switchTool('focus')
  $('#camPin').onclick = () => switchTool('pin')
  $('#camZoom').onchange = (e) =>
    preview({ mode: 'pin', center: info?.center || [0.5, 0.5], zoom: +e.target.value / 100 })
  $('#camClear').onclick = () => {
    for (const el of $$('#camLayers input')) el.checked = false
    preview({ mode: 'clear' })
  }
  $('#camPins').onclick = (e) => {
    const b = e.target.closest('button')
    if (b?.id === 'camDrop') preview({ mode: 'drop' })
    else if (b) go(+b.dataset.at)
  }
  let start = null
  source.onpointerdown = (e) => {
    if (running || e.button !== 0 || !origin) return
    start = normAt(source, e)
    source.setPointerCapture(e.pointerId)
  }
  function motion(e) {
    if (!start) return
    const [x, y] = normAt(source, e)
    provisional = [x, y]
    if (tool === 'focus')
      mark = [Math.min(x, start[0]), Math.min(y, start[1]), Math.abs(x - start[0]), Math.abs(y - start[1])]
    guides()
  }
  source.onpointermove = motion
  source.onpointercancel = () => {
    mark = provisional = start = null
    guides()
  }
  source.onpointerup = (e) => {
    if (!start) return
    motion(e)
    start = null
    if (tool === 'pin') {
      preview({ mode: 'pin', center: provisional, zoom: +$('#camZoom').value / 100 })
      return
    }
    if (mark[2] < 0.018 || mark[3] < 0.018) {
      const side = 0.18 * Math.min(a.w, a.h),
        w = side / a.w,
        h = side / a.h
      mark = [clamp(provisional[0] - w / 2, 0, 1 - w), clamp(provisional[1] - h / 2, 0, 1 - h), w, h]
      guides()
    }
    preview({ mode: 'focus', rect: mark })
  }
  scrub.oninput = () => go(+scrub.value)
  $('#camPrev').onclick = () => go(t - 1)
  $('#camNext').onclick = () => go(t + 1)
  function explain() {
    const sep = $('#camSeparate').checked
    if ($('#camRecover')) $('#camRecover').disabled = !sep
    $('#camHelp').textContent = sep
      ? $('#camRecover')?.checked
        ? '会提取固定图形，填补原位。遮住的纹理可能需要手修。'
        : '已有字层、小窗单独排版。原片文字可先建字轨。'
      : '原位保留图文，必要时放宽取景。'
  }
  $('.camOptions').oninput = (e) => {
    if (e.target.nextSibling?.tagName === 'OUTPUT') e.target.nextSibling.textContent = e.target.value + '%'
    dirty = true
    explain()
    status.textContent = '设置已更改'
    confirmBtn.disabled = false
  }
  tryBtn.onclick = () => (running ? rpc('cancel') : preview())
  explain()
  showInfo()
  await loadFrame()
  const answer = await open
  closed = true
  clearTimeout(timer)
  clearInterval(bar)
  observer.disconnect()
  origin?.close()
  const options = params()
  try {
    if (running) {
      await rpc('cancel')
      return
    }
    if (!answer) return
    if (dirty || (answer === 'multi' && !draft))
      await busy('智能取景', () => rpc('cameraDraft', { ...scope, t, change: { ...options, mode: 'auto' } }))
    if (answer === 'multi') return await frameExport(scope, options)
    const s = await rpc('cameraCommit', scope)
    if (s) {
      accept(s, { keep: true })
      seek(t)
    }
  } finally {
    await rpc('cameraDismiss', scope)
  }
}
async function frameExport(scope, opts) {
  const sizes = [...framePresets]
  const select = opts.w + ',' + opts.h
  if (!sizes.some((v) => v[0] === select)) sizes.unshift([select, opts.w + ' × ' + opts.h])
  const html = sizes
    .map(
      ([v, n]) =>
        '<label class="camCheck"><input type="checkbox" name="camOutput" value="' +
        v +
        '" ' +
        (v === select || v === '1080,1080' ? 'checked' : '') +
        '>' +
        n +
        '</label>',
    )
    .join('')
  if (
    !(await modal(
      '多画幅导出',
      html +
        (p.variants?.length?'<label class="camCheck"><input type="checkbox" id="camVariants">包含版本表中的全部 '+p.variants.length+' 个版本</label>':'')+
        '<small>每个画幅保留可编辑工程。选择上次的目录可续跑，改过的文件会保留。</small>',
      [
        ['', '取消'],
        ['export', '选择目录', 'primary'],
      ],
    ))
  )
    return
  const dims = $$('[name=camOutput]:checked').map((x) => x.value.split(',').map(Number))
  if (!dims.length) return
  const versions=!!$('#camVariants')?.checked
  const out = await backgroundTask('多画幅导出', () =>
    rpc('formats', { ...scope, dims, versions, change: { mode: 'auto', all: true } }),
  )
  if (!out?.results) return
  await modal(
    '多画幅导出',
    (out.results.cancelled?note('已停止。选择相同目录可续跑。'):'')+
    note(out.results.items.map(x=>{
      const label=x.canvas.join(' × ')+' · '
      if(x.error)return label+x.error
      if(!x.versions)return label+(x.reused?'已复用':'已保存')
      const failed=x.versions.filter(v=>v.error)
      return label+'完成 '+(x.versions.length-failed.length)+' / '+x.versions.length+'，其中复用 '+x.versions.filter(v=>v.reused).length+
        failed.map(v=>'\n'+v.name+' · '+v.error).join('')
    }).join('\n')) +
      note(out.path),
  )
}
