// Presentation-only coordinates. Hermite tangents are supplied by Rust.
// All curve fitting, slicing, source limits and edit decisions live in the engine.
let timePicked = new Set(),
  tmScope = new Set()
function tmPoint(c, t) {
  const q = c.offset + t - c.start,
    keys = c.warp?.knots
  if (!keys) return q
  let l = 0,
    r = keys.length - 1
  while (r - l > 1) {
    const m = (l + r) >> 1
    if (keys[m][0] <= q) l = m
    else r = m
  }
  const a = keys[l],
    b = keys[r],
    d = b[0] - a[0],
    u = clamp((q - a[0]) / d, 0, 1),
    k = u * u * (3 - 2 * u)
  return a[1] * (1 - k) + b[1] * k + d * u * (1 - u) * ((1 - u) * a[3] - u * b[2])
}
// Rust supplies monotone spans and their exclusive sample caps. Hit tests,
 // key diamonds and the playhead must use the same pass as the renderer.
const tmBack = c => c.sections?.find(v=>v[2])?.[2] < 0
function tmSection(c,t) {
  const rows=c.sections
  if(!rows?.length)return
  let a=0,b=rows.length
  while(b-a>1){const i=(a+b)>>1;if(rows[i][0]<=t)a=i;else b=i}
  return rows[a]
}
function tmPosition(c,t) {
  if (!c.warp) return c.offset+t-c.start
  const q=tmSection(c,t)
  const pos=Math.min(tmPoint(c,t+(q?.[2]<0?1:0)),(q?.[3]??Infinity)-1)
  return c.binding?pos:Math.max(0,pos)
}
const tmFrame=(c,t)=>Math.round(tmPosition(c,t))
function tmTimes(c,f,exact=true) {
  if (!c.warp) return [f + c.start - c.offset]
  const times=[]
  for(const [a,b,d] of c.sections||[]) {
    let l=a,r=b
    while(l<r) {
      const t=(l+r)>>1
      if(d<0 ? tmFrame(c,t)>f : tmFrame(c,t)<f)l=t+1
      else r=t
    }
    const k=Math.min(l,b-1)
    if(exact&&tmFrame(c,k)!==f)continue
    if(!exact&&k>a&&Math.abs(tmPosition(c,k-1)-f)<Math.abs(tmPosition(c,k)-f))times.push(k-1)
    else times.push(k)
  }
  return times
}
function tmAt(c,f,near=T) {
  if(!c.warp)return f+c.start-c.offset
  if(active(c,near)&&tmFrame(c,near)===f)return near
  const cost=t=>Math.abs(tmFrame(c,t)-f)*(c.len+1)+Math.abs(t-near)
  return tmTimes(c,f,false).reduce((a,b)=>cost(a)<=cost(b)?a:b,c.start)
}
function tmBounds(c) {
  return c.sourceWindow||[c.offset,c.offset+c.len]
}
function tmStripes(c) {
  if(!c.sections?.length)return ''
  const pos=t=>100*(t-c.start)/c.len+'%'
  let html='',edge=c.start
  for(const [l,r] of c.visits||[[c.start,end(c)]]){
    if(l>edge)html+='<i class="reelGap" style="left:'+pos(edge)+';right:'+100*(end(c)-l)/c.len+'%"></i>'
    edge=r
  }
  if(edge<end(c))html+='<i class="reelGap" style="left:'+pos(edge)+';right:0"></i>'
  if(c.sections.length>1&&c.len*ppf/c.sections.length>13)
    for(const [a,b,d] of c.sections)html+='<i class="reelLeg" style="left:'+pos(a)+';width:'+100*(b-a)/c.len+'%">'+(d<0?'←':d?'→':'Ⅱ')+'</i>'
  return html
}
function tmIDs(c = current()) {
  if (!c) return []
  const ids = timePicked.has(c.id) ? [...timePicked].filter(clip) : [c.id]
  const groups = new Set(ids.map((id) => clip(id)?.group).filter(Boolean))
  if (groups.size) for (const x of p.clips) if (groups.has(x.group) && !ids.includes(x.id)) ids.push(x.id)
  return ids
}
function tmPick(c, add) {
  if (add) {
    const ids = new Set(tmIDs())
    if (ids.has(c.id)) ids.delete(c.id)
    else ids.add(c.id)
    timePicked = ids
    const id = ids.has(c.id) ? c.id : [...ids].at(-1) || ''
    select(id, false, true)
  } else {
    timePicked = new Set([c.id])
    select(c.id, false, true)
  }
}
function tmBadge(c) {
  const tag = c.group ? '<span class="tmGroup" title="已成组"></span>' : ''
  if (!c.warp || !tmMedia(c)) return tag
  const rate = (c.sections||[]).reduce((s,[l,r])=>s+Math.abs(tmPoint(c,r)-tmPoint(c,l)),0)/c.len
  return (
    tag +
    '<b class="tmBadge">' +
    (c.sections?.length>1?'往返 / 停顿 ':tmBack(c)?'倒放 ':'') +
    (rate === 0 ? '定格' : c.warp.knots.length > 2 ? '曲线' : +rate.toFixed(2) + '×') +
    '</b>'
  )
}
const tmSeq = (kind, extra = {}, ids = tmIDs()) => ({ op: 'sequence', ids, change: { kind, ...extra } })
const tmMedia = (c) => c && ['video', 'audio','compound'].includes(c.kind)
function tmMenu(x, y) {
  const c = current(),
    ids = tmIDs(),
    items = []
  if(c)items.push(...reelMenu(c),null)
  if (tmMedia(c))
    items.push(
      ['tmSpeed', '速度与时间曲线', 'Ctrl R'],
      ['tmHold', '在播放头定格'],
      ['tmReverse', c.sections?.length>1?'反转整条曲线':tmBack(c) ? '正向播放' : '倒放片段'],
      ['tmSlip', '滑移源片…'],
      ...(c.kind === 'video' && mxCan(c) && !c.muted ? [['tmDetach', '分离音频']] : []),
      null,
    )
  if (ids.length > 1) items.push(['tmGroup', '编组', 'Ctrl G'])
  if (ids.some((id) => clip(id).group)) items.push(['tmUngroup', '解除编组', 'Ctrl Shift G'])
  if (ids.length === 2) items.push(['tmRoll', '滚动修剪切点…'], ['tmTransition', '添加交叉溶解…'])
  if (c) items.push(['tmRipple', '波纹删除时段', 'Shift Del'], ['tmKeep', '只保留时段…'])
  items.push(['tmInsert', '在播放头插入素材或空隙…'])
  menu(x, y, items)
}
function tmEffect(info) {
  if (!info.count) return '<strong>尚未调整</strong><br>修改帧数或移动锚点后，这里会显示受影响的片段和轨道。'
  const tracks = info.tracks.map((i) => '轨 ' + (i + 1)).join('、')
  const list = info.ids.map(clip).filter(Boolean)
  const names = [...new Set(list.map((c) => name(c).replace(/\s+/g, ' ').slice(0, 18)))].slice(0, 4)
  return (
    '<strong>' +
    info.count +
    ' 个片段</strong> · ' +
    esc(tracks || '无轨道变化') +
    ' · 工程 ' +
    tc(info.duration, false) +
    '<div class="cut" title="' +
    esc(names.join('、')) +
    '">' +
    esc(names.join('、')) +
    '</div>' +
    info.warnings.map((v) => '<span class="tmWarn">' + esc(v) + '</span>').join(' ')
  )
}
function tmPlanView(factory, paint) {
  const button = $('#dialog [data-end=apply]'),
    out = $('#tmImpact')
  const revision = p.revision
  let sequence = 0,
    last = null,
    delay
  const update = () => {
    const n = ++sequence
    button.disabled = true
    clearTimeout(delay)
    delay = setTimeout(async () => {
      try {
        const command = factory()
        const data = await rpc('timePlan', { command, t: T })
        if (sequence !== n || !out.isConnected) return
        if (data.base !== revision || revision !== p.revision) throw Error('工程已改变，请重新选择')
        last = command
        out.innerHTML = tmEffect(data)
        paint(data)
        const ok = $('#tmApprove')
        if (ok) ok.closest('label').hidden = !data.protected
        button.disabled = !data.count || (data.protected && !ok?.checked)
      } catch (e) {
        if (sequence === n) out.textContent = e.message
      }
    }, 32)
  }
  update()
  return {
    update,
    get: () => {
      if (!last || button.disabled || p.revision !== revision) throw Error('工程或选区已改变，请重新选择')
      return last
    },
  }
}
const tmOptions = () => [
  ['', '取消'],
  ['apply', '应用', 'primary'],
]
async function tmRange(kind, phrase = null) {
  stop()
  const c = current(),
    insert = kind === 'insert',
    keep = kind === 'keep'
  const tracks = [...new Set(p.clips.map((c) => c.track))].sort((a, b) => b - a)
  const ids = phrase ? [phrase.id] : tmIDs(),
    ls = ids.map(clip)
  const left = insert ? T : Math.min(...ls.map((x) => x.start)),
    right = insert ? T + Math.round(hz()) : Math.max(...ls.map(end))
  const choice = modal(
    phrase ? '按对白剪辑' : insert ? '波纹插入' : keep ? '仅保留时段' : '波纹删除时段',
    '<div class="tmStack">' +
      (insert
        ? '<div class="tmPair"><label>插入内容<select id="tmAsset"><option value="">空隙</option>' +
          p.assets.map((a) => '<option value="' + esc(a.id) + '">' + esc(a.name) + '</option>').join('') +
          '</select></label><label>放入轨道<select disabled id="tmPlace">' +
          Array.from(
            { length: Math.min(64, p.tracks + 1) },
            (_, i) =>
              '<option value="' + i + '">' + (i === p.tracks ? '新建轨道' : '轨 ' + (i + 1)) + '</option>',
          ).join('') +
          '</select></label></div>'
        : '') +
      (phrase
        ? '<div class="tmQuote">' +
          esc(phrase.text) +
          '</div><div class="tmGrid"><label>处理方式<select id="tmRangeType"><option value="rippleDelete">删除选词对应的音画，后续前移</option><option value="keep">仅保留选词对应的音画</option></select></label></div>'
        : '<div class="tmPair"><label>起始帧<input id="tmA" type="number" min="0" value="' +
          left +
          '"></label><label>' +
          (insert ? '<span id="tmInsertLabel">插入时长（帧）</span>' : '末帧（含）') +
          '<input type="number" id="tmB" min="0" value="' +
          (insert ? right - left : lastFrame(right)) +
          '"></label></div>') +
      '<div id="tmRangeTime"></div><b>参与剪辑的轨道</b><div class="tmTracks">' +
      tracks
        .map((track) => {
          const list = p.clips.filter((x) => x.track === track),
            fixed = list.every((x) => x.parent)
          return (
            '<label><input type="checkbox" data-follow="' +
            track +
            '" checked ' +
            (fixed ? 'disabled' : '') +
            '>轨 ' +
            (track + 1) +
            ' · ' +
            esc(kinds[list[0].kind] || '图层') +
            (fixed ? '（随原片）' : '') +
            '</label>'
          )
        })
        .join('') +
      '</div><small>取消勾选的独立轨道保持原位。关联改字层随原片，字幕与配音一起分切。</small><label hidden class="tmWarn"><input id="tmApprove" type="checkbox">同时拆分已锁定或校对的译文。分段后将转为待校对，可撤销。</label><div id="tmImpact"></div></div>',
    tmOptions(),
  )
  const plan = tmPlanView(
    () => {
      const allowReflow = $('#tmApprove').checked,
        excludeTracks = $$('[data-follow]:not(:checked)').map((n) => +n.dataset.follow)
      if (phrase)
        return tmSeq(
          $('#tmRangeType').value,
          { from: phrase.from, to: phrase.to, allowReflow, excludeTracks },
          ids,
        )
      return tmSeq(
        kind,
        {
          start: +$('#tmA').value,
          [insert ? 'len' : 'end']: insert?+$('#tmB').value:$('#tmB').valueAsNumber+1,
          allowReflow,
          excludeTracks,
          ...(insert && $('#tmAsset').value
            ? { asset: $('#tmAsset').value, track: +$('#tmPlace').value }
            : {}),
        },
        [],
      )
    },
    (v) => {
      $('#tmRangeTime').textContent = v.range
        ? tc(v.range[0]) + '  —  ' + tc(lastFrame(v.range[1])) + '  ·  ' + (v.range[1] - v.range[0]) + ' 帧'
        : ''
    },
  )
  if (insert)
    $('#tmAsset').onchange = () => {
      const a = asset($('#tmAsset').value)
      $('#tmPlace').disabled = !a
      $('#tmPlace').value = a?.kind === 'audio' ? 0 : 1
      $('#tmB').min = a ? 0 : 1
      $('#tmB').value = a ? 0 : Math.round(hz())
      $('#tmInsertLabel').textContent = a ? '帧数 · 0 使用完整素材' : '插入时长（帧）'
      plan.update()
    }
  $('#form').oninput = plan.update
  if ((await choice) === 'apply') {
    const op = plan.get()
    if (phrase) await ldCommit(op)
    else await edit(op, { keep: true })
    seek(
      clamp(
        op.change.kind === 'keep' ? 0 : phrase ? phrase.start : op.change.start,
        0,
        Math.max(0, dur() - 1),
      ),
    )
  }
}
async function tmAction(k, b) {
  const c = current(),
    ids = tmIDs(),
    short = (kind, data) => edit(tmSeq(kind, data, ids), { keep: true })
  if (k === 'tmMenu') {
    const rect = b?.getBoundingClientRect() || $('#edits').getBoundingClientRect()
    return tmMenu(rect.left, rect.top + 30)
  }
  if (k === 'tmSpeed' && tmMedia(c)) return tmSpeed(c)
  if (k === 'tmGroup' || k === 'tmUngroup') return short(k === 'tmGroup' ? 'group' : 'ungroup')
  if (k === 'tmDetach') return edit(tmSeq('detach', {}, [c.id]), {keep:true})
  if (k === 'tmReverse')
    return edit({ op: 'retime', id: c.id, change: { reverse: !tmBack(c), follow: false } }, { keep: true })
  if (k === 'tmInsert') return tmRange('insert')
  if (!c) return
  if (k === 'tmRipple' || k === 'tmKeep') return tmRange(k === 'tmRipple' ? 'rippleDelete' : 'keep')
  const data = {
    tmSlip: ['滑移源片', '源入出点同时移动，时间线位置不动。正数取更晚的画面。', 1],
    tmRoll: ['滚动修剪', '正数向后移动切点，后一段缩短。两段总时长不变。', 1],
    tmTransition: [
      '交叉溶解',
      '使用切点前后未用的素材交接画面与声音。没有余量时可改用重叠。',
      Math.max(2, Math.round(hz() / 3)),
    ],
    tmHold: ['插入定格', '保留播放头所在的画面。定格内原声静音，继续播放后恢复。', Math.round(hz())],
  }[k]
  if (!data) return
  const [title, tip, value] = data
  const choice = modal(
    title,
    '<div class="tmStack"><small>' +
      tip +
      '</small><label>帧数<input type="number" id="tmDelta" value="' +
      value +
      '"></label>' +
      (k === 'tmTransition'
        ? '<label><input type="checkbox" id="tmOverlap">重叠两段并提前后续片段，缩短工程时长</label>'
        : '') +
      (k === 'tmHold'
        ? '<label><input type="checkbox" id="tmFollow" checked> 同步内部图层与字幕</label>'
        : '') +
      '<div id="tmImpact"></div></div>',
    tmOptions(),
  )
  const plan = tmPlanView(
    () => {
      const n = +$('#tmDelta').value
      return k === 'tmHold'
        ? { op: 'retime', id: c.id, change: { hold: [T, n], ripple: true, follow: $('#tmFollow').checked } }
        : k === 'tmTransition'
          ? tmSeq('transition', { len: n, overlap: $('#tmOverlap').checked }, ids)
          : tmSeq(k === 'tmSlip' ? 'slip' : 'roll', { delta: n }, ids)
    },
    () => {},
  )
  $('#form').oninput = plan.update
  if ((await choice) === 'apply') return edit(plan.get(), { keep: true })
}

