// The renderer owns timing, position, pivots and sampling, including retimed clips.
// Only a projected path and a compact summary of the source evidence enter WebView.
const cueBtn = (...args) => btn(...args).replace('data-do=', 'id=')
const cueDesk = { id: '', tool: 'move', view: null, request: null, fold: new Set() }
function cueEligible(c) {
  return (
    c &&
    ['video', 'image', 'text', 'caption', 'patch', 'cutout'].includes(c.kind) &&
    !c.plane &&
    (!isWindow(c) || c.slot?.role === 'mark') &&
    !ldPreview()
  )
}
function cueActive(c = current()) {
  return cueEligible(c) && cueDesk.id === c.id && !gradeActive(c) && !mxActive(c)
}
function cueOpen(c) {
  stop()
  cueDesk.id = c?.id || ''
  cueDesk.tool = 'move'
  cueDesk.direction = false
  cueDesk.view = null
  mode = 'select'
  original = false
  $('#controls').scrollTop = 0
  if (c && !active(c)) seek(c.cue?.capture?.reference ?? c.start, false)
  drawAll()
}
function cueEntry(c, el) {
  if (!cueEligible(c)) return
  const message = c.cue?.count
    ? '动效路径 · ' + c.cue.count + ' 点'
    : ['video', 'patch'].includes(c.kind)
      ? '提取动效与编辑路径'
      : '编辑动效路径'
  el.insertAdjacentHTML('beforeend',cueBtn('cueOpen','key','动效',message+' · 进出场、路径与时间控制','small '+(c.cue?.count?'on':'alt')))
  el.querySelector('#cueOpen').onclick = () => cueOpen(c)
}
async function cueDialog(c, t, rect) {
  const lo = Math.max(c.start, t - Math.round(hz() * 4)),
    hi = Math.min(end(c), t + Math.round(hz() * 4))
  const fresh = !!rect,
    range = fresh || c.len > Math.round(hz() * 8)
  mode = 'select'
  original = false
  tools()
  refresh()
  const form =
    (fresh
      ? `<label>画面原文<input id="cueOld" placeholder="提取图形时留空" autocomplete="off"></label>
 <label>替换成<input id="cueNew" placeholder="可在提取后编辑" autocomplete="off"></label>
 <label>模板字段<input id="cueParam" placeholder="选填 · 用于多版本"></label>`
      : '') +
    (range
      ? `<div class="pair"><label>起始帧<input type="number" id="cueLo" min="${c.start}" max="${t}" value="${fresh ? lo : c.start}"></label><label>结束帧（含）<input type="number" id="cueHi" min="${t}" max="${end(c) - 1}" value="${(fresh ? hi : end(c)) - 1}"></label></div>`
      : '')
  const body = `<div class="cueForm"><div>以第 ${t} 帧为参考，向前和向后追踪${range ? '。长片自动续接，可停止后按原范围重试' : '至片段两端'}。</div>${form}<small>选取完整、清晰的一行字或一个图形。运动与内容可分开调整。${c.cue ? '重新提取将重设当前动效路径。' : ''}</small></div>`
  const dialog = modal('从原片提取动效', body + (range ? '<button class="small alt" id="cueWhole">使用整个片段</button>' : ''), [
      ['', '取消'],
      ['ok', '开始提取', 'primary'],
    ])
  if (range) $('#cueWhole').onclick = () => { $('#cueLo').value = c.start; $('#cueHi').value = end(c) - 1 }
  if ((await dialog) !== 'ok') return
  let change = { mode: 'trace' }
  if (range) Object.assign(change, { start: +$('#cueLo').value, end: +$('#cueHi').value + 1 })
  if (fresh) {
    const original = $('#cueOld').value.trim(),
      text = $('#cueNew').value.trim() || original
    if (text && !original) return toast('提取文字需要填入画面原文')
    Object.assign(change, { original, text, rect, param: $('#cueParam').value.trim() })
  }
  try {
    const s = await backgroundTask('提取动效', () => rpc('traceAnimation', { id: c.id, base: p.revision, t, change }))
    if (!s) return
    accept(s)
    cueOpen(current())
    if (s.message) toast(s.message)
  } catch (e) {
    fail(e)
  }
}
function cueApply(change, t = T, id = sel) {
  return edit({ op: 'animate', t, id, change }, { keep: true })
}
function cuePreview(change, t = T, id = sel) {
  pending = {
    t: T,
    original: false,
    rev: p.revision,
    id: ++renderId,
    draft: { op: 'animate', t, id, base: p.revision, change },
  }
  pump()
}
function cueRead(c) {
  if (!cueActive(c) || playing || !active(c)) return null
  const key = p.revision + '/' + c.id + '/' + T
  if (cueDesk.view?.key === key) return cueDesk.view
  if (cueDesk.request !== key) {
    cueDesk.request = key
    rpc('cueView', { id: c.id, t: T, base: p.revision })
      .then((v) => {
        if (cueDesk.request !== key || !cueActive() || key !== p.revision + '/' + sel + '/' + T || playing)
          return
        cueDesk.view = { ...v, key }
        const el = $('#controls'),
          y = el.scrollTop
        cuePanel(c, el)
        el.scrollTop = y
        handles()
      })
      .catch((e) => {
        if (cueDesk.request === key) fail(e)
      })
      .finally(() => {
        if (cueDesk.request === key) cueDesk.request = null
      })
  }
  return null
}
function cuePanel(c, el) {
  const q = c.cue || {},
    cap = q.capture,
    graphic = c.slot?.role === 'mark'
  const glyph = ['patch', 'text', 'caption'].includes(c.kind)
  const v = cueRead(c),
    isKey = v?.controls.some((k) => k.t === T),
    prev = v?.controls.filter((k) => k.t < T).sort((a, b) => b.t - a.t)[0],
    next = v?.controls.filter((k) => k.t > T).sort((a, b) => a.t - b.t)[0]
  const fold = (name, title, body) =>
    `<details class="cueDetails" data-cue-fold="${name}" ${cueDesk.fold.has(name) ? 'open' : ''}><summary>${title}</summary>${section(body)}</details>`
  const field = (key, title, n, min = -1e5, max = 1e5, unit = 1, step = 0.1) =>
    `<label class="cueField">${title}<input type="number" step="${step}" id="cu-${key}" data-cue="${key}" data-unit="${unit}" min="${min}" max="${max}" value="${Number((n * unit).toFixed(2))}"></label>`
  const dropdown = (key, title, list, x) =>
    `<label class="cueField">${title}<select data-cue="${key}" id="cu-${key}">${option(list, x)}</select></label>`
  let head = row(
    cueBtn('cueBack', 'prev', '属性', '返回片段属性', 'small alt') +
      '<h3>动效路径</h3>' +
      space +
      '<small>' +
      tc(T, false) +
      '</small>',
  )
  if (c.kind === 'video' || c.kind === 'patch') {
    head += cueBtn(
      'cueExtract',
      mode === 'cuePick' ? 'close' : 'key',
      mode === 'cuePick'
        ? '取消框选'
        : c.kind === 'video'
          ? '框选原片文字或图形'
          : cap
            ? '重新提取动效'
            : '从本帧提取原字或图形动效',
      '选完整清晰的一帧',
      'wide ' + (cap ? 'alt small' : 'primary'),
    )
    if (cap)
      head +=
        row(
          `<small>${cap.end > cap.start ? '原片 ' + cap.start + '–' + (cap.end - 1) + ' 帧' : '仅保留编辑路径'}</small>` +
            space +
            (cap.clipped
              ? '<small title="参考帧在当前裁切区间外或已跳帧">参考帧不可见</small>'
              : `<button class="small alt" data-cue-go="${cap.reference}">参考帧</button>`),
        ) +
        (cap.review.length
          ? `<div class="cueWarnings">待核对 ${cap.review
              .slice(0, 5)
              .map((x) => `<button data-cue-go="${x}">${x}</button>`)
              .join(' ')}${cap.review.length > 5 ? '…' : ''}</div>`
          : '')
  }
  const pin = cueDesk.tool === 'pin' && !!cap
  if (cap)
    head += cueBtn(
      'cuePin',
      '',
      pin ? '完成原片校正' : '校正原片位置',
      '校准原始笔画和邻近帧，保留手调路径',
      'small wide ' + (pin ? 'on' : 'alt'),
    )
  if (v?.related && clip(v.related)) {
    const friend = clip(v.related)
    head += cueBtn(
      'cueRelated',
      '',
      '联动 · ' + esc(name(friend).slice(0, 12)),
      '运动与停留一致，使用同一运动中心和节奏',
      'small wide alt',
    )
  }
  let html = section(head)
  if (pin && cap) {
    const a = v?.observed?.pose
    html += section(
      !a
        ? '<small>此帧缺少可靠的原片证据。请定位到邻近帧。</small>'
        : '<h3>原片取样范围</h3>' +
            pair(field('x', '横移', a.x) + field('y', '纵移', a.y)) +
            pair(
              field('scale', '缩放 %', a.scale, 1, 5000, 100) +
                field('angle', '旋转 °', a.angle, -3600, 3600),
            ) +
            field('alpha', '不透明 %', a.alpha, 0, 100, 100) +
            (v.observed.guard
              ? cueBtn('cueGuard', '', '解除此帧的遮挡保护', '仅在原字可见时使用', 'small alt wide')
              : '') +
            '<small class="hint">拖动橙框校准。修正向两侧最多传播 12 帧，遇手调点停止。已手调的替换路径不跟随。</small>',
    )
  } else if (v && !playing) {
    const a = v.pose,
      k = v.controls.find((k) => k.t === T)?.k
    html += section(
      row(
        cueBtn('cuePrev', 'prev', '', '上一路径点', 'small alt', !prev) +
          space +
          cueBtn(
            'cuePoint',
            'key',
            isKey ? '删除当前点' : '添加路径点',
            '在当前帧调整轨迹',
            'small ' + (isKey ? 'on' : 'alt'),
          ) +
          space +
          cueBtn('cueNext', 'next', '', '下一路径点', 'small alt', !next),
      ) +
        ((k && !c.warp) || (q.hold && !c.warp)
          ? pair(
              (k
                ? field('time', '帧位', T, c.start, end(c) - 1, 1, 1)
                : '<small class="hint">可调停留时长</small>') +
                (q.hold ? field('hold', '停留帧', q.hold, 1, 2000000, 1, 1) : ''),
            )
          : '') +
        pair(field('x', '横移', a.x) + field('y', '纵移', a.y)) +
        pair(
          field('scale', '缩放 %', a.scale, 1, 5000, 100) + field('angle', '旋转 °', a.angle, -3600, 3600),
        ) +
        pair(
          field('alpha', '不透明 %', a.alpha, 0, 100, 100) +
            dropdown(
              'ease',
              '到下点',
              [
                ['auto', '自动'],
                ['smooth', '缓入缓出'],
                ['in', '缓入'],
                ['out', '缓出'],
                ['linear', '线性'],
                ['hold', '保持'],
                ['custom', '自定曲线'],
              ],
              v.mode,
            ),
        ) +
        (v.mode === 'custom'
          ? `<div class="cueTiming">${(k?.timing || [0.35, 0, 0.65, 1]).map((n, i) => field('curve' + i, ['X₁', 'Y₁', 'X₂', 'Y₂'][i], n, i % 2 ? -3 : 0, i % 2 ? 3 : 1, 1, 0.05)).join('')}</div>`
          : '') +
        row(
          cueBtn(
            'cuePivot',
            'key',
            '中心',
            '切换后拖动画面中的中心十字',
            'small ' + (cueDesk.tool === 'pivot' ? 'on' : 'alt'),
          ) +
            space +
            cueBtn(
              'cueDirection',
              '',
              '方向',
              '拖动手柄控制两侧的方向',
              'small ' + (cueDesk.direction ? 'on' : 'alt'),
            ) +
            cueBtn(
              'cueAuto',
              '',
              '还原',
              '清除当前点的方向手柄',
              'small alt',
              !k || !(k.incoming || k.outgoing),
            ),
        ) +
        '<small class="hint">' +
        (cueDesk.tool === 'pivot'
          ? '拖动十字设置中心，再点「中心」返回。'
          : '拖圆点改位置，点方向调弧度。拖时间线菱形改时间。') +
        '</small>',
    )
    if (glyph)
      html += section(
        pair(
          field('show', '显现 %', a.show, 0, 100, 100) +
            dropdown(
              'reveal',
              '方式',
              [
                ['wipe', '从左'],
                ['reverse', '从右'],
                ...(!graphic
                  ? [
                      ['letters', '逐字'],
                      ['words', '逐词'],
                      ['lines', '逐行'],
                    ]
                  : []),
              ],
              q.reveal || 'wipe',
            ),
        ) + field('shutter', '运动模糊 %', q.shutter || 0, 0, 100, 100),
      )
    if (q.shape && !c.slot?.replacement) {
      const s = q.shape
      html += fold(
        'shape',
        '图形外观',
        dropdown(
          'kind',
          '形状',
          [
            ['source', '原片轮廓'],
            ['rect', '圆角矩形'],
            ['ellipse', '椭圆'],
            ['line', '线条'],
          ],
          s.kind,
        ) +
          (s.kind === 'source'
            ? ''
            : pair(
                field('width', '宽 %', s.width, 1, 800, 100) + field('height', '高 %', s.height, 1, 800, 100),
              ) +
              pair(field('radius', '圆角', s.radius, 0, 4096) + field('border', '描边', s.border, 0, 512)) +
              row(
                `<label>填充</label><input type=color data-cue="fill" value="${s.fill}">${space}<label>描边</label><input type=color data-cue="stroke" value="${s.stroke}">`,
              )),
      )
    }
  } else if (!active(c))
    html += section(`<button class="wide alt" data-cue-go="${c.start}">定位至片段开头</button>`)
  const other = p.clips.filter((x) => x.id !== c.id && x.cue?.count > 0)
  if (other.length || q.count || q.group)
    html += fold(
      'more',
      '套用与联动',
      (other.length
        ? `<select id="cueCopyFrom">${option(
            other.map((x) => [x.id, name(x) + ' · ' + x.start + ' 帧']),
            other[0].id,
          )}</select>` +
          pair(
            cueBtn('cueCopy', '', '套用路径', '只复制动作，自动调整停留', 'alt small') +
              cueBtn('cueLink', '', '联动路径', '同组共用运动中心与节奏', 'alt small'),
          )
        : '') +
        (q.group ? cueBtn('cueUnlink', '', '解除联动', '保留当前运动', 'small wide alt') : '') +
        (q.count
          ? cueBtn(
              'cueClear',
              '',
              cap ? '还原提取的路径' : '清除动效',
              '保留内容和普通关键帧',
              'wide small alt',
            )
          : ''),
    )
  el.innerHTML = html
  const on = (s, f) => {
    const node = $(s)
    if (node) node.onclick = f
  }
  on('#cuePin', () => {
    cueDesk.tool = pin ? 'move' : 'pin'
    inspector()
    refresh()
  })
  on('#cueGuard', () => cueApply({ mode: 'pin', auto: true }))
  on('#cueRelated', () => cueApply({ mode: 'copy', from: v.related, link: true }))
  on('#cueDirection', () => {
    cueDesk.tool = 'move'
    cueDesk.direction = !cueDesk.direction
    inspector()
    handles()
  })
  on('#cueBack', () => cueOpen(null))
  on('#cueExtract', () => {
    stop()
    if (!active(c)) return toast('先定位到这个片段的清晰帧')
    if (c.kind === 'patch') return cueDialog(c, T, null)
    mode = mode === 'cuePick' ? 'select' : 'cuePick'
    tools()
    inspector()
    refresh()
  })
  on('#cuePrev', () => seek(prev.t))
  on('#cueNext', () => seek(next.t))
  on('#cuePoint', () => cueApply({ mode: isKey ? 'drop' : 'key' }))
  on('#cuePivot', () => {
    cueDesk.tool = cueDesk.tool === 'move' ? 'pivot' : 'move'
    inspector()
    handles()
  })
  on('#cueAuto', () => cueApply({ mode: 'key', auto: true }))
  for (const id of ['Copy', 'Link'])
    on('#cue' + id, () => cueApply({ mode: 'copy', from: $('#cueCopyFrom').value, link: id === 'Link' }))
  on('#cueUnlink', () => cueApply({ mode: 'unlink' }))
  on('#cueClear', () => cueApply({ mode: 'clear' }))
  for (const b of el.querySelectorAll('[data-cue-go]')) b.onclick = () => seek(+b.dataset.cueGo)
  for (const b of el.querySelectorAll('[data-cue-fold]'))
    b.ontoggle = () => {
      if (b.isConnected) cueDesk.fold[b.open ? 'add' : 'delete'](b.dataset.cueFold)
    }
  for (const b of el.querySelectorAll('[data-cue]')) {
    const change = () => {
      const key = b.dataset.cue,
        x = b.type === 'number' ? clamp(+b.value, +b.min, +b.max) / +b.dataset.unit : b.value
      if (pin) return { mode: 'pin', [key]: x }
      if (key === 'time') return { mode: 'time', at: Math.round(x) }
      if (key === 'hold') return { mode: 'hold', frames: Math.round(x) }
      if (key === 'reveal' || key === 'shutter') return { mode: 'options', [key]: x }
      if (key.startsWith('curve'))
        return {
          mode: 'key',
          ease: 'custom',
          timing: Array.from({ length: 4 }, (_, i) => +$('#cu-curve' + i).value),
        }
      if (q.shape && key in q.shape) {
        const shape = { ...q.shape, [key]: x }
        if (key === 'kind' && x === 'line' && q.shape.kind !== 'line') {
          shape.height = Math.min(shape.height, 0.06)
          shape.radius = 0
        }
        if (key === 'kind' && q.shape.kind === 'line' && x !== 'line') shape.height = 1
        return { mode: 'options', shape }
      }
      return { mode: 'key', [key]: x }
    }
    b.oninput = () => {
      if (!pin && b.value && b.validity.valid && !['hold', 'time'].includes(b.dataset.cue))
        cuePreview(change())
    }
    b.onchange = () => {
      if (!b.value) {
        inspector()
        refresh()
        return
      }
      const op = change()
      if (op.mode === 'time') {
        cueApply(op).then((ok) => {
          if (ok) seek(op.at)
        })
      } else cueApply(op)
    }
  }
}

