// Audio clock owns picture time. Parameter changes replace only the queued
// sound at that absolute sample, with a short ramp between the two renders.
const mxDesk = {
  open: false,
  scope: 'clip',
  tab: 'levels',
  scrub: false,
  meters: null,
  target: -16,
  listen: null,
  take: '',
  half: 12000,
  point: null,
}
function mxCan(c) {
  return !!c?.inside?.audio || c && ['audio', 'video'].includes(c.kind) && (asset(c.asset)?.audio || c.alignment)
}
function mxEligible(c) {
  return mxCan(c) || c?.kind === 'video'
}
function mxActive(c = current()) {
  return mxDesk.open && mxEligible(c)
}
function mxReset() {
  Object.assign(mxDesk, { open: false, scope: 'clip', tab: 'levels', point: null, meters: null, take: '' })
  mxDesk.graphRef = null
  mxWaveJob.clear()
  mxKill()
}
const mxWaveJob = new Map()
let mxWaveCount = 0
function mxQueue() {
  while (mxWaveCount < 2 && mxWaveJob.size) {
    const [node, task] = mxWaveJob.entries().next().value
    mxWaveJob.delete(node)
    if (!node.isConnected) continue
    mxWaveCount++
    task()
      .catch(() => {})
      .finally(() => {
        mxWaveCount--
        mxQueue()
      })
  }
}
function mxWave(node, c, box) {
  if (!mxCan(c) || state.missing.includes(c.asset)) return
  const x = Math.max(0, Math.floor(-box.left - 184)),
    width = Math.ceil(Math.min(box.width, innerWidth - box.left + 184) - x)
  if (width <= 1 || box.width < 22) return
  node.style.left = x + 'px'
  node.style.width = width + 'px'
  const w = Math.min(3000, width),
    h = 36
  node.width = w
  node.height = h
  const sample = (x) => Math.round(((c.start + (c.len * x) / box.width) * 48000) / hz())
  mxWaveJob.set(node, async () => {
    const data = new Uint8Array(
      await rpc('mixWave', { id: c.id, from: sample(x), until: sample(x + width), width: w }, true),
    )
    if (!node.isConnected || !data.length) return
    const ctx = node.getContext('2d')
    ctx.fillStyle = '#7fe4d5'
    for (let j = 0; j < data.length; j++) {
      const a = Math.min(18, Math.max(1, Math.round((data[j] / 255) * 25)))
      ctx.fillRect(j, 18 - a, 1, a * 2)
    }
  })
  mxQueue()
}
function mxPacket(data, at, fade = 0, tail = false) {
  if (!data.length) return
  const b = audioCtx.createBuffer(2, data.length / 2, 48000)
  for (let i = 0; i < 2; i++) {
    const d = b.getChannelData(i)
    for (let j = 0; j < d.length; j++) d[j] = data[j * 2 + i]
  }
  const src = audioCtx.createBufferSource(),
    g = audioCtx.createGain()
  src.buffer = b
  src.connect(g)
  g.connect(audioCtx.destination)
  const time = Math.max(at, audioCtx.currentTime + 0.002)
  if (time >= at + b.duration) return
  if (fade > 0) {
    g.gain.setValueAtTime(0, time)
    g.gain.linearRampToValueAtTime(1, time + fade)
  }
  if (tail && time + fade < at + b.duration - 0.006) {
    g.gain.setValueAtTime(1, at + b.duration - 0.005)
    g.gain.linearRampToValueAtTime(0, at + b.duration)
  }
  src.mx = { at, g }
  src.onended = () => {
    audioSrc = audioSrc.filter((a) => a !== src)
    src.disconnect()
    g.disconnect()
  }
  src.start(time, time - at)
  audioSrc.push(src)
}
function mxFade(t, d = 0.008) {
  for (const src of audioSrc) {
    if (src.mx.retired) continue
    src.mx.retired = true
    const g = src.mx.g.gain
    try {
      if (src.mx.at >= t) {
        src.stop()
        continue
      }
      g.cancelAndHoldAtTime(t)
      g.linearRampToValueAtTime(0, t + d)
      src.stop(t + d)
    } catch {
      try {
        src.stop()
      } catch {}
    }
  }
}
let mxScrubStamp = 0,
  mxLastScrub = 0
