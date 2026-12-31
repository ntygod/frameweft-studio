// Source-space selection and refinement. Prompt positions and source-space masks are independent
// of preview zoom, timeline scale and transforms of the displayed instance.
// At most two leases: e.g. a source and its reframed result. A competing
// player or retouch request can still use the regular compressed fallback.
async function previewBitmap(op, params, edge = 1280) {
  const lease = claimFrame(false, Math.min(edge * edge * 4, sharedFrame?.byteLength || 0)) || claimFrame(true)
  const imageOffset = lease?.offset ?? 0
  try {
    const data = await rpc(op, lease ? { ...params, imageOffset, imageBytes: lease.limit } : params, true)
    if (lease && data.byteLength === 8) {
      const [w,h] = new Uint32Array(data)
      const pixels = new Uint8ClampedArray(sharedFrame, imageOffset, w * h * 4)
      return await createImageBitmap(new ImageData(pixels, w, h))
    }
    return createImageBitmap(new Blob([data], {type:'image/jpeg'}))
  } finally {
    lease?.()
  }
}
function frameSource(c, t) {
  return previewBitmap('source', { id: c.id, t })
}
function normAt(canvas, e) {
  const a = canvas.getBoundingClientRect()
  return [clamp((e.clientX - a.left) / a.width, 0, 1), clamp((e.clientY - a.top) / a.height, 0, 1)]
}
function alphaTile(matte) {
  const mask = document.createElement('canvas')
  mask.width = matte.w
  mask.height = matte.h
  const g = mask.getContext('2d')
  g.fillStyle = '#78e5c2'
  for (const [y, l, r] of matte.runs) g.fillRect(l, y, r - l, 1)
  return mask
}
// Geometry and graphic separation are available without a segmentation model.
function boxMode(c) {
  stop()
  mode = 'cutout'
  original = false
  tools()
  inspector()
  refresh()
  toast(
    c.kind === 'video'
      ? '在画面上拖框选图形，可复制、移除或分离到新层。'
      : '拖框复制图像区域，在右侧调整轮廓。',
  )
}
async function cutBox(c, t, rect, evidence='manual', gesture=beginGesture('graphic')) {
  mode = 'select'
  tools()
  const copy = () => edit({ op: 'cutout', id: c.id, t, rect })
  if (c.kind !== 'video' || rect[2] * rect[3] >= 0.26) return copy()
  const revision = p.revision
  const step = await modal(
    '框选图形',
    '<label>分离轮廓<select id="graphicShape">' +
      option(
        [
          ['auto', '自动贴合 · 实色标记'],
          ['rect', '矩形 · 保留完整边框'],
          ['ellipse', '椭圆'],
        ],
        'auto',
      ) +
      '</select></label>' +
      note('分离或移除会在当前镜头内沿连续原片帧寻找相同图形，作用于播放头所在的这一次。底图优先取自原片，其余区域用纹理补绘。') +
      '<button data-end="unmix" class="markChoice"><span>'+icon('cutout')+'提取透明图形</span>'+
      '<small>适合位置固定、横跨不同背景的多色标记。需要能看到它出现前和消失后的画面。</small></button>',
    [
      ['copy', '仅复制矩形', 'alt'],
      ['remove', '预览移除', 'alt'],
      ['lift', '预览分离', 'primary'],
    ],
  )
  handles()
  if (!step) return
  if (revision !== p.revision) return toast('工程已变化，请重新框选')
  if (step === 'copy') return copy()
  if (step === 'unmix') return separateMark(c, t, rect, gesture)
  const shape = $('#graphicShape').value
  try {
    const remove=step==='remove'
    const selection={sourceId:c.id,frame:t,rect,evidence,goal:{kind:'graphic',remove}}
    markGesture(gesture,'requested')
    const result = await busy('定位图形与还原底图', () =>
      rpc('graphic', { id: c.id, base: revision, t, rect, shape, remove, preview:true, selection }),
    )
    if(!result)return
    const [start,end]=result.range, label=remove?'移除并补底':'分离图形'
    const answer=await trialReview(label+' · 当前镜头',revision,[],[
      {at:t,start,end,label}, {at:start,start,end:start+1,label:'首帧'},
      {at:end-1,start:end-1,end,label:'末帧'}
    ],true,result,gesture)
    if(answer==='back')return cutBox(c,t,rect,evidence,gesture)
  } catch (e) {
    if (
      revision === p.revision &&
      (await ask('未能稳定分离', e.message + '。可保留原画面，复制此区域后手动调整。', '仅复制矩形'))
    )
      return copy()
    handles()
  }
}
async function subjectDialog(pin = false, reselect = false, seed = null) {
  await chain
  const c = pin || reselect ? current() : target(),
    t = T
  if (!c || !active(c)) return toast('请选择播放头所在的视频或图片')
  const base = p.revision
  const canFollow = !pin && !reselect && c.kind === 'video'
  const engines = pin ? {} : await rpc('maskEngines')
  const fixedMask = pin && c.matte ? (await rpc('maskAt',{id:c.id,t,baseOnly:true})).matte : null
  const hasVideo = (canFollow || reselect) && engines.vos
  const im = await frameSource(c, t)
  const [w, h] = [im.width, im.height]
  let video = false,
    adaptive = !pin
  const methods = [['adaptive', '自适应轮廓 · 本机']]
  if (hasVideo) methods.push(['video', '扩展 · 视频记忆'])
  if (engines.segment) methods.push(['quick', '扩展 · 快速选取'])
  const actions = [
    ['copy', '复制主体 · 保留原片'],
    ['lift', '切出主体 · 原位补底'],
    ['remove', '移除主体 · 只留底图'],
  ]
  const pendingDialog = modal(
    pin ? '校正取样位置' : reselect ? '在原片上重选主体' : '抠像与分层',
    `
 <div class="mask-layout">
 <div class="mask-stage"><canvas id="maskCanvas" width="${w}" height="${h}"></canvas></div>
 <div class="mask-tools subject-options">
 <div class="between"><b>${pin ? '校正帧' : reselect ? '新参考帧' : '选取主体'}</b><small class="mint">${tc(t, false)}</small></div>
 ${
   pin
     ? `<small>在原片中拖动蒙版或点选新的中心。保存后会记住这一帧的位置。</small>
 <div class="row"><button id="pinReset" class="alt">还原位置</button></div>
 <small>固定轮廓仅沿画面平移。校正后可重新执行双向跟踪。</small>`
     : `
 ${methods.length > 1 ? '<select aria-label="分割方式" id="maskMethod">' + option(methods, 'adaptive') + '</select>' : ''}
 <small id="maskGuide"></small>
 <div class="row"><button id="positive" class="on">＋ 补选</button><button id="negative" class="alt">－ 排除</button></div>
 <div class="row"><button class="alt" id="lastPoint">上一步</button><button class="alt" id="clearPoint">清空</button></div>
 <div id="maskChoices" class="row"></div>
 <label id="showAlpha"><input type="checkbox" id="maskAlpha"> 查看透明背景</label>
 <div class="mask-message" id="maskMessage">等待选择主体</div>
 ${
   canFollow
     ? `<div id="maskTrack">
 <select id="splitMode" aria-label="分层方式">${option(actions, 'copy')}</select>
 <select id="splitRange" aria-label="跟踪范围">${option(
   [
     ['shot', '当前镜头 · 前后各 8 秒内'],
     ['whole', '整个片段 · ' + c.len + ' 帧'],
   ],
   'shot',
 )}</select>
 <label id="splitLight" hidden><input type="checkbox" id="splitShadow"> 同时提取柔和投影</label>
 </div>`
     : ''
 }
 <div class="mask-more"><button id="simpleCrop" class="alt wide">矩形、椭圆或绿幕抠像</button></div>`
 }
 </div></div>`,
    [
      ['', '取消'],
      [
        'commit',
        pin ? '保存校正帧' : reselect ? '保存参考帧' : canFollow ? '仅建固定轮廓' : '创建独立图层',
        canFollow ? 'pill' : 'primary',
      ],
      ...(canFollow ? [['moving', '复制并跟踪', 'primary']] : []),
    ],
    true,
  )
  const canvas = $('#maskCanvas'),
    g = canvas.getContext('2d')
  const button = dlg.querySelector('[data-end="commit"]')
  const anchor = keyAt(c, 'motion')
  const overlays = new WeakMap(),
    history = []
  let stroke = []
  let rect = [...anchor],
    items = [],
    chosen = 0,
    points = [],
    sign = 1,
    waiting = false,
    closing = false,
    ghost = null
  const box = (r, color) => {
    g.strokeStyle = color
    g.lineWidth = Math.max(2, w / 440)
    g.strokeRect(r[0] * w, r[1] * h, r[2] * w, r[3] * h)
  }
  function paint() {
    g.clearRect(0, 0, w, h)
    const candidate = pin ? { rect, matte: fixedMask } : items[chosen]
    const alpha = !pin && candidate && $('#maskAlpha').checked
    if (!alpha) g.drawImage(im, 0, 0)
    if (candidate) {
      const r = candidate.rect
      if (candidate.matte) {
        if (!overlays.has(candidate.matte)) overlays.set(candidate.matte, alphaTile(candidate.matte))
        const mask = overlays.get(candidate.matte)
        g.globalAlpha = alpha ? 1 : 0.52
        g.drawImage(mask, r[0] * w, r[1] * h, r[2] * w, r[3] * h)
        g.globalAlpha = 1
        if (alpha) {
          g.globalCompositeOperation = 'source-in'
          g.drawImage(im, 0, 0)
          g.globalCompositeOperation = 'source-over'
        }
      }
      if (pin) box(r, '#ffce72')
    }
    if (ghost) box(ghost, '#77ebce')
    if (stroke.length) {
      g.strokeStyle = stroke[0][2] ? '#40dcaa' : '#fd735f'
      g.lineWidth = Math.max(w, h) / 140
      g.lineJoin = g.lineCap = 'round'
      g.beginPath()
      stroke.forEach(([x, y]) => g.lineTo(x * w, y * h))
      g.stroke()
    }
    if (!alpha && !adaptive)
      for (const [x, y, k] of points) {
        if (k >= 2) continue
        g.beginPath()
        g.arc(x * w, y * h, Math.max(w, h) / 126, 0, Math.PI * 2)
        g.fillStyle = k ? '#35d8a3' : '#ff6659'
        g.fill()
        g.strokeStyle = 'white'
        g.lineWidth = Math.max(w, h) / 420
        g.stroke()
      }
  }
  function pick(i) {
    chosen = i
    const item = items[chosen]
    $('#maskGuide').textContent = adaptive
      ? points.length
        ? '涂抹补选或排除，按住 Shift 临时切换。清空后可重新框选。'
        : '拖框包住主体，或点一下主体内部。随后涂抹修正。'
      : '点击或拖框选主体。按住 Shift 点击可排除背景。'
    if (canFollow) {
      $('#maskTrack').hidden = !adaptive
      const task = $('#splitMode').value
      $('#splitLight').hidden = task === 'copy'
      button.hidden = adaptive && task !== 'copy'
      dlg.querySelector('[data-end=moving]').textContent = adaptive
        ? { copy: '复制并跟踪', lift: '切出并补底', remove: '移除并补底' }[task]
        : video
          ? '逐帧分离'
          : '创建并跟踪'
    }
    $('#maskChoices').innerHTML = (video || items.length <= 1 ? [] : items)
      .map(
        (_, n) =>
          '<button data-choice="' +
          n +
          '" class="small ' +
          (n === i ? 'on' : 'alt') +
          '">轮廓 ' +
          (n + 1) +
          '</button>',
      )
      .join('')
    $('#maskMessage').textContent = item
      ? (!adaptive && item.engine ? (item.engine === 'CPU' ? 'CPU · ' : 'GPU · ') : '') +
        '覆盖画面 ' +
        (item.area * 100).toFixed(1) +
        '%' +
        (item.score < 0.7 ? ' · 请核对边缘' : '')
      : '等待选择主体'
    button.disabled = !item
    if (canFollow) dlg.querySelector('[data-end=moving]').disabled = !item
    $('#maskAlpha').disabled = !item
    paint()
  }
  async function infer() {
    if (!points.length) {
      items = []
      return pick(0)
    }
    button.disabled = true
    if (canFollow) dlg.querySelector('[data-end=moving]').disabled = true
    waiting = job = true
    for (const b of dlg.querySelectorAll('.mask-tools button, #maskMethod')) b.disabled = true
    $('#maskMessage').textContent = '正在本机分割…'
    try {
      const result = await rpc('segment', { id: c.id, t, points, video, adaptive })
      if (closing) return
      items = result
      pick(0)
    } catch (e) {
      if (!closing) {
        items = []
        pick(0)
        $('#maskMessage').textContent = e.message
      }
    } finally {
      waiting = job = false
      if (!closing)
        for (const b of dlg.querySelectorAll('.mask-tools button, #maskMethod')) b.disabled = false
    }
  }
  if (!pin) {
    if (canFollow)
      $('#splitMode').onchange = () => {
        if (!waiting) pick(chosen)
      }
    if ($('#maskMethod'))
      $('#maskMethod').onchange = (e) => {
        video = e.target.value === 'video'
        adaptive = e.target.value === 'adaptive'
        if (!adaptive && points.length > (video ? 32 : 6))
          points = points.slice(0, points[0][2] === 2 ? 2 : 1)
        history.length = 0
        infer()
      }
    pick(0)
    const choose = (v) => {
      sign = v
      $('#positive').className = sign ? 'on' : 'alt'
      $('#negative').className = sign ? 'alt' : 'on'
    }
    $('#positive').onclick = () => choose(1)
    $('#negative').onclick = () => choose(0)
    $('#maskAlpha').onchange = paint
    $('#maskChoices').onclick = (e) => {
      if (e.target.dataset.choice != null) pick(+e.target.dataset.choice)
    }
    if (reselect)
      $('.mask-more').innerHTML = c.rig?.adaptive
        ? updateRange('adjacent')
        : '<small>此帧将成为新的跟踪起点。保存后可选择重算范围。</small>'
    else $('#simpleCrop').onclick = () => closeModal('basic')
    $('#clearPoint').onclick = () => {
      history.length = 0
      points = []
      choose(1)
      infer()
    }
    $('#lastPoint').onclick = () => {
      points = history.pop() || []
      infer()
    }
  } else
    $('#pinReset').onclick = () => {
      rect = [...anchor]
      paint()
    }
  canvas.onpointerdown = (e) => {
    if (e.button !== 0 || waiting) return
    const [x, y] = normAt(canvas, e)
    const start = [...rect]
    const brush = adaptive && points.length > 0
    if (brush) stroke = [[x, y, e.shiftKey ? 1 - sign : sign]]
    const move = (ev, finish = false) => {
      const [u, v] = normAt(canvas, ev)
      const far = Math.hypot(ev.clientX - e.clientX, ev.clientY - e.clientY) > 5
      if (pin) {
        rect = [
          clamp(far ? start[0] + u - x : u - start[2] / 2, 0, 1 - start[2]),
          clamp(far ? start[1] + v - y : v - start[3] / 2, 0, 1 - start[3]),
          start[2],
          start[3],
        ]
        paint()
        return
      }
      if (brush) {
        const [a, b, s] = stroke.at(-1)
        const n = Math.ceil(Math.hypot((u - a) * w, (v - b) * h) / Math.max(1.5, Math.min(w, h) * 0.004))
        for (let i = 1; i <= n && stroke.length <= 512; i++)
          stroke.push([a + ((u - a) * i) / n, b + ((v - b) * i) / n, s])
        if (!finish) return paint()
        if (points.length + stroke.length > 512) {
          stroke = []
          $('#maskMessage').textContent = '笔画已达上限，请撤回或创建后精修。'
          return paint()
        }
        history.push(points)
        points = points.concat(stroke)
        stroke = []
        infer()
        return
      }
      ghost = far ? [Math.min(x, u), Math.min(y, v), Math.abs(u - x), Math.abs(v - y)] : null
      if (!finish) {
        paint()
        return
      }
      if (ghost && ghost[2] > 0.005 && ghost[3] > 0.005) {
        history.push(points)
        points = [
          [ghost[0], ghost[1], 2],
          [ghost[0] + ghost[2], ghost[1] + ghost[3], 3],
        ]
      } else if (points.length >= (video ? 32 : 6)) {
        $('#maskMessage').textContent = '已达提示点上限，请撤回或清空'
        ghost = null
        paint()
        return
      } else {
        history.push(points)
        points = points.concat([[x, y, e.shiftKey ? 1 - sign : sign]])
      }
      ghost = null
      infer()
    }
    drag(
      e,
      (m) => move(m),
      (m) => move(m, true),
    )
  }
  paint()
  if(seed){points=seed;infer()}
  const decision = await pendingDialog
  closing = true
  im.close()
  if (waiting) {
    await rpc('cancel')
    return
  }
  if (decision === 'basic') return boxMode(c)
  if (decision !== 'commit' && decision !== 'moving') return
  mode = 'select'
  original = false
  if (pin) return edit({ op: 'region', id: c.id, t, rect, pin: true })
  const m = items[chosen]
  if (!m || base !== p.revision) return toast('工程已变化，请重新选择主体')
  if (reselect) return reviseSubject(c, t, m, base)
  if (decision === 'moving' && adaptive) {
    const task = $('#splitMode').value
    const range = $('#splitRange').value === 'whole' ? { start: c.start, end: c.start + c.len } : {}
    const shade =
      task !== 'copy' && $('#splitShadow').checked
        ? Math.min(240, Math.round(Math.max(m.rect[2] * w, m.rect[3] * h) * 0.56))
        : 0
    const options = { id: c.id, t, base, seed: m, mode: task, shade, ...range }
    const status = { copy: '双向跟踪与修边', lift: '分离主体与重建底图', remove: '移除主体与重建底图' }
    return accept(await busy(status[task], () => rpc('subject', options)))
  }
  if (decision === 'moving') {
    const s = await busy('创建运动主体', () =>
      rpc('follow', { create: true, video, id: c.id, t, rect: m.rect, matte: m.matte }),
    )
    return accept(s)
  }
  await edit({ op: 'cutout', id: c.id, t, rect: m.rect, matte: m.matte, mask: 'subject' })
  toast('已新建主体层 · 可移位、调色或跟踪运动。原片保留在下层。', 4800)
}