function cueDraw(c, el, v = cueRead(c), mark = null) {
  if (!v || mode !== 'select' || playing || original) return
  const s = 1 / scaleScreen(),
    selected = v.controls.find((k) => k.t === T),
    pivot = cueDesk.tool === 'pivot'
  const pos = mark?.main || v.pos
  const pts = v.route.map((a) => (a[0] === T ? pos : a[1])).join(' ')
  const bar = (a, b) => `<line x1="${a[0]}" y1="${a[1]}" x2="${b[0]}" y2="${b[1]}"/>`
  const box = (at, kind, n = 4) =>
    `<rect data-cue-h="${kind}" x="${at[0] - n * s}" y="${at[1] - n * s}" width="${2 * n * s}" height="${2 * n * s}" rx="${s}"/>`
  let lines = '',
    nodes = ''
  if (cueDesk.tool === 'pin') {
    if (!v.observed) return
    const [x, y] = v.observed.pos
    const poly = v.observed.corners.map(([u, w]) =>
      mark?.pin ? [u - x + mark.pin[0], w - y + mark.pin[1]] : [u, w],
    )
    el.innerHTML = `<svg class="cuePath" viewBox="0 0 ${p.width} ${p.height}" style="stroke-width:${s * 1.4}"><polygon data-cue-h="pin" points="${poly.join(' ')}" style="fill:#ffc98909;stroke:#ffc989"/></svg>`
    return
  }
  if (pivot) {
    const a = mark?.pivot || v.pivot
    lines =
      bar(pos, a) +
      bar([a[0] - s * 12, a[1]], [a[0] + s * 12, a[1]]) +
      bar([a[0], a[1] - s * 12], [a[0], a[1] + s * 12])
    nodes = `<circle data-cue-h="pivot" cx="${a[0]}" cy="${a[1]}" r="${s * 8}" style="fill:#10131844"/>`
  } else {
    for (const k of v.controls) if (k !== selected) nodes += box(k.pos, 'jump' + k.t, 3.2)
    for (const [side, sgn] of [
      ['left', -1],
      ['right', 1],
    ]) {
      const neighbor = v.controls.find((k) => sgn * (k.t - T) > 0)
      if (!neighbor || (!selected?.[side] && !cueDesk.direction)) continue
      const end = mark?.[side] || selected?.[side] || [pos[0] + sgn * s * 35, pos[1] - sgn * s * 17]
      lines += bar(pos, end)
      nodes += box(end, side, 4.8)
    }
    nodes += `<circle data-cue-h="main" cx="${pos[0]}" cy="${pos[1]}" r="${s * 6.5}"/>`
  }
  el.innerHTML = `<svg class="cuePath" viewBox="0 0 ${p.width} ${p.height}" style="stroke-width:${s * 1.5}"><polyline points="${pts}" fill="none"/>${lines}${nodes}</svg>`
}
function cueDown(e, c) {
  const v = cueRead(c),
    which = e.target.closest('[data-cue-h]')?.dataset.cueH
  if (!v || !which) return
  if (which.startsWith('jump')) {
    seek(+which.slice(4))
    return
  }
  const a = point(e),
    [xx, xy, yx, yy] = v.axes,
    det = xx * yy - xy * yx
  if (Math.abs(det) < 1e-9) return
  const inv = ([x, y]) => [(x * yy - y * yx) / det, (xx * y - xy * x) / det]
  const plus = ([x, y], [u, w]) => [x + u, y + w]
  let change = null
  const t = T,
    base = p.revision
  drag(
    e,
    (m) => {
      if (T !== t || sel !== c.id || p.revision !== base) return
      let b = point(m),
        d = [b[0] - a[0], b[1] - a[1]]
      if (m.shiftKey) d[Math.abs(d[0]) > Math.abs(d[1]) ? 1 : 0] = 0
      if (which === 'pin') {
        change = { mode: 'pin', delta: d }
        cueDraw(c, $('#handles'), v, { pin: plus(v.observed.pos, d) })
        return
      }
      const at = which === 'pivot' ? plus(v.pivot, d) : which === 'main' ? plus(v.pos, d) : b
      change =
        which === 'main'
          ? { mode: 'key', delta: d }
          : which === 'pivot'
            ? { mode: 'options', pivot: plus(v.origin, inv(d)) }
            : {
                mode: 'key',
                [which === 'left' ? 'incoming' : 'outgoing']: inv([at[0] - v.pos[0], at[1] - v.pos[1]]),
              }
      cueDraw(c, $('#handles'), v, { [which]: at })
      if (which === 'main') {
        const [dx, dy] = inv(d)
        $('#cu-x').value = round(v.pose.x + dx)
        $('#cu-y').value = round(v.pose.y + dy)
      }
      cuePreview(change)
    },
    (m) => {
      if (m.type === 'pointercancel' || T !== t || sel !== c.id || p.revision !== base) return refresh()
      if (change) cueApply(change, t, c.id)
    },
  )
}
function cueDots(c) {
  if (!cueActive(c)) return ''
  return (c.cue?.ticks || [])
    .filter((t) => t >= c.start && t < end(c))
    .map((t) => `<i data-cue-time="${t}" title="路径点 · ${t} 帧" style="left:${(t - c.start) * ppf}px"></i>`)
    .join('')
}
function cueTime(e, el) {
  const c = current(),
    t = +el.dataset.cueTime,
    keys = c.cue.ticks,
    pp = ppf,
    base = p.revision
  let dest = t
  const left = Math.max(c.start, ...keys.filter((x) => x < t).map((x) => x + 1)),
    right = Math.min(end(c) - 1, ...keys.filter((x) => x > t).map((x) => x - 1))
  seek(t)
  drag(
    e,
    (m) => {
      if (!c.warp && cueActive(c) && base === p.revision) {
        const x = clamp(t + Math.round((m.clientX - e.clientX) / pp), left, right)
        if (x === dest) return
        dest = x
        el.style.left = (dest - c.start) * pp + 'px'
        T = dest
        cursor(true)
        cuePreview({ mode: 'time', at: dest }, t)
      }
    },
    (m) => {
      if (!cueActive(c) || base !== p.revision) return
      if (m.type === 'pointercancel' || t === dest) return seek(t)
      cueApply({ mode: 'time', at: dest }, t, c.id)
    },
  )
}