function mxKill() {
  clearTimeout(scheduleAudio)
  mxDesk.listen = null
  ++mxScrubStamp
  if (audioCtx) mxFade(audioCtx.currentTime, 0.004)
}
function mxSeekSound() {
  if (playing || previewMute || !mxDesk.scrub || performance.now() - mxLastScrub < 62) return
  mxLastScrub = performance.now()
  const stamp = ++mxScrubStamp
  const start = T
  audioCtx ??= new AudioContext({ sampleRate: 48000 })
  audioCtx
    .resume()
    .then(() =>
      rpc(
        'sound',
        {
          t: start,
          until: start + Math.max(1, Math.round(hz() * 0.09)),
          assistant: agentKey(),
          language: ldPreview(),
        },
        true,
      ),
    )
    .then((data) => {
      if (playing || stamp !== mxScrubStamp || previewMute || !mxDesk.scrub) return
      const t = audioCtx.currentTime + 0.005
      mxFade(t)
      mxPacket(new Float32Array(data), t, 0.005, true)
    })
    .catch(() => {})
}
async function mxClock(id, from) {
  if (id !== playingId) return null
  mxKill()
  if (previewMute) return null
  const d = mxDesk
  const clk = { serial: 0, draft: null, next: from, last: 0 }
  d.listen = clk
  const alive = () => d.listen === clk && id === playingId
  const when = (n) =>
    clk.origin + (Math.round((n * 48000) / hz()) - Math.round((from * 48000) / hz())) / 48000
  const render = async (n, swap = false) => {
    if (!alive() || n >= dur()) return
    const serial = clk.serial
    const m = Math.min(dur(), n + Math.max(2, Math.round(hz() * (p.dubbed ? 2.5 : 1))))
    const b = new Float32Array(
      await rpc(
        'sound',
        { t: n, until: m, assistant: agentKey(), language: ldPreview(), draft: clk.draft },
        true,
      ),
    )
    if (!alive() || serial !== clk.serial) return
    clk.origin ??= audioCtx.currentTime + 0.026
    let at = when(n)
    if (swap) {
      if (when(m) < audioCtx.currentTime + 0.055 && m < dur()) return render(T, true)
      mxFade(Math.max(at, audioCtx.currentTime + 0.002), 0.012)
    }
    mxPacket(b, at, swap ? 0.012 : n === from ? 0.004 : 0, m === dur())
    clk.next = m
    clearTimeout(scheduleAudio)
    if (m < dur())
      scheduleAudio = setTimeout(
        () => render(m).catch(fail),
        Math.max(1, (when(m) - audioCtx.currentTime - (p.dubbed ? 1.45 : 0.5)) * 1000),
      )
  }
  // Coalesce slider gestures while an earlier parameter version is rendering.
  clk.request = (draft) => {
    clk.draft = draft
    clk.dirty = true
    if (clk.busy || !clk.origin) return
    async function drain() {
      clk.busy = true
      try {
        while (alive() && clk.dirty) {
          clk.dirty = false
          ++clk.serial
          clearTimeout(scheduleAudio)
          const pos = Math.max(0, audioCtx.currentTime - clk.origin)
          const at = Math.min(dur() - 1, from + Math.ceil((pos + 0.012) * hz()))
          await render(at, true)
        }
      } finally {
        clk.busy = false
      }
    }
    drain().catch((e) => {
      if (alive()) {
        stop()
        fail(e)
      }
    })
  }
  await render(from)
  if (clk.dirty) clk.request(clk.draft)
  return clk.origin
}
function mxLevels() {
  $('#mxGraph')?.playhead?.()
  const time = audioCtx?.currentTime
  const src = audioSrc.find((s) => !s.mx.retired && time >= s.mx.at && time < s.mx.at + s.buffer.duration)
  const ch = $('#mxMeter')
  if (!ch || !src) return
  for (let k = 0; k < 2; k++) {
    const data = src.buffer.getChannelData(k)
    const end = Math.min(data.length, 1 + Math.round((time - src.mx.at) * 48000))
    let m = 0
    for (let j = Math.max(0, end - 2400); j < end; j++) m = Math.max(m, Math.abs(data[j]))
    const i = ch.children[k],
      db = Math.max(-60, 20 * Math.log10(Math.max(1e-6, m)))
    i.querySelector('b').style.width = 100 + (db * 100) / 60 + '%'
    i.querySelector('output').textContent = db <= -60 ? '−∞' : db.toFixed(1)
    i.classList.toggle('hot', db >= 0)
  }
}

