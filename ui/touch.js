// The WebView owns the viewport, pen gesture and hit testing. The only
// persistent geometry is in Rust, in source coordinates, before placement.
async function touchDialog(c) {
  stop()
  await chain
  if (!c || !active(c)) return toast('请先定位到片段内')
  const subject = c.kind === 'cutout',
    surface = !!c.plane,
    parent = surface ? clip(c.parent) : c,
    plain = !surface && !subject
  const id = c.id,
    base = p.revision,
    actions = {
      add: '添加',
      subtract: '相减',
      intersect: '相交',
      protect: '保护',
      replace: '替换',
      reshape: '原轮廓',
      clone: '仿制',
      heal: '修复',
    }
  const stroke = (mode) => ['clone', 'heal'].includes(mode)
  const guards = p.clips.filter((q) => q.id !== id && q.kind === 'cutout' && q.asset === parent.asset)
  const refs = p.clips.filter((q) => q.id !== parent.id && ['video', 'image', 'cutout'].includes(q.kind))
  const name = (q) => (asset(q.asset)?.name || q.kind) + ' · ' + q.start + ' 帧'
  const buttons = (group, data) =>
    data
      .map(
        ([v, label, hint]) =>
          `<button class="small" data-${group}="${v}" title="${hint || label}">${label}</button>`,
      )
      .join('')
  const dialog = modal(
    '路径与修复 · 原片空间',
    `<div class="tp">
 <div class="tp-tools"><div>${buttons('tool', [
   ['select', '选择', 'V · 拖动节点与控制柄，双击曲线加点'],
   ['pen', '钢笔', 'P · 单击落点，拖动拉出控制柄'],
   ['clone', '仿制', 'C · 从指定位置复制纹理'],
   ['heal', '修复', 'H · 保留周围光影并融合接缝'],
 ])}</div>${space}
 <select id="tpBg" aria-label="查看底色">${option(
   [
     ['mix', '原片对照'],
     ['check', '透明网格'],
     ['dark', '黑底'],
     ['light', '白底'],
     ['mask', '黑白蒙版'],
     ['raw', '仅看原片'],
   ],
   subject ? 'check' : 'mix',
 )}</select>
 <button class="small" id="tpLine" title="G · 显示控制线">控制线</button>
 <button class="small" id="tpFocus" title="F · 放大当前路径">局部</button><button class="small alt" id="tpFit" title="双击空白处还原缩放">适应</button>
 <button class="ico small" id="tpUndo" title="撤销 Ctrl+Z">${icon('undo')}</button><button class="ico small" id="tpRedo" title="重做 Ctrl+Y">${icon('redo')}</button></div>
 <div class="tp-stage"><canvas tabindex="0" aria-label="精修画面，滚轮缩放，按住空格拖动画面" id="tpCanvas"></canvas>
 <div class="tp-tip" id="tpTip"></div><span id="tpZoom"></span></div>
 <div class="tp-time"><button class="ico small" id="tpPrev" title="上一帧">${icon('prev')}</button><input type="range" id="tpSeek" min="${c.start}" max="${end(c) - 1}" step="1" value="${T}" aria-label="精修时间"><button class="ico small" id="tpNext" title="下一帧">${icon('next')}</button><time class="mint" id="tpClock"></time></div>
 <div class="tp-side">
 <div class="tp-row"><b>路径与笔画</b>${space}${subject ? '<button class="small alt" id="tpTrace" title="保留原柔边。选择工具下 Ctrl 单击任意边缘，可只提取该轮廓或内孔">提取轮廓</button>' : ''}</div>
 <div id="tpList"></div>
 <div id="tpOps" class="tp-row">${buttons('press', [
   ['copy', '复制'],
   ['raise', '上移'],
   ['lower', '下移'],
   ['remove', '移除'],
 ])}</div>
 <div id="tpProps"></div>
 <div id="tpArea"><div class="tp-row"><b>作用时间</b>${space}<button class="small" id="tpOnce" title="定格或慢放时，同一源帧的多次显示会一起变化">本源帧</button><button class="small" id="tpAll">整段</button></div>
 <div class="tp-row"><label>首帧 <input type="number" id="tpIn"></label><label>末帧 <input type="number" id="tpOut"></label></div>
 <div class="tp-row"><select id="tpFollow" aria-label="跟随方式">${option([['fixed', '固定在原片'], ...(plain ? [] : [['layer', surface ? '随曲面变形' : '随主体移动']]), ['flow', '局部跟踪']], plain ? 'fixed' : 'layer')}</select><button class="small alt" id="tpTrack">跟踪</button></div>
 <label>调整影响<select id="tpReach" title="记录在源帧上，变速后跟随同一源画面">${option(
   [
     ['8', '前后 8 源帧'],
     ['24', '前后 24 源帧'],
     ['1000000', '到相邻锚点'],
     ['0', '仅此源帧'],
     ['-1', '整体调整'],
   ],
   '8',
 )}</select></label>
 <div id="tpEvidence"></div></div>
 <div class="tp-help" id="tpHelp"></div></div>
 <div id="tpTask" hidden><span></span><button class="small" id="tpCancel">取消任务</button></div>
 </div>`,
    [['', '取消'], ...(plain ? [['extract', '生成主体层', 'alt']] : []), ['ok', '应用修改', 'primary']],
    true,
  )
  const root = $('.tp'),
    can = $('#tpCanvas'),
    g = can.getContext('2d'),
    bg = $('#tpBg'),
    props = $('#tpProps'),
    hint = $('#tpTip'),
    layers = $('#tpList'),
    stage = $('.tp-stage'),
    slider = $('#tpSeek'),
    task = $('#tpTask'),
    apply = dlg.querySelector('[data-end="ok"]'),
    extract = dlg.querySelector('[data-end="extract"]')
  const buffer = () => document.createElement('canvas'),
    original = buffer(),
    result = buffer(),
    ref = buffer()
  let frame = T,
    meta,
    mark = '',
    tool = c.retouch?.marks.length ? 'select' : 'pen',
    selected = -1,
    nodes = [],
    drawing = [],
    drag,
    pointer,
    ctrl = true,
    hold = false,
    closed = false,
    processing = false,
    queued,
    delayed,
    busyNow = false,
    reference,
    error = '',
    zoom = 1,
    pan = [0, 0],
    fitNext = true,
    placing = false,
    blocking = false
  let diameter = 30,
    hardness = 0.7,
    opacity = 1,
    feather = 1,
    mode = subject ? 'subtract' : 'add',
    snap = false,
    sample,
    refLayer = '',
    at = frame,
    freeze = false
  let customRange = false
  const oneSource = () => !customRange && plain && stroke(tool) && asset(parent.asset)?.kind === 'video'
  let first = c.start,
    last = end(c) - 1
  const current = () => meta?.current,
    editing = () => tool === 'select' && current()
  const sourceImage = () => (reference ? ref : original)
  const inside = (q) => q.every((n) => n >= 0 && n <= 1)
  const xy = ([x, y]) => [
    can.width / 2 + pan[0] + (x - 0.5) * zoom * sourceImage().width,
    can.height / 2 + pan[1] + (y - 0.5) * zoom * sourceImage().height,
  ]
  const uv = ([x, y]) => [
    0.5 + (x - can.width / 2 - pan[0]) / (zoom * sourceImage().width),
    0.5 + (y - can.height / 2 - pan[1]) / (zoom * sourceImage().height),
  ]
  const pos = (e) => {
    const r = can.getBoundingClientRect()
    return [((e.clientX - r.left) * can.width) / r.width, ((e.clientY - r.top) * can.height) / r.height]
  }
  const distance = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1])
  const fit = () => {
    const im = sourceImage()
    zoom = Math.min((can.width - 22) / im.width, (can.height - 22) / im.height)
    pan = [0, 0]
    draw()
  }
  function focusArea() {
    const shape = nodes.length ? nodes : current()?.guide
    if (!shape?.length) return fit()
    const bounds = [1, 1, 0, 0]
    for (const [a] of shape)
      for (let j = 0; j < 2; j++) {
        bounds[j] = Math.min(bounds[j], a[j])
        bounds[j + 2] = Math.max(bounds[j + 2], a[j])
      }
    zoom =
      Math.min(
        9,
        can.width / ((bounds[2] - bounds[0] + 0.06) * original.width),
        can.height / ((bounds[3] - bounds[1] + 0.08) * original.height),
      ) * 0.86
    pan = [
      (0.5 - (bounds[2] + bounds[0]) / 2) * zoom * original.width,
      (0.5 - (bounds[3] + bounds[1]) / 2) * zoom * original.height,
    ]
    draw()
  }
  function cross(pt, color) {
    if (!pt) return
    const [x, y] = xy(pt)
    g.beginPath()
    g.arc(x, y, 7, 0, Math.PI * 2)
    g.moveTo(x - 11, y)
    g.lineTo(x + 11, y)
    g.moveTo(x, y - 11)
    g.lineTo(x, y + 11)
    g.lineWidth = 3
    g.strokeStyle = '#121419'
    g.stroke()
    g.lineWidth = 1.3
    g.strokeStyle = color
    g.stroke()
  }
  function bez(body, loop, paint) {
    if (!body.length) return
    g.beginPath()
    g.moveTo(...xy(body[0][0]))
    for (let i = 1; i < body.length + (loop ? 1 : 0); i++) {
      const a = body[i - 1],
        b = body[i % body.length]
      if (paint) g.lineTo(...xy(b[0]))
      else g.bezierCurveTo(...xy(a[2]), ...xy(b[1]), ...xy(b[0]))
    }
    g.lineWidth = 3
    g.strokeStyle = '#0c1015bf'
    g.stroke()
    g.lineWidth = 1.35
    g.strokeStyle = paint ? '#f9bf79' : '#72f2d7'
    g.stroke()
    for (let i = 0; i < body.length; i++) {
      if (paint && i > 0) break
      const [a, b, d] = body[i].map(xy)
      if (!paint && (i === selected || (!loop && i === body.length - 1))) {
        g.beginPath()
        g.moveTo(...b)
        g.lineTo(...a)
        g.lineTo(...d)
        g.strokeStyle = '#fff'
        g.lineWidth = 1
        g.stroke()
        for (const q of [b, d]) {
          g.beginPath()
          g.arc(...q, 3.6, 0, Math.PI * 2)
          g.fillStyle = '#fff'
          g.fill()
          g.strokeStyle = '#25292f'
          g.stroke()
        }
      }
      const r = i === selected ? 5 : 3.65
      g.fillStyle = i === selected ? '#f6d287' : '#78f0dc'
      g.strokeStyle = '#133035'
      g.fillRect(a[0] - r, a[1] - r, r * 2, r * 2)
      g.strokeRect(a[0] - r, a[1] - r, r * 2, r * 2)
    }
  }
  const board = buffer()
  board.width = board.height = 20
  const cells = board.getContext('2d')
  cells.fillStyle = '#373b40'
  cells.fillRect(0, 0, 20, 20)
  cells.fillStyle = '#292c32'
  cells.fillRect(0, 0, 10, 10)
  cells.fillRect(10, 10, 10, 10)
  const checker = g.createPattern(board, 'repeat')
  function draw() {
    if (closed || !meta) return
    const [x, y] = xy([0, 0]),
      im = sourceImage(),
      w = im.width * zoom,
      h = im.height * zoom
    g.clearRect(0, 0, can.width, can.height)
    g.imageSmoothingEnabled = zoom < 3
    g.save()
    g.beginPath()
    g.rect(x, y, w, h)
    g.clip()
    const view = hold || reference ? 'raw' : bg.value
    if (view === 'raw' || view === 'mix') {
      g.drawImage(im, x, y, w, h)
      if (view === 'mix' && !surface) {
        g.fillStyle = '#080a1080'
        g.fillRect(x, y, w, h)
      }
    } else {
      g.fillStyle = view === 'check' ? checker : view === 'light' ? '#fff' : '#030405'
      g.fillRect(x, y, w, h)
    }
    if (view !== 'raw') {
      if (view === 'mask') g.filter = 'brightness(0) invert(1)'
      g.drawImage(result, x, y, w, h)
      g.filter = 'none'
    }
    if (drag?.stroke) {
      const a = drag.stroke
      g.beginPath()
      g.moveTo(...xy(a[0]))
      for (const q of a) g.lineTo(...xy(q))
      g.lineTo(xy(a.at(-1))[0] + 0.02, xy(a.at(-1))[1])
      g.lineCap = 'round'
      g.lineJoin = 'round'
      g.lineWidth = diameter * zoom
      g.strokeStyle = '#74ffe94d'
      g.stroke()
      const point = xy(sample.donor),
        start = xy(a[0]),
        last = xy(a.at(-1))
      const offset = uv([point[0] + last[0] - start[0], point[1] + last[1] - start[1]])
      cross(offset, '#ffca8d')
    }
    g.restore()
    if (!hold && !reference) {
      if (ctrl && editing()) {
        const body = nodes.length ? nodes : current().guide || []
        if (!nodes.length || placing) {
          g.save()
          g.globalAlpha = 0.6
          g.setLineDash([6, 4])
        }
        bez(body, !stroke(current().mode), stroke(current().mode))
        if (!nodes.length || placing) {
          g.restore()
          if (body.length) cross(body[0][0], '#ffe48e')
        }
        if (current().point && !current().donor?.asset) cross(current().point, '#ffcb8c')
      }
      if (tool === 'pen') bez(drawing, false, false)
      if (stroke(tool)) {
        if (!drag && sample && !sample.donorLayer) cross(sample.donor, '#ffca8d')
        if (pointer) {
          g.beginPath()
          g.arc(...pointer, Math.max(0.6, (diameter * zoom) / 2), 0, Math.PI * 2)
          g.lineWidth = 2.6
          g.strokeStyle = '#101213'
          g.stroke()
          g.lineWidth = 1
          g.strokeStyle = '#fff'
          g.stroke()
        }
      }
    }
    $('#tpZoom').textContent = Math.round(zoom * 100) + '%'
  }

  function tip(text = '') {
    hint.classList.toggle('tp-error', !!text)
    hint.textContent =
      text ||
      (placing ? '单击指定黄色起点的新位置 · Esc 取消' : '') ||
      (reference
        ? '单击选取样点 · Esc 返回'
        : !meta?.present
          ? '当前帧没有可靠的图层定位'
          : tool === 'pen'
            ? drawing.length
              ? '点击起点或 Enter 闭合 · 退格撤点'
              : '单击落点，拖出曲线手柄'
            : stroke(tool)
              ? sample
                ? '拖动涂抹 · Alt 单击重新取样'
                : '按住 Alt 单击原片取样，或选择参考帧'
              : editing() && !current().nodes
                ? '本帧定位缺失，暂停生效'
                : editing() && !current().active
                  ? '已隐藏或超出作用时段'
                  : editing()
                    ? '拖动节点 · 双击曲线加点 · 按住空格平移'
                    : '滚轮缩放 · 按住空格拖动')
  }
  function bar(id, label, value, min, max, step = 1, suffix = '') {
    return `<label class="tp-range">${label}<input id="${id}" aria-label="${label}" type="range" value="${value}" min="${min}" max="${max}" step="${step}"><output>${value}${suffix}</output></label>`
  }
  const opts = (obj, value) => option(Object.entries(obj), value)
  function render() {
    if (closed || !meta) return
    const m = editing(),
      activeMode = m ? m.mode : tool === 'pen' ? mode : tool,
      brush = stroke(activeMode),
      any = m || tool !== 'select'
    const part = $('#tpArea'),
      times = m ? [m.start, m.end - 1] : oneSource() ? [frame, frame] : [first, last]
    if (current()) mark = current().id
    else mark = ''
    if (selected >= nodes.length) selected = -1
    $('#tpClock').textContent = tc(frame, false) + ' · ' + frame + ' 帧'
    $('#tpUndo').disabled = !meta.undo && !drawing.length
    $('#tpRedo').disabled = !meta.redo
    apply.disabled = !meta.undo || !!drawing.length || !!reference
    if (extract)
      extract.disabled =
        !meta.marks.some(
          (q) => !q.hidden && ['add', 'replace'].includes(q.mode) && q.start <= frame && q.end > frame,
        ) ||
        !!drawing.length ||
        !!reference
    $('#tpPrev').disabled = frame <= c.start
    $('#tpNext').disabled = frame >= end(c) - 1
    $('#tpLine').classList.toggle('on', ctrl)
    root.querySelectorAll('[data-tool]').forEach((b) => b.classList.toggle('on', b.dataset.tool === tool))
    layers.innerHTML = meta.marks.length
      ? meta.marks
          .map(
            (v, i) =>
              `<div class="tp-layer ${m && mark === v.id ? 'active' : ''}"><button data-show="${esc(v.id)}" title="${v.hidden ? '显示' : '隐藏'}" class="small ico">${v.hidden ? '○' : '●'}</button><button class="small" data-id="${esc(v.id)}">${i + 1}　${actions[v.mode]}<small>${v.start}–${v.end - 1} ${v.pins ? '◆' : ''}</small></button></div>`,
          )
          .reverse()
          .join('')
      : '<small>每条路径或笔画都可单独调整。</small>'
    $('#tpOps').hidden = !m
    part.hidden = !any
    const op = brush
      ? { clone: '仿制 · 复制纹理', heal: '修复 · 融合明暗' }
      : {
          ...(m?.outline ? { reshape: '原轮廓 · 保留细边' } : {}),
          add: '添加',
          subtract: '相减',
          intersect: '相交',
          protect: '保护原状',
          replace: '替换',
        }
    props.innerHTML = any
      ? `<div class="tp-row"><select id="tpMode" aria-label="笔画模式">${opts(op, activeMode)}</select>${!brush && activeMode !== 'reshape' ? `<label><input id="tpInvert" type="checkbox" ${(m ? m.invert : invert) ? 'checked' : ''}>反选</label>` : ''}</div>
  ${brush ? bar('tpSize', '直径', m ? m.diameter : diameter, 1, Math.max(280, m?.diameter || diameter), 1, ' px') + bar('tpHard', '硬度', Math.round((m ? m.hardness : hardness) * 100), 0, 100, 1, '%') : bar('tpFeather', '羽化', m ? m.feather : feather, 0, Math.max(36, m?.feather || feather), 0.25, ' px')}
  ${bar('tpOpacity', '强度', Math.round((m ? m.opacity : opacity) * 100), 0, 100, 1, '%')}
  ${
    brush
      ? `<div class="tp-row"><select id="tpLayer" aria-label="取样原片">${option([['', '当前原片'], ...refs.map((q) => [q.id, name(q)])], refLayer)}</select></div><div class="tp-row"><label>帧<input type="number" id="tpSourceTime" value="${at}" /></label><button class="small alt" id="tpPick">指定取样</button></div>
  <div class="tp-row"><small>${m?.donor?.frame != null ? '锁定源帧 ' + m.donor.frame : sample?.donorFrame != null && !m ? '锁定参考 ' + sample.donorFrame : '随当前帧取样'}</small>${space}<button class="small" id="tpLive">随帧</button></div>
  ${guards.length ? `<label>保护<select id="tpGuard">${option([['', '不遮挡'], ...guards.map((q) => [q.id, name(q)])], guards.find((q) => q.id === m?.guard || q.matteOrigin === m?.guard)?.id || guard)}</select></label>` : ''}`
      : `<div class="tp-row">${
          m
            ? buttons('press', [
                ['smooth', '平滑'],
                ['corner', '折角'],
                ['delete', '删点'],
              ])
            : '<button class="small alt" id="tpClose">闭合路径</button><button class="small" id="tpDrop">清空</button>'
        }</div>
  <div class="tp-row"><label><input type="checkbox" id="tpSnap" ${snap ? 'checked' : ''}>吸附强边</label>${m ? '<button id="tpEdge" class="small">整圈贴边</button>' : ''}</div>`
  }`
      : ''
    if (m && !brush) for (const b of props.querySelectorAll('[data-press]')) b.disabled = selected < 0
    for (const [q, v] of [
      [$('#tpIn'), times[0]],
      [$('#tpOut'), times[1]],
    ]) {
      q.min = c.start
      q.max = end(c) - 1
      q.value = v
    }
    $('#tpFollow').value = m ? m.follow : follow
    $('#tpFollow').querySelector('[value=flow]').disabled = !m || asset(parent.asset)?.kind !== 'video'
    $('#tpTrack').disabled = !m || asset(parent.asset)?.kind !== 'video'
    $('#tpTrack').textContent =
      m?.follow === 'flow' ? '重算' : m && m.end - m.start === 1 ? '跟踪整段' : '跟踪'
    $('#tpTrack').title = '在作用时间内双向定位。单帧笔画可扩展至整段，切镜时停止。'
    const next = (ar) => ar.find((n) => n > frame) ?? ar[0]
    const pins = m
      ? [...new Set(m.keys.filter((k) => selected < 0 || k.node === selected).map((k) => k.t))].sort(
          (a, b) => a - b,
        )
      : []
    $('#tpEvidence').innerHTML = m
      ? `<div class="tp-row">${pins.length ? `<button class="small" data-go="${next(pins)}">◆ ${pins.length} 锚帧</button>` : ''}${m.keys.some((k) => k.f === meta.source && (selected < 0 || selected === k.node)) ? '<button class="small" data-press="dropKey">解除锚点</button>' : ''}
  ${m.review.length ? `<button class="small tp-warn" data-go="${next(m.review)}">复核 ${next(m.review)} 帧</button>` : ''}</div>`
      : ''
    if (plain && meta.marks.some((v) => !stroke(v.mode))) {
      const a = meta.clipAlpha
      const selector = document.createElement('label')
      selector.className = 'tp-alpha'
      selector.title = '开启会裁切整个图层，关闭只限制仿制与修复'
      selector.innerHTML = '<input id="tpAlpha" type="checkbox" ' + (a ? 'checked' : '') + '>路径裁切图层'
      props.append(selector)
      if (a && bg.value === 'mix' && !meta.marks.some((v) => stroke(v.mode))) apply.textContent = '应用蒙版'
      else apply.textContent = '应用修改'
    } else apply.textContent = '应用修改'
    if (m?.follow === 'flow') {
      const a = document.createElement('div')
      a.className = 'tp-row'
      a.innerHTML =
        '<button class="small alt" id="tpPin">重新定位</button><button class="small" data-go="' +
        next(m.references) +
        '">' +
        m.references.length +
        ' 个参考帧</button>'
      $('#tpEvidence').append(a)
    }
    $('#tpHelp').textContent = reference
      ? '取用原始像素，不包含参考层的调色和贴图。'
      : brush
        ? oneSource()
          ? '默认修复当前源帧。选中笔画后可跟踪，或指定作用时间。'
          : 'Alt 单击取当前帧。按 [ 和 ] 调笔刷，按住 Q 查看原片。'
        : m?.mode === 'reshape'
          ? '只改变拖过的轮廓段。Ctrl 单击其他边缘或内孔可单独提取。'
          : plain
            ? '路径限制仿制和修复范围。生成主体层后可移动、调色或补底。'
            : surface
              ? '路径控制贴图与改字的可见区域。'
              : 'Alt 拖动单侧手柄，双击线段加点。按住 Q 查看原片。'
    tip(error)
    draw()
  }
  let invert = false,
    guard = '',
    follow = plain ? 'fixed' : 'layer'
  function read(buf, start) {
    const [n, w, h, x, y, a, b, full] = new Uint32Array(buf, 0, 8)
    const state = JSON.parse(new TextDecoder().decode(new Uint8Array(buf, 32, n)))
    const rgb = (i, w, h) =>
      new ImageData(
        new Uint8ClampedArray(full & 2 ? sharedFrame : buf, full & 2 ? start + i - 32 - n : i, w * h * 4),
        w,
        h,
      )
    if (full & 1) {
      const dest = state.sample ? ref : original
      if (dest.width !== w || dest.height !== h) {
        dest.width = w
        dest.height = h
        fitNext = true
      }
      dest.getContext('2d').putImageData(rgb(32 + n + a * b * 4, w, h), 0, 0)
      if (state.sample) {
        reference = { zoom, pan }
        fit()
        render()
        return
      }
      if (result.width !== w || result.height !== h) {
        result.width = w
        result.height = h
      }
    }
    const ctx = result.getContext('2d')
    if (state.clear) ctx.clearRect(0, 0, w, h)
    if (state.copySource) ctx.drawImage(original, 0, 0)
    if (a && b) ctx.putImageData(rgb(32 + n, a, b), x, y)
    if (state.preview) {
      if (!drag?.stroke && editing() && state.current.id === mark) {
        nodes = state.current.nodes || []
        current().point = state.current.point
      }
      draw()
      return
    }
    if (state.current?.donor && tool === 'select') {
      refLayer = state.current.sampleLayer || ''
      at = state.current.sampleTime ?? state.t
    }
    meta = state
    nodes = current()?.nodes || []
    frame = state.t
    slider.value = frame
    if (fitNext) {
      fitNext = false
      fit()
    }
    render()
  }
  async function jobRun(run) {
    busyNow = true
    task.hidden = false
    task.firstChild.textContent = '处理中…'
    const poll = setInterval(async () => {
      const [v, msg] = await rpc('status')
      task.firstChild.textContent = msg + ' · ' + Math.round(v * 100) + '%'
    }, 170)
    try {
      return await run()
    } finally {
      clearInterval(poll)
      busyNow = false
      task.hidden = true
    }
  }
  const locked = () => busyNow || blocking || (processing && queued?.phase === 'apply') || !!delayed
  async function update(phase = 'frame', cmd, extra = {}) {
    if (closed || busyNow) return
    const work = { id, base, t: frame, mark, phase, cmd, ...extra }
    if (processing) {
      if (phase === 'preview' || phase === 'frame') {
        if (!queued || queued.phase !== 'apply') queued = work
      } else {
        queued = work
        delayed = true
      }
      return
    }
    processing = true
    let item = work
    while (item && !closed) {
      queued = null
      blocking = ['apply', 'undo', 'redo', 'sample', 'open'].includes(item.phase)
      const releaseFrame = claimFrame(true)
      try {
        item.shared = !!releaseFrame
        item.offset = releaseFrame?.offset || 0
        const { pen, ...request } = item
        let accepted = 0
        if (pen) {
          accepted = pen.stroke.length
          request.tail = pen.sent || 0
          request.cmd = { ...item.cmd, points: pen.stroke.slice(request.tail) }
        }
        const run = () => rpc('touchView', request, true)
        const buf =
          item.cmd?.action === 'track' || item.cmd?.follow === 'flow' ? await jobRun(run) : await run()
        if (closed) break
        error = ''
        read(buf, item.offset)
        if (pen) pen.sent = accepted
        if (item.cmd?.action === 'trace' || (item.phase === 'open' && subject && nodes.length)) focusArea()
      } catch (e) {
        error = e.message
        tip(error)
        if (meta) render()
      } finally {
        releaseFrame?.()
      }
      item = queued
    }
    processing = false
    delayed = false
    blocking = false
  }
  const run = (action, data = {}) => {
    if (locked()) return
    update('apply', { action, mark, ...data })
  }
  const put = (value) => run('set', value)
  const reach = () => +$('#tpReach').value
  function timing(a, b) {
    if (a < c.start || b >= end(c) || b < a) return tip('请在当前片段内指定首末帧')
    if (editing()) put({ start: a, end: b + 1 })
    else {
      customRange = true
      first = a
      last = b
      render()
    }
  }
  function select(v) {
    if (locked()) return
    if (drawing.length && v !== 'pen') return tip('请先闭合或清空当前路径')
    tool = v
    selected = -1
    ctrl = true
    error = ''
    if (stroke(v) && !reference) {
      refLayer = sample?.donorLayer || ''
      at = sample?.donorFrame ?? frame
    }
    if (v === 'select' && current()?.donor) {
      refLayer = current().sampleLayer || ''
      at = current().sampleTime ?? frame
    }
    render()
  }
  function seekTo(t) {
    if (locked() || drag || reference || drawing.length) {
      slider.value = frame
      return
    }
    update('frame', null, { t: clamp(t, c.start, end(c) - 1) })
  }
  const range = () =>
    oneSource() ? { start: frame, end: frame + 1, follow } : { start: first, end: last + 1, follow }
  const brushCmd = (points) => ({
    action: 'create',
    mode: tool,
    points,
    ...sample,
    ...range(),
    opacity,
    hardness,
    diameter,
    guard,
  })
  function closePath() {
    if (drawing.length < 3) return tip('至少需要三个点才能闭合')
    const body = drawing
    drawing = []
    tool = 'select'
    selected = -1
    update('apply', {
      action: 'create',
      mode,
      nodes: body,
      invert,
      opacity,
      feather,
      ...range(),
      snap: snap ? 6 : 0,
    })
  }
  function useSource(q, still) {
    if (!inside(q)) return
    const data = still ? { donor: q, donorLayer: refLayer, donorFrame: at } : { donor: q, live: true }
    if (reference) {
      zoom = reference.zoom
      pan = reference.pan
      reference = null
    }
    if (editing() && stroke(current().mode)) put(data)
    else {
      sample = data
      render()
    }
  }
  function cancelRef() {
    if (!reference) return
    zoom = reference.zoom
    pan = reference.pan
    reference = null
    render()
  }

  function hit(a) {
    if (!editing() || !ctrl) return null
    let best = 10,
      found = null
    const scan = (i, j) => {
      const l = distance(a, xy(nodes[i][j]))
      if (l < best) {
        best = l
        found = { node: i, part: j }
      }
    }
    if (nodes[selected])
      for (const i of [1, 2])
        if (distance(xy(nodes[selected][0]), xy(nodes[selected][i])) > 3) scan(selected, i)
    for (let i = 0; i < (stroke(current().mode) ? Math.min(nodes.length, 1) : nodes.length); i++) scan(i, 0)
    return found
  }
  function segment(at) {
    let best = 10,
      chosen
    for (let i = 0; i < nodes.length; i++) {
      const a = nodes[i],
        b = nodes[(i + 1) % nodes.length]
      const p = [a[0], a[2], b[1], b[0]].map(xy)
      let prev = p[0]
      for (let k = 1; k <= 48; k++) {
        const t = k / 48,
          r = 1 - t
        const v = [0, 1].map(
          (j) =>
            p[0][j] * r * r * r + 3 * p[1][j] * r * r * t + 3 * p[2][j] * r * t * t + p[3][j] * t * t * t,
        )
        const dx = v[0] - prev[0],
          dy = v[1] - prev[1]
        const u = clamp(
          ((at[0] - prev[0]) * dx + (at[1] - prev[1]) * dy) / Math.max(0.0001, dx * dx + dy * dy),
          0,
          1,
        )
        const l = distance(at, [prev[0] + dx * u, prev[1] + dy * u])
        if (l < best) {
          chosen = { node: i, split: (k - 1 + u) / 48 }
          best = l
        }
        prev = v
      }
    }
    return chosen
  }
  let spaceDown = false,
    lastBrush = 0
  can.onpointerdown = (e) => {
    if (locked() || drag || !meta) return
    const a = pos(e),
      q = uv(a)
    can.focus()
    error = ''
    if (spaceDown || e.button !== 0) drag = { pan, start: a }
    else if (placing) {
      if (!inside(q)) return
      placing = false
      return run('track', { to: q })
    } else if (reference || (e.altKey && (stroke(tool) || stroke(editing()?.mode))))
      return useSource(q, !!reference)
    else if (subject && tool === 'select' && e.ctrlKey && inside(q)) {
      selected = -1
      ctrl = true
      return update('apply', { action: 'trace', to: q })
    } else if (tool === 'pen') {
      if (drawing.length > 2 && distance(a, xy(drawing[0][0])) < 10) return closePath()
      if (!inside(q)) return
      drawing.push([q, q, q])
      drag = { pen: q }
      tip()
    } else if (stroke(tool)) {
      if (!sample) return tip('按住 Alt 单击取样，或在右侧指定取样帧')
      if (!inside(q)) return
      drag = { stroke: [q] }
      lastBrush = performance.now()
    } else {
      const h = hit(a)
      if (h) {
        selected = h.node
        drag = { ...h, start: a, action: e.shiftKey || stroke(current().mode) ? 'shift' : 'move' }
      } else {
        selected = -1
        drag = { pan, start: a }
      }
      render()
    }
    can.setPointerCapture(e.pointerId)
    draw()
  }
  can.oncontextmenu = (e) => e.preventDefault()
  can.onpointermove = (e) => {
    if (!meta) return
    const a = pos(e),
      q = uv(a)
    pointer = a
    if (!drag) {
      can.style.cursor = spaceDown
        ? 'grab'
        : tool !== 'select' || reference
          ? 'crosshair'
          : hit(a)
            ? 'move'
            : 'default'
      if (stroke(tool)) draw()
      return
    }
    if (drag.pan) pan = [0, 1].map((j) => drag.pan[j] + a[j] - drag.start[j])
    if (drag.pen) drawing[drawing.length - 1] = [drag.pen, drag.pen.map((v, i) => 2 * v - q[i]), q]
    if (drag.stroke) {
      if (
        drag.stroke.length < 8192 &&
        distance(a, xy(drag.stroke.at(-1))) > Math.min(3, Math.max(0.7, diameter * zoom * 0.09))
      )
        drag.stroke.push(q)
      if (performance.now() - lastBrush > 32 && (drag.sent || 0) < drag.stroke.length) {
        lastBrush = performance.now()
        update('preview', brushCmd([]), { pen: drag })
      }
    }
    if (drag.action && (drag.cmd || distance(a, drag.start) > 1)) {
      drag.cmd = {
        action: drag.action,
        node: drag.node,
        part: drag.part,
        mark,
        to: q,
        reach: reach(),
        smooth: !e.altKey,
        snap: snap && !stroke(current().mode) ? 6 : 0,
      }
      update('preview', drag.cmd)
    }
    draw()
  }
  can.onpointerup = (e) => {
    if (!drag) return
    const d = drag
    drag = null
    if (d.stroke) update('apply', brushCmd(d.stroke))
    else if (d.cmd) update('apply', d.cmd)
    else render()
  }
  can.onpointercancel = () => {
    drag = null
    update()
  }
  can.onpointerleave = () => {
    pointer = null
    draw()
  }
  can.ondblclick = (e) => {
    if (tool !== 'select' || reference) return
    const point = pos(e)
    if (hit(point)) return
    const seg = editing() && !stroke(current().mode) && segment(point)
    if (seg) {
      selected = seg.node + 1
      run('insert', seg)
    } else fit()
  }
  can.onwheel = (e) => {
    e.preventDefault()
    const a = pos(e),
      q = uv(a)
    zoom = clamp(zoom * Math.exp(-0.0016 * e.deltaY), 0.015, 48)
    const dest = xy(q)
    pan = pan.map((v, i) => v + a[i] - dest[i])
    draw()
  }
  root.onclick = (e) => {
    const b = e.target.closest('button')
    if (!b || !meta) return
    if (b.id === 'tpCancel') return rpc('cancel')
    if (placing) {
      placing = false
      return render()
    }
    if (locked() || drag) return
    const d = b.dataset
    if (b.id === 'tpFocus') return focusArea()
    if (b.id === 'tpFit') return fit()
    if (reference) return cancelRef()
    if (d.tool) return select(d.tool)
    if (d.press)
      return run(
        d.press,
        ['smooth', 'corner', 'delete', 'dropKey'].includes(d.press)
          ? { node: selected >= 0 ? selected : undefined, reach: reach() }
          : {},
      )
    if (d.id) {
      if (drawing.length) return tip('请先闭合路径')
      tool = 'select'
      selected = -1
      ctrl = true
      return update('frame', null, { mark: d.id })
    }
    if (d.show) return run('set', { mark: d.show, hidden: !meta.marks.find((q) => q.id === d.show).hidden })
    if (d.go) return seekTo(+d.go)
    switch (b.id) {
      case 'tpLine':
        ctrl = !ctrl
        return render()
      case 'tpTrace':
        if (drawing.length) return tip('请先闭合路径')
        tool = 'select'
        selected = -1
        return update('apply', { action: 'trace' })
      case 'tpClose':
        return closePath()
      case 'tpDrop':
        drawing = []
        return render()
      case 'tpOnce':
        return timing(frame, frame)
      case 'tpAll':
        return timing(c.start, end(c) - 1)
      case 'tpLive':
        if (editing()) return put({ live: true })
        if (sample) sample = { donor: sample.donor, live: true }
        return render()
      case 'tpPick':
        return update('sample', null, { at, layer: refLayer })
      case 'tpPin':
        placing = true
        ctrl = true
        return render()
      case 'tpTrack':
        return run(
          'track',
          current()?.follow !== 'flow' && current()?.end - current()?.start === 1
            ? { start: c.start, end: end(c) }
            : {},
        )
      case 'tpEdge':
        return run('snap', { snap: 7, reach: reach() })
      case 'tpPrev':
        return seekTo(frame - 1)
      case 'tpNext':
        return seekTo(frame + 1)
      case 'tpUndo':
        if (drawing.length) {
          drawing.pop()
          return render()
        }
        return update('undo')
      case 'tpRedo':
        return update('redo')
    }
  }
  function setting(b) {
    const key = { tpSize: 'diameter', tpOpacity: 'opacity', tpHard: 'hardness', tpFeather: 'feather' }[b.id]
    const pc = ['opacity', 'hardness'].includes(key)
    const value = +b.value / (pc ? 100 : 1)
    if (key) b.nextElementSibling.textContent = b.value + (pc ? '%' : ' px')
    return key ? { [key]: value } : null
  }
  root.oninput = (e) => {
    const b = e.target
    if (b === slider) return seekTo(+b.value)
    if (b.type === 'range') {
      const prop = setting(b)
      if (editing()) update('preview', { action: 'set', mark, ...prop })
    }
  }
  root.onchange = (e) => {
    const b = e.target,
      x = b.value
    if (b === slider) return
    switch (b.id) {
      case 'tpBg':
        return draw()
      case 'tpIn':
      case 'tpOut':
        return timing(+$('#tpIn').value, +$('#tpOut').value)
      case 'tpFollow':
        if (editing())
          return put(
            x === 'flow' && current().end - current().start === 1
              ? { follow: x, start: c.start, end: end(c) }
              : { follow: x },
          )
        follow = x
        return
      case 'tpSnap':
        snap = b.checked
        return
      case 'tpAlpha':
        return put({ isolate: b.checked })
      case 'tpGuard':
        if (editing()) return put({ guard: x })
        guard = x
        return
      case 'tpLayer':
        refLayer = x
        at = refLayer ? clip(x).start : frame
        $('#tpSourceTime').value = at
        return
      case 'tpSourceTime':
        at = Math.round(+x)
        return
      case 'tpMode':
        if (editing()) return put({ mode: x })
        if (stroke(tool)) return select(x)
        mode = x
        return
      case 'tpInvert':
        if (editing()) return put({ invert: b.checked })
        invert = b.checked
        return
    }
    const s = setting(b)
    if (!s) return
    if (editing()) return put(s)
    diameter = s.diameter ?? diameter
    opacity = s.opacity ?? opacity
    hardness = s.hardness ?? hardness
    feather = s.feather ?? feather
    draw()
  }
  const key = (e) => {
    if (closed || !dlg.open || e.target.matches('input[type=number],select')) return
    const k = e.key.toLowerCase()
    if (e.type === 'keyup') {
      if (k === 'q') {
        hold = false
        draw()
      }
      if (k === ' ') spaceDown = false
      return
    }
    let action = e.ctrlKey
      ? { z: e.shiftKey ? 'tpRedo' : 'tpUndo', y: 'tpRedo' }[k]
      : {
          f: 'tpFocus',
          g: 'tpLine',
          arrowleft: 'tpPrev',
          arrowright: 'tpNext',
          backspace: drawing.length ? 'tpUndo' : 'delete',
          delete: 'delete',
          enter: 'tpClose',
        }[k]
    const next = { p: 'pen', v: 'select', c: 'clone', h: 'heal' }[k]
    if (!action && !next && !['q', ' ', '[', ']', 'escape'].includes(k)) return
    if (k === 'escape' && !placing && !reference && !drawing.length && !drag && !busyNow) return
    e.preventDefault()
    e.stopPropagation()
    if (k === 'q') {
      hold = true
      return draw()
    }
    if (k === ' ') return (spaceDown = true)
    if (k === 'escape') {
      if (busyNow) return rpc('cancel')
      if (placing) {
        placing = false
        return render()
      }
      if (reference) return cancelRef()
      if (drag) {
        drag = null
        return update()
      }
      drawing = []
      return render()
    }
    if (drag || locked()) return
    if (next && !e.ctrlKey) return select(next)
    if (action === 'delete') return props.querySelector('[data-press=delete]')?.click()
    if (action) return $('#' + action)?.click()
    if ((k === '[' || k === ']') && $('#tpSize')) {
      const b = $('#tpSize')
      b.value = Math.round(+b.value * (k === '[' ? 0.8 : 1.24))
      b.dispatchEvent(new Event('change', { bubbles: true }))
    }
  }
  const resize = new ResizeObserver(() => {
    can.width = stage.clientWidth
    can.height = stage.clientHeight
    if (meta) fit()
  })
  resize.observe(stage)
  dlg.addEventListener('keydown', key, true)
  dlg.addEventListener('keyup', key, true)
  const close = dlg.onclick
  dlg.oncancel = (e) => {
    e.preventDefault()
    if (!busyNow) closeModal()
  }
  dlg.onclick = async (e) => {
    const btn = e.target.closest('[data-end]')
    if (!btn || busyNow) return
    if (!btn.dataset.end) return close(e)
    if (processing || drag || !meta) return
    try {
      const res = await jobRun(() => rpc('touchFinish', { base, id, t: frame, layer: btn === extract }))
      closeModal('applied')
      accept(res)
      seek(frame)
    } catch (e) {
      tip(e.message)
    }
  }
  apply.disabled = true
  if (extract) extract.disabled = true
  can.focus()
  update('open')
  const done = await dialog
  closed = true
  dlg.removeEventListener('keydown', key, true)
  dlg.removeEventListener('keyup', key, true)
  resize.disconnect()
  if (done !== 'applied') rpc('endTouch').catch(() => {})
}