async function tmSpeed(c) {
  stop()
  const rev = p.revision
  const init = await rpc('timePlan', { id: c.id, t: T })
  if (p.revision !== rev || c.id !== sel) return
  let pins = init.pins.map((q) => q.slice()),
    dirty = false,
    activeIndex = 0,
    reset = false
  const buttons = [
    ['', '取消'],
    ['apply', '应用变速', 'primary'],
  ]
  const choice = modal(
    '速度与时间曲线',
    '<div class="tmStack tmDesk"><div class="tmSummary"><b class="cut">' +
      esc(name(c)) +
      '</b>' +
      space +
      '<span>原时长  ' +
      tc(c.len) +
      '</span><i>→</i><strong id="tmTotal"></strong></div>' +
      '<div class="tmKnobs"><label>平均速度  ×<input type="number" step="0.05" min="0.01" max="64" id="tmRate"></label><label>时长  ·  帧<input type="number" min="1" id="tmLength"></label><label title="源片入点和出点使用工程帧率。出点不含这一帧">源入点<input type="number" id="tmLow" min="0"></label><label>源出点<input type="number" id="tmHigh" max="' +
      init.sourceFrames +
      '"></label><label>画面采样<select id="tmSampler"><option value="flow">光流补帧</option><option value="nearest">邻帧 · 快速</option></select></label></div>' +
      '<div class="tmTools"><b>时间映射</b><span id="tmHint">双击加点</span><label class="tmVelocity"><input id="tmVelocity" type="checkbox">速度参考线</label>' +
      space +
      '<button class="small" id="tmAdd">＋ 锚点</button><button class="small" id="tmDrop">移除</button><button class="small" id="tmPause" title="在选中锚点插入半秒定格">停住</button><button class="small" id="tmReturn" title="从末端折回上一段的起点">＋ 折返</button><button class="small" id="tmFull" title="从原片第一帧到最后一帧重新映射这些锚点，恢复超出范围的关联层">整段原片</button><button class="small" id="tmReset">恢复原速</button></div>' +
      '<div id="tmPlot"><svg viewBox="0 0 720 174" preserveAspectRatio="none" aria-label="横轴为输出时间，纵轴为源帧"></svg><small id="tmRead"></small></div>' +
      '<div class="tmTools"><label><input type="checkbox" id="tmBack"> 反向</label><label><input type="checkbox" id="tmSmooth"> 平滑过渡</label><span>上行正放 · 平段定格 · 下行倒放</span>' +
      space +
      '<label>输出帧 <input type="number" id="tmPinTime"></label><label>源帧 <input type="number" step="0.1" id="tmPinSrc"></label></div>' +
      '<div class="tmTools tmFollow"><label><input type="checkbox" checked id="tmRipple"> 波纹移动后续片段</label><label><input type="checkbox" id="tmFollow" checked> 同步片段内的字幕与独立图层</label>' +
      space +
      '<span>原声自动保调</span></div>' +
      '<div id="tmImpact"></div></div>',
    buttons,
    true,
  )
  const el = (s) => $('#tm' + s),
    round = (x) => Math.round(x * 1000) / 1000
  const plot = $('#tmPlot svg')
  const length = () => pins.at(-1)[0],
    lo = () => Math.min(...pins.map(v=>v[1])),
    hi = () => Math.max(...pins.map(v=>v[1])),
    distance=()=>pins.reduce((s,v,i)=>s+(i?Math.abs(v[1]-pins[i-1][1]):0),0)
  let dragRange=null
  const floor=()=>dragRange?.[0]??lo(),span=()=>dragRange?.[1]??Math.max(1,hi()-lo())
  const x = (t) => 24 + (672 * t) / length(),
    y = (f) => 153 - ((f - floor()) * 132) / span()
  let samples = init.curve
  const draw = () => {
    const path = samples.map(([t, f], i) => (i ? 'L' : 'M') + x(t) + ' ' + y(f)).join(' ')
    const top = Math.max(1, ...samples.map((q) => Math.abs(q[2] || 0)))
    const velocity =
      el('Velocity').checked && samples[0].length > 2
        ? '<path fill="none" stroke="#a3bdfa" stroke-opacity=".85" stroke-width="1.6" stroke-dasharray="3 2" d="' +
          samples
            .map(([t, , v], i) => (i ? 'L' : 'M') + x(t) + ' ' + (153 - (122 * Math.abs(v)) / top))
            .join(' ') +
          '"/><text x="691" y="18" text-anchor="end">' +
          round(top) +
          '×</text>'
        : ''
    const marks = pins
      .map(
        ([t, f], i) =>
          '<g data-pin="' +
          i +
          '" transform="translate(' +
          x(t) +
          ',' +
          y(f) +
          ')"><circle r="12" fill="transparent"/><circle r="5.4" stroke="#78e5c2" stroke-width="2" fill="' +
          (i === activeIndex ? '#78e5c2' : '#1b3835') +
          '"/></g>',
      )
      .join('')
    const guides = [1, 2, 3]
      .map((i) => '<path d="M' + (24 + 168 * i) + ' 17V153M24 ' + (21 + 33 * i) + 'H696"/>')
      .join('')
    const token = (t) => clamp(Math.round(t), 0, length())
    const now = [clamp((init.at-c.start)*length()/c.len,0,length())]
    plot.innerHTML =
      '<g stroke="#323942" stroke-width="1" fill="none"><rect x="24" y="21" width="672" height="132"/>' +
      guides +
      '</g><path d="M' +
      x(now[0]) +
      ' 14V158" stroke-width="1.5" stroke="#eac07b" stroke-dasharray="4 4"/><path d="' +
      path +
      ' L696 153 H24Z" fill="#78e5c210"/><path d="' +
      path +
      '" fill="none" stroke="#78e5c2" stroke-width="2.25"/>' +
      velocity +
      marks +
      '<text x="24" y="169">0</text><text x="696" y="169" text-anchor="end">' +
      token(length()) +
      ' 帧</text>'
    const point = pins[activeIndex]
    const outer = !activeIndex || activeIndex === pins.length - 1
    el('Drop').disabled = outer
    el('PinTime').disabled = outer
    el('PinSrc').disabled = false
    el('PinTime').value = point[0]
    el('PinSrc').value = round(point[1])
    el('Total').textContent = tc(length())
    el('Length').value = length()
    el('Rate').value = round(distance() / length())
    el('Low').value = round(lo())
    el('High').value = round(hi())
    el('Full').disabled = lo() === 0 && hi() === init.sourceFrames
    el('Low').title = '入点前还有 ' + round(lo()) + ' 帧'
    el('High').title = '出点后还有 ' + round(init.sourceFrames - hi()) + ' 帧'
    el('Back').checked = pins.find(v=>v[1]!==pins[0][1])?.[1]<pins[0][1]
    el('Return').disabled=!distance()||pins.length>=2048
    el('Pause').disabled=pins.length>=2048
    el('Read').style.left = el('Back').checked ? 'auto' : '46px'
    el('Read').style.right = el('Back').checked ? '46px' : 'auto'
    el('Read').textContent = '源帧 ' + round(point[1]) + '   /   输出 ' + point[0]
  }
  el('Velocity').onchange = draw
  el('Sampler').value = init.sampling
  el('Smooth').checked = init.smooth
  draw()
  const plan = tmPlanView(
    () => ({
      op: 'retime',
      id: c.id,
      change: {
        ...(reset
          ? { reset: true }
          : dirty
            ? { pins: pins.map((q) => q.slice()) }
            : { reverse: el('Back').checked }),
        sampling: el('Sampler').value,
        smooth: el('Smooth').checked,
        ripple: el('Ripple').checked,
        follow: el('Follow').checked,
      },
    }),
    (data) => {
      samples = data.map.curve
      draw()
    },
  )
  function changed() {
    dirty = true
    reset = false
    samples = pins
    draw()
    plan.update()
  }
  function point(i, t, f) {
    const time=(!i||i===pins.length-1)?pins[i][0]:clamp(Math.round(t),pins[i-1][0]+1,pins[i+1][0]-1)
    pins[i]=[time,clamp(round(f),0,init.sourceFrames)]
    changed()
  }
  const position = (e) => {
    const rect = plot.getBoundingClientRect()
    return [
      clamp((((e.clientX - rect.x) / rect.width) * 720 - 24) / 672, 0, 1) * length(),
      floor() + clamp((153 - ((e.clientY - rect.y) / rect.height) * 174) / 132, 0, 1) * span(),
    ]
  }
  let dragging = null
  plot.onpointerdown = (e) => {
    const key = e.target.closest('[data-pin]')
    if (!key) return
    activeIndex = Number(key.dataset.pin)
    dragging = activeIndex
    dragRange=[floor(),span()]
    plot.setPointerCapture(e.pointerId)
    draw()
  }
  plot.onlostpointercapture = () => {dragging=null;dragRange=null;draw()}
  plot.onpointermove = (e) => {
    const [t, f] = position(e)
    if (dragging != null) return point(dragging, t, f)
    const q = samples.reduce((a, b) => (Math.abs(t - a[0]) < Math.abs(t - b[0]) ? a : b))
    el('Read').textContent =
      '输出 ' + Math.round(t) + '  ·  源 ' + round(q[1]) + (q.length > 2 ? '  ·  ' + round(q[2]) + '×' : '')
  }
  function add(t, f) {
    const i = pins.findIndex((p) => p[0] > t)
    if (i <= 0 || pins[i][0] - pins[i - 1][0] < 2) return
    activeIndex = i
    pins.splice(i, 0, [0, 0])
    point(i, t, f)
  }
  plot.ondblclick = (e) => {
    if (!e.target.closest('[data-pin]')) add(...position(e))
  }
  el('Add').onclick = () => {
    let max = 0,
      idx = 1
    for (let i = 1; i < pins.length; i++)
      if (pins[i][0] - pins[i - 1][0] > max) {
        max = pins[i][0] - pins[i - 1][0]
        idx = i
      }
    const at = pins[idx - 1][0] + max / 2
    const q = samples.reduce((a, b) => (Math.abs(at - a[0]) < Math.abs(at - b[0]) ? a : b))
    add(at, samples === pins ? (pins[idx - 1][1] + pins[idx][1]) / 2 : q[1])
  }
  el('Return').onclick=()=>{
    const [t,f]=pins.at(-1)
    let i=pins.length-1
    while(i>0&&pins[i-1][1]===f)--i
    if(!i)return
    const sign=Math.sign(f-pins[i-1][1]), edge=pins[i][0]
    while(i>0&&Math.sign(pins[i][1]-pins[i-1][1])===sign)--i
    pins.push([t+edge-pins[i][0],pins[i][1]])
    activeIndex=pins.length-1
    changed()
  }
  el('Pause').onclick=()=>{
    const [t,f]=pins[activeIndex],delay=Math.max(1,Math.round(hz()/2))
    for(let j=activeIndex+1;j<pins.length;j++)pins[j][0]+=delay
    pins.splice(++activeIndex,0,[t+delay,f])
    changed()
  }
  el('Drop').onclick = () => {
    pins.splice(activeIndex, 1)
    activeIndex--
    changed()
  }
  el('Reset').onclick = () => {
    pins = [
      [0, init.sourceIn],
      [Math.max(1, Math.round(init.sourceOut - init.sourceIn)), init.sourceOut],
    ]
    activeIndex = 0
    reset = true
    dirty = false
    samples = pins
    draw()
    plan.update()
  }
  el('PinTime').onchange = el('PinSrc').onchange = () =>
    point(activeIndex, +el('PinTime').value, +el('PinSrc').value)
  el('Back').onchange = () => {
    const n = length()
    pins = pins.reverse().map(([t, f]) => [n - t, f])
    activeIndex = pins.length - 1 - activeIndex
    if (dirty || reset || init.passes?.length>1) changed()
    else {
      samples = pins
      draw()
      plan.update()
    }
  }
  for (const k of ['Smooth', 'Sampler', 'Ripple', 'Follow']) el(k).onchange = plan.update
  el('Rate').onchange = el('Length').onchange = (e) => {
    const len = Math.max(
      pins.length - 1,
      Math.round(
        e.target === el('Rate') ? distance() / clamp(+el('Rate').value, 0.01, 64) : +el('Length').value,
      ),
    )
    const old = length()
    pins.forEach(
      (q, i) =>
        (q[0] = clamp(Math.round((q[0] * len) / old), i ? pins[i - 1][0] + 1 : 0, len - pins.length + 1 + i)),
    )
    changed()
  }
  el('Full').onclick = () => {
    el('Low').value = 0
    el('High').value = init.sourceFrames
    el('High').onchange()
  }
  el('Low').onchange = el('High').onchange = () => {
    const a = +el('Low').value,
      b = +el('High').value
    if (!(a >= 0 && a < b && b <= init.sourceFrames)) {
      draw()
      $('#tmImpact').textContent =
        '请输入 0 至 ' + init.sourceFrames + ' 帧之间的有效范围，入点必须早于出点。'
      return
    }
    const l = lo(),
      h = hi()
    pins = pins.map(([t, f]) => [t, a + (b - a) * (h === l ? t / length() : (f - l) / (h - l))])
    changed()
  }
  if ((await choice) === 'apply' && p.revision === rev) {
    const op = plan.get()
    await edit(op)
    const target = clip(c.id)||current()
    if (target) seek(clamp(tmAt(target, Math.round(init.source)), target.start, end(target) - 1))
  }
}
