// An index belongs to a particular immutable revision of the layer. Animation
// and scrubbing never scan the whole trajectory to find the current pose.
const motionCache = new WeakMap()
function motionIndex(c) {
  if (motionCache.has(c)) return motionCache.get(c)
  const { frames, keys, shapes } = c.rig || { frames: c.plane?.frames || c.typeTrack, keys: [], shapes: [] },
    [first,last]=tmBounds(c)
  const pins = new Set(keys)
  const anchors =
    c.typeTrack || c.plane
      ? frames.filter((h) => h.key && h.f >= first && h.f < last).map((h) => h.f)
      : shapes
          .filter((s) => pins.has(s.id) && s.f >= first && s.f < last)
          .map((s) => s.f)
          .sort((a, b) => a - b)
  const hits = new Map(), bands = []
  // Keep hit geometry in the source clock. All strips and navigation use
  // the timeline clock, including repeated visits to the same source frame.
  const report=c.warp&&(c.plane?.report||c.motionReport)
  let cursor = c.start, refined = 0
  function band(kind, start, end) {
    if (start >= end) return
    const prev = bands.at(-1)
    if (prev?.kind===kind && prev.end===start) prev.end=end
    else bands.push({kind,start,end})
  }
  for (const h of frames) {
    if (h.f < first || h.f >= last) continue
    hits.set(h.f, h)
    if (h.outline || h.soft) refined++
    if(report)continue
    const t=c.start+h.f-c.offset
    band('lost', cursor, t)
    band(h.score < (c.plane ? 0.52 : c.typeTrack ? 0.68 : 0.64) ? 'review' : 'ok', t, t+1)
    cursor = t+1
  }
  if(report){
    const risks=[...report.lost.map(([l,r])=>[l,r,'lost']),...report.review.map(([l,r])=>[l,r,'review'])]
      .sort((a,b)=>a[0]-b[0])
    let i=0
    for(const [l,r] of c.visits||[[c.start,end(c)]]){
      band('idle',cursor,l)
      cursor=l
      while(i<risks.length&&risks[i][1]<=l)i++
      for(let j=i;j<risks.length&&risks[j][0]<r;j++){
        const [a,b,kind]=risks[j]
        band('ok',cursor,a)
        band(kind,Math.max(a,l),Math.min(b,r))
        cursor=Math.min(r,b)
      }
      band('ok',cursor,r)
      cursor=r
    }
    band('idle',cursor,end(c))
  }else band('lost',cursor,end(c))
  const warnings=bands.filter(b=>b.kind==='lost'||b.kind==='review')
  const markers=report?.anchors??anchors.map(f=>f+c.start-c.offset)
  const result = { anchors, hits, bands, warnings, markers, refined, tracked:report?.tracked??hits.size }
  motionCache.set(c, result)
  return result
}
// One useful correction per weak run and playback pass. Cache the inverse
// mapping with the clip, so repeated seeks never walk the full track.
function nextMotionIssue(c, at) {
  const idx=motionIndex(c)
  if(!idx.issues){
    idx.issues=idx.warnings.map(b=>{
      if(b.kind==='lost')return b.start
      // A long freeze can map hours to one sample. The native exposure
      // already reports a continuous weak span for retimed material.
      if(c.warp)return b.start+Math.floor((b.end-b.start-1)/2)
      let low=b.start
      for(let t=b.start+1;t<b.end;t++)
        if(idx.hits.get(tmFrame(c,t)).score<idx.hits.get(tmFrame(c,low)).score)low=t
      return low
    })
  }
  const ts=idx.issues
  let l=0, r=ts.length
  while(l<r){
    const m=(l+r)>>1
    if(ts[m]<=at)l=m+1
    else r=m
  }
  return ts[l]??ts[0]
}
function motionTrack(c) {
  const { bands, markers } = motionIndex(c)
  const pct = (t) => Math.round(((t-c.start)*1e5) / c.len) / 1e3 + '%'
  const colors = { ok: '#6ae4ba', review: '#ffbc52', lost: '#f47779', idle: 'transparent' }
  const gradient = bands.map(b=> colors[b.kind]+' '+pct(b.start)+' '+pct(b.end)).join(',')
  return (
    '<div class="motion-strip" style="background:linear-gradient(90deg,' +
    gradient +
    ')"></div>' +
    markers.map((f) => '<i class="motion-key" style="left:' + pct(f) + '"></i>').join('')
  )
}
function motionJump(c, f, label, cls = '') {
  return motionFrame(tmAt(c,f),label,cls)
}
function motionFrame(t, label, cls) {
  return (
    '<button class="small ' +
    cls +
    '" data-do="motionJump" data-frame="' +
    t +
    '" title="定位到第 ' +
    t +
    ' 帧 · ' +
    tc(t) +
    '">' +
    label +
    '</button>'
  )
}
function motionRead(c) {
  const f = tmFrame(c,T),
    { hits, anchors } = motionIndex(c),
    h = hits.get(f),
    manual = anchors.includes(f),
    live = active(c)
  const status = !live
    ? '移至主体片段内'
    : !h
      ? '未跟住 · 此帧透明'
      : manual
        ? '人工参考帧'
        : (h.score < 0.64 ? '请复核' : '匹配') + ' ' + Math.round(h.score * 100) + '%'

  return (
    '<div class="motion-read"><span class="' +
    (!h ? 'lost' : h.score < 0.64 ? 'review' : 'mint') +
    '">' +
    status +
    '</span>' +
    (h
      ? h.soft
        ? '<span>' + (h.guided ? '含画笔修正' : h.paired ? '双向融合' : '逐帧柔边') + '</span>'
        : '<span title="相对于参考帧的缩放与角度">' +
          Math.round(h.scale * 100) +
          '%　' +
          round(h.angle) +
          '°</span>'
      : '') +
    '</div>'
  )
}
function updateMotionRead() {
  const c = current(),
    node = $('.motion-read')
  if (c?.rig && node) node.outerHTML = motionRead(c)
  if (c?.plane && node) node.outerHTML = planeRead(c)
  if (c?.typeTrack && node) node.outerHTML = wordRead(c)
}
function motionControls(c) {
  const rig = c.rig,
    f = tmFrame(c,T)
  const live = active(c)
  if (!rig) {
    return (
      '<div class="between"><h3>主体跟踪</h3></div>' +
      btn(
        'adaptive',
        'cutout',
        '自适应跟踪 · 逐帧柔边',
        '跟随非刚性运动，重算每帧轮廓',
        'small primary wide',
        !live,
      ) +
      btn('follow', 'track', '快速跟踪 · 缩放旋转', '从参考帧开始，向前和向后分析', 'small alt wide', !live) +
      row(
        btn('track', '', '仅平移', '平移固定轮廓', 'small alt', !live) +
          btn('maskPin', 'key', '校正位置', '添加平移校正点', 'small pill', !live) +
          (c.motion.length ? btn('untrack', 'refresh', '', '清除平移轨迹和校正点', 'small') : ''),
      ) +
      (c.motion.length
        ? '<small>平移跟踪 ' + c.motion.length + ' 帧 · 校正 ' + c.pins.length + ' 处</small>'
        : '') +
      (c.pins.some(([n]) => n === f) && c.motion.length
        ? btn('unpin', '', '移除此帧校正', '移除此帧的位置参考', 'small alt')
        : '') +
      btn('paintSubject', 'edit', '精修主体轮廓', '调整跟踪前的基础轮廓', 'small on wide', !live)
    )
  }
  const { anchors, hits, warnings, refined, tracked } = motionIndex(c)
  const h = hits.get(f),
    manual = anchors.includes(f)
  const jump = warnings.map((b) =>
    motionFrame(b.start, (b.kind === 'lost' ? '缺失 ' : '复核 ') + b.start +
        (b.end - 1 === b.start ? '' : '–' + (b.end-1)), b.kind))
  if (rig.adaptive) {
    const refs = new Set(anchors)
    let worst
    for (const h of hits.values()) {
      if (!refs.has(h.f) && (!worst || h.score < worst.score)) worst = h
    }
    if (worst) jump.unshift(motionJump(c,worst.f,'优先复核 · 第 '+tmAt(c,worst.f)+' 帧','on'))
  }
  const refs = anchors.map((n) => motionJump(c, n, String(tmAt(c,n)), n === f ? 'on' : 'pill'))
  const pairOK = anchors.length >= 2 && f >= anchors[0] && f <= anchors.at(-1)
  return (
    '<div class="between"><h3>' +
    (rig.adaptive ? '自适应轮廓' : rig.videoMatte ? '视频记忆' : '主体运动') +
    '</h3><small class="mint">' +
    tracked +
    ' / ' +
    c.len +
    ' 帧</small></div>' +
    motionRead(c) +
    (rig.videoMatte
      ? btn('edges', 'cutout', '检查边缘与去色', '切换深浅底，调整柔边与去色强度', 'small on wide', !live)
      : '') +
    (jump.length ? '<div class="motion-jumps">' + jump.join('') + '</div>' : '') +
    pair(
      btn('reselect', 'cutout', '重选主体', '在当前源画面重新分割并保存为参考帧', 'small alt', !live) +
        btn('paintSubject', 'edit', '精修轮廓', '画笔精修后生成当前参考帧', 'small alt', !h),
    ) +
    '<div class="motion-jumps"><small>参考帧</small>' +
    refs.join('') +
    (manual && anchors.length > 1 ? btn('dropAnchor', 'minus', '', '移除当前参考帧', 'small') : '') +
    '</div>' +
    row(
      btn(
        rig.adaptive ? 'adaptive' : rig.videoMatte ? 'memory' : 'follow',
        'track',
        '重算全段',
        '保留参考帧，重算当前片段',
        'small on',
        !live || !anchors.length,
      ) +
        btn('between', '', '重算区间', '把播放头移到两个参考帧之间，仅重算该段', 'small pill', !pairOK) +
        space +
        btn('untrack', 'refresh', '', '清除运动和参考帧', 'small'),
    ) +
    btn(
      rig.adaptive ? 'follow' : 'adaptive',
      '',
      rig.adaptive ? '改用快速几何跟踪' : '改用自适应轮廓 · 逐帧柔边',
      '保留参考帧并更换跟踪方式',
      'small alt wide',
      !live,
    ) +
    (!rig.videoMatte && refined
      ? '<label class="refinement"><input type="checkbox" id="refineEdges" ' +
        (c.rawMotion ? '' : 'checked') +
        '>贴合边缘 <small>已分析 ' +
        refined +
        ' 帧</small></label>'
      : '')
  )
}
async function saveAnchor(c, t, m) {
  await edit({ op: 'anchor', id: c.id, t, rect: m.rect, matte: m.matte, paint: m.paint })
  toast('已保存第 ' + t + ' 帧。重算全段或将播放头放在两个参考帧之间局部更新。', 5500)
}

