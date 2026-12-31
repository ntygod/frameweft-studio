// The inspector only stages typed changes. Rust resolves source clocks,
// masks, white balance, key interpolation, LUTs and display scopes.
const gradeDesk = { open: false, page: 'main', before: '', scope: 'wave', pin: null }
const gradeTargets = ['video', 'image', 'cutout', 'compound', 'adjustment']
const gradeProfile = [
  ['legacy', '自动 · 兼容旧工程'],
  ['sdr', 'SDR · 709 · 8 位'],
  ['sdr10', 'SDR · 709 · 10 位'],
  ['pq', 'HDR · 2020 PQ · 10 位'],
  ['hlg', 'HDR · 2020 HLG · 10 位'],
]
const gradeBlend = [
  ['normal', '正常'],
  ['multiply', '正片叠底'],
  ['screen', '滤色'],
  ['overlay', '叠加'],
  ['softlight', '柔光'],
  ['add', '相加'],
  ['difference', '差值'],
]
const gradeKnobs = {
  exposure: ['曝光', -6, 6, 0, 'EV'],
  temperature: ['色温', -1, 1, 0],
  tint: ['色调', -1, 1, 0],
  contrast: ['对比', 0, 2.5, 1],
  saturation: ['饱和', 0, 3, 1],
  shadows: ['阴影', -2, 2, 0],
  midtones: ['中间调', -2, 2, 0],
  highlights: ['高光', -3, 3, 0],
  hue: ['色相', -180, 180, 0, '°'],
  skin: ['护肤色', 0, 1, 0],
  strength: ['强度', 0, 1, 1],
  lutMix: ['LUT', 0, 1, 1],
}
function gradeActive(c = current()) {
  return !!(c && gradeTargets.includes(c.kind) && (gradeDesk.open || c.kind === 'adjustment'))
}
function gradeTitle(g) {
  if (!g) return '未调色'
  const out = Object.entries(g.values || {}).map(
    ([key, v]) => esc(gradeKnobs[key]?.[0] || key) + ' ' + round(v),
  )
  if (g.mask) out.push('跟随主体')
  if (g.inverse) out.push('反选')
  if (g.key) out.push('选色 ' + esc(g.key))
  if (g.ellipse) out.push('椭圆区域')
  if (g.blend && g.blend !== 'normal') out.push(gradeBlend.find((s) => s[0] === g.blend)?.[1] || '混合')
  if (g.source?.input !== 'auto') out.push(esc(g.source?.input || ''))
  if (g.bypass) out.push('旁路')
  return out.join(' · ') || '线性调色'
}
function gradeMaster() {
  return p.master || (p.clips.some((c) => c.grade || p.managed || c.kind === 'adjustment') ? 'sdr' : 'legacy')
}
const gradeTen = () => ['sdr10', 'hlg', 'pq'].includes(gradeMaster())
function gradeOutput() {
  const profile = gradeMaster()
  return (
    '<label class="grLabel">工程输出<select aria-label="工程输出" data-gr="master">' +
    option(gradeProfile, p.master || 'legacy') +
    '</select></label>' +
    '<small>' +
    (gradeTen() ? 'HEVC 10 位 · ' : 'H.264 · ') +
    (profile === 'legacy'
      ? '启用精细调色后，全工程自动转为线性 SDR'
      : ['pq', 'hlg'].includes(profile)
        ? '画布为 SDR 映射，导出保留 HDR'
        : '线性合成 · SDR 监看') +
    '</small>'
  )
}
function grValue(c, key) {
  return c.keys['grade.' + key]?.length
    ? keyAt(c, 'grade.' + key)
    : (c.grade?.values?.[key] ?? gradeKnobs[key][3])
}
function grSlider(c, key) {
  const standalone = ['radius', 'feather'].includes(key)
  const [label, lo, hi, neutral, unit] = gradeKnobs[key] || [key === 'radius' ? '容差' : '羽化', 0, 1, 0.22]
  const val = round(standalone ? (c.grade?.[key] ?? neutral) : grValue(c, key))
  const points = c.keys['grade.' + key],
    has = points?.some(([f]) => f === tmFrame(c, T))
  const common =
    ' min="' + lo + '" max="' + hi + '" step="' + (key === 'hue' ? 1 : 0.01) + '" value="' + val + '"'
  return (
    '<div class="grLine" data-knob="' +
    key +
    '"><label title="双击还原">' +
    label +
    '</label><input class="grRail" aria-label="' +
    label +
    '" type="range"' +
    common +
    '><input type="number" aria-label="' +
    label +
    (unit || ' 数值') +
    '"' +
    common +
    '>' +
    (standalone
      ? ''
      : btn(
          'grKey',
          'key',
          '',
          has ? '移除此帧关键帧' : '在本帧记录' + label,
          'small ' + (has ? 'on' : points?.length ? 'grMarked' : ''),
          !active(c),
        )) +
    '</div>'
  )
}
function gradePanel(c) {
  const g = c.grade || {},
    a = asset(c.asset),
    adj = c.kind === 'adjustment',
    d = gradeDesk
  const tabs = [
    ['main', '光色'],
    ['local', '局部'],
    ['look', '匹配'],
    ['signal', '色彩管理'],
  ]
  const actions = (tab, label) =>
    '<button class="' +
    (tab === d.page ? 'active' : '') +
    '" data-do="grTab" data-page="' +
    tab +
    '">' +
    label +
    '</button>'
  const lines = (s) =>
    s
      .split(' ')
      .map((k) => grSlider(c, k))
      .join('')
  let html =
    '<div class="grPanel"><div class="grScopes">' +
    row(
      btn('grWave', '', '亮度波形', 'SDR 显示亮度波形', 'small ' + (d.scope === 'wave' ? 'on' : '')) +
        btn('grHist', '', 'RGB', 'RGB 直方图', 'small ' + (d.scope === 'hist' ? 'on' : '')) +
        space +
        btn('grLayer', 'compare', '单层', '看本层调色前', 'small ' + (d.before === c.id ? 'on' : '')) +
        btn('grAll', '', '全部', '看所有层调色前', 'small ' + (d.before === '*' ? 'on' : '')),
    ) +
    '<canvas id="gradeScope" width="480" height="144" aria-label="SDR 监看示波器"></canvas>' +
    (d.before === '@mask'
      ? '<button data-do="grAfter" class="grBadge">白色为选区 · 返回效果</button>'
      : d.before
        ? '<button data-do="grAfter" class="grBadge">正在看' +
          (d.before === '*' ? '整体' : '本层') +
          '调色前 · 返回效果</button>'
        : '') +
    '</div><div class="grNav">' +
    tabs.map((x) => actions(...x)).join('') +
    '</div>'
  if (!active(c)) html += '<button data-do="grJump" class="alt wide small">跳到片段首帧</button>'
  if (gradeMaster() === 'legacy' && d.page === 'main')
    html +=
      '<section><small>兼容工程。应用调色后，整条时间线按 709 线性合成。可在色彩管理中指定输出。</small></section>'
  if (c.hidden) html += '<button data-do="hide" class="alt wide small">图层已隐藏 · 显示</button>'
  if (g.bypass) html += '<button data-do="grBypass" class="alt wide small">调色已旁路 · 启用</button>'
  if (d.page === 'main') {
    html += section(
      lines('exposure temperature tint contrast saturation') +
        '<div class="grDivider"></div>' +
        lines('shadows midtones highlights') +
        row(
          btn(
            'grBalance',
            'adjustment',
            '自动平衡',
            '测量当前画面的曝光和偏色',
            'small alt',
            c.hidden || !active(c),
          ) +
            space +
            btn('grReset', 'refresh', '重置', '重置当前调色', 'small', !c.grade),
        ),
    )
    html += section(
      lines('hue skin strength') +
        '<label class="grLabel">混合模式<select data-gr="blend">' +
        option(gradeBlend, g.blend || 'normal') +
        '</select></label>' +
        row(
          btn(
            'grBypass',
            g.bypass ? 'hide' : 'eye',
            '旁路',
            '只关闭本层精细调色',
            'small ' + (g.bypass ? 'on' : 'alt'),
          ) +
            btn(
              'grClearKeys',
              '',
              '固定当前值',
              '移除调色动画，保留当前值',
              'small alt',
              !Object.keys(c.keys).some((k) => k.startsWith('grade.')),
            ),
        ),
    )
  } else if (d.page === 'local') {
    let masks = p.clips.filter(
      (m) =>
        m.kind === 'cutout' &&
        m.id !== c.id &&
        (adj || (c.asset === m.asset && c.kind !== 'cutout')) &&
        m.start < end(c) &&
        end(m) > c.start,
    )
    const m =
      masks.find((q) => g.mask && (q.matteOrigin || q.id) === g.mask && active(q)) ||
      masks.find((q) => g.mask && (q.matteOrigin || q.id) === g.mask)
    html += section(
      row(
        btn(
          'grMatte',
          '',
          '看选区',
          '黑白预览调色范围',
          'small ' + (d.before === '@mask' ? 'on' : 'alt'),
          !active(c) || c.hidden,
        ) +
          space +
          btn(
            'grInverse',
            '',
            '反选',
            '只调选区之外',
            'small ' + (g.inverse ? 'on' : 'alt'),
            !g.ellipse && !g.key && !g.mask,
          ) +
          btn('grClear', '', '清空', '清除区域和选色', 'small'),
      ) +
        (c.kind !== 'cutout'
          ? '<select class="wide" data-gr="mask" aria-label="跟随主体">' +
            option(
              [
                ['', '不跟随主体'],
                ...masks.map((m) => [
                  m.id,
                  '轨 ' + (m.track + 1) + ' · ' + name(m) + (m.hidden ? ' · 仅轮廓' : ''),
                ]),
              ],
              m?.id || '',
            ) +
            '</select>'
          : '<small>使用当前主体的逐帧透明轮廓。</small>') +
        (g.mask && !m
          ? '<small class="grWarn">未找到关联轮廓，已暂停局部调色。</small>'
          : m && !active(m)
            ? '<small class="grWarn">本帧无主体，暂停调色。</small>'
            : m && !m.hidden && m.track > c.track
              ? '<small>主体副本叠在上方，如需只使用轮廓可隐藏它。</small>' +
                btn('grMaskOnly', 'hide', '只用轮廓', '隐藏主体副本，保留跟踪', 'small alt wide')
              : '') +
        row(
          btn(
            'grOval',
            'adjustment',
            g.ellipse ? '重画椭圆' : '画椭圆',
            '在画面拖出椭圆区域',
            'small ' + (mode === 'grOval' ? 'on' : 'alt'),
            !active(c),
          ) + btn('grEraseOval', '', '移除椭圆', '移除椭圆区域', 'small', !g.ellipse),
        ) +
        (g.ellipse ? lines('feather') : ''),
    )
    html += section(
      row(
        '<h3>选取颜色</h3>' +
          space +
          btn(
            'grSample',
            'ink',
            '画面取色',
            '在画布点取颜色',
            'small ' + (mode === 'grSample' ? 'on' : 'alt'),
            c.hidden || !active(c),
          ),
      ) +
        row(
          '<input type="color" title="指定颜色" data-gr="key" value="' +
            esc(g.key || '#78e5c2') +
            '"><span>' +
            esc(g.key || '尚未选色') +
            '</span>' +
            space +
            btn('grUnkey', '', '移除选色', '清空颜色限制', 'small', !g.key),
        ) +
        (g.key ? lines('radius') : '') +
        lines('hue saturation exposure') +
        '<small>颜色、椭圆与跟踪轮廓取交集。反选后可只调背景。</small>',
    )
  } else if (d.page === 'look') {
    const ref = d.pin
    html += section(
      '<h3>匹配参考帧</h3>' +
        (ref
          ? '<button class="grThumb" data-do="grRefJump"><img alt="参考帧" src="' +
            ref.img +
            '"><span>' +
            tc(ref.t) +
            '<br>跳到此处</span></button>'
          : '<small>先停在要参考的画面并记下该帧，再选中要校正的镜头。</small>') +
        row(
          btn(
            'grRemember',
            'pin',
            ref ? '更新参考' : '设为参考',
            '冻结当前画面的影调与偏色，之后剪辑不会改变参考',
            'small alt',
          ) +
            btn(
              'grMatch',
              'compare',
              '匹配',
              '用参考帧的色温、曝光和影调校正本层',
              'small on',
              c.hidden || !ref || !active(c),
            ),
        ) +
        '<small>定格参考帧的色彩数据。有局部选区时只校正选区，参数不随画面跳动。</small>' +
        lines('strength skin'),
    )
    html += section(
      '<h3>3D LUT</h3>' +
        row(
          '<span class="cut">' +
            esc(c.lutName || '未加载') +
            '</span>' +
            space +
            btn('grLUT', 'import', '载入', '读取 .cube 并嵌入工程', 'small alt') +
            btn('grNoLUT', 'trash', '', '移除 LUT', 'small', !c.lutName),
        ) +
        (c.lutName ? lines('lutMix') : '') +
        '<small>支持 2³–65³ 的 .cube · 709 显示编码域。高光超出部分单独保留。</small>',
    )
  } else {
    if (!adj) {
      const s = a?.signal,
        src = g.source || {}
      const source = (key, label, values) =>
        '<label class="grLabel">' +
        label +
        '<select data-gr="src-' +
        key +
        '">' +
        option([['auto', '自动'], ...values], src[key] || 'auto') +
        '</select></label>'
      html += section(
        '<h3>素材解释</h3><small>' +
          esc(
            s
              ? [s.depth + ' 位', s.format, s.primaries, s.transfer, s.matrix, s.range]
                  .filter(Boolean)
                  .join(' · ')
              : '旧素材 · 调色时读取原片标记',
          ) +
          '</small>' +
          source('input', '色域与曲线', [
            ['bt709', '709 / BT.1886'],
            ['srgb', 'sRGB'],
            ['bt2020', '2020 · SDR'],
            ['pq', '2020 · PQ'],
            ['hlg', '2020 · HLG'],
            ['p3', 'Display P3'],
          ]) +
          source('matrix', '矩阵', [
            ['bt601', 'BT.601'],
            ['bt709', 'BT.709'],
            ['bt2020', 'BT.2020'],
          ]) +
          source('range', '信号范围', [
            ['limited', '视频 / 有限'],
            ['full', '全范围'],
          ]) +
          '<small>无标记视频按 709 显示，标清默认 601 矩阵。静态图默认 sRGB。只在原片标签缺失或错误时指定。</small>',
      )
    }
    html += section(
      '<h3>监看与交付</h3>' +
        gradeOutput() +
        '<small>画布与示波器显示 SDR。工作空间为扩展线性 709，HDR 参考白 203 尼特，HLG 按 1000 尼特解释。</small>',
    )
  }
  html += section(btn('grAdjust', 'plus', '添加调整层', '影响此时段下方的图层', 'wide alt'))
  if (adj)
    html += section(
      row(field('opacity', '不透明度 %', keyAt(c, 'opacity') * 100, 0, 100)) +
        pair(field('fadeIn', '淡入帧', c.fadeIn, 0, c.len) + field('fadeOut', '淡出帧', c.fadeOut, 0, c.len)),
    )
  return html + '</div>'
}