const mxProps = {
  db: ['增益 dB', -60, 18, 0.1, 0],
  pan: ['声像', -1, 1, 0.01, 0],
  width: ['立体宽度', 0, 2, 0.01, 1],
  point: ['包络 dB', -60, 18, 0.1, 0],
  hp: ['低切 Hz', 20, 500, 1, 80],
  low: ['低频 dB', -15, 15, 0.1, 0],
  mid: ['中频 dB', -15, 15, 0.1, 0],
  frequency: ['中心 Hz', 100, 12000, 10, 2400],
  q: ['带宽 Q', 0.25, 8, 0.05, 1],
  high: ['高频 dB', -15, 15, 0.1, 0],
  voice: ['对白', -1, 1, 0.01, 0],
  threshold: ['阈值 dB', -60, 0, 1, -20],
  ratio: ['压缩比', 1, 20, 0.1, 1],
  attack: ['启动 ms', 1, 100, 1, 12],
  release: ['释放 ms', 20, 400, 1, 150],
  duckDb: ['压低 dB', 0, 30, 0.5, 10],
  ceiling: ['上限 dBTP', -12, -0.1, 0.1, -1],
}
function mxSummary(s) {
  if (!s) return '原始设置'
  const out = []
  for (const [k, v] of Object.entries(s)) {
    if (k !== 'ceiling' && mxProps[k] && v != null && v !== mxProps[k][4])
      out.push(mxProps[k][0] + ' ' + round(v))
  }
  if (s.ceiling != null) out.push('真峰值上限 ' + round(s.ceiling) + ' dBTP')
  if (s.solo) out.push('独听')
  if (s.mute) out.push('静音')
  if (s.delay) out.push('延时 ' + s.delay + ' 个采样')
  if (s.keys?.length) out.push(s.keys.length + ' 个包络点')
  if (s.duckTrack >= 0) out.push('轨道 ' + (s.duckTrack + 1) + ' 触发闪避')
  return out.join(' · ') || '原始设置'
}
function mxScope(c) {
  return mxDesk.scope === 'clip' ? c.strip || {} : p.console?.[mxDesk.scope === 'track' ? c.track : -1] || {}
}
function mxCmd(c, change) {
  return { op: 'mix', id: c.id, t: T, change: { scope: mxDesk.scope, ...change } }
}
function mxSend(cmd, soft = false) {
  if (agentKey()) {
    toast('请先采纳或退出助手试改，再调整声音')
    return Promise.resolve(false)
  }
  mxDesk.meters = null
  const preview = mxDesk.listen
  return serial(async () => {
    const res = await rpc('edit', { ops: [cmd], base: p.revision, delta: true })
    if (res?.delta && (res.base !== p.revision || !clip(res.id))) return accept(await rpc('state'))
    const ok = accept(res, {
      keep: !cmd.change.camera,
      soft,
      mix: !cmd.change.camera && !!res?.delta,
      labels: !!(
        cmd.change.point != null ||
        cmd.change.unkey ||
        cmd.change.pin ||
        cmd.change.sync ||
        cmd.change.unlink ||
        cmd.change.bypass != null ||
        cmd.change.reset ||
        ['solo', 'mute', 'delay'].some((k) => k in (cmd.change.set || {}))
      ),
    })
    preview?.request(null)
    if (!soft && mxDesk.open) mxLevels()
    return ok
  }).catch((e) => {
    preview?.request(null)
    inspector()
    throw e
  })
}
function mxSet(c, values) {
  return mxSend(mxCmd(c, { set: values }))
}
const mxTab = (id, name, on, title) => btn(id, '', name, title || name, on ? 'on' : '')
function mxKnob(s, k) {
  const [label, min, max, step, def] = mxProps[k],
    v = round(s[k] ?? def)
  return `<div class="mxKnob"><label for="mx_${k}" title="双击滑杆或标签还原">${label}</label><input aria-label="${label}" data-mx="${k}" type="range" id="mx_${k}" min="${min}" max="${max}" step="${step}" value="${v}" style="--v:${(100 * (v - min)) / (max - min)}%"><input data-mx="${k}" aria-label="${label}数值" type="number" min="${min}" max="${max}" step="${step}" value="${v}"></div>`
}
function mxPanel(c) {
  const d = mxDesk,
    s = mxScope(c),
    isClip = d.scope === 'clip',
    isMain = d.scope === 'master'
  if (!mxCan(c)) {
    d.scope = 'clip'
    d.tab = 'sync'
    return (
      '<div class="mxPanel mxAligning"><section><h3>为无声视频配上录音</h3><small>找到画面的起始动作，输入外录里同一声音的秒数，或拖动波形试听后设点。再设一点可以校正时钟。</small></section>' +
      mxAlignPanel(c) +
      '</div>'
    )
  }
  if (d.tab === 'sync' && (!isClip||c.inside)) d.tab = 'levels'
  const knobs = (...keys) => keys.map((k) => mxKnob(s, k)).join('')
  const muted = isClip ? c.muted : s.mute
  const eq = d.tab === 'eq'
  let html = `<div class="mxPanel${d.tab === 'sync' ? ' mxAligning' : ''}"><section class="mxTop">
 <div class="mxScope">${mxTab('mxClip', '片段', isClip)}${mxTab('mxTrack', '轨道 ' + (c.track + 1), d.scope === 'track')}${mxTab('mxMaster', '总线', isMain, '所有音轨与配音叠加之后')}</div>
 <div class="row"><span class="cut" title="${esc(name(c))}">${isClip ? esc(name(c)) : isMain ? '最终混音' : '轨道 ' + (c.track + 1) + ' 上的声音'}</span>${space}
 ${isMain ? '' : mxTab('mxSolo', '独听', s.solo, '只听选中的片段或轨道')}${mxTab('mxMute', '静音', muted)}${btn('mxReset', 'undo', '', '重置当前声道，保留同步关系')}</div>
 <div class="mxOut"><div id="mxMeter">${['L', 'R'].map((k) => `<div><small>${k}</small><i><b></b></i><output>−∞</output></div>`).join('')}</div><small>输出<br>dBFS</small></div>
 ${knobs('db', 'pan')}</section>
 <div class="mxNav">${mxTab('mxLevels', '混音', d.tab === 'levels')}${mxTab('mxEq', '均衡', eq)}${mxTab('mxDynamic', '动态', d.tab === 'dynamic')}${isClip&&!c.inside ? mxTab('mxSync', '对齐', d.tab === 'sync', '关联外部录音或多机位视频') : ''}</div>`
  if (d.tab === 'levels') {
    const view =
      d.meters?.revision === p.revision && d.meters.id === c.id && d.meters.scope === d.scope
        ? d.meters
        : null
    html += `<section>${knobs('width')}
 <div class="row"><h3>音量包络</h3>${space}<small>${isClip ? '随原片' : '随时间线'}</small>${btn('mxPrev', 'prev', '', '上一个包络点', '', !s.keys?.length)}${btn('mxMark', 'key', '', '在播放头添加或移除包络点', '', isClip && !active(c))}${btn('mxNext', 'next', '', '下一个包络点', '', !s.keys?.length)}</div>
 <div class="mxAuto"><canvas id="mxGraph" aria-label="音量包络曲线"></canvas><i hidden></i></div><small id="mxRead">点击加点 · 拖动调整 · 右键删除</small>
 ${!isClip || active(c) ? mxKnob({ point: 0 }, 'point') : '<small>移动播放头到片段内即可设点</small>'}</section>
 <section><div class="row"><h3>综合响度</h3>${space}<select id="mxTarget" aria-label="目标响度">${option(
   [-14, -16, -18, -23, -24].map((n) => [n, n + ' LUFS']),
   d.target,
 )}</select>${btn('mxMeasure', '', view ? '重测' : '测量', '测量当前范围的综合响度与真峰值', 'alt')}</div>
 ${view ? `<div class="row mxResult"><span>${view.lufs == null ? '低于门限' : round(view.lufs) + ' LUFS'}</span><span>${round(view.dbtp)} dBTP</span>${space}${view.lufs != null ? btn('mxApply', '', '匹配', '按实测写入当前增益', 'primary') : ''}</div>${view.lufs != null && view.dbtp + view.gainDb - view.base > 0 ? '<small class="mxWarn">提升后可能过载，请在总线启用限幅。</small>' : ''}` : '<small>按所选范围测量，匹配后可继续调整。</small>'}
 ${isMain ? `<div class="row"><h3>真峰值限幅</h3>${space}${mxTab('mxCeiling', s.ceiling == null ? '开启' : '已开启', s.ceiling != null)}</div>${s.ceiling != null ? knobs('ceiling') : ''}` : ''}</section>`
    if (isClip)
      html += `<section class="mxOffer"><div class="row"><div class="flex"><h3>${c.alignment ? '同步录音' : '录音与机位'}</h3><small>${c.alignment ? esc(asset(c.alignment.asset)?.name) : '匹配原声，校正时差和漂移'}</small></div>${btn('mxSync', 'audio', c.alignment ? '调整' : '对齐', '比对两路波形', 'alt')}</div></section>`
  } else if (eq) {
    html += `<section><div class="row"><h3>低切滤波</h3>${space}${mxTab('mxHp', s.hp ? '已开启' : '开启', s.hp > 0)}</div>${s.hp ? knobs('hp') : ''}</section><section><h3>参数均衡</h3>${knobs('low', 'mid', 'frequency', 'q', 'high')}<small>低频 120 Hz · 高频 8.5 kHz · 双击还原</small></section>`
  } else if (d.tab === 'dynamic') {
    const tracks = [...new Set(p.clips.filter(mxCan).map((v) => v.track))].filter((t) => t !== c.track)
    html += `<section><div class="row"><h3>中央对白</h3>${space}${mxTab('mxReduce', '减弱', s.voice < 0)}${mxTab('mxFocus', '突出', s.voice > 0)}</div>${knobs('voice')}<small>负值保留环境，正值突出居中人声。</small></section>
 <section><h3>压缩器</h3>${knobs('ratio', 'threshold', 'attack', 'release')}</section>
 ${isMain ? '' : `<section><div class="row"><h3>自动闪避</h3>${space}<select aria-label="触发轨" id="mxDuck">${option([[-1, '关闭'], ...tracks.map((i) => [i, '跟随轨道 ' + (i + 1)])], s.duckTrack ?? -1)}</select></div>${s.duckTrack >= 0 ? knobs('duckDb') : '<small>另一轨有人声时自动压低本轨。</small>'}</section>`}`
  } else html += mxAlignPanel(c)
  return (
    html +
    `<section class="mxFoot">${mxTab('mxScrub', '拖动回听', d.scrub, '拖动时间尺时短暂试听落点')}<small>48 kHz · 立体声</small></section></div>`
  )
}
function mxAlignPanel(c) {
  const d = mxDesk,
    s = c.strip || {},
    a = c.alignment
  const takes = p.assets.filter((q) => q.audio && q.id !== c.asset)
  if (!takes.some((q) => q.id === d.take) || d.owner !== c.id) {
    d.take = a?.asset || takes[0]?.id || ''
    d.owner = c.id
  }
  const using = a && d.take === a.asset
  const reference = asset(c.asset)?.audio
  const cam = asset(d.take)?.kind === 'video'
  const select = `<div class="row"><h3>外录与机位</h3>${space}${btn('mxImport', 'plus', '导入', '选择录音或带声音的视频', 'alt')}</div>`
  let html = `<section>${select}`
  if (takes.length) {
    html += `<div class="row"><select aria-label="外录素材" id="mxTake">${option(
      takes.map((a) => [a.id, a.name]),
      d.take,
    )}</select>${reference ? btn('mxAlign', '', using ? '重新对齐' : '自动对齐', '在本机按波形校准，替代本片段的原声', using ? 'alt' : 'primary') : ''}</div>`
    if (using) {
      html += `<div class="row mxSupport"><small title="${a.support ? `匹配置信度 ${Math.round(a.confidence * 100)}% · 校准残差 ${(a.residual / 48).toFixed(2)} ms` : '按人工同步点插值'}">${a.support ? `${a.support} 处匹配` : '手动对齐'}</small>${space}<small id="mxPpm"></small></div>
 <div class="mxScope">${mxTab('mxCam', reference ? '原声' : '无声', a.bypass)}${mxTab('mxRec', '外录', !a.bypass)}${reference || c.kind === 'video' ? mxTab('mxDrop', '解除', false) : ''}</div>`
    } else if (reference) html += `<small>按共同声音匹配。重叠的同源录音只播放一次。</small>`
    html += `</section><section><div class="row"><h3>手动校准</h3>${space}<select id="mxSpan" aria-label="波形范围">${option(
      [
        [144000, '6 秒'],
        [24000, '1 秒'],
        [12000, '500 ms'],
        [2400, '100 ms'],
        [480, '20 ms'],
      ],
      d.half,
    )}</select></div>
 <div class="mxCompare"><canvas id="mxDual" width="720" height="166" title="左右拖动下方波形寻找同一处声音"></canvas><small>${reference ? '原声' : '无参考声'}</small><small>外录</small></div>
 <div class="row mxSample"><label>外录秒数<input id="mxSample" step="0.000021" type="number" aria-label="外录位置（秒）" title="秒"></label>${btn('mxCue', 'play', '', '从外录落点前 0.25 秒开始试听')}${btn('mxMarkSync', '', '设同步点', '对齐到播放头。按住 Shift 点击，重新只用这一个同步点', 'alt', !active(c))}</div>
 ${
   using
     ? `<div class="row"><select id="mxAnchors" aria-label="同步点">${option(
         a.anchors.map(([x, y], i) => [i, `${(x / 48000).toFixed(3)} → ${(y / 48000).toFixed(3)} 秒`]),
         -1,
       )}</select>${btn('mxGo', 'play', '', '跳转同步点')}${btn('mxRemove', 'trash', '', '移除同步点', '', a.anchors.length < 2)}</div>`
     : ''
 }`
    if (using && cam)
      html += `<div class="row">${btn('mxAngle', 'video', '插入同步机位', '在重合区上方放置静音视频层', 'alt')}</div>`
    if (using)
      html += `<div class="row">${reference ? mxTab('mxFill', '缺口用原声', a.fallback) : ''}${mxTab('mxOne', '避免双声', !a.keepDuplicate)}</div>`
  } else html += `<small>导入另一设备的录音或带声音的视频。</small>`
  if (!mxCan(c)) return html + '</section>'
  return (
    html +
    `</section><section><div class="row"><h3>延时微调</h3>${space}<small>正值延后</small></div>
 <div class="mxDelay"><input type="number" id="mxDelay" min="-96000" max="96000" step="1" value="${s.delay || 0}" aria-label="延时采样数"><span>采样</span><input type="number" step="0.1" id="mxMs" value="${Math.round((s.delay || 0) / 0.048) / 1000}" aria-label="延时毫秒"><span>ms</span></div></section>`
  )
}