// Inspect the actual decoded source and stored fringe at native resolution.
// Keep one request in flight during a drag and replace queued timestamps.
async function inspectAlpha(c) {
  stop()
  await chain
  if (!c?.rig) return
  let frame = clamp(T, c.start, c.start + c.len - 1)
  const panel = modal(
    '检查主体边缘',
    `
   <div class="mask-layout edge-lab">
    <div class="edge-preview">
      <div class="mask-stage" id="edgeView"><canvas id="edgeBitmap"></canvas></div>
      <div class="row edge-time">
        <button class="small alt" id="edgePlay" aria-pressed="false" title="逐帧循环查看">播放</button>
        <button class="small alt" id="edgePrev" title="前一帧">‹</button>
        <input type="range" aria-label="查看帧" id="edgeTime" min="${c.start}" max="${c.start + c.len - 1}" value="${frame}">
        <button class="small alt" id="edgeNext" title="后一帧">›</button>
        <span id="edgeFrame">${frame} 帧</span>
      </div>
    </div>
    <div class="mask-tools">
      <div class="between"><b>检查底色</b><small>原片局部</small></div>
      <div class="row edge-colors" aria-label="切换底色">
        <button data-bg="light" title="浅底" aria-label="浅底"></button>
        <button data-bg="dark" title="深底" aria-label="深底"></button>
        <button data-bg="vivid" title="高对比" aria-label="高对比"></button>
        <button data-bg="clear" title="透明底" aria-label="透明底"></button>
        <button data-bg="alpha" title="透明度蒙版">蒙版</button>
      </div>
      <div class="row"><button class="small on" id="edgeFit">适合窗口</button><button class="small alt" id="edgeNative">原始像素</button></div>
      <div class="edge-pair"><label for="edgeSpill">去除底色</label><output></output></div>
      <input id="edgeSpill" type="range" min="0" max="100" value="${Math.round((c.spill ?? 1) * 100)}">
      <div class="edge-pair"><label for="edgeBias">收缩 / 扩张</label><output></output></div>
      <input id="edgeBias" type="range" min="-50" max="50" value="${Math.round((c.alphaBias ?? 0) * 100)}">
      <label><input type="checkbox" id="edgeHard"> 对比硬边</label>
      <div id="edgeHint" class="mask-message" role="status"></div>
      <div class="mask-more"><small>参数作用于本层的柔边帧。缺口或漏选可在对应帧用画笔修正。</small>
      <button class="small alt" id="edgeReset">恢复默认</button></div>
    </div>
   </div>`,
    [
      ['', '取消'],
      ['fix', '定位到此帧', 'pill'],
      ['apply', '应用到图层', 'primary'],
    ],
    true,
  )
  const canvas = $('#edgeBitmap'),
    view = $('#edgeView'),
    time = $('#edgeTime'),
    hint = $('#edgeHint'),
    spill = $('#edgeSpill'),
    bias = $('#edgeBias'),
    hard = $('#edgeHard')
  const state = { bg: 'light', native: false }
  const bounds = [1, 1, 0, 0]
  for (const {
    rect: [x, y, w, h],
  } of motionIndex(c).hits.values()) {
    bounds[0] = Math.min(bounds[0], x)
    bounds[1] = Math.min(bounds[1], y)
    bounds[2] = Math.max(bounds[2], x + w)
    bounds[3] = Math.max(bounds[3], y + h)
  }
  let busy = false,
    serial = 0,
    closed = false,
    pixels = null
  function paint() {
    view.dataset.bg = state.bg
    for (const b of dlg.querySelectorAll('[data-bg]:is(button)'))
      b.setAttribute('aria-pressed', b.dataset.bg === state.bg)
    if (!pixels) {
      canvas.hidden = true
      return
    }
    const { w, h, data } = pixels
    let rgba = data
    if (state.bg === 'alpha') {
      rgba = data.slice()
      for (let i = 0; i < data.length; i += 4) {
        rgba[i] = rgba[i + 1] = rgba[i + 2] = data[i + 3]
        rgba[i + 3] = 255
      }
    }
    // A moving crop must not pump the magnification on every frame.
    // Keep a fixed source-space inspection window across the shot.
    const box = state.native ? [0, 0, w, h] : pixels.viewport
    const [l, u, width, height] = box
    if (canvas.width !== width) canvas.width = width
    if (canvas.height !== height) canvas.height = height
    const scale = state.native ? 1 : Math.min(view.clientWidth / width, view.clientHeight / height)
    canvas.style.width = Math.max(1, scale * width) + 'px'
    canvas.style.height = Math.max(1, scale * height) + 'px'
    const ctx = canvas.getContext('2d')
    ctx.clearRect(0, 0, width, height)
    ctx.putImageData(new ImageData(rgba, w, h), -l, -u)
    canvas.hidden = false
  }
  function showZoom(native) {
    state.native = native
    $('#edgeFit').className = 'small ' + (native ? 'alt' : 'on')
    $('#edgeNative').className = 'small ' + (native ? 'on' : 'alt')
    paint()
    view.scrollLeft = (view.scrollWidth - view.clientWidth) / 2
    view.scrollTop = (view.scrollHeight - view.clientHeight) / 2
  }
  const fit = new ResizeObserver(paint)
  fit.observe(view)
  async function load() {
    frame = Number(time.value)
    $('#edgeFrame').textContent = frame + ' 帧'
    $('#edgePrev').disabled = frame === c.start
    $('#edgeNext').disabled = frame === c.start + c.len - 1
    spill.previousElementSibling.lastElementChild.textContent = spill.value + '%'
    bias.previousElementSibling.lastElementChild.textContent = (+bias.value > 0 ? '+' : '') + bias.value
    spill.disabled = bias.disabled = hard.checked
    serial++
    if (busy) return
    busy = true
    while (!closed) {
      const n = serial,
        t = frame,
        hit = motionIndex(c).hits.get(tmFrame(c,t))
      try {
        if (!hit) {
          canvas.dataset.frame = t
          pixels = null
          hint.textContent = '未跟住 · 此帧透明'
          paint()
          break
        }
        const raw = await rpc(
          'mattePreview',
          { id: c.id, t, spill: +spill.value / 100, bias: +bias.value / 100, hard: hard.checked },
          true,
        )
        if (closed) break
        if (n !== serial) continue
        const [w, h, sw, sh, x, y] = new Uint32Array(raw, 0, 6)
        const pad = Math.round(
          Math.max(20, Math.max((bounds[2] - bounds[0]) * sw, (bounds[3] - bounds[1]) * sh) * 0.12),
        )
        const l = Math.max(0, Math.floor(bounds[0] * sw) - pad),
          u = Math.max(0, Math.floor(bounds[1] * sh) - pad)
        const viewport = [
          l - x,
          u - y,
          Math.min(sw, Math.ceil(bounds[2] * sw) + pad) - l,
          Math.min(sh, Math.ceil(bounds[3] * sh) + pad) - u,
        ]
        pixels = { w, h, viewport, data: new Uint8ClampedArray(raw, 24) }
        hint.textContent = !hit.soft
          ? '此帧使用参考或几何轮廓'
          : hard.checked
            ? '仅预览二值边缘'
            : hit.guided
              ? '柔边 · 含画笔约束'
              : hit.paired
                ? '柔边 · 双向融合'
                : '柔边 · 原图取色'
        paint()
        canvas.dataset.frame = t
      } catch (e) {
        if (n !== serial) continue
        pixels = null
        paint()
        pause()
        hint.textContent = e.message
      }
      break
    }
    busy = false
  }
  const play = $('#edgePlay')
  let cycle = 0,
    playing = false
  function pause() {
    cycle++
    playing = false
    play.textContent = '播放'
    play.setAttribute('aria-pressed', 'false')
  }
  play.onclick = async () => {
    if (playing) return pause()
    playing = true
    play.textContent = '暂停'
    play.setAttribute('aria-pressed', 'true')
    const run = ++cycle
    let next = performance.now()
    while (!closed && run === cycle) {
      if (busy) {
        await new Promise(requestAnimationFrame)
        continue
      }
      time.value = frame >= c.start + c.len - 1 ? c.start : frame + 1
      await load()
      if (run !== cycle || closed) break
      next = Math.max(next + 1000 / hz(), performance.now())
      await new Promise((resolve) => setTimeout(resolve, Math.max(0, next - performance.now())))
    }
  }
  for (const el of [time, spill, bias, hard])
    el.oninput = () => {
      pause()
      load()
    }
  time.onpointerdown = pause
  for (const b of dlg.querySelectorAll('button[data-bg]'))
    b.onclick = () => {
      state.bg = b.dataset.bg
      paint()
    }
  $('#edgeReset').onclick = () => {
    bias.value = 0
    spill.value = 100
    hard.checked = false
    load()
  }
  $('#edgeFit').onclick = () => showZoom(false)
  $('#edgeNative').onclick = () => showZoom(true)
  $('#edgeNext').onclick = () => {
    pause()
    time.stepUp()
    load()
  }
  $('#edgePrev').onclick = () => {
    pause()
    time.stepDown()
    load()
  }
  load()
  const result = await panel
  closed = true
  pause()
  fit.disconnect()
  if (!result) return
  if (result === 'apply')
    await set({ spill: +spill.value / 100, alphaBias: +bias.value / 100, rawMotion: false })
  seek(frame)
}
