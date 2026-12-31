// Motion belongs to the original letterforms. User keyframes stay in
// the local coordinate system of the replacement.
function wordPose(c, t = T) {
  if (!c.typeTrack) return { rect: keyAt(c, 'motion', t), tilt: c.tilt || 0, zoom: 1 }
  const f = tmFrame(c,t)
  const exact = motionIndex(c).hits.get(f)
  if (exact) return exact
  const list = c.typeTrack
  let l = 0,
    r = list.length
  while (l < r) {
    const m = (l + r) >> 1
    if (list[m].f < f) l = m + 1
    else r = m
  }
  return l && (!list[l] || f - list[l - 1].f < list[l].f - f) ? list[l - 1] : list[l]
}
function wordVisible(c, t = T) {
  const f = tmFrame(c,t)
  return (
    active(c, t) &&
    (c.typeTrack
      ? motionIndex(c).hits.has(f)
      : !c.coverage?.length || c.coverage.some(([a, b]) => a <= f && f < b))
  )
}

// Visits and observations are in timeline frames. A pose returned by wordPose
// or nearestChart can be a neighbour for repair, never evidence of a hit.
function scopeReason(c, t = T) {
  if (!c) return 'unknown'
  if (!active(c, t)) return t < c.start || t >= end(c) ? 'outside' : 'visit'
  if (c.hidden) return 'hidden'
  if (c.slot?.suppressed) return 'suppressed'
  if (c.asset && state.missing.includes(c.asset)) return 'missing'
  if (c.parent) {
    const parent = clip(c.parent)
    if (!parent) return 'unknown'
    const why = scopeReason(parent, t)
    if (why) return why === 'hidden' ? 'parentHidden' : why === 'transparent' ? 'parentTransparent' : why
  }
  if (c.observations && !c.observations.some(([l,r]) => l <= t && t < r)) return 'gap'
  if (c.plane || c.rig) {
    if (!(c.plane || c.rig).frames) return 'unknown'
    if (!motionIndex(c).hits.has(tmFrame(c, t))) return 'gap'
  } else if (['patch','cutout'].includes(c.kind) && !wordVisible(c, t)) return 'gap'
  if (c.lift && !inLift(c, t)) return 'absent'
  const capture = c.cue?.capture
  if (capture && (t < capture.start || t >= capture.end)) return 'absent'
  if (keyAt(c, 'opacity', t) <= 0 || (c.fadeIn && t === c.start && !c.fadeTrim?.[0])) return 'transparent'
  return ''
}
function readOnlyReason(c = current()) {
  if (!c || !isObject(c)) return ''
  if (original) return 'original'
  if (agentKey() || ldPreview()) return 'preview'
  if (playing) return 'playing'
  return scopeReason(c)
}
function wordRead(c) {
  const hit = motionIndex(c).hits.get(tmFrame(c,T))
  const msg = !active(c)
    ? '移至改字层内'
    : !hit
      ? '未匹配 · 保留原画面'
      : hit.key
        ? '人工参考帧'
        : (hit.score < 0.68 ? '请复核 ' : '匹配 ') + Math.round(hit.score * 100) + '%'
  return (
    '<div class="motion-read"><span class="' +
    (!hit ? 'lost' : hit.score < 0.68 ? 'review' : 'mint') +
    '">' +
    msg +
    '</span>' +
    (hit ? '<span>' + Math.round(hit.zoom * 100) + '%　' + round(hit.tilt) + '°</span>' : '') +
    '</div>'
  )
}
function wordTabs(c) {
  const repair = mode === 'region'
  return (
    '<div class="word-tabs">' +
    btn('select', '', '替换文字', '调整新文字', repair ? 'small' : 'small on') +
    btn('region', 'patch', '原字修复', '调整原字角度、范围和背景', repair ? 'small on' : 'small') +
    '</div>' +
    row(
      '<small>原文</small><span class="cut flex" title="' +
        esc(c.original) +
        '">' +
        esc(c.original || '手工框选') +
        '</span>' +
        btn(
          'compareRepair',
          'compare',
          '局部对比',
          '查看原字、笔画与擦除结果',
          'small pill',
          !wordVisible(c),
        ),
    ) +
    (clip(c.parent)?.kind==='video' ?
      btn('checkMotion','play','连续核对','放大检查修改前后，逐帧标记并保护前景','wide alt small') : '')
  )
}
function wordTrackControls(c) {
  const video = clip(c.parent)?.kind === 'video'
  if (!video || c.len === 1) return ''
  const tracked = !!c.typeTrack,
    f = tmFrame(c,T),
    idx = tracked && motionIndex(c),
    pin = tracked && idx.anchors.includes(f),
    between =
      tracked && idx.anchors.some((h) => h <= f) && idx.anchors.some((h) => h >= f) && idx.anchors.length > 1
  const visible = active(c)
  const clear = btn('untrack', 'refresh', '', '清除跟踪', 'small')
  const track = btn(
    'lettering',
    'track',
    tracked ? '重算全段' : '跟踪文字',
    '匹配位置、旋转和缩放',
    tracked ? 'small on' : 'small primary',
    !visible,
  )
  let s = row(
    '<h3>原字跟踪</h3>' +
      space +
      (tracked
        ? '<small>' + idx.tracked + ' / ' + c.len + ' 帧</small>'
        : '<small>移动 · 缩放 · 旋转</small>'),
  )
  if (!tracked) {
    s += row(
      track +
        btn('track', '', '仅平移', '平移固定范围', 'small alt', !visible) +
        space +
        (c.motion.length ? clear : ''),
    )
    if (c.motion.length)
      s += row(
        '<small>平移 ' +
          c.motion.length +
          ' 帧</small>' +
          space +
          (c.pins?.some(([n]) => n === f)
            ? btn('unpin', 'key', '移除点', '移除平移校正点', 'small')
            : btn('pin', 'key', '校正帧', '固定平移参考', 'small')),
      )
    return section(s)
  }
  s +=
    wordRead(c) +
    row(
      track +
        btn('letterBetween', '', '重算区间', '仅重算播放头所在的参考帧区间', 'small alt', !between) +
        space +
        clear,
    )
  s += row(
    '<small>参考帧</small><div class="word-chips">' +
      idx.anchors.map((n) => motionJump(c, n, tmAt(c,n), n === f ? 'on' : 'pill')).join('') +
      '</div>' +
      space +
      (pin && idx.anchors.length > 1
        ? btn('dropTypeKey', 'key', '', '移除此参考帧', 'small on')
        : btn('typeKey', 'key', '', '固定当前角度和范围', 'small', pin || !visible)),
  )
  if (idx.warnings.length)
    s += '<div class="word-chips">' + idx.warnings.map(b=>
      motionFrame(b.start,(b.kind==='lost'?'未匹配 ':'复核 ')+b.start+'–'+(b.end-1),b.kind)
    ).join('')+'</div>'
  return section(s)
}
function wordRepairControls(c) {
  const pose = wordPose(c),
    parent = clip(c.parent),
    detail = c.repair === 'detail'
  let body = pair(
    field('wordTilt', '原字 °', pose.tilt, -360, 360, 0.1) +
      btn('fitLine', 'track', '贴合字行', '根据原字色估计单行角度和范围', 'small alt', !active(c)),
  )
  if (c.typeTrack)
    body += pair(field('wordZoom', '倍率 %', pose.zoom * 100, 2, 4000, 0.5) + '<small>校正此帧</small>')
  body += row(
    choice(
      'repair',
      [
        ['detail', '笔画修复 · 保留字间纹理'],
        ['surface', '四边融合'],
        ['vertical', '上下插值'],
        ['horizontal', '左右插值'],
        ['flat', '纯色填充'],
        ['ink', '按字色补全 · 旧版'],
        ['blur', '模糊遮挡'],
      ],
      c.repair,
    ) + (c.repair === 'flat' ? '<div style="width:48px">' + shade('fill', c.fill) + '</div>' : ''),
  )
  body += row(
    '<small>原字色</small><div style="width:32px">' +
      shade('inkColor', c.inkColor || '#ffffff') +
      '</div>' +
      field('tolerance', '色差', c.tolerance, 1, 440),
  )
  if (detail) {
    body += row(
      field('halo', '扩边 px', c.halo, 0, 16, 0.25) +
        btn('compareRepair', '', '取字色', '从局部原图取色', 'small alt', !wordVisible(c)),
    )
    if (parent.kind === 'video') {
      const n = c.cleanFrame == null ? null : tmAt(parent,c.cleanFrame)
      body += row(
        btn(
          'platePick',
          'image',
          n == null ? '选无字背景帧' : '背景帧 ' + n + (c.cleanOther == null ? '' : ' / ' + (tmAt(parent,c.cleanOther))),
          '从同一原片选择背景并检查对齐',
          'small ' + (n == null ? 'alt' : 'on'),
          !wordVisible(c),
        ) +
          (n != null ? btn('plateClear', 'close', '', '停用背景帧', 'small') : '') +
          space +
          btn('audit', 'check', '检查', '逐帧检查笔画和背景匹配', 'small'),
      )
    }
  }
  return section(body)
}
async function readRepair(id, t, view, plateT) {
  const buffer = await rpc(view === 'thumbnail' ? 'plateView' : 'repairView', { id, t, view, plateT }, true)
  return readPicture(buffer)
}
function readPicture(buffer) {
  const [w, h, n] = new Uint32Array(buffer, 0, 3)
  const info = JSON.parse(new TextDecoder().decode(new Uint8Array(buffer, 12, n)))
  return { info, im: new ImageData(new Uint8ClampedArray(buffer, 12 + n), w, h) }
}
function putRepair(el, value) {
  el.width = value.im.width
  el.height = value.im.height
  el.getContext('2d').putImageData(value.im, 0, 0)
}
function repairStatus(info) {
  const n = info.pixels ? info.pixels + ' 像素　' : ''
  if(info.sourceFrames){
    const stats=[n+repairSource(info)]
    if(info.mae!=null)stats.push('平均色差 '+round(info.mae))
    if(info.protectedPixels)stats.push('保护 '+info.protectedPixels+' 像素')
    if(info.conflictPixels)stats.push('冲突 '+info.conflictPixels+' 像素')
    return stats.join(' · ')
  }
  return (
    n +
    (info.method === 'plate'
      ? '背景已对齐　X ' + round(info.dx) + '　Y ' + round(info.dy) + '　平均色差 ' + round(info.mae)
      : info.method === 'detail'
        ? info.reason
          ? '已回退至局部修复 · ' + info.reason
          : '局部笔画修复'
        : info.reason || '使用当前修复方式')
  )
}
async function compareRepair(c, t) {
  const start = beginDirect()
  await chain
  const a = await readRepair(c.id, t, 'original'),
    b = await readRepair(c.id, t, 'erase')
  const canMask = c.repair === 'detail'
  const mask = canMask && (await readRepair(c.id, t, 'mask'))
  const dialog = modal(
    '局部对比　·　第 ' + t + ' 帧',
    '<div class="word-compare"><div class="between"><strong>原片</strong><small id="pipette">点击原字取色</small></div><canvas id="beforeInk"></canvas>' +
      '<div class="between"><strong id="viewName">擦除后</strong>' +
      (canMask ? '<button class="small alt" id="maskSwitch">查看笔画</button>' : '') +
      '</div><canvas id="afterInk"></canvas><small>' +
      esc(repairStatus(b.info)) +
      '</small></div>',
    [
      ['', '关闭'],
      ['color', '应用原字色', 'primary'],
    ],
    true,
  )
  putRepair($('#beforeInk'), a)
  putRepair($('#afterInk'), b)
  const use = $('[data-end="color"]')
  use.disabled = true
  let picked,
    show = false
  $('#beforeInk').onclick = (e) => {
    const el = e.target,
      r = el.getBoundingClientRect(),
      x = Math.floor(((e.clientX - r.left) * el.width) / r.width),
      y = Math.floor(((e.clientY - r.top) * el.height) / r.height)
    const rgb = el.getContext('2d').getImageData(x, y, 1, 1).data
    picked =
      '#' +
      [...rgb]
        .slice(0, 3)
        .map((n) => n.toString(16).padStart(2, '0'))
        .join('')
    $('#pipette').innerHTML = '<i style="background:' + picked + '"></i>原字色 ' + picked
    use.disabled = false
  }
  if (mask)
    $('#maskSwitch').onclick = (e) => {
      show = !show
      putRepair($('#afterInk'), show ? mask : b)
      $('#viewName').textContent = show ? '修复范围 · 红色标记' : '擦除后'
      e.target.textContent = show ? '查看擦除' : '查看笔画'
    }
  if ((await dialog) === 'color' && picked)
    return edit({ op: 'set', id: c.id, values: { inkColor: picked }, t },{start})
}
async function pickPlate(c, t) {
  await chain
  const base = p.revision
  const parent = clip(c.parent),
    lo = parent.start,
    hi = end(parent) - 1
  const ok = (n) => n >= lo && n <= hi && !wordVisible(c, n)
  let initial = c.cleanFrame == null ? null : tmAt(parent,c.cleanFrame)
  if (initial == null || !ok(initial)) {
    initial = null
    for (let d = 1; d <= hi - lo; d++) {
      if (ok(t - d)) {
        initial = t - d
        break
      }
      if (ok(t + d)) {
        initial = t + d
        break
      }
    }
  }
  if (initial == null) return toast('请先跟踪文字或缩短改字层，在同一原片中留出无字帧。', 5500)
  const dialog = modal(
    '选择无字背景帧',
    '<div class="word-plate"><small>选原字尚未出现或已经消失的画面。此选择会替换这一层原有的背景参考。纹理不匹配时改用局部补绘。</small><canvas id="plateCanvas"></canvas>' +
      '<div class="row"><input type="range" id="plateSlider" min="' +
      lo +
      '" max="' +
      hi +
      '" value="' +
      initial +
      '"><span>帧</span><input type="number" id="plateN" min="' +
      lo +
      '" max="' +
      hi +
      '" value="' +
      initial +
      '"></div>' +
      '<small id="plateMsg">正在读取原片…</small></div>',
    [
      ['', '取消'],
      ['use', '预览替换参考', 'primary'],
    ],
    true,
  )
  let serial = 0,
    timer
  const use = $('[data-end="use"]'),
    slider = $('#plateSlider'),
    number = $('#plateN'),
    msg = $('#plateMsg'),
    canvas = $('#plateCanvas')
  async function show(n, seq) {
    try {
      const result = await readRepair(c.id, n, 'thumbnail')
      if (serial !== seq) return
      putRepair(canvas, result)
      if (!ok(n)) {
        msg.textContent = '该帧仍在改字范围内，请选无字帧。'
        return
      }
      const { info } = await readRepair(c.id, t, 'erase', n)
      if (serial !== seq) return
      msg.textContent = '第 ' + t + ' 帧预检　' + repairStatus(info)
      use.disabled = false
    } catch (e) {
      if (serial === seq) msg.textContent = e.message
    }
  }
  function request(n) {
    clearTimeout(timer)
    use.disabled = true
    const key = ++serial
    msg.textContent = '正在核对…'
    timer = setTimeout(() => show(n, key), 95)
  }
  number.oninput = () => {
    if (!number.value || !number.validity.valid) {
      serial++
      use.disabled = true
      return
    }
    slider.value = number.value
    request(+number.value)
  }
  slider.oninput = () => {
    number.value = slider.value
    request(+number.value)
  }
  request(initial)
  const action = await dialog
  serial++
  clearTimeout(timer)
  if (action === 'use' && !use.disabled)
    return trialReview('核对背景参考 · 第 '+number.value+' 帧',base,
      [{op:'plate', id:c.id, t:+number.value}],repairStops(c.start,end(c),t))
}