function updateRange(value) {
  return (
    '<label>更新范围</label><select id="paintScope" aria-label="更新范围">' +
    option(
      [
        ['nearby', '附近帧 · 前后约 1 秒'],
        ['adjacent', '直到相邻参考帧或片段边界'],
        ['frame', '仅当前帧'],
      ],
      value,
    ) +
    '</select>'
  )
}
async function reviseSubject(c, t, seed, base) {
  if (base !== p.revision) return toast('工程已变化，请重新检查当前画面')
  const scope = $('#paintScope')?.value
  if (!scope) return saveAnchor(c, t, seed)
  return accept(await busy('传播轮廓修正', () => rpc('roto', { id: c.id, t, seed, scope, base })))
}

async function paintSubject() {
  await chain
  const revision = p.revision
  const c = current(),
    t = T
  if (!c?.matte || !active(c)) return toast('请把播放头放在主体图层上')
  if (c.rig?.adaptive && motionIndex(c).hits.has(tmFrame(c, t))) return adaptivePaint(c, t, revision)
  const sample = await rpc('maskAt', { id: c.id, t, baseOnly:!c.rig })
  const frame = await frameSource(c, t)
  const [x, y, w, h] = sample.rect
  const tile = alphaTile(sample.matte),
    a = tile.getContext('2d', { willReadFrequently: true })
  const W = tile.width,
    H = tile.height
  const result = modal(
    c.rig ? '精修第 ' + t + ' 帧轮廓' : '精修主体轮廓',
    `<div class="mask-layout">
    <div class="mask-stage"><canvas id="paintCanvas" width="${W}" height="${H}"></canvas></div>
    <div class="mask-tools">
    <b>蒙版画笔</b><small>在取样区域内涂抹，${c.rig ? '修正会保留在参考帧。' : '调整所有帧共用的轮廓。'}按住 Shift 临时切换画笔。</small>
    <div class="row"><button class="on" id="eraseMatte">擦除</button><button class="alt" id="addMatte">恢复</button></div>
    <div class="between"><small>直径</small><small id="brushValue"></small></div>
    <input type="range" min="1" max="${Math.max(12, Math.floor(Math.min(W, H) / 2))}" value="${Math.max(3, Math.round(Math.min(W, H) * 0.09))}" id="brushSize">
    <label><input id="paintAlpha" type="checkbox" checked> 查看透明背景</label>
    <div class="row"><button id="paintUndo" disabled class="alt">撤回一笔</button><button class="alt" id="paintReset">全部还原</button></div>
    <small id="paintInfo"></small>
    ${c.rig?.adaptive ? updateRange('nearby') : ''}</div>
    </div>`,
    [
      ['', '取消'],
      ['ok', c.rig ? '保存参考帧' : '应用轮廓', 'primary'],
    ],
    true,
  )
  const canvas = $('#paintCanvas'),
    g = canvas.getContext('2d'),
    size = $('#brushSize'),
    stack = []
  const resizeBrush = new ResizeObserver(([ent]) => {
    const b = ent.contentRect
    const ratio = Math.min(b.width / W, b.height / H)
    canvas.style.width = ratio * W + 'px'
    canvas.style.height = ratio * H + 'px'
  })
  resizeBrush.observe(canvas.parentNode)
  let add = false,
    mask
  const base = a.getImageData(0, 0, W, H)
  const save = () => {
    stack.push(a.getImageData(0, 0, W, H))
    if (stack.length > 14) stack.shift()
  }
  function draw(pos) {
    g.clearRect(0, 0, W, H)
    g.drawImage(frame, x * frame.width, y * frame.height, w * frame.width, h * frame.height, 0, 0, W, H)
    if ($('#paintAlpha').checked) g.globalCompositeOperation = 'destination-in'
    else g.globalAlpha = 0.52
    g.drawImage(tile, 0, 0)
    g.globalAlpha = 1
    g.globalCompositeOperation = 'source-over'
    if (pos) {
      g.beginPath()
      g.arc(...pos, +size.value / 2, 0, 2 * Math.PI)
      g.strokeStyle = '#000b'
      g.lineWidth = 1.7
      g.stroke()
      g.strokeStyle = add ? '#7affcf' : '#fff'
      g.lineWidth = 0.8
      g.stroke()
    }
    $('#brushValue').textContent = size.value + ' px'
    $('#paintUndo').disabled = !stack.length
  }
  function sync() {
    const data = a.getImageData(0, 0, W, H).data
    const runs = []
    for (let row = 0; row < H; row++) {
      let x = 0
      while (x < W) {
        if (data[(row * W + x) * 4 + 3] < 128) {
          x++
          continue
        }
        const start = x
        while (x < W && data[(row * W + x) * 4 + 3] >= 128) x++
        runs.push([row, start, x])
      }
    }
    const paint = []
    if (c.rig)
      for (let y = 0; y < H; y++) {
        let l = 0
        const delta = (x) => {
          const i = (y * W + x) * 4 + 3
          return Number(data[i] >= 128) - Number(base.data[i] >= 128)
        }
        while (l < W) {
          const d = delta(l)
          if (!d) {
            l++
            continue
          }
          let r = l + 1
          while (r < W && delta(r) === d) r++
          paint.push([y, l, r, Number(d > 0)])
          l = r
        }
      }
    mask = { w: W, h: H, runs }
    sample.paint = paint
    const bad = !runs.length || runs.length > 65000
    dlg.querySelector('[data-end=ok]').disabled = bad
    $('#paintInfo').textContent = bad ? '蒙版为空或过于复杂，请调整画笔。' : '取样尺寸 ' + W + ' × ' + H
    draw()
  }
  function toggle(v) {
    add = v
    $('#eraseMatte').className = add ? 'alt' : 'on'
    $('#addMatte').className = add ? 'on' : 'alt'
  }
  $('#eraseMatte').onclick = () => toggle(false)
  $('#addMatte').onclick = () => toggle(true)
  $('#paintUndo').onclick = () => {
    if (stack.length) {
      a.putImageData(stack.pop(), 0, 0)
      sync()
    }
  }
  $('#paintReset').onclick = () => {
    save()
    a.putImageData(base, 0, 0)
    sync()
  }
  $('#paintAlpha').onchange = () => draw()
  size.oninput = () => draw()
  const mouse = (e) => {
    const [u, v] = normAt(canvas, e)
    return [u * W, v * H]
  }
  canvas.onpointermove = (e) => {
    if (!dragging) draw(mouse(e))
  }
  canvas.onpointerleave = () => draw()
  canvas.onpointerdown = (e) => {
    if (e.button !== 0) return
    save()
    let last = mouse(e)
    function stroke(evt) {
      const pt = mouse(evt)
      a.globalCompositeOperation = add !== evt.shiftKey ? 'source-over' : 'destination-out'
      a.lineCap = 'round'
      a.strokeStyle = '#78e5c2'
      a.lineWidth = +size.value
      a.beginPath()
      a.moveTo(...last)
      a.lineTo(pt[0] + 0.001, pt[1])
      a.stroke()
      last = pt
      draw(pt)
    }
    stroke(e)
    drag(e, stroke, sync)
  }
  sync()
  const applied = await result
  resizeBrush.disconnect()
  frame.close()
  if (applied) {
    if (c.rig) return reviseSubject(c, t, { matte: mask, rect: sample.rect, paint: sample.paint }, revision)
    await set({ matte: mask })
  }
}