function grChange(change, opt = {}) {
  const id = sel
  if (gradeDesk.before !== '@mask' || change.reset) gradeDesk.before = ''
  if (original) {
    original = false
    tools()
  }
  return edit({ op: 'grade', t: T, id, change }, { keep: true, ...opt })
}
function grBind(c, el) {
  const preview = (change) => {
    if (!active(c) || sel !== c.id) return
    stop(false)
    original = false
    if (gradeDesk.before !== '@mask') gradeDesk.before = ''
    pending = {
      t: T,
      rev: p.revision,
      id: ++renderId,
      scope: true,
      colorMask: gradeDesk.before === '@mask' ? sel : '',
      draft: { op: 'grade', id: sel, t: T, change },
    }
    pump()
  }
  el.querySelectorAll('.grLine').forEach((row) => {
    const key = row.dataset.knob,
      bar = row.querySelector('[type=range]'),
      box = row.querySelector('[type=number]')
    const change = (v) => (gradeKnobs[key] ? { values: { [key]: +v }, bypass: false } : { [key]: +v })
    bar.oninput = () => {
      box.value = bar.value
      preview(change(bar.value))
    }
    bar.onchange = () => grChange(change(bar.value)).catch(fail)
    box.onchange = () => {
      if (!box.value) return inspector()
      bar.value = box.value
      grChange(change(bar.value)).catch(fail)
    }
    row.querySelector('label').ondblclick = () => grChange(change(gradeKnobs[key]?.[3] ?? 0.22)).catch(fail)
  })
  el.querySelectorAll('[data-gr]').forEach(
    (field) =>
      (field.onchange = () => {
        const key = field.dataset.gr,
          value = field.value
        if (key === 'master') return edit({ op: 'master', profile: value }, { keep: true }).catch(fail)
        if (key.startsWith('src-'))
          return grChange({ source: { ...c.grade?.source, [key.slice(4)]: value } }).catch(fail)
        grChange({ [key]: value }).catch(fail)
      }),
  )
}
function grShowScope(bytes) {
  const cv = $('#gradeScope')
  if (!cv || bytes.length !== 13184) return
  const ctx = cv.getContext('2d'),
    w = cv.width,
    h = cv.height
  ctx.clearRect(0, 0, w, h)
  ctx.fillStyle = '#101216'
  ctx.fillRect(0, 0, w, h)
  ctx.fillStyle = '#343b42'
  for (let i = 1; i < 4; i++) ctx.fillRect(0, (i * h) / 4, w, 1)
  if (gradeDesk.scope === 'hist') {
    ctx.globalCompositeOperation = 'lighter'
    for (let k = 0; k < 3; k++) {
      ctx.fillStyle = ['#da4141', '#38aa68', '#3866da'][k]
      ctx.beginPath()
      ctx.moveTo(0, h)
      for (let i = 0; i < 128; i++)
        ctx.lineTo(((i + 0.5) * w) / 128, h - (bytes[12800 + 128 * k + i] * (h - 4)) / 255)
      ctx.lineTo(w, h)
      ctx.fill()
    }
    ctx.globalCompositeOperation = 'source-over'
  } else {
    const im = ctx.getImageData(0, 0, w, h)
    for (let y = 0; y < h; y++)
      for (let x = 0; x < w; x++) {
        const v = bytes[Math.floor((y * 80) / h) * 160 + Math.floor((x * 160) / w)]
        const i = (y * w + x) * 4
        im.data[i] += v * 0.55
        im.data[i + 1] += v
        im.data[i + 2] += v * 0.88
      }
    ctx.putImageData(im, 0, 0)
    ctx.fillStyle = '#101216b8'
    ctx.fillRect(0, 0, 41, h)
    ctx.fillStyle = '#ccd4da'
    ctx.font = '18px Consolas,monospace'
    ctx.fillText('100', 4, 17)
    ctx.fillText('50', 14, h / 2 + 6)
    ctx.fillText('0', 24, h - 5)
  }
}
function grPaintShape(c, r) {
  const g =
    c.kind === 'adjustment' ? { x: p.width / 2, y: p.height / 2, w: p.width, h: p.height, angle: 0 } : geom(c)
  if (!g || !r) return
  const a = (r[0] + r[2] / 2 - 0.5) * g.w,
    b = (r[1] + r[3] / 2 - 0.5) * g.h,
    turn = (g.angle * Math.PI) / 180
  const pos = {
    x: g.x + a * Math.cos(turn) - b * Math.sin(turn),
    y: g.y + a * Math.sin(turn) + b * Math.cos(turn),
    angle: g.angle,
    w: r[2] * g.w,
    h: r[3] * g.h,
  }
  $('#handles').innerHTML = '<div class="box grEllipse" style="' + boxStyle(pos) + '"></div>'
}
function grPick(e, c, a) {
  const g =
    c.kind === 'adjustment' ? { x: p.width / 2, y: p.height / 2, w: p.width, h: p.height, angle: 0 } : geom(c)
  if (!g || !active(c)) return toast('先把播放头移到要调整的片段')
  const origin = localPoint(a, g)
  if (!origin.every((v) => v >= 0 && v <= 1)) return toast('请在当前图层内取样')
  if (mode === 'grSample') {
    const cv = $('#canvas')
    if (Number(cv.dataset.frame) !== T) return toast('正在定位画面，请稍等')
    const t = T
    mode = 'select'
    tools()
    return rpc('measureGrade', { id: sel, t, sample: origin })
      .then((v) => {
        if (v.base !== p.revision || sel !== c.id || T !== t) return toast('画面已变化，请重新取色')
        return grChange({ key: v.key, radius: c.grade?.radius ?? 0.22 })
      })
      .catch(fail)
  }
  let rect
  const frame = T,
    rev = p.revision
  drag(
    e,
    (m) => {
      const uv = localPoint(point(m), g).map((v) => clamp(v, 0, 1))
      rect = [
        Math.min(uv[0], origin[0]),
        Math.min(uv[1], origin[1]),
        Math.abs(uv[0] - origin[0]),
        Math.abs(uv[1] - origin[1]),
      ]
      grPaintShape(c, rect)
    },
    () => {
      mode = 'select'
      tools()
      if (
        c.id !== sel ||
        T !== frame ||
        rev !== p.revision ||
        !rect ||
        rect[2] * g.w < 3 ||
        rect[3] * g.h < 3
      ) {
        inspector()
        return refresh()
      }
      grChange({ ellipse: rect, feather: c.grade?.feather || 0.24 }).catch(fail)
    },
  )
}
async function gradeAction(k, b) {
  const d = gradeDesk,
    c = current()
  if (k === 'grOpen') {
    if (!gradeTargets.includes(c?.kind)) return toast('选择视频、图片或主体后调色')
    d.before = ''
    mode = 'select'
    d.open = !d.open
    original = false
    if (c.kind === 'adjustment' && !d.open) {
      const base = target()
      if (base) return select(base.id)
    }
    $('#controls').scrollTop = 0
    return drawAll()
  }
  if (!c) return
  if (k === 'grJump') return seek(c.start)
  if (k === 'grTab') {
    if (d.before === '@mask') d.before = ''
    d.page = b.dataset.page
    $('#controls').scrollTop = 0
    mode = 'select'
  }
  if (k === 'grWave' || k === 'grHist') d.scope = k === 'grHist' ? 'hist' : 'wave'
  if (['grLayer', 'grAll', 'grAfter', 'grMatte'].includes(k)) {
    const next = k === 'grMatte' ? '@mask' : k === 'grLayer' ? c.id : k === 'grAll' ? '*' : ''
    original = false
    d.before = d.before === next ? '' : next
  }
  if (k === 'grReset') return grChange({ reset: true })
  if (k === 'grClearKeys') return grChange({ clearKeys: true })
  if (k === 'grBypass') return grChange({ bypass: !c.grade?.bypass })
  if (k === 'grKey') {
    const name = b.closest('.grLine').dataset.knob
    const has = c.keys['grade.' + name]?.some(([f]) => f === tmFrame(c, T))
    return grChange(has ? { dropKeys: [name] } : { values: { [name]: grValue(c, name) }, keyframe: true })
  }
  if (k === 'grAdjust') {
    const span = active(c) ? [c.start, end(c)] : [0, dur()]
    const how = await modal('添加调整层', '<p>从上方调整下方的全部画面。可在时间线上移动、修剪或隐藏。</p>', [
      ['', '取消'],
      ['all', '整条时间线'],
      ['clip', '所选时段', 'primary'],
    ])
    if (!how) return
    d.page = 'main'
    d.open = true
    d.before = ''
    return edit({
      op: 'adjustment',
      start: how === 'clip' ? span[0] : 0,
      end: how === 'clip' ? span[1] : dur(),
      change: {},
    })
  }
  if (k === 'grLUT') return change('cube', { id: c.id, t: T }, { keep: true })
  if (k === 'grNoLUT') return grChange({ removeLut: true })
  if (k === 'grRemember') {
    stop()
    if (Number($('#canvas').dataset.frame) !== T || agentKey() || ldPreview() || original || d.before)
      return toast('参考帧需要工程当前的调色后画面')
    const thumb = document.createElement('canvas')
    thumb.width = 180
    thumb.height = Math.max(12, Math.round((180 * p.height) / p.width))
    thumb.getContext('2d').drawImage($('#canvas'), 0, 0, thumb.width, thumb.height)
    const t = T
    const v = await rpc('measureGrade', { id: c.id, t, pin: true })
    if (p.revision !== v.base || t !== T || sel !== c.id) return toast('画面已变化，请重新选参考')
    d.pin = { t, img: thumb.toDataURL('image/jpeg', 0.9), frozen: v.frozen }
  }
  if (k === 'grRefJump')
    return d.pin.t < dur() ? seek(d.pin.t) : toast('时间线已缩短，仍可使用保存的色彩数据')
  if (k === 'grMatch' || k === 'grBalance') {
    stop()
    const t = T
    b.disabled = true
    try {
      const v = await rpc('measureGrade', { id: sel, t, frozen: k === 'grMatch' ? d.pin.frozen : null })
      if (v.base !== p.revision || sel !== c.id || T !== t) return toast('画面已变化，请重新匹配')
      return grChange({ values: v.values, bypass: false })
    } finally {
      b.disabled = false
    }
  }
  if (k === 'grClear') return grChange({ mask: '', clearEllipse: true, key: '', inverse: false })
  if (k === 'grMaskOnly') {
    const m = p.clips.find(
      (m) => m.kind === 'cutout' && (m.matteOrigin || m.id) === c.grade?.mask && active(m),
    )
    if (m) return edit({ op: 'set', id: m.id, values: { hidden: true } }, { keep: true })
  }
  if (k === 'grInverse') return grChange({ inverse: !c.grade?.inverse })
  if (k === 'grUnkey')
    return grChange({ key: '', inverse: !!(c.grade?.inverse && (c.grade?.mask || c.grade?.ellipse)) })
  if (k === 'grEraseOval')
    return grChange({ clearEllipse: true, inverse: !!(c.grade?.inverse && (c.grade?.mask || c.grade?.key)) })
  if (k === 'grSample' || k === 'grOval') {
    stop()
    original = false
    d.before = ''
    if (agentKey() || ldPreview()) return toast('返回工作版本后选择调色区域')
    mode = mode === k ? 'select' : k
  }
  tools()
  inspector()
  refresh()
}