function mxUpdatePoint(c) {
  const canvas = $('#mxDual')
  if (!canvas) return
  const d = mxDesk
  let currentValue,
    busy = false,
    dirty = false
  const token = (canvas.paintId = (canvas.paintId || 0) + 1)
  async function paint() {
    if (!canvas.isConnected || token !== canvas.paintId) return
    dirty = false
    let pt
    try {
      pt = await rpc('mixPoint', { id: c.id, asset: d.take, t: T, sample: currentValue, half: d.half })
    } finally {
      busy = dirty
      if (dirty) requestAnimationFrame(() => paint().catch(fail))
    }
    if (dirty || token !== canvas.paintId || !canvas.isConnected) return
    d.point = pt
    const sample = $('#mxSample')
    if (document.activeElement !== sample) sample.value = (pt.target / 48000).toFixed(6)
    const ppm = $('#mxPpm')
    if (ppm) {
      const diff = (pt.target - pt.sample) / 48
      ppm.textContent = (diff > 0 ? '+' : '') + diff.toFixed(2) + ' ms · ' + Math.round(pt.ppm) + ' ppm'
      ppm.title = '此处外录素材时刻减原片时刻 · 当前时钟漂移'
    }
    const ctx = canvas.getContext('2d')
    ctx.clearRect(0, 0, 720, 166)
    for (const [i, v] of [pt.camera, pt.recording].entries()) {
      const y = i * 84 + 41
      ctx.fillStyle = i ? '#e8b873' : '#75dbbd'
      v.forEach((n, k) => {
        const a = Math.max(1, (n * 37) / 255)
        ctx.fillRect(2 * k, y - a, 1.6, 2 * a)
      })
    }
    ctx.fillStyle = '#efeeee'
    ctx.fillRect(359, 1, 2, 164)
    ctx.fillStyle = '#ffffff20'
    ctx.fillRect(0, 82, 720, 2)
  }
  const go = (n) => {
    currentValue = Math.round(n)
    dirty = true
    if (!busy) {
      busy = true
      requestAnimationFrame(() => paint().catch(fail))
    }
  }
  d.point = null
  busy = true
  paint().catch(fail)
  $('#mxSample').onchange = (e) => go(+e.target.value * 48000)
  canvas.onpointerdown = (e) => {
    if (e.button !== 0 || !d.point) return
    e.preventDefault()
    const start = d.point.target,
      width = canvas.clientWidth
    drag(e, (m) => go(start - ((m.clientX - e.clientX) * 2 * d.half) / width))
  }
}
// The line and point addresses come from the Rust mixer, including reverse
// playback and holds. Only the cursor and dB scale live in screen space.
function mxGraph(c) {
  const canvas = $('#mxGraph'),
    readout = $('#mxRead')
  if (!canvas) return
  const scope = mxDesk.scope
  const ref = scope + ':' + (scope === 'clip' ? c.id : scope === 'track' ? c.track : '')
  if (mxDesk.graphRef !== ref) {
    mxDesk.graphRef = ref
    mxDesk.frames = undefined
  }
  const w = canvas.clientWidth,
    h = canvas.clientHeight
  if (!w) return
  canvas.width = w * 2
  canvas.height = h * 2
  const ctx = canvas.getContext('2d')
  ctx.scale(2, 2)
  let view,
    seq = 0
  const x = (t) => 6 + ((w - 12) * (t - view.start)) / Math.max(1, view.end - 1 - view.start)
  const y = (g) => 6 + (h - 12) * (g >= -18 ? (18 - g) / 54 : 2 / 3 + (-18 - g) / 126)
  const gain = (y) => {
    let k = clamp((y - 6) / (h - 12), 0, 1)
    return k <= 2 / 3 ? 18 - 54 * k : -18 - 126 * (k - 2 / 3)
  }
  const at = (k) =>
    clamp(
      view.start + Math.round(((k - 6) / (w - 12)) * (view.end - 1 - view.start)),
      view.start,
      view.end - 1,
    )
  function draw(temp, old) {
    if (!view) return
    ctx.clearRect(0, 0, w, h)
    ctx.lineWidth = 1
    ctx.font = '10px Consolas, monospace'
    for (const k of [0, -18]) {
      const j = Math.round(y(k)) + 0.5
      ctx.fillStyle = k === 0 ? '#37444d' : '#242d36'
      ctx.fillRect(0, j, w, 1)
      ctx.fillStyle = '#a4b2c4'
      ctx.fillText(k + ' dB', 5, j - 4)
    }
    ctx.beginPath()
    view.curve.forEach((a, i) => {
      const px = 6 + ((w - 12) * i) / (view.curve.length - 1)
      if (i) ctx.lineTo(px, y(a))
      else ctx.moveTo(px, y(a))
    })
    ctx.lineWidth = 1.45
    ctx.strokeStyle = temp ? '#5c867a' : '#7ce6c6'
    ctx.stroke()
    const dot = ([f, g], hot) => {
      ctx.fillStyle = hot ? '#ffd08a' : '#a1efd6'
      ctx.strokeStyle = '#151d25'
      ctx.beginPath()
      ctx.arc(x(f), y(g), hot ? 4.6 : 3.6, 0, Math.PI * 2)
      ctx.fill()
      ctx.stroke()
    }
    for (const q of view.dots) if (q !== old) dot(q, q[0] === T)
    if (temp) dot(temp, true)
    head()
  }
  const head = () => {
    if (!view) return
    const el = canvas.nextElementSibling
    el.hidden = T < view.start || T >= view.end
    el.style.left = x(T) + 'px'
  }
  canvas.playhead = head
  const show = (f, g) => {
    readout.textContent = tc(f, false) + '  ·  ' + (g > 0 ? '+' : '') + g.toFixed(1) + ' dB'
  }
  async function load() {
    let k = ++seq
    const v = await rpc('mixInfo', { id: c.id, t: T, scope, frames: mxDesk.frames, width: w * 2 })
    if (!canvas.isConnected || k !== seq) return
    view = v
    const marker = $('[data-do="mxMark"]')
    marker?.classList.toggle('on', v.marked)
    const node = $('#mx_point')
    if (node && document.activeElement !== node && document.activeElement !== node.nextElementSibling) {
      for (const e of document.querySelectorAll('[data-mx="point"]')) {
        e.value = round(v.value)
        e.style.setProperty('--v', ((v.value + 60) / 78) * 100 + '%')
      }
    }
    draw()
    readout.textContent = '点击加点 · 拖动调整 · 右键删除'
    canvas.title =
      tc(v.start, false) + ' – ' + tc(v.end - 1, false) + ' · Ctrl 加滚轮缩放，Shift 拖动精调音量'
  }
  canvas.sync = () => load().catch(fail)
  const locate = (e) => {
    let r = canvas.getBoundingClientRect(),
      px = e.clientX - r.left,
      py = e.clientY - r.top
    let best = 9,
      hit = null
    for (const q of view.dots) {
      const d = Math.hypot(px - x(q[0]), py - y(q[1]))
      if (d <= best) {
        hit = q
        best = d
      }
    }
    return { px, py, hit }
  }
  canvas.onwheel = (e) => {
    if (!view || !e.ctrlKey) return
    e.preventDefault()
    mxDesk.frames = Math.min(
      view.max,
      Math.max(6, Math.round((view.end - view.start) * (e.deltaY > 0 ? 1.8 : 0.55))),
    )
    canvas.sync()
  }
  canvas.onpointermove = (e) => {
    if (!view || dragging) return
    const { hit, px, py } = locate(e)
    canvas.style.cursor = hit ? 'grab' : 'crosshair'
    show(...(hit || [at(px), gain(py)]))
  }
  canvas.onpointerleave = () => {
    if (!dragging) readout.textContent = '点击加点 · 拖动调整 · 右键删除'
  }
  canvas.oncontextmenu = (e) => {
    e.preventDefault()
    if (!view) return
    const { hit } = locate(e)
    if (hit) mxSend({ ...mxCmd(c, { fromKey: hit[2], unkey: true }), t: hit[0] }).catch(fail)
  }
  canvas.onpointerdown = (e) => {
    if (!view || e.button !== 0) return
    e.preventDefault()
    if (agentKey()) return toast('请先采纳或退出助手试改')
    const { hit, px, py } = locate(e)
    const rev = p.revision
    let f = hit?.[0] ?? at(px),
      g = hit?.[1] ?? gain(py)
    const initial = f,
      base = g
    const cmd = () => ({ ...mxCmd(c, { point: Math.round(g * 10) / 10, fromKey: hit?.[2] }), t: f })
    let moved = false
    show(f, g)
    drag(
      e,
      (m) => {
        if (!canvas.isConnected) return
        const dx = m.clientX - e.clientX,
          dy = m.clientY - e.clientY
        if (Math.abs(dx) + Math.abs(dy) < 3 && !moved) return
        moved = true
        f = m.shiftKey || Math.abs(dx) < 3 ? initial : at(x(initial) + dx)
        g = m.shiftKey ? clamp(base - dy / 10, -60, 18) : gain(y(base) + dy)
        if (!m.shiftKey && Math.abs(g) < 0.55) g = 0
        show(f, g)
        draw([f, g], hit)
        mxDesk.listen?.request(cmd())
      },
      (m) => {
        if (!canvas.isConnected || rev !== p.revision || m.type === 'pointercancel') {
          mxDesk.listen?.request(null)
          draw()
          return
        }
        if (!playing) seek(f, false)
        if (!hit || moved) mxSend(cmd()).catch(fail)
        else inspector()
      },
    )
  }
  canvas.sync()
}
function mxBind(c, el) {
  const d = mxDesk,
    s = mxScope(c)
  const marker = $('[data-do="mxMark"]')
  if (marker) mxGraph(c)
  const changed = (k) => {
    const node = $('#mx_' + k)
    const val = +node.value
    return mxCmd(c, k === 'point' ? { point: val } : { set: { [k]: val } })
  }
  for (const range of el.querySelectorAll('input[type=range][data-mx]')) {
    const k = range.dataset.mx,
      label = range.previousElementSibling,
      num = range.nextElementSibling
    const draw = () => {
      num.value = range.value
      range.style.setProperty('--v', (100 * (+range.value - +range.min)) / (+range.max - +range.min) + '%')
    }
    range.oninput = () => {
      draw()
      if (!agentKey()) d.listen?.request(changed(k))
    }
    range.onchange = () => {
      draw()
      mxSend(changed(k), true)
        .then(() => {
          if (!range.isConnected) return
          const m = $('.mxResult')
          if (m) {
            m.textContent = '设置已变更，请重新测量'
          }
          if (k === 'point') $('#mxGraph')?.sync?.()
        })
        .catch(fail)
    }
    num.onchange = () => {
      range.value = num.value
      range.onchange()
    }
    label.ondblclick = range.ondblclick = () => {
      range.value = mxProps[k][4]
      range.onchange()
    }
  }
  if ($('#mxTarget'))
    $('#mxTarget').onchange = (e) => {
      d.target = +e.target.value
      d.meters = null
      inspector()
    }
  if ($('#mxDuck')) $('#mxDuck').onchange = (e) => mxSet(c, { duckTrack: +e.target.value }).catch(fail)
  if ($('#mxDelay')) {
    $('#mxDelay').onchange = (e) => mxSet(c, { delay: Math.round(+e.target.value) }).catch(fail)
    $('#mxMs').onchange = (e) => mxSet(c, { delay: Math.round(+e.target.value * 48) }).catch(fail)
  }
  if ($('#mxTake')) {
    $('#mxTake').onchange = (e) => {
      d.take = e.target.value
      inspector()
    }
    $('#mxSpan').onchange = (e) => {
      d.half = +e.target.value
      mxUpdatePoint(c)
    }
    mxUpdatePoint(c)
  }
}
async function mxAction(k, event) {
  const d = mxDesk
  let c = current()
  if (k === 'mxOpen') {
    if (!mxEligible(c))
      c = ordered.find((x) => mxCan(x) && active(x)) || ordered.find(mxCan) || ordered.find(mxEligible)
    if (!c) return toast('请在时间线上放入有声音的片段')
    if (sel !== c.id) select(c.id, true)
    d.open = !d.open
    gradeDesk.open = false
    gradeDesk.before = ''
    $('#controls').scrollTop = 0
    inspector()
    timeline()
    refresh()
    return
  }
  if (!mxEligible(c)) return
  const scope = { mxClip: 'clip', mxTrack: 'track', mxMaster: 'master' }[k]
  const tab = { mxLevels: 'levels', mxEq: 'eq', mxDynamic: 'dynamic', mxSync: 'sync' }[k]
  if (tab || scope) {
    if (tab === 'sync') stop()
    d.tab = tab || d.tab
    d.scope = scope || d.scope
    $('#controls').scrollTop = 0
    inspector()
    return
  }
  const s = mxScope(c),
    activeId = c.id,
    rev = p.revision
  const set = (items) => mxSet(c, items)
  const act = (change) => mxSend(mxCmd(c, change))
  const valid = () => rev === p.revision && activeId === sel
  const anchor = c.alignment
  const assign = (sync) => act({ sync })
  switch (k) {
    case 'mxMute':
      return set({ mute: d.scope === 'clip' ? !c.muted : !s.mute })
    case 'mxSolo':
      return set({ solo: !s.solo })
    case 'mxReset':
      return act({ reset: true })
    case 'mxHp':
      return set({ hp: s.hp ? 0 : 80 })
    case 'mxFocus':
      return set({ voice: s.voice > 0 ? 0 : 0.72 })
    case 'mxReduce':
      return set({ voice: s.voice < 0 ? 0 : -0.85 })
    case 'mxScrub':
      d.scrub = !d.scrub
      inspector()
      return
    case 'mxCeiling':
      return set({ ceiling: s.ceiling == null ? -1 : null })
    case 'mxMeasure': {
      const result = await busy('测量声音', () =>
        rpc('mixMeter', { id: c.id, scope: d.scope, target: d.target }),
      )
      if (valid() && result) {
        d.meters = { ...result, revision: rev, id: c.id }
        inspector()
      }
      return
    }
    case 'mxApply': {
      const m = d.meters
      if (m && m.revision === p.revision && m.scope === d.scope && c.id === m.id && m.gainDb != null) {
        const set = { db: round(m.gainDb) }
        if (d.scope === 'master' && m.dbtp + m.gainDb - m.base > -0.99 && s.ceiling == null) {
          set.ceiling = -1
          toast('已同时开启 −1 dBTP 限幅，可重测最终响度')
        }
        return mxSet(c, set)
      }
      return toast('请重新测量')
    }
    case 'mxPrev':
    case 'mxNext': {
      const points = s.keys
        .map(([f]) => (d.scope === 'clip' ? tmAt(c, f) : f))
        .sort((x, y) => x - y)
        .filter((f) => f >= 0 && f < dur() && (d.scope !== 'clip' || active(c, f)))
      const n =
        k === 'mxPrev'
          ? (points.filter((f) => f < T).at(-1) ?? points.at(-1))
          : (points.find((f) => f > T) ?? points[0])
      if (n != null) seek(n)
      return
    }
    case 'mxMark':
      return act(
        $('[data-do="mxMark"]').classList.contains('on') ? { unkey: true } : { point: +$('#mx_point').value },
      )
    case 'mxImport': {
      stop()
      const old = new Set(p.assets.map((a) => a.id))
      await change('import', { append: false }, { keep: true })
      const a = p.assets.find((a) => a.audio && !old.has(a.id))
      if (a) {
        d.take = a.id
        inspector()
      }
      return
    }
    case 'mxAlign': {
      stop()
      const match = await busy('同步外部录音', () => rpc('mixAlign', { id: c.id, asset: d.take }))
      if (!valid() || !match) return
      if (match.confidence < 0.55) toast('匹配依据有限，请试听并校准同步点')
      return assign(match)
    }
    case 'mxCue': {
      if (previewMute) return toast('请先打开播放器声音')
      const val = $('#mxSample').value
      if (!val) return toast('请填写外录位置')
      const req = { asset: d.take, sample: Math.round(+val * 48000) }
      stop()
      mxKill()
      const stamp = mxScrubStamp
      audioCtx ??= new AudioContext({ sampleRate: 48000 })
      await audioCtx.resume()
      const audio = await rpc('mixCue', req, true)
      if (!playing && !previewMute && stamp === mxScrubStamp && valid() && d.take === req.asset)
        mxPacket(new Float32Array(audio), audioCtx.currentTime + 0.015, 0.005, true)
      return
    }
    case 'mxMarkSync': {
      if (!d.point || d.point.frame !== T) return toast('请等波形更新')
      const val = $('#mxSample').value
      if (!val) return toast('请填写外录位置')
      return act({
        pin: { asset: d.take, sample: Math.round(Number(val) * 48000), restart: !!event?.shiftKey },
      })
    }
    case 'mxRemove':
      return assign({
        ...anchor,
        support: 0,
        confidence: 0,
        residual: 0,
        anchors: anchor.anchors.filter((_, i) => i !== +$('#mxAnchors').value),
      })
    case 'mxGo':
      return seek(
        clamp(
          tmAt(c, Math.round((anchor.anchors[+$('#mxAnchors').value][0] * hz()) / 48000)),
          c.start,
          end(c) - 1,
        ),
      )
    case 'mxFill':
      return assign({ ...anchor, fallback: !anchor.fallback })
    case 'mxOne':
      return assign({ ...anchor, keepDuplicate: !anchor.keepDuplicate })
    case 'mxAngle': {
      stop()
      const ok = await modal(
        '插入同步机位',
        `<p>截取另一机位的可用画面，放在上方静音层，保留当前混音。</p><div class="pair"><label>开始帧<input type="number" id="mxIn" value="${active(c) ? T : c.start}"></label><label>末帧（含）<input type="number" id="mxOut" value="${lastFrame(end(c))}"></label></div>`,
        [
          ['no', '取消'],
          ['yes', '插入', 'primary'],
        ],
      )
      if (ok === 'yes' && valid()) return act({ camera: [+$('#mxIn').value, frameEnd($('#mxOut'))] })
      return
    }
    case 'mxDrop':
      return act({ unlink: true })
    case 'mxCam':
      return act({ bypass: true })
    case 'mxRec':
      return act({ bypass: false })
  }
}