// Zoom in source pixels so a one-pixel filament remains paintable even
// outside the initial selection. The preview draws provisional gestures;
// the native compositor rasterizes the saved strokes against the source.
async function adaptivePaint(c, t, base) {
  const data = await rpc('maskSurface', { id: c.id, t }, true)
  const [W, H, x, y, w, h] = new Uint32Array(data, 0, 6)
  const layer = () => {
    const el = document.createElement('canvas')
    el.width = W
    el.height = H
    return el.getContext('2d')
  }
  const original = layer(),
    initial = layer(),
    mask = layer()
  const pixels = new Uint8ClampedArray(data, 24)
  const matte = new ImageData(w, h)
  for (let i = 0; i < H; i++) {
    for (let j = 0; j < W; j++) {
      const p = 4 * (W * i + j)
      if (j >= x && j < x + w && i >= y && i < y + h) {
        const a = 4 * (w * (i - y) + j - x)
        matte.data[a] = 104
        matte.data[a + 1] = 228
        matte.data[a + 2] = 189
        matte.data[a + 3] = pixels[p + 3]
      }
      pixels[p + 3] = 255
    }
  }
  original.putImageData(new ImageData(pixels, W, H), 0, 0)
  initial.putImageData(matte, x, y)
  const applied = modal(
    '精修主体 · 第 ' + t + ' 帧',
    `
    <div class="mask-layout ink-editor">
    <div class="ink-left">
      <div class="mask-stage"><canvas id="paintCanvas" width="${W}" height="${H}"></canvas><i id="inkCursor" hidden></i></div>
      <div class="row ink-view">
        <button id="inkFit" class="small alt">全图</button><button id="inkRegion" class="small alt">主体</button>
        <button id="inkLess" class="small pill" title="缩小">−</button>
        <small id="inkRate"></small>
        <button id="inkMore" class="small pill" title="放大">＋</button>
        ${space}<small>滚轮缩放 · 空格拖动画面</small>
      </div>
    </div>
    <div class="mask-tools">
      <div class="between"><b>修边画笔</b><small class="mint">${W} × ${H}</small></div>
      <div class="row"><button id="addMatte" class="on">＋ 保留</button><button id="eraseMatte" class="alt">－ 排除</button></div>
      <small>可在原片任意位置补画。按住 Shift 临时切换，方括号键调节大小。</small>
      <div class="between"><label for="brushSize">直径</label><small id="brushValue"></small></div>
      <input type="range" min="1" max="140" value="${Math.min(48, Math.max(3, Math.round(Math.min(w, h) * 0.034)))}" id="brushSize">
      <div class="between"><label for="inkHard">硬度</label><small id="inkValue"></small></div>
      <input type="range" min="0" max="100" value="78" id="inkHard">
      <select id="inkBack" aria-label="预览背景">${option(
        [
          ['source', '原图 · 显示选区'],
          ['clear', '透明背景'],
          ['light', '浅色背景'],
          ['dark', '深色背景'],
          ['alpha', '黑白蒙版'],
        ],
        'source',
      )}</select>
      <div class="row"><button id="paintUndo" class="alt">撤回一笔</button><button id="paintReset" class="alt">全部还原</button></div>
      <div class="mask-more">${updateRange('nearby')}</div>
    </div></div>`,
    [
      ['', '取消'],
      ['ok', '保存参考帧', 'primary'],
    ],
    true,
  )
  const canvas = $('#paintCanvas'),
    g = canvas.getContext('2d'),
    stage = canvas.parentNode,
    cursor = $('#inkCursor')
  const size = $('#brushSize'),
    hard = $('#inkHard'),
    back = $('#inkBack'),
    stack = []
  const pointer = $('#inkRate')
  let add = true,
    hand = false,
    factor = 1,
    ox = 0,
    oy = 0,
    fit = true
  const applyView = () => {
    const [cw, ch] = [stage.clientWidth, stage.clientHeight]
    factor = clamp(factor, Math.min(cw / W, ch / H), Math.max(18, cw / W, ch / H))
    const limit = (a, u, v) => (u < v ? (v - u) / 2 : clamp(a, v - u, 0))
    ox = limit(ox, W * factor, cw)
    oy = limit(oy, H * factor, ch)
    canvas.style.transform = 'translate(' + ox + 'px,' + oy + 'px) scale(' + factor + ')'
    pointer.textContent = Math.round(100 * factor) + '%'
    cursor.style.width = cursor.style.height = Math.max(2, +size.value * factor) + 'px'
    canvas.style.imageRendering = factor > 3 ? 'pixelated' : 'auto'
  }
  function view(subject) {
    fit = subject
    const [cw, ch] = [stage.clientWidth, stage.clientHeight]
    factor = Math.min(cw / (fit ? w : W), ch / (fit ? h : H))
    ox = cw / 2 - (fit ? x + w / 2 : W / 2) * factor
    oy = ch / 2 - (fit ? y + h / 2 : H / 2) * factor
    applyView()
  }
  const zoom = (delta, u = stage.clientWidth / 2, v = stage.clientHeight / 2) => {
    if (dragging) return
    const next = clamp(factor * delta, Math.min(stage.clientWidth / W, stage.clientHeight / H), 18)
    ox = u + ((ox - u) * next) / factor
    oy = v + ((oy - v) * next) / factor
    factor = next
    applyView()
  }
  stage.onwheel = (e) => {
    e.preventDefault()
    const r = stage.getBoundingClientRect()
    zoom(Math.exp(clamp(-e.deltaY * 0.002, -0.7, 0.7)), e.clientX - r.left, e.clientY - r.top)
  }
  $('#inkFit').onclick = () => view(false)
  $('#inkRegion').onclick = () => view(true)
  $('#inkLess').onclick = () => zoom(1 / 1.5)
  $('#inkMore').onclick = () => zoom(1.5)
  const observer = new ResizeObserver(() => view(fit))
  observer.observe(stage)
  function toggle(v) {
    add = v
    $('#addMatte').className = add ? 'on' : 'alt'
    $('#eraseMatte').className = add ? 'alt' : 'on'
  }
  $('#addMatte').onclick = () => toggle(true)
  $('#eraseMatte').onclick = () => toggle(false)
  size.oninput = hard.oninput = () => {
    $('#brushValue').textContent = size.value + ' px'
    $('#inkValue').textContent = hard.value + '%'
    applyView()
  }
  function stroke(path) {
    const v = new Path2D(),
      [a, ...tail] = path.points
    v.moveTo(a[0] * W, a[1] * H)
    v.lineTo(a[0] * W + 0.005, a[1] * H)
    for (const q of tail) v.lineTo(q[0] * W, q[1] * H)
    mask.save()
    mask.globalCompositeOperation = path.keep ? 'source-over' : 'destination-out'
    mask.strokeStyle = '#68e4bd'
    mask.lineCap = mask.lineJoin = 'round'
    const feather = Math.max(1, path.diameter * (1 - path.hardness) * 0.5)
    const bands = Math.min(16, Math.ceil(feather))
    let previous = 0
    for (let i = 0; i < bands; i++) {
      const k = (i + 1) / bands
      const target = k * k * (3 - 2 * k)
      mask.globalAlpha = clamp((target - previous) / (1 - previous), 0, 1)
      previous = target
      mask.lineWidth = Math.max(0.4, path.diameter + 1 - (2 * feather * (i + 0.5)) / bands)
      mask.stroke(v)
    }
    mask.restore()
  }
  // A brush move should update a few pixels, even on a 4K source.
  // Clip destination-in too, otherwise it clears the rest of the layer.
  const bounds = new WeakMap()
  function area(path) {
    const d = path.diameter / 2 + 2
    let x = W,
      y = H,
      r = 0,
      b = 0
    for (const [u, v] of path.points) {
      x = Math.min(x, Math.floor(u * W - d))
      y = Math.min(y, Math.floor(v * H - d))
      r = Math.max(r, Math.ceil(u * W + d))
      b = Math.max(b, Math.ceil(v * H + d))
    }
    return [x, y, r - x, b - y]
  }
  const full = [0, 0, W, H]
  function clip(ctx, region) {
    ctx.save()
    ctx.beginPath()
    ctx.rect(...region)
    ctx.clip()
  }
  function preview(region = full) {
    clip(g, region)
    g.clearRect(...region)
    const mode = back.value
    if (mode === 'alpha') {
      g.fillStyle = '#fff'
      g.fillRect(0, 0, W, H)
    } else g.drawImage(original.canvas, 0, 0)
    g.save()
    if (mode === 'source') g.globalAlpha = 0.48
    else g.globalCompositeOperation = 'destination-in'
    g.drawImage(mask.canvas, 0, 0)
    g.restore()
    g.restore()
    canvas.style.background =
      { light: '#eceeed', dark: '#15161c', alpha: '#000', source: '#121416' }[mode] || ''
    $('#paintUndo').disabled =
      $('#paintReset').disabled =
      dlg.querySelector('[data-end=ok]').disabled =
        !stack.length
  }
  function replay(region = full) {
    clip(mask, region)
    mask.clearRect(...region)
    mask.drawImage(initial.canvas, 0, 0)
    const [x, y, w, h] = region
    for (const line of stack) {
      const [l, u, a, b] = bounds.get(line) || full
      if (l < x + w && x < l + a && u < y + h && y < u + b) stroke(line)
    }
    mask.restore()
    preview(region)
  }
  function undo() {
    if (!dragging && stack.length) replay(bounds.get(stack.pop()))
  }
  $('#paintUndo').onclick = undo
  $('#paintReset').onclick = () => {
    stack.length = 0
    replay()
  }
  back.onchange = () => preview()
  function travel(e) {
    const r = stage.getBoundingClientRect()
    cursor.hidden = hand || e.target !== canvas
    cursor.style.left = e.clientX - r.left + 'px'
    cursor.style.top = e.clientY - r.top + 'px'
    cursor.style.borderColor = add !== e.shiftKey ? '#68ffcd' : '#ff9680'
  }
  stage.onpointermove = travel
  stage.onpointerleave = () => {
    cursor.hidden = true
  }
  stage.onpointerdown = (e) => {
    if (e.button === 1 || hand) {
      e.preventDefault()
      const [sx, sy] = [ox, oy]
      drag(e, (m) => {
        ox = sx + m.clientX - e.clientX
        oy = sy + m.clientY - e.clientY
        applyView()
      })
      return
    }
    if (e.button !== 0 || e.target !== canvas || dragging) return
    const line = {
      keep: add !== e.shiftKey,
      diameter: +size.value,
      hardness: +hard.value / 100,
      points: [normAt(canvas, e)],
    }
    stack.push(line)
    const record = (m) => {
      const q = normAt(canvas, m),
        a = line.points.at(-1)
      if (Math.hypot((q[0] - a[0]) * W, (q[1] - a[1]) * H) < 0.25) return
      line.points.push(q)
      const piece = { ...line, points: [a, q] }
      stroke(piece)
      preview(area(piece))
    }
    stroke(line)
    preview(area(line))
    drag(e, record, (m) => {
      record(m)
      const dirty = area(line)
      bounds.set(line, dirty)
      replay(dirty)
    })
  }
  function keys(e) {
    if (e.code === 'Space') {
      e.preventDefault()
      hand = e.type === 'keydown'
      canvas.style.cursor = hand ? 'grab' : 'none'
      cursor.hidden = true
    } else if (e.type === 'keydown') {
      if (e.ctrlKey && e.code === 'KeyZ') {
        e.preventDefault()
        undo()
      }
      if (e.code === 'BracketLeft' || e.code === 'BracketRight') {
        size.value =
          +size.value + (e.code === 'BracketLeft' ? -1 : 1) * Math.max(1, Math.round(size.value / 8))
        size.oninput()
      }
    }
  }
  dlg.addEventListener('keydown', keys)
  dlg.addEventListener('keyup', keys)
  size.oninput()
  replay()
  view(true)
  const decision = await applied
  dlg.removeEventListener('keydown', keys)
  dlg.removeEventListener('keyup', keys)
  observer.disconnect()
  if (decision !== 'ok' || !stack.length) return
  const task = { id: c.id, t, base, scope: $('#paintScope').value, strokes: stack }
  return accept(await busy('应用笔触与轮廓修正', () => rpc('roto', task)))
}
