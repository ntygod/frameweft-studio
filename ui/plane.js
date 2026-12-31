// The pin is defined in fitted, pre-transform source space. Keep this small
// mapping in JS for hot pointer events only. All rendered pixels come from Rust.
function chartMap(q) {
  const [a, b, c, d] = q
  const [x, y] = [0, 1].map((i) => a[i] - b[i] + c[i] - d[i])
  const l = b[0] - c[0],
    m = d[0] - c[0],
    r = b[1] - c[1],
    s = d[1] - c[1],
    det = l * s - m * r
  const g = (x * s - y * m) / det,
    h = (l * y - r * x) / det
  const row = (i) => [b[i] * (1 + g) - a[i], d[i] * (1 + h) - a[i], a[i]]
  const [xx, xy, tx] = row(0),
    [yx, yy, ty] = row(1)
  return {
    at: (u, v) => [
      (xx * u + xy * v + tx) / (1 + g * u + h * v),
      (yx * u + yy * v + ty) / (1 + g * u + h * v),
    ],
    uv: ([x, y]) => {
      const a = xx - x * g,
        b = xy - x * h,
        c = yx - y * g,
        d = yy - y * h,
        i = x - tx,
        j = y - ty
      return [(i * d - b * j) / (a * d - b * c), (a * j - i * c) / (a * d - b * c)]
    },
  }
}
function nearestChart(c, t) {
  const frames = c.plane.frames,
    f = tmFrame(c, t)
  let i = 0,
    j = frames.length
  while (i < j) {
    const mid = (i + j) >> 1
    if (frames[mid].f < f) i = mid + 1
    else j = mid
  }
  return i && (!frames[i] || f - frames[i - 1].f < frames[i].f - f) ? frames[i - 1] : frames[i]
}
function planeGeom(c) {
  const parent = geom(clip(c.parent)),
    a = motionIndex(c).hits.get(tmFrame(c, T))
  if (!a) return null
  const co = Math.cos((parent.angle * Math.PI) / 180),
    si = Math.sin((parent.angle * Math.PI) / 180)
  const q = a.q.map(([x, y]) => [
    parent.x + co * (x - 0.5) * parent.w - si * (y - 0.5) * parent.h,
    parent.y + si * (x - 0.5) * parent.w + co * (y - 0.5) * parent.h,
  ])
  const [x, y] = chartMap(q).at(0.5, 0.5)
  const span = ([x, y], [u, v]) => Math.hypot(x - u, y - v)
  const base = c.plane.frames
    .find((v) => v.f === c.plane.base)
    .q.map(([a, b]) => [(a * parent.w) / parent.scale, (b * parent.h) / parent.scale])
  const res = [
    (span(base[0], base[1]) + span(base[2], base[3])) / 2,
    (span(base[1], base[2]) + span(base[3], base[0])) / 2,
  ]
  if (c.plane.aspect) res[1] = res[0] / c.plane.aspect
  return { x, y, q, res, w: span(q[0], q[1]), h: span(q[0], q[3]), scale: keyAt(c, 'scale'), angle: 0 }
}
function chartHandles(el, c) {
  const g = planeGeom(c)
  if (!g) return
  if (c.plane.report.mesh?.enabled && !playing) {
    const frame = T,
      rev = p.revision
    rpc('meshHandles', { id: c.id, t: frame })
      .then((data) => {
        if (!data || T !== frame || p.revision !== rev || current()?.id !== c.id || playing || dlg.open ||
            el.querySelector('.plane-center.moving'))
          return
        const ring = el.querySelector('.plane-handle polygon'),
          center = el.querySelector('.plane-center')
        if (!ring || !center) return
        ring.setAttribute('points', data.outline.map((v) => v.join(',')).join(' '))
        center.style.left = (data.center[0] * 100) / p.width + '%'
        center.style.top = (data.center[1] * 100) / p.height + '%'
      })
      .catch(() => {})
  }
  const [u, v] = chartMap(g.q).at(0.5 + keyAt(c, 'x') / g.res[0], 0.5 + keyAt(c, 'y') / g.res[1])
  el.innerHTML = `<svg class="plane-handle" viewBox="0 0 ${p.width} ${p.height}" preserveAspectRatio="none"><polygon points="${g.q.map((x) => x.join(',')).join(' ')}"/></svg><i class="plane-center" style="left:${(u / p.width) * 100}%;top:${(v / p.height) * 100}%"></i>`
}
function movePrint(e, c, a) {
  const g = planeGeom(c)
  if (!g) return
  const start = beginDirect()
  let cmd = null
  const marker = $('.plane-center')
  const centerAt =
    c.plane.report.mesh?.enabled && marker
      ? [(parseFloat(marker.style.left) * p.width) / 100, (parseFloat(marker.style.top) * p.height) / 100]
      : chartMap(g.q).at(0.5 + keyAt(c, 'x') / g.res[0], 0.5 + keyAt(c, 'y') / g.res[1])
  drag(
    e,
    (m) => {
      if (!sameDirect(start)) return
      const [u,v] = point(m)
      let dx = u-a[0], dy = v-a[1]
      if (!cmd && Math.hypot(m.clientX - e.clientX, m.clientY - e.clientY) < 2) return
      if (m.shiftKey) {
        if (Math.abs(dx)>Math.abs(dy)) dy=0
        else dx=0
      }
      $('#nearby').hidden=true
      cmd = { op: 'set', id: c.id, t: T, values: { dx, dy } }
      const center = $('.plane-center')
      if (center) {
        center.classList.add('moving')
        const [l, t] = [centerAt[0] + dx, centerAt[1] + dy]
        center.style.left = (l / p.width) * 100 + '%'
        center.style.top = (t / p.height) * 100 + '%'
      }
      const offset = n => (Math.round(n)>0?'+':'')+Math.round(n)
      showDisplacement(m.clientX,m.clientY,'ΔX '+offset(dx)+'   ΔY '+offset(dy))
      pending = { t:T, original:false, rev:p.revision, id:++renderId, draft:cmd, gesture:start }
      pump()
    },
    (m) => {
      if (m.type === 'pointercancel' || !sameDirect(start) ||
          (cmd && !cmd.values.dx && !cmd.values.dy)) return refresh()
      if (cmd) edit(cmd,{start}).catch(err=>{refresh();fail(err)})
    },true,
  )
}
function planeRead(c) {
  const hit = motionIndex(c).hits.get(tmFrame(c, T))
  const msg = !active(c)
    ? '片段外'
    : !hit
      ? '未定位 · 保留原片'
      : hit.key
        ? '四角参考'
        : (hit.score < 0.52 ? '请复核 ' : '匹配 ') + Math.round(hit.score * 100) + '%'
  return `<div class="motion-read"><span class="${!hit ? 'lost' : hit.score < 0.52 ? 'review' : 'mint'}">${msg}</span><span>${c.plane.report.tracked} / ${c.len} 帧</span></div>`
}
function planeControls(c) {
  const { anchors, warnings: gaps } = motionIndex(c),
    f = tmFrame(c, T),
    live = active(c),
    s = c.plane.report
  const mesh = s.mesh
  const other = anchors.includes(f) && f !== c.plane.base
  const between = anchors.length > 1 && f >= anchors[0] && f <= anchors.at(-1)
  return section(
    `<div class="between"><h3>${mesh?.enabled ? '曲面贴合' : '四角平面'}</h3><small>${s.clean.length ? '原片取样 ' + s.clean.length + ' 帧' : c.plane.method === 'none' ? '保留底图' : '局部补绘'}</small></div>` +
      planeRead(c) +
      pair(
        btn('planeKey', 'edit', '调整四角', '校正当前帧或修改修复范围', 'small on', !live) +
          btn('planeLook', 'eye', '对比', '查看合成、擦除与遮挡', 'small alt', !live),
      ) +
      pair(
        btn('planeSolve', 'track', '重算全段', '保留所有手动参考', 'small alt') +
          btn('planeSpan', '', '两点之间', '只重算播放头两侧参考帧之间', 'small alt', !between),
      ) +
      (clip(c.parent)?.kind === 'video' && c.len > 1
        ? btn('checkMotion', 'play', '连续核对', '查找漂移、闪变及跟踪缺口，循环查看前后画面', 'wide alt small')
        : '') +
      (mesh?.enabled
        ? pair(
            btn('meshEdit', 'edit', '网格钉点', '局部校正跟踪或自由变形图案', 'small on', !live) +
              btn('meshSwitch', '', '停用网格', '保留现有的网格和校正点，仅查看四角姿态', 'small alt'),
          ) +
          '<div class="plane-links"><small>' +
          mesh.grid.cols +
          ' × ' +
          mesh.grid.rows +
          ' · ' +
          mesh.pins +
          ' 个钉点</small>' +
          (mesh.weakest != null
            ? motionJump(c, tmFrame(c, mesh.weakest), '复核 ' + mesh.weakest, 'pill review')
            : '') +
          '</div>'
        : '<details class="subFold"><summary>曲面变形与网格（高级）</summary>' +
          pair(
            btn('meshTrack', 'track', '跟踪曲面', '按原片纹理和形变重新跟踪', 'small alt') +
              btn(
                'meshSwitch',
                '',
                mesh ? '恢复网格' : '手动变形',
                '不重新跟踪，拖动图案或表面上的钉点',
                'small alt',
                !live,
              ),
          ) +
          '</details>') +
      (gaps.length
        ? `<div class="plane-links">${gaps
            .slice(0, 6)
            .map((b) =>
              motionFrame(
                b.start,
                (b.kind === 'lost' ? '缺口 ' : '复核 ') + b.start,
                'pill ' + b.kind,
              ),
            )
            .join('')}</div>`
        : '') +
      (anchors.length
        ? `<div class="plane-links"><small>参考</small>${anchors
            .slice(0, 8)
            .map((v) => motionJump(c, v, String(tmAt(c, v)), f === v ? 'on' : 'pill'))
            .join('')}${other ? btn('dropPlaneKey', 'trash', '', '移除此帧参考', 'small') : ''}</div>`
        : '') +
      row(
        btn(
          'planeClean',
          'camera',
          c.plane.clean ? '更换无字底图' : '指定无字底图',
          '在同一原视频选择一帧，手动对齐四角',
          'small alt',
        ) + (c.plane.clean ? btn('clearClean', '', '自动', '恢复自动取样', 'small alt') : ''),
      ),
  )
}
async function solveChart(c, options = {}) {
  await chain
  const s = await busy('表面改字与贴图', () =>
    rpc('planar', { id: c.id, t: T, base: p.revision, ...options }),
  )
  mode = 'select'
  original = false
  return accept(s)
}
function validChart(q) {
  return q.length === 4 && q.every(([x, y], i) => {
    const [u, v] = q[(i + 1) % 4], [l, t] = q[(i + 2) % 4]
    return (u - x) * (t - v) - (v - y) * (l - u) > 0.000005
  })
}
async function planeDialog(kind,seed=null) {
  await chain
  const editing = kind !== 'plane',
    clean = kind === 'planeClean',
    look = kind === 'planeLook'
  const c = editing ? current() : target(),
    src = editing ? clip(c.parent) : c,
    a = editing ? c.plane : null
  let frame = T
  if (!src || (!clean && !active(c))) return toast('请将播放头移到选中的图层内')
  if (clean)
    frame = a.clean
      ? tmAt(c, a.clean.f)
      : clamp(c.start > src.start ? c.start - 1 : end(c), src.start, end(src) - 1)
  let img = await frameSource(src, frame),
    imgFrame = frame
  const w = img.width,
    h = img.height
  let q = editing ? structuredClone((clean && a.clean ? a.clean : nearestChart(c, frame)).q) : structuredClone(seed||[])
  const methods = [
    ['auto', '自动识别笔画'],
    ['light', '浅色字'],
    ['dark', '深色字'],
    ['ink', '指定字色'],
    ['paint', '双色漆面'],
    ['all', '整面修复'],
    ['panel', '保留边框'],
    ['none', '保留原画 · 仅叠加'],
  ]
  const pics = [
    ['', '替换为文字'],
    ...p.assets.filter((i) => i.kind === 'image').map((i) => [i.id, i.name]),
    ...(!editing ? p.assets.filter((i) => i.kind === 'video' && !i.preview && i.id !== src.asset)
      .map((i) => [i.id, '视频 · ' + i.name]) : []),
  ]
  const hasScreen = a?.artwork?.some(i => i.content.kind === 'video')
  const canTrack = src.kind === 'video',
    baseT = tmAt(c, a?.base || 0)
  const buttons = look
    ? [
        ['x', '返回'],
        ['at', '在此帧校正', 'primary'],
      ]
    : clean
      ? [
          ['', '取消'],
          ['save', '用作底图', 'primary'],
        ]
      : [
          ['', '取消'],
          ...(canTrack ? [['save', editing ? '仅应用' : '仅这一帧', 'alt']] : []),
          ['all', canTrack ? (editing ? '应用并重算' : '应用并跟踪') : '应用', 'primary'],
        ]
  const dialog = modal(
    look ? '检查平面合成' : clean ? '指定无字底图' : editing ? '校正四角与修复' : '表面改字与贴图',
    `<div class="chart-dialog ${look ? 'chart-look' : ''}"><div class="chart-left">
 <div class="chart-line"><div id="chartTabs">${(clean
   ? [
       ['pin', '对齐底图'],
       ['source', '原片'],
     ]
   : [
       ...(look ? [] : [['pin', '四角']]),
       ['source', '原片'],
       ['final', '合成'],
       ['erase', '底图'],
       ['mask', '笔画'],
       ['occlusion', '遮挡'],
     ]
 )
   .map(([k, n]) => `<button class="small" data-view="${k}">${n}</button>`)
   .join('')}</div>${space}<button class="small alt" id="chartZoom">局部放大</button></div>
 <div class="chart-stage"><canvas tabindex="0" width="${w}" height="${h}" id="chartCanvas"></canvas></div>
 ${look || clean ? `<div class="chart-line"><button id="chartPrev" class="ico small" aria-label="上一帧" title="上一帧">${icon('prev')}</button><input type="range" id="chartTime" min="${(clean ? src : c).start}" max="${end(clean ? src : c) - 1}" value="${frame}" aria-label="预览帧"><button id="chartNext" class="ico small" aria-label="下一帧" title="下一帧">${icon('next')}</button><time id="chartFrame"></time></div>` : ''}
 <div class="chart-line"><small id="chartHint"></small>${space}<time class="mint" id="chartClock">${tc(frame, false)}</time></div>
 </div>
 ${
   look
     ? ''
     : `<div class="chart-options">${
         clean
           ? `<b>用可见纹理替代补绘</b><small>拖动滑块找到同一平面没有文字的时刻。用相同顺序对准四角，确定后只取笔画覆盖的部分。</small><div class="chart-ref"><canvas id="refShot"></canvas></div><small>上图为原字的四角参考</small>`
           : `<label>${hasScreen ? '主层内容' : '贴合内容'}${pics.length === 1 && !hasScreen ? ' · 请先导入图片或视频' : ''}<select id="chartMedia">${option(pics, a?.decal || '')}</select></label>
 <small id="chartVideo" hidden>${hasScreen ? '视频图层可在正视编辑中调整' : '仅画面，沿用原声。完成后可在正视编辑中换片、调构图和循环'}</small>
 <input aria-label="替换文字" id="chartText" placeholder="留空只擦除原字" value="${esc(editing ? c.text : '新文字')}">
 <label>成像<select id="chartOptics" title="按当前画面的边缘和运动调整新字或贴图的清晰度，保留原有修复范围">${option([['lens','跟随镜头'],['sharp','保持清晰'],['legacy','旧版采样']],a?.optics || 'lens')}</select></label>
 <div class="chart-sub" id="chartRepairTitle">原字修复</div>
 <div class="chart-line"><select id="chartMethod" aria-label="修复方式">${option(methods, a?.method || 'auto')}</select><input type="color" id="chartInk" title="原字颜色" aria-label="原字颜色" value="${esc(a?.report.ink || '#ffffff')}"></div>
 <small id="chartPaint" hidden>适合单色文字和有边框的单色漆底。用色块指定原字的明暗，先看底图两端，再检查合成。</small>
 <label class="chart-pair">笔画外扩 <input type="number" id="chartHalo" placeholder="自动" min="0" max="36" step=".5" value="${a ? round(a.halo) : ''}"></label>
 <label class="chart-pair">保护前景 <input aria-label="前景保护强度" id="chartProtect" type="range" min="0" max="100" value="${Math.round((a?.protect ?? 0.65) * 100)}"></label>
 <label>跟踪方式<select id="chartFlex">${option(
   [
     ['rigid', '透视平面 · 标牌、屏幕'],
     ['mesh', '柔性曲面 · 织物、书页'],
     ...(!a?.report.mesh ? [['fine', '密集曲面 · 细小褶皱']] : []),
   ],
   a?.report.mesh?.enabled ? 'mesh' : 'rigid',
 )}</select></label>
 <label class="chart-pair">向外借纹理<input id="chartMargin" type="range" min="0" max="80" value="${Math.round((a?.margin ?? 0.32) * 100)}"></label>
 ${editing ? `<small>四角变化会记为参考。重算保留所有人工校正。</small>` : canTrack ? `<div class="chart-line"><label>首帧<input type="number" id="chartFirst" min="${c.start}" max="${frame}" value="${c.start}"></label><label>末帧<input type="number" id="chartLast" min="${frame}" max="${end(c) - 1}" value="${end(c) - 1}"></label></div>` : ''}`
       }
 <div class="chart-line">${clean ? '' : '<button class="small on" id="chartFit">贴合字行</button>'}<button class="small alt" id="chartReset">重画</button><button class="small alt" id="chartUndo">还原</button></div>
 </div>`
 }</div>`,
    buttons,
    true,
  )
  const canvas = $('#chartCanvas'),
    g = canvas.getContext('2d'),
    hint = $('#chartHint')
  const missing = editing && !look && !clean && !motionIndex(c).hits.has(tmFrame(c, frame))
  let view = look ? 'final' : 'pin',
    draft = null,
    rev = 0,
    modified = missing,
    zoomed = false,
    windowBox = [0, 0, 1, 1],
    focus = 0,
    timer
  const valid = () => validChart(q)
  function operation() {
    if (clean) return { op: 'planeClean', t: frame, id: c.id, quad: q }
    const media = $('#chartMedia').value
    const video = !editing && asset(media)?.kind === 'video'
    const op = {
      op: editing ? (modified ? 'planeKey' : 'planeOptions') : 'plane',
      id: c.id,
      t: frame,
      quad: q,
      flex: $('#chartFlex').value !== 'rigid',
      density: $('#chartFlex').value === 'fine' ? 20 : undefined,
      method: $('#chartMethod').value,
      ink: ['ink','paint'].includes($('#chartMethod').value) ? $('#chartInk').value : a?.ink || '#ffffff',
      margin: +$('#chartMargin').value / 100,
      protect: +$('#chartProtect').value / 100,
      optics: $('#chartOptics').value,
      decal: video ? '' : media,
      text: video ? '' : $('#chartText').value,
      artwork: video ? [{key:'screen', x:.5, y:.5, width:1, content:{kind:'video', asset:media}}] : undefined,
      start: +($('#chartFirst')?.value ?? c.start),
      end: +($('#chartLast')?.value ?? end(c) - 1) + 1,
    }
    if ($('#chartHalo').value !== '' && (!a || +$('#chartHalo').value !== round(a.halo)))
      op.halo = clamp(+$('#chartHalo').value, 0, 36)
    return op
  }
  function setZoom() {
    windowBox = [0, 0, 1, 1]
    if (zoomed && q.length) {
      const x = q.map((v) => v[0]),
        y = q.map((v) => v[1])
      const span = clamp(
        Math.max(Math.max(...x) - Math.min(...x), Math.max(...y) - Math.min(...y)) * 1.38,
        0.09,
        1,
      )
      windowBox = [
        clamp((Math.max(...x) + Math.min(...x) - span) / 2, 0, 1 - span),
        clamp((Math.max(...y) + Math.min(...y) - span) / 2, 0, 1 - span),
        span,
        span,
      ]
    }
    $('#chartZoom').textContent = zoomed ? '适应画面' : '局部放大'
  }
  function paint() {
    const [l, t, r, b] = windowBox
    const im = draft || img
    g.drawImage(im, l * im.width, t * im.height, r * im.width, b * im.height, 0, 0, w, h)
    if (view !== 'pin') return
    const k = w / Math.max(1, canvas.getBoundingClientRect().width)
    const path = (q, color, dash, close = true) => {
      g.beginPath()
      for (const [x, y] of q) g.lineTo(((x - l) * w) / r, ((y - t) * h) / b)
      if (close) g.closePath()
      g.lineWidth = 1.6 * k
      g.strokeStyle = color
      g.setLineDash(dash ? [6 * k, 4 * k] : [])
      g.stroke()
    }
    if (valid()) {
      const f = chartMap(q).at
      if (!clean) {
        const seg = ([x, y], [u, v]) => Math.hypot((x - u) * w, (y - v) * h)
        const x = seg(q[0], q[1]) + seg(q[2], q[3]),
          y = seg(q[0], q[3]) + seg(q[1], q[2])
        const m = (+$('#chartMargin').value / 200) * Math.max(x, y)
        const a = Math.min(0.475, m / x),
          d = Math.min(0.825, m / y)
        path([f(-a, -d), f(1 + a, -d), f(1 + a, 1 + d), f(-a, 1 + d)], '#ffca75', true)
      }
      for (let i = 1; i < 3; i++) {
        const u = i / 3
        path([f(u, 0), f(u, 1)], '#b9ffe868', false, false)
        path([f(0, u), f(1, u)], '#b9ffe868', false, false)
      }
    }
    path(q, valid() || q.length < 4 ? '#6affc4' : '#ff8b73', false, q.length === 4)
    q.forEach(([x, y], i) => {
      g.beginPath()
      g.arc(((x - l) * w) / r, ((y - t) * h) / b, k * (focus === i ? 6 : 5), 0, 2 * Math.PI)
      g.fillStyle = i === focus ? '#76fcd0' : '#fff'
      g.fill()
      g.strokeStyle = '#14302c'
      g.lineWidth = 1.4 * k
      g.stroke()
    })
    hint.textContent =
      q.length < 4
        ? '拖出矩形，或从左上起顺时针点选四角'
        : !valid()
          ? '四角交叉或过窄，请调整'
          : clean
            ? '拖动四角对齐同一区域 · 方向键微调'
            : missing
              ? '此帧未定位，已借用邻帧四角。请对准后再添加参考。'
              : '绿框内编辑 · 橙色虚线内跟踪 · 方向键微调选中角'
    for (const button of dlg.querySelectorAll('[data-end="all"],[data-end="save"]'))
      button.disabled = !valid()
  }
  const loc = (e) => {
    const [x, y] = normAt(canvas, e)
    return [windowBox[0] + x * windowBox[2], windowBox[1] + y * windowBox[3]]
  }
  canvas.onpointerdown = (e) => {
    if (view !== 'pin' || imgFrame !== frame) return
    canvas.focus()
    const [x, y] = loc(e),
      start = q.map((z) => z.slice())
    const dist = q.map(([u, v]) => Math.hypot((x - u) * w, (y - v) * h))
    const nearest = Math.min(...dist)
    const i = nearest < (14 * windowBox[2] * w) / canvas.clientWidth ? dist.indexOf(nearest) : -1
    const inside =
      valid() &&
      chartMap(q)
        .uv([x, y])
        .every((k) => k >= 0 && k <= 1)
    if (i >= 0) focus = i
    else if (!inside) {
      if (q.length === 4) q = []
      focus = q.length
      q.push([x, y])
      modified = true
    }
    function move(m) {
      if (Math.hypot(m.clientX - e.clientX, m.clientY - e.clientY) < 1.5) return
      const [u, v] = loc(m)
      if (i >= 0) q[i] = [u, v]
      else if (inside) q = start.map(([a, b]) => [clamp(a + u - x, 0, 1), clamp(b + v - y, 0, 1)])
      else if (!focus) {
        const l = Math.min(x, u),
          r = Math.max(x, u),
          t = Math.min(y, v),
          b = Math.max(y, v)
        q = [
          [l, t],
          [r, t],
          [r, b],
          [l, b],
        ]
      } else q[focus] = [u, v]
      modified = true
      paint()
    }
    paint()
    drag(e, move, () => paint())
  }
  canvas.onkeydown = (e) => {
    if (view !== 'pin' || !q[focus] || !e.key.startsWith('Arrow')) return
    e.preventDefault()
    e.stopPropagation()
    const [x, y] = q[focus],
      k = e.shiftKey ? 5 : 1
    q[focus] = [
      clamp(x + (((e.key === 'ArrowRight') - (e.key === 'ArrowLeft')) * k) / w, 0, 1),
      clamp(y + (((e.key === 'ArrowDown') - (e.key === 'ArrowUp')) * k) / h, 0, 1),
    ]
    modified = true
    paint()
  }

  async function show(next) {
    clearTimeout(timer)
    const seq = ++rev
    if (!look && next !== 'pin' && next !== 'source' && !valid()) {
      hint.textContent = '请先在原片上标出四角'
      return
    }
    view = next
    for (const b of dlg.querySelectorAll('[data-view]')) b.classList.toggle('on', b.dataset.view === view)
    canvas.style.cursor = view === 'pin' ? 'crosshair' : 'default'
    hint.textContent = '正在生成局部预览…'
    try {
      if (imgFrame !== frame && (view === 'source' || view === 'pin')) {
        const fresh = await frameSource(src, frame)
        if (seq !== rev) {
          fresh.close()
          return
        }
        img.close()
        img = fresh
        imgFrame = frame
      }
      draft?.close()
      draft = null
      if (view !== 'pin' && view !== 'source') {
        const op = look ? null : operation()
        const operationData = op ? { operation: op, text: op.text } : {}
        const fresh = await previewBitmap('planeView', { id: c.id, t: frame, view: view === 'final' ? '' : view, ...operationData }, 4096)
        if (seq !== rev) {
          fresh.close()
          return
        }
        draft = fresh
      }
      hint.textContent =
        look && !motionIndex(c).hits.has(tmFrame(c, frame))
          ? '未定位 · 保留原片'
          : {
              erase: '只看原字擦除后的底图',
              final: '替换内容与原画面合成',
              source: '原片 · 未应用任何改动',
              mask: '橙色区域将被修复',
              occlusion: '蓝色为估计遮挡，绿色为手绘保护',
            }[view] || ''
      if (clean) dlg.querySelector('[data-end="save"]').disabled = !valid()
      paint()
    } catch (err) {
      if (seq === rev) hint.textContent = err.message || String(err)
    }
  }
  const reset = () => {
    q = editing
      ? structuredClone(clean && a.clean?.f === tmFrame(c, frame) ? a.clean.q : nearestChart(c, frame).q)
      : []
    modified = missing
    focus = 0
    zoomed = false
    setZoom()
    show('pin')
  }
  if (!look) {
    $('#chartReset').onclick = () => {
      reset()
      q = []
      modified = true
      paint()
    }
    $('#chartUndo').onclick = reset
  }
  if (!clean && !look) {
    $('#chartFit').onclick = async () => {
      if (!valid()) {
        hint.textContent = '请先粗框一行文字，再贴合'
        return
      }
      const button = $('#chartFit')
      button.disabled = true
      const seq = ++rev
      try {
        const fitted = await rpc('planeFit', { id: src.id, t: frame, quad: q })
        if (rev !== seq) return
        q = fitted
        modified = true
        focus = 0
        setZoom()
        show('pin')
      } catch (e) {
        hint.textContent = e.message || String(e)
      } finally {
        button.disabled = false
      }
    }
    let choseMethod = false
    const options = (e) => {
      if (e?.target.id === 'chartMethod') choseMethod = true
      if (e?.target.id === 'chartMedia' && !editing && !choseMethod)
        $('#chartMethod').value = $('#chartMedia').value ? 'none' : 'auto'
      $('#chartInk').hidden = !['ink','paint'].includes($('#chartMethod').value)
      $('#chartPaint').hidden = $('#chartMethod').value !== 'paint'
      $('#chartText').hidden = !!$('#chartMedia').value
      const screen = hasScreen || asset($('#chartMedia').value)?.kind === 'video'
      $('#chartVideo').hidden = !screen
      $('#chartFit').hidden = !!screen
      $('#chartRepairTitle').textContent = screen ? '底图与前景' : '原字修复'
      $('#chartHalo').disabled = ['all', 'none'].includes($('#chartMethod').value)
      clearTimeout(timer)
      if (view === 'pin') paint()
      else timer = setTimeout(() => show(view), 170)
    }
    for (const b of dlg.querySelectorAll('.chart-options input,.chart-options select')) b.oninput = options
    options()
  }
  $('#chartZoom').onclick = () => {
    zoomed = !zoomed
    setZoom()
    paint()
  }
  for (const button of dlg.querySelectorAll('[data-view]')) button.onclick = () => show(button.dataset.view)
  if (clean || look) {
    const slider = $('#chartTime')
    const update = () => {
      $('#chartFrame').textContent = '第 ' + frame + ' 帧'
      $('#chartPrev').disabled = frame <= +slider.min
      $('#chartNext').disabled = frame >= +slider.max
    }
    update()
    $('#chartPrev').onclick = () => {
      slider.stepDown()
      slider.oninput()
    }
    $('#chartNext').onclick = () => {
      slider.stepUp()
      slider.oninput()
    }
    slider.oninput = () => {
      ++rev
      frame = +slider.value
      update()
      hint.textContent = '正在定位…'
      if (clean) dlg.querySelector('[data-end="save"]').disabled = true
      $('#chartClock').textContent = tc(frame, false)
      q = structuredClone(clean && a.clean?.f === tmFrame(c, frame) ? a.clean.q : nearestChart(c, frame).q)
      setZoom()
      clearTimeout(timer)
      timer = setTimeout(() => show(view), 55)
    }
    if (clean) {
      const ref = $('#refShot'),
        f = clamp(baseT, src.start, end(src) - 1)
      const base = await frameSource(src, f)
      ref.width = w
      ref.height = h
      const r = ref.getContext('2d')
      r.drawImage(base, 0, 0, w, h)
      r.strokeStyle = '#75ffd0'
      r.lineWidth = 6
      r.beginPath()
      for (const [x, y] of nearestChart(c, f).q) r.lineTo(x * w, y * h)
      r.closePath()
      r.stroke()
      base.close()
    }
  }
  show(view)
  const result = await dialog
  clearTimeout(timer)
  rev++
  img.close()
  draft?.close()
  if (look) {
    if (result === 'at') {
      seek(frame)
      return planeDialog('planeKey')
    }
    return
  }
  if (!result || !valid()) return
  const cmd = operation()
  if (result === 'save' && !editing) {
    cmd.start = frame
    cmd.end = frame + 1
  }
  return solveChart(c, {
    operation: cmd,
    text: clean ? undefined : cmd.text,
    solve: result === 'all' && canTrack,
  })
}
// Geometry and compositing both come from Rust. During a gesture at most
// one solve and one image read are pending. Drop superseded pointer work.
async function meshDialog(c) {
  stop()
  await chain
  const summary = c.plane.report.mesh,
    parent = clip(c.parent),
    base = p.revision
  if (!summary?.enabled || !active(c)) return toast('请先选中曲面所在的帧')
  const guards = p.clips.filter(
    (q) => q.kind === 'cutout' && q.asset === parent.asset && q.start < end(c) && end(q) > c.start,
  )
  const guardValue = ({ guard, inside }) =>
    guard
      ? (inside ? 'in:' : 'out:') +
        (guards.find((g) => g.id === guard || g.matteOrigin === guard)?.id ?? guard)
      : ''
  const detached =
    summary.guard && !guards.some((g) => g.id === summary.guard || g.matteOrigin === summary.guard)
  let frame = T,
    art = tmFrame(c, T) === c.plane.base,
    grid = true,
    view = '',
    pose,
    image,
    detail,
    dragging,
    hover = -1,
    selected = -1,
    closed = false,
    working = false,
    dirty = false,
    bitmapBusy = false,
    bitmapDirty = false
  let motion = 0,
    serialNo = 0,
    lastDraw = -1,
    fitNext = true,
    gesture,
    sz = 1,
    cx = 0.5,
    cy = 0.5,
    overlayError = '',
    locked = false
  const ops = [],
    undone = [],
    id = c.id
  const buttons = (field, entries) =>
    entries.map(([v, title]) => `<button class="small" data-${field}="${v}">${title}</button>`).join('')
  const dialog = modal(
    '曲面网格',
    `<div class="mesh-desk">
 <div class="mesh-bar">
 <span class="mesh-pick">${buttons('meshmode', [
   ['skin', '校正表面'],
   ['art', '变形图案'],
 ])}</span>
 <span class="mesh-pick">${buttons('meshview', [
   ['', '合成'],
   ['source', '原片'],
   ['erase', '底图'],
   ['occlusion', '遮挡'],
 ])}</span>
 ${space}<button class="small" id="meshShow" title="G · 显示或隐藏网格">网格</button><button class="small alt" id="meshFit" title="双击空白处切换">全画面</button></div>
 <div class="mesh-stage"><canvas id="meshCanvas" tabindex="0" aria-label="拖动钉点，滚轮缩放，拖动空白平移"></canvas><small id="meshTip"></small></div>
 <div class="mesh-bar mesh-time"><button class="ico small" id="meshPrev" aria-label="上一帧">${icon('prev')}</button>
 <input aria-label="时间" type="range" min="${c.start}" max="${end(c) - 1}" value="${T}" id="meshFrame">
 <button class="ico small" id="meshNext" aria-label="下一帧">${icon('next')}</button><time id="meshClock"></time>
 <button class="small alt" id="meshJump">待复核</button>
 </div>
 <div class="mesh-bar mesh-edits">
 <label>影响范围<select id="meshReach">${option(
   [
     ['0', '仅当前源帧'],
     ['3', '前后 3 源帧'],
     ['8', '前后 8 源帧'],
     ['24', '前后 24 源帧'],
     ['1000000', '延续至相邻钉点'],
   ],
   '8',
 )}</select></label>
 ${
   guards.length || detached
     ? `<label>主体关系<select id="meshGuard">${option(
         [
           ['', '按画面检测'],
           ...(detached ? [[guardValue(summary), '未关联 · 重新选择']] : []),
           ...guards.flatMap((g, i) => [
             ['out:' + g.id, '避开主体 ' + (i + 1) + ' · 轨道 ' + g.track],
             ['in:' + g.id, '随主体 ' + (i + 1) + ' 移动'],
           ]),
         ],
         guardValue(summary),
       )}</select></label>`
     : ''
 }
 <small id="meshMessage"></small>${space}
 <button class="small alt" id="meshRemove">移除钉点</button>
 <button class="small ico" id="meshBack" title="撤销钉点 · Ctrl+Z">${icon('undo')}</button>
 <button class="small ico" id="meshRedo" title="重做钉点 · Ctrl+Y">${icon('redo')}</button>
 </div></div>`,
    [
      ['', '取消'],
      ['ok', '应用修改', 'primary'],
    ],
    true,
  )
  const canvas = $('#meshCanvas'),
    g = canvas.getContext('2d'),
    desk = $('.mesh-desk'),
    hint = $('#meshTip'),
    slider = $('#meshFrame'),
    status = $('#meshMessage'),
    apply = dlg.querySelector('[data-end="ok"]')
  const ratio = () => (image ? image.width / image.height : p.width / p.height)
  const dims = () => [sz * ratio(), sz]
  const xy = ([u, v]) => [canvas.width / 2 + (u - cx) * dims()[0], canvas.height / 2 + (v - cy) * sz]
  const uv = ([x, y]) => [cx + (x - canvas.width / 2) / dims()[0], cy + (y - canvas.height / 2) / sz]
  const cursor = (e) => {
    const b = canvas.getBoundingClientRect()
    return [((e.clientX - b.left) * canvas.width) / b.width, ((e.clientY - b.top) * canvas.height) / b.height]
  }
  const now = () => pose && pose.t === frame && !pose.missing
  const pts = () => now() && ((art && pose.art) || pose.points)
  const manual = (i) => now() && pose.pins.find((pin) => pin.art === art && pin.node === i)
  const weakFrames = () =>
    [
      ...new Set([
        summary.weakest,
        ...(c.plane.report.review || []).map((g) => g[0]),
        ...(c.plane.report.lost || []).map((g) => g[0]),
        ...summary.keys,
        ...ops.filter((v) => v.action === 'pin').map((v) => v.t),
      ]),
    ]
      .filter((t) => t != null && t >= c.start && t < end(c))
      .sort((a, b) => a - b)
  const fit = (local = true) => {
    let vs = (local && pts()) || [
      [0, 0],
      [1, 1],
    ]
    const x = vs.map((v) => v[0]),
      y = vs.map((v) => v[1])
    cx = (Math.min(...x) + Math.max(...x)) / 2
    cy = (Math.min(...y) + Math.max(...y)) / 2
    const pad = local ? 0.78 : 0.985
    sz = clamp(
      pad *
        Math.min(
          canvas.width / ratio() / Math.max(0.015, Math.max(...x) - Math.min(...x)),
          canvas.height / Math.max(0.015, Math.max(...y) - Math.min(...y)),
        ),
      50,
      20000,
    )
    $('#meshFit').textContent = local ? '全画面' : '局部放大'
  }
  function ui() {
    for (const b of desk.querySelectorAll('[data-meshmode]')) {
      b.classList.toggle('on', art === (b.dataset.meshmode === 'art'))
      b.disabled = now() && pose.base && b.dataset.meshmode === 'skin'
      b.title = b.disabled ? '底图帧定义初始形状，请在其它帧校正跟踪' : ''
    }
    for (const b of desk.querySelectorAll('[data-meshview]'))
      b.classList.toggle('on', b.dataset.meshview === view)
    $('#meshShow').classList.toggle('on', grid)
    $('#meshBack').disabled = !ops.length || locked
    $('#meshRedo').disabled = !undone.length || locked
    $('#meshRemove').textContent = manual(selected) ? '移除钉点' : '固定此点'
    $('#meshRemove').disabled = !now() || selected < 0 || locked || !!dragging
    if ($('#meshGuard')) $('#meshGuard').disabled = locked || !!dragging
    apply.disabled = !ops.length || locked || !!dragging
    $('#meshClock').textContent = tc(frame, false) + ' · ' + frame + ' 帧'
    $('#meshPrev').disabled = frame <= c.start
    $('#meshNext').disabled = frame >= end(c) - 1
    const weak = weakFrames()
    $('#meshJump').disabled = !weak.length
    $('#meshJump').textContent = weak.length
      ? summary.weakest != null
        ? '复核 / 钉点'
        : '参考位置'
      : '无待复核'
    hint.textContent =
      overlayError ||
      (pose?.t !== frame
        ? '正在定位…'
        : lastDraw !== frame
          ? image
            ? '正在切换源帧…'
            : '正在读取原片…'
          : pose.missing
            ? '此帧未定位，保留原画面。请返回校正四角'
            : pose.guardIssue
              ? {
                  hidden: '主体层已隐藏，合成时图案也会隐藏',
                  no_subject: '此帧无同步主体，图案暂停显示。请检查主体关系',
                  no_guard: '此帧无同步遮罩，仅按画面检测遮挡',
                }[pose.guardIssue]
              : pose.limited
                ? '已限制位移，避免网格翻折'
                : art
                  ? $('#meshGuard')?.value.startsWith('in:')
                    ? '按原片校正 · 图案随主体移动'
                    : '只改变图案形状 · 底图不动'
                  : '校正跟踪与擦除位置 · 琥珀色为纹理不足')
    hint.classList.toggle('alert', !!overlayError || !!pose?.missing || !!pose?.limited || !!pose?.guardIssue)
    status.textContent =
      now() && selected >= 0
        ? '点 ' +
          (selected + 1) +
          (manual(selected)
            ? ' · 已固定'
            : pose.confidence
              ? ' · 支持 ' + Math.round((pose.confidence[selected] * 100) / 255) + '%'
              : '')
        : '滚轮缩放 · 拖空白平移'
  }
  function draw() {
    if (closed) return
    g.fillStyle = '#101215'
    g.fillRect(0, 0, canvas.width, canvas.height)
    if (image) {
      const [left, top] = xy([0, 0])
      const [w, h] = dims()
      if (lastDraw !== frame) g.globalAlpha = 0.45
      g.drawImage(image, left, top, w, h)
      if (detail) {
        const sx = w / image.width,
          sy = h / image.height
        g.drawImage(
          detail.tile,
          left + sx * detail.x,
          top + sy * detail.y,
          sx * detail.tile.width,
          sy * detail.tile.height,
        )
      }
      g.globalAlpha = 1
    }
    if (!grid || !now() || lastDraw !== frame) return
    const v = pts().map(xy),
      n = pose.grid.cols + 1
    g.beginPath()
    for (let i = 0; i < v.length; i++) {
      if (i % n) {
        g.moveTo(...v[i - 1])
        g.lineTo(...v[i])
      }
      if (i >= n) {
        g.moveTo(...v[i - n])
        g.lineTo(...v[i])
      }
    }
    g.lineWidth = 2.5
    g.strokeStyle = '#07121388'
    g.stroke()
    g.lineWidth = 1.1
    g.strokeStyle = art ? '#b8ceffbb' : '#76efc9ca'
    g.stroke()
    for (let i = 0; i < v.length; i++) {
      const hot = i === selected || hover === i,
        key = manual(i)
      g.beginPath()
      g.arc(...v[i], hot ? 5 : key ? 4 : 2.8, 0, 2 * Math.PI)
      g.fillStyle = key
        ? '#ffffff'
        : !art && pose.confidence?.[i] < 66
          ? '#ffbd65'
          : art
            ? '#a6c4ff'
            : '#74f0c6'
      g.fill()
      g.strokeStyle = '#0a1422'
      g.lineWidth = 1.4
      g.stroke()
      if (hot || key) {
        g.beginPath()
        g.arc(...v[i], hot ? 7 : 5.5, 0, Math.PI * 2)
        g.strokeStyle = hot ? '#FFFFFF' : '#7af5cc'
        g.lineWidth = 1.3
        g.stroke()
      }
    }
  }
  function resize() {
    const a = canvas.parentElement.getBoundingClientRect()
    canvas.width = Math.round(a.width)
    canvas.height = Math.round(a.height)
    if (image) fit()
    draw()
  }
  const observer = new ResizeObserver(resize)
  observer.observe(canvas.parentElement)
  resize()
  const request = () => ({ id, t: frame, base, pins: ops.length ? ops.slice() : [] })
  async function picture() {
    bitmapDirty = true
    if (bitmapBusy) return
    bitmapBusy = true
    while (bitmapDirty && !closed) {
      bitmapDirty = false
      const seq = serialNo
      try {
        const live = gesture && view !== 'source'
        const background = !image || lastDraw !== frame
        const mode = view
        const buf = await rpc(
          'planeView',
          { ...request(), view, background, ...(live ? { pins: [...ops, gesture], gesture: true } : {}) },
          true,
        )
        if (seq !== serialNo || closed || mode !== view) continue
        const [w, h, x, y, rw, rh] = new Uint32Array(buf, 0, 6)
        const decode = (i, w, h) =>
          createImageBitmap(new ImageData(new Uint8ClampedArray(buf, i, 4 * w * h), w, h))
        const [tile, baseImage] = await Promise.all([
          rw && rh ? decode(24, rw, rh) : null,
          background ? decode(24 + rw * rh * 4, w, h) : null,
        ])
        if (seq !== serialNo || closed || mode !== view) {
          baseImage?.close()
          tile?.close()
          continue
        }
        if (baseImage) {
          image?.close()
          image = baseImage
        }
        detail?.tile.close()
        detail = tile ? { tile, x, y } : null
        lastDraw = frame
        ui()
        if (fitNext) {
          fitNext = false
          fit()
        }
        if (now()) {
          const p = pts().map(xy)
          if (!p.some(([x, y]) => x > 0 && y > 0 && x < canvas.width && y < canvas.height)) fit()
        }
        draw()
      } catch (e) {
        if (!closed && seq === serialNo) {
          overlayError = e.message
          ui()
        }
      }
    }
    bitmapBusy = false
  }
  async function load() {
    const seq = ++serialNo
    motion++
    gesture = null
    selected = hover = -1
    overlayError = ''
    ui()
    draw()
    try {
      const v = await rpc('meshState', request())
      if (closed || seq !== serialNo) return
      pose = v
      if (pose.base) art = true
      if (pose.weak != null && !art) selected = pose.weak
      ui()
      picture()
    } catch (e) {
      if (!closed) {
        overlayError = e.message
        ui()
      }
    }
  }
  const nearest = (position) => {
    if (!grid || !now() || lastDraw !== frame) return -1
    let best = -1,
      r = 14
    pts().forEach((v, i) => {
      const [x, y] = xy(v),
        d = Math.hypot(x - position[0], y - position[1])
      if (d < r) {
        r = d
        best = i
      }
    })
    return best
  }
  async function preview() {
    dirty = true
    if (working) return
    working = true
    while (dirty && !closed && gesture) {
      dirty = false
      const seq = motion
      try {
        const v = await rpc('meshState', { ...request(), pins: [...ops, gesture], gesture: true })
        if (seq === motion && !closed) {
          pose = v
          overlayError = ''
          draw()
          ui()
          if (view !== 'source') picture()
        }
      } catch (e) {
        if (!closed && seq === motion) {
          overlayError = e.message
          ui()
        }
      }
    }
    working = false
  }
  async function commit(cmd, redo = false) {
    if (locked || !cmd) return
    locked = true
    motion++
    gesture = null
    overlayError = ''
    ui()
    const seq = ++serialNo
    try {
      const v = await rpc('meshState', { ...request(), pins: [...ops, cmd] })
      if (closed || seq !== serialNo) return
      pose = v
      ops.push(cmd)
      if (!redo) undone.length = 0
      draw()
      picture()
    } catch (e) {
      if (!closed) {
        await load()
        overlayError = e.message
      }
    } finally {
      locked = false
      if (!closed) ui()
    }
  }
  canvas.onpointerdown = (e) => {
    if (locked || dragging) return
    const p = cursor(e)
    selected = e.button === 0 ? nearest(p) : -1
    dragging = { start: p, center: [cx, cy], pin: selected >= 0 ? pts()[selected] : null }
    canvas.setPointerCapture(e.pointerId)
    canvas.style.cursor = selected >= 0 ? 'grabbing' : 'move'
    canvas.focus()
    ui()
    draw()
  }
  canvas.onpointermove = (e) => {
    const p = cursor(e)
    if (!dragging) {
      const i = nearest(p)
      canvas.style.cursor = i >= 0 ? 'grab' : 'move'
      if (i !== hover) {
        hover = i
        draw()
      }
      return
    }
    const dx = (p[0] - dragging.start[0]) / dims()[0],
      dy = (p[1] - dragging.start[1]) / sz
    if (!dragging.pin) {
      cx = clamp(dragging.center[0] - dx, 0, 1)
      cy = clamp(dragging.center[1] - dy, 0, 1)
      draw()
      return
    }
    if (!gesture && Math.hypot(p[0] - dragging.start[0], p[1] - dragging.start[1]) < 2) return
    const [x, y] = dragging.pin
    gesture = {
      op: 'bend',
      action: 'pin',
      id,
      t: frame,
      node: selected,
      art,
      to: [x + dx, y + dy],
      reach: +$('#meshReach').value,
    }
    motion++
    preview()
  }
  canvas.onpointerup = (e) => {
    if (!dragging) return
    const pin = dragging.pin
    dragging = null
    canvas.releasePointerCapture(e.pointerId)
    if (pin && gesture) commit(gesture)
    else ui()
  }
  canvas.onpointercancel = () => {
    dragging = null
    load()
  }
  canvas.onwheel = (e) => {
    e.preventDefault()
    if (dragging) return
    const p = cursor(e),
      at = uv(p)
    sz = clamp(
      sz * Math.exp(-e.deltaY * 0.0015),
      Math.min(canvas.height, canvas.width / ratio()) * 0.68,
      20000,
    )
    const now = uv(p)
    cx = clamp(cx + at[0] - now[0], 0, 1)
    cy = clamp(cy + at[1] - now[1], 0, 1)
    draw()
  }
  function setFrame(v) {
    if (locked || dragging) {
      slider.value = frame
      return
    }
    slider.value = frame = clamp(v, c.start, end(c) - 1)
    load()
  }
  slider.oninput = () => setFrame(+slider.value)
  $('#meshPrev').onclick = () => setFrame(frame - 1)
  $('#meshNext').onclick = () => setFrame(frame + 1)
  $('#meshJump').onclick = () => {
    const a = weakFrames()
    if (a.length) setFrame(a.find((t) => t > frame) ?? a[0])
  }
  $('#meshShow').onclick = () => {
    grid = !grid
    ui()
    draw()
  }
  $('#meshFit').onclick = () => {
    fit($('#meshFit').textContent !== '全画面')
    draw()
  }
  canvas.ondblclick = (e) => {
    if (nearest(cursor(e)) < 0) $('#meshFit').click()
  }
  for (const b of desk.querySelectorAll('[data-meshmode]'))
    b.onclick = () => {
      if (locked) return
      art = b.dataset.meshmode === 'art'
      grid = true
      selected = -1
      ui()
      draw()
    }
  for (const b of desk.querySelectorAll('[data-meshview]'))
    b.onclick = () => {
      if (locked) return
      view = b.dataset.meshview
      ui()
      picture()
    }
  $('#meshRemove').onclick = () => {
    if (!now() || selected < 0) return
    const action = manual(selected) ? 'unpin' : 'pin'
    commit({
      op: 'bend',
      id,
      t: frame,
      action,
      node: selected,
      art,
      to: pts()[selected],
      reach: +$('#meshReach').value,
    })
  }
  const guard = $('#meshGuard')
  if (guard)
    guard.onchange = () =>
      commit({
        op: 'bend',
        id,
        t: frame,
        action: 'guard',
        guard: guard.value.slice(guard.value.indexOf(':') + 1),
        inside: guard.value.startsWith('in:'),
      })
  $('#meshBack').onclick = () => {
    if (locked || !ops.length) return
    const op = ops.pop()
    undone.push(op)
    if (guard) guard.value = guardValue(ops.findLast((v) => v.action === 'guard') ?? summary)
    art = op.art ?? art
    setFrame(op.t)
  }
  $('#meshRedo').onclick = async () => {
    if (locked || !undone.length) return
    const op = undone.pop()
    art = op.art ?? art
    if (guard && op.action === 'guard') guard.value = guardValue(op)
    if (frame !== op.t) {
      frame = op.t
      slider.value = frame
    }
    await commit(op, true)
  }
  desk.onkeydown = (e) => {
    if (e.target.tagName === 'SELECT' || dragging) return
    const key = e.key.toLowerCase()
    if ((key === 'delete' || key === 'backspace') && !manual(selected)) return
    const b = e.ctrlKey
      ? key === 'z' && !e.shiftKey
        ? 'meshBack'
        : key === 'y' || key === 'z'
          ? 'meshRedo'
          : ''
      : {
          g: 'meshShow',
          f: 'meshRemove',
          delete: 'meshRemove',
          backspace: 'meshRemove',
          arrowleft: 'meshPrev',
          arrowright: 'meshNext',
        }[key]
    if (b) {
      e.preventDefault()
      e.stopPropagation()
      $('#' + b).click()
    }
  }
  canvas.focus()
  load()
  const result = await dialog
  closed = true
  observer.disconnect()
  detail?.tile.close()
  image?.close()
  rpc('endMesh').catch(() => {})
  if (result === 'ok' && ops.length) {
    if (p.revision !== base) return toast('工程已改变，请重新打开曲面网格')
    await edit(ops)
    seek(frame)
  }
}
