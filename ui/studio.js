'use strict'
const $ = (s) => document.querySelector(s),
  $$ = (s) => [...document.querySelectorAll(s)]
const esc = (v) =>
  String(v ?? '').replace(
    /[&<>"']/g,
    (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c],
  )
const clamp = (x, a, b) => Math.max(a, Math.min(x, b)),
  round = (n) => Math.round(n * 100) / 100
const paths = {
  layers: 'M2 7 12 2l10 5-10 5L2 7Zm0 5 10 5 10-5M2 17l10 5 10-5',
  folder:'M3 18V6a2 2 0 0 1 2-2h5l2 3h6a2 2 0 0 1 2 2v2M3 19l2-7a2 2 0 0 1 2-1h14l-2 7a2 2 0 0 1-2 2H4Z',
  search:'M18 10a7.5 7.5 0 1 1-15 0 7.5 7.5 0 1 1 15 0Zm-2 5 5 6',
  list:'M3 5h1m4 0h13M3 12h1m4 0h13M3 19h1m4 0h13',
  book:'M12 6Q8 3 2 5v14q6-2 10 1 4-3 10-1V5Q16 3 12 6v14',
  keys:'M4 5h16a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2ZM5 9h.1m3.4 0h.1m3.4 0h.1m3.4 0h.1m3.4 0h.1M5 12h.1m3.4 0h.1m3.4 0h.1m3.4 0h.1m3.4 0h.1M8 15h8',
  sortList:'M6 4v16l-3-4m3 4 3-4M10 5h11M10 10h8m-8 5h5',
  unlock:'M7 10V7a5 5 0 0 1 9.9-1M6 10h12a2 2 0 0 1 2 2v8H4v-8a2 2 0 0 1 2-2ZM12 14v2',
  clock:'M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0ZM12 6v6l4 2',
  history:'M3 4v6h6M3.4 10a9 9 0 1 1 .8 7M12 7v5l3.5 2',
  layout:'M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Zm-2 6h18M9 9v12',
  media:'M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2Zm5 0v18M10 14h11',
  slate:'M3 10h18v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V10L2 6l17.5-3.5 1 4L3 10ZM7 5l3 3.5M13 4l3 3.5',
  link:'M10 13.6a4 4 0 0 0 5.5.1l4.3-4.2a4 4 0 0 0-5.6-5.7L12 6m2 4.4a4 4 0 0 0-5.5-.1l-4.3 4.2a4 4 0 0 0 5.6 5.7L12 18',
  scissors:'M8.5 6.5a3 3 0 1 1-6 0 3 3 0 0 1 6 0Zm0 11a3 3 0 1 1-6 0 3 3 0 0 1 6 0ZM8 8l13 13M8 16 21 3',
  inPoint:'M4 4v16M19 5 9 12l10 7z',
  outPoint:'M20 4v16M5 5l10 7-10 7z',
  skipBack:'M5 4v16M19 4v16L8 12z',
  skipNext:'M19 4v16M5 4v16l11-8z',
  steps:'m4 5 2 2 4-4M14 6h7M4 12l2 2 4-4M14 13h7M4 19l2 2 4-4M14 20h7',
  stepLeft:'M5 5v14l-2-2m15-12L8 12l10 7z',
  expandRow:'M6 6l6 6 6-6m-12 6 6 6 6-6',
  scale:'M9 5H5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-4M10 14 21 3M14 3h7v7',
  spacing:'M2 12h20M6 8l-4 4 4 4M18 8l4 4-4 4',
  timeArrow:'M4 12h16M13 5l7 7-7 7',
  locked:'M6 10h12a2 2 0 0 1 2 2v8H4v-8a2 2 0 0 1 2-2ZM7 10V7a5 5 0 0 1 10 0v3M12 14v2',
  locate:'M20 12a8 8 0 1 1-16 0 8 8 0 1 1 16 0ZM12 1v5M12 18v5M1 12h5M18 12h5M12 12h.01',
  caution:'M10.3 4a2 2 0 0 1 3.4 0L22 19a1 1 0 0 1-1 1.5H3A1 1 0 0 1 2 19ZM12 9v5M12 17v.1',
  pick:'M8 3H3v5M16 3h5v5M3 16v5h5M21 16v5h-5M8 12a4 4 0 1 1 8 0 4 4 0 1 1-8 0M12 12h.1',
  speed:'M3 18a10 10 0 1 1 18 0M12 14l5-6M11 14a1 1 0 1 0 2 0a1 1 0 1 0-2 0M4 18h16',
  file: 'M3 6h7l2 2h9v12H3z M3 6V4h7l2 2h7v2',
  save: 'M4 3h13l4 4v14H3V3z M8 3v6h8V3 M7 21v-8h10v8',
  undo: 'M9 5 3 11l6 6 M4 11h11a6 6 0 0 1 6 6v2',
  redo: 'm15 5 6 6-6 6 M20 11H9a6 6 0 0 0-6 6v2',
  down: 'm6 9 6 6 6-6',
  plus: 'M12 4v16M4 12h16',
  minus: 'M4 12h16',
  close: 'M6 6l12 12M6 18 18 6',
  grid: 'M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z',
  export: 'M12 16V3m-5 5 5-5 5 5M4 14v6h16v-6',
  import: 'M12 3v13m-5-5 5 5 5-5M4 14v6h16v-6',
  batch: 'm12 3 10 5-10 5L2 8zM2 12l10 5 10-5M2 16l10 5 10-5',
  new: 'M6 3h9l4 4v14H5V3z M12 10v7m-3-3.5h6',
  film: 'M3 4h18v16H3z M7 4v16M17 4v16M3 9h4m10 0h4M3 15h4m10 0h4',
  audio: 'M3 10v4M7 6v12M11 2v20M15 7v10M19 5v14M22 10v4',
  image: 'M3 4h18v16H3z M3 17l5-5 4 4 4-6 5 6 M8 8h.1',
  text: 'M4 7V4h16v3M12 4v16m-4 0h8',
  language:'M3 5h12M9 2v3m3 0Q11 12 4 16m1-8q2 4 7 7m0 6 5-12 5 12m-8.5-3.5h7',
  patch: 'M8 3H3v5m13-5h5v5M3 16v5h5m13-5v5h-5M8 8h8m-4 0v9m-2 0h4',
  scan: 'M8 3H3v5m13-5h5v5M3 16v5h5m13-5v5h-5M7 9h10M7 12h10M7 15h5',
  cursor: 'm5 3 15 9-7 1.5L10 21z',
  adjustment:'M3 6h4m4 0h10M3 12h10m4 0h4M3 18h6m4 0h8M11 6a2 2 0 1 1-4 0 2 2 0 1 1 4 0M17 12a2 2 0 1 1-4 0 2 2 0 1 1 4 0M13 18a2 2 0 1 1-4 0 2 2 0 1 1 4 0',
  ink:'m15 6 3-3a2.2 2.2 0 0 1 3 3l-3 3m-6-5 8 8M13 6 4 15l-1 6 6-1 9-9',
  pin:'m9 4 11 11-6 1-4 4-6-6 4-4zM8 17l-5 5',
  cutout: 'M4 4h3m4 0h2m4 0h3v3M4 8v3m0 4v5h4 M12 10h9v11h-9zM17 10V7',
  review: 'M4 4h16v16H4z M9 4v16 M12 12l2 2 4-5',
  compare: 'M4 5h16v14H4z M12 2v20 M15 8h2v8h-2z',
  next: 'm6 5 10 7-10 7zM19 5v14',
  prev: 'm18 5-10 7 10 7zM5 5v14',
  play: 'M6 3 20 12 6 21z',
  pause: 'M6 5h4v14H6z M14 5h4v14h-4z',
  focus: 'M3 9V4h6m6 0h6v5M3 15v5h6m6 0h6v-5',
  caption: 'M2 5h20v14H2z M10 10a2.5 2.5 0 1 0 0 4M18 10a2.5 2.5 0 1 0 0 4',
  mute: 'M3 9h4l5-4v14l-5-4H3z M16 10l5 5m-5 0 5-5',
  volume: 'M3 9h4l5-4v14l-5-4H3z M16 9q3 3 0 6m3-9q6 6 0 12',
  split: 'M12 2v20M9 6H3v12h6M15 6h6v12h-6',
  copy: 'M8 8h12v13H8z M5 16H3V3h12v2',
  trash: 'M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7',
  eye: 'M2 12q10-15 20 0-10 15-20 0zM15 12a3 3 0 1 0-6 0 3 3 0 1 0 6 0',
  hide: 'M3 3l18 18M2 12q3-5 6-6M22 12q-3 5-6 6M2 12q5 8 12 7 M22 12q-5-8-12-7',
  key: 'm12 2 10 10-10 10L2 12z',
  fit: 'M4 5v14M20 5v14M8 12h8m-5-3-3 3 3 3m2-6 3 3-3 3',
  snap: 'M4 4h5v9a3 3 0 0 0 6 0V4h5v9a8 8 0 0 1-16 0z M4 8h5m6 0h5',
  more: 'M5 12h.3m6.5 0h.3m6.5 0h.3',
  edit: 'm4 16 12-12 4 4L8 20H4zM14 6l4 4',
  bold: 'M6 4h8a4 4 0 0 1 0 8H6zM6 12h9a4 4 0 0 1 0 8H6z',
  left: 'M4 5h16M4 10h10M4 15h16M4 20h8',
  center: 'M4 5h16M7 10h10M4 15h16M8 20h8',
  right: 'M4 5h16M10 10h10M4 15h16M12 20h8',
  track: 'M12 2v5m0 10v5M2 12h5m10 0h5M20 12a8 8 0 1 0-16 0 8 8 0 1 0 16 0',
  check: 'm4 13 5 5L20 6',
  star: 'm12 3 2.82 5.68 6.18.91-4.5 4.4L17.55 20 12 17.12 6.45 20l1.05-6.01-4.5-4.4 6.18-.91Z',
  help: 'M22 12a10 10 0 1 0-20 0 10 10 0 1 0 20 0M9 9a3 3 0 1 1 4 3l-1 1v1m0 3h.1',
  refresh: 'M3 10a9 9 0 1 1 0 5M3 4v6h6',
  camera: 'M3 7h5l2-3h4l2 3h5v13H3z M16 13a4 4 0 1 0-8 0 4 4 0 1 0 8 0',
  back: 'M15 5l-7 7 7 7',
  forward: 'm9 5 7 7-7 7',
}
const icon = (n) =>
  n
    ? `<svg viewBox="0 0 24 24" aria-hidden="true"><path d="${paths[n] || paths.film}" ${n == 'play' || n == 'pause' ? 'style="fill:currentColor"' : ''}/></svg>`
    : ''
const btn = (do_, i, label = '', tip = label, cls = '', dis = false) =>
  `<button data-do="${do_}" title="${esc(tip)}" aria-label="${esc(tip || label)}" class="${label ? '' : 'ico'} ${cls}" ${dis ? 'disabled' : ''}>${icon(i)}${label}</button>`
const sep = '<div class="separator"></div>',
  space = '<div class="spacer"></div>'
const kinds = {
  video: '视频',
  image: '图片',
  audio: '音频',
  compound:'复合片段',
  cutout: '抠像图层',adjustment:'调整层',
  text: '文字',
  patch: '画面改字',
  caption: '字幕',
}
const kindIcon = (k) => (k === 'video' ? 'film' : k==='compound'?'batch':k)
let state,
  p,
  T = 0,
  sel = '',
  tab = 'media',
  libraryId = '',
  mode = 'select',
  candidates = [],
  snap = true,
  original = false,
  zoom = 1,
  pan = [0, 0],
  ppf = 4,
  autoFit = true,
  previewMute = false,
  playing = false,
  playingId = 0,
  audioCtx,
  audioSrc = [],
  renderId = 0,
  pending = null,
  rendering = false,
  drawer = false,
  job = false
let clipMap = new Map(),
  assetMap = new Map(),
  ordered = [],
  projectEnd = 0
const asset = (id) => assetMap.get(id),
  clip = (id) => clipMap.get(id),
  current = () => clip(sel),
  end = (c) => c.start + c.len,
  active = (c, t = T) => c.start <= t && end(c) > t && (!c.visits||c.visits.some(([a,b])=>a<=t&&t<b)),
  dur = () => projectEnd
function screenArtwork(c) {
  if (c?.plane && !c.plane.decal && !c.text)
    return c.plane.artwork?.find(it => it.content.kind === 'video')?.content
}
const name = (c) =>
    c.inside?c.inside.name:c.kind==='adjustment'?'调整层 · '+(c.lutName||'调色'):isWindow(c)?slotLabel(c): c.plane?.decal
      ? '贴图 · ' + (asset(c.plane.decal)?.name || '图片')
      : screenArtwork(c) ? '屏幕 · ' + (asset(screenArtwork(c).asset)?.name || '视频')
      : c.text || (c.mask === 'subject' ? '主体 · ' : '') + (asset(c.asset)?.name || '擦除原文'),
  layers = () => ordered
const isType = (c) => c && !isWindow(c) && ['caption', 'patch', 'text'].includes(c.kind)
const keyAt = (c, n, t = T) => {
  const arr = n === 'motion' ? c.motion : c.keys[n],
    f = n==='motion' ? tmFrame(c,t) : tmPosition(c,t)
  if (n === 'motion' && c.rig) return motionIndex(c).hits.get(f)?.rect || c.rect
  if (!arr?.length) return n === 'motion' ? c.rect : c[n]
  let i=0, end=arr.length
  while(i<end){
    const mid=(i+end)>>>1
    if(arr[mid][0]<f)i=mid+1
    else end=mid
  }
  if (i===arr.length) return arr[i-1][1]
  if (!i) return arr[0][1]
  const [a, v] = arr[i - 1],
    [b, u] = arr[i],
    k = (f - a) / (b - a)
  return Array.isArray(v) ? v.map((n, i) => n + (u[i] - n) * k) : v + (u - v) * k
}
// Timeline indices never skip. In drop-frame timecode only the printed
// labels at whole minutes are skipped, except every tenth minute.
// User-facing integer ranges include the last visible frame. Keep source
// boundaries, elapsed milliseconds and durations in their original units.
function lastFrame(end){ return end-1 }
function frameEnd(input){
  const n=input.valueAsNumber
  if(!Number.isSafeInteger(n)||n<0)throw Error('末帧请输入非负整数')
  return n+1
}
const hz = (project = p) => (project.frameRate ? project.frameRate.num / project.frameRate.den : project.fps)
const rateLabel = (project = p) => String(+hz(project).toFixed(3))
const dropCount = (project = p) =>
  project.frameRate?.den === 1001 && [30, 60].includes(project.fps) ? project.fps / 15 : 0
const tc = (f, full = true, project = p) => {
  const fps = project.fps,
    drop = dropCount(project)
  if (drop) {
    const minute = fps * 60 - drop,
      ten = minute * 10 + drop
    f += drop * (9 * Math.floor(f / ten) + Math.max(0, Math.floor(((f % ten) - drop) / minute)))
  }
  const n = Math.floor(f / fps)
  return (
    [Math.floor(n / 3600), Math.floor(n / 60) % 60, n % 60]
      .slice(full || n >= 3600 ? 0 : 1)
      .map((k) => String(k).padStart(2, '0'))
      .join(':') +
    (drop ? ';' : ':') +
    String(f % fps).padStart(fps > 100 ? 3 : 2, '0')
  )
}
function readTimecode(input) {
  const s = input.trim()
  if (/^\d+$/.test(s)) return Number(s)
  const m = s.match(/^(?:(\d+):)?(\d{1,2}):(\d{1,2})[:;](\d{1,3})$/)
  if (!m) return NaN
  const [, h = 0, min, sec, f] = m,
    minutes = Number(h) * 60 + Number(min),
    drop = dropCount()
  if (min >= 60 || sec >= 60 || f >= p.fps || (drop && minutes % 10 && Number(sec) === 0 && f < drop))
    return NaN
  return (minutes * 60 + Number(sec)) * p.fps + Number(f) - drop * (minutes - Math.floor(minutes / 10))
}
let playbackQuality = 'auto'
const qualityOptions = [
  ['auto', '自动'],
  ['proxy', '代理'],
  ['full', '全分辨率'],
  ['half', '1/2'],
  ['quarter', '1/4'],
]
function setPlaybackQuality(q) {
  if (!qualityOptions.some((x) => x[0] === q)) return
  playbackQuality = q
  if ($('#quality')) $('#quality').value = q
  if (playing) refresh()
}
const seconds = (s) =>
  [Math.floor(s / 60), Math.floor(s % 60)].map((v) => String(v).padStart(2, '0')).join(':')
let toastTimer, toastRevision
function toast(msg, ms = 3500, revision) {
  toastRevision = revision
  const x = $('#toast')
  delete x.dataset.feedback
  const compact=!document.body.matches('.blank') && Array.from(String(msg)).length<=48 && !String(msg).includes('\n')
  // A short, nonblocking receipt belongs to the viewer. It must never move
  // the project title or cover the timeline and its keyboard controls.
  const parent=compact?$('#viewer'):document.body
  if(x.parentNode!==parent)parent.append(x)
  x.title=x.textContent=msg
  x.hidden = false
  surfaceEnter(x,'receipt')
  scheduleReceipt(ms)
}
const fail = (e) => toast(e?.message || String(e), 6000)
window.addEventListener('unhandledrejection', (e) => {
  e.preventDefault()
  fail(e.reason)
})
$('#toast').onclick = () => ($('#toast').hidden = true)
async function rpc(op, body = {}, raw = false) {
  const base = !raw && state?.tracks ? clipMap : null
  const view = base ? {epoch:state.epoch, revision:p.revision} : undefined
  const res = await fetch(op==='frame'?'/canvas':'/api', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ op, ...body, _view:view }),
  })
  if (!res.ok) throw Error(await res.text())
  if (raw) return res.arrayBuffer()
  const s = await res.json()
  if (s?.retainTracks?.length) {
    const layers = new Map(s.p.clips.map(c => [c.id,c]))
    for (const [id, fields] of s.retainTracks) {
      const previous=base.get(id), layer=layers.get(id)
      for (const field of fields) {
        if (field==='corners') layer.plane.frames=previous.plane.frames
        else layer[field]=previous[field]
      }
    }
    delete s.retainTracks
  }
  return s
}
let chain = Promise.resolve()
function serial(fn) {
  const result = chain.then(fn)
  chain = result.catch(fail)
  return result
}
function recentProjects() {
  try {
    const raw = JSON.parse(localStorage.getItem('frameweft.recent') || '[]')
    return Array.isArray(raw) ? raw.filter((x) => x?.path && x?.name).slice(0, 6) : []
  } catch {
    return []
  }
}
function recentAt(path) {
  return path && recentProjects().find(item=>item.path.toLowerCase()===path.toLowerCase())
}
function recordRecent(path, saved = false) {
  if (!path || state.demo || state.dirty || p.levels?.length) return
  const prior=recentAt(path), match=prior?.revision===p.revision
  const item={
    path, name:p.name || path.split(/[\\/]/).pop(), time:Date.now(),
    format:p.width+' × '+p.height+' · '+rateLabel()+' fps', revision:p.revision,
    favorite:prior?.favorite, duration:tc(dur()),
    view:saved ? {t:T,id:sel,zoom,pan} : match ? prior.view : null,
    image:match && !saved && prior.coverAt!=null ? prior.image : null,
    coverAt:match && !saved ? prior?.coverAt : null,
  }
  const rows=[item,...recentProjects().filter(x=>x.path.toLowerCase()!==path.toLowerCase())].slice(0,6)
  try {
    localStorage.setItem('frameweft.recent',JSON.stringify(rows))
    desk.cover=item.image?null:{path,epoch:state.epoch,t:T,revision:p.revision}
  } catch {}
}
// A fade from black is common. Probe a few committed frames without seeking,
// touching the monitor, or replacing the actual resume time with the poster.
function usablePoster(src) {
  const probe=document.createElement('canvas')
  probe.width=48
  probe.height=27
  const ctx=probe.getContext('2d',{willReadFrequently:true})
  ctx.drawImage(src,0,0,48,27)
  const pixels=ctx.getImageData(0,0,48,27).data
  let sum=0, squares=0
  for(let i=0;i<pixels.length;i+=4){
    const y=(pixels[i]+2*pixels[i+1]+pixels[i+2])/4
    sum+=y
    squares+=y*y
  }
  const count=pixels.length/4
  return squares/count-(sum/count)**2>64
}
function projectPoster(src) {
  const thumb=document.createElement('canvas')
  const scale=Math.min(1,1376/Math.max(src.width,src.height))
  thumb.width=Math.max(1,Math.round(src.width*scale))
  thumb.height=Math.max(1,Math.round(src.height*scale))
  const ctx=thumb.getContext('2d')
  ctx.imageSmoothingQuality='high'
  ctx.drawImage(src,0,0,thumb.width,thumb.height)
  const image=thumb.toDataURL('image/jpeg',.84)
  if(image.length<=390000)return image
  // Preserve space for older covers and layout preferences in this profile.
  thumb.width=Math.max(1,Math.round(thumb.width*.65))
  thumb.height=Math.max(1,Math.round(thumb.height*.65))
  ctx.drawImage(src,0,0,thumb.width,thumb.height)
  return thumb.toDataURL('image/jpeg',.76)
}
async function captureRecentFrame(frame) {
  const request=desk.cover
  const valid=()=>request && desk.cover===request && request.epoch===state.epoch &&
    request.revision===p.revision && !state.dirty && !state.missing.length && state.path===request.path
  if (!valid() || request.busy || request.t!==frame) return
  request.busy=true
  const source=$('#canvas')
  let poster=projectPoster(source), at=frame
  try {
    if (!usablePoster(source)) {
      for(const fraction of [.4,.65,.2]) {
        if(!valid() || playing || dragging || T!==frame || job || typeSession)break
        const t=Math.floor(dur()*fraction)
        if(t===frame)continue
        const canvas=await projectFrameCanvas(t,Math.max(p.width,p.height)<=2048?'full':'half')
        if(usablePoster(canvas)){
          poster=projectPoster(canvas)
          at=t
          break
        }
      }
    }
  } catch { /* A cover is optional. Keep the verified monitor frame. */ }
  if(!valid())return
  desk.cover=null
  const rows=recentProjects(),saved=rows.find(row=>row.path===request.path&&row.revision===request.revision)
  if(!saved)return
  saved.image=poster
  saved.coverAt=at
  try { localStorage.setItem('frameweft.recent',JSON.stringify(rows)) } catch {}
}
function removeRecent(path) {
  if (!path) return
  try {
    const items = recentProjects().filter((x) => x.path.toLowerCase() !== path.toLowerCase())
    localStorage.setItem('frameweft.recent', JSON.stringify(items))
  } catch {}
}
const selections = new Map()
function accept(s, { keep = false, seek = false, reset = false, soft = false, restore = false, mix=false, labels=false, record, group } = {}) {
  if (!s) return false
  if (reset || restore) scopeGeneration++
  if (p) selections.set(p.revision, sel)
  if (selections.size > 256) selections.delete(selections.keys().next().value)
  const prev = sel, previous = state, prior = record?.id && clip(record.id)
  if (s.delta) {
    // This reply cannot change order or duration. Retain unchanged layers
    // and cached indexes, and only read back values committed by Rust.
    const layer = { ...clip(s.id), ...s.delta }
    if ('alignment' in s.delta) sheetPaint=null
    const clips = p.clips.slice()
    clips[clips.indexOf(clip(s.id))] = layer
    ordered[ordered.indexOf(clip(s.id))] = layer
    clipMap.set(layer.id, layer)
    const {delta, base, revision, ...meta} = s
    const next = { ...p, clips, revision,console:s.console??p.console }
    agentChanged(next, false)
    p = next
    state = { ...state, ...meta, p }
  } else {
    const changedLevel=p&&(p.levels||[]).map(x=>x.content).join('/')!==(s.p.levels||[]).map(x=>x.content).join('/')
    if(changedLevel){
      scopeGeneration++
      ++renderId;pending=null;mxReset();cueDesk.id='';cueDesk.view=null
      gradeDesk.open=false;gradeDesk.before='';timePicked.clear();tmScope.clear()
      mode='select';candidates=[];original=false;zoom=1;pan=[0,0];autoFit=true;sel=''
    }
    agentChanged(s.p, reset||changedLevel)
    state = s
    p = s.p
    clipMap = new Map(p.clips.map((c) => [c.id, c]))
    laneIndex=indexLanes(p)
    assetMap = new Map(p.assets.map((a) => [a.id, a]))
    ordered = p.clips.slice().sort((a, b) => a.track - b.track).reverse()
    projectEnd = p.duration ?? p.clips.reduce((n, c) => Math.max(n, end(c)), 0)
  }
  const walked = observeHistory(previous,reset,record,group,prior)
  if (reset || (toastRevision && p.revision !== toastRevision)) {
    clearTimeout(toastTimer)
    $('#toast').hidden = true
    toastRevision = undefined
  }
  if (reset) {
    desk.allTracks = false
    desk.cover=null
    scopeFrames.clear()
    letterHitKey = letterPending = ''
    ++renderId
    pending = null
    for (const promise of tileCache.values()) promise.then(releaseTile)
    tileCache.clear()
    requests.length = 0
  }
  if (reset) {
    mxReset()
    cueDesk.id='';cueDesk.view=null
    gradeDesk.open=false;gradeDesk.pin=null;gradeDesk.before='';gradeDesk.page='main'
    timePicked.clear();tmScope.clear(); T = 0
    const words = p.clips.find((c) =>
      (c.plane?.frames || c.typeTrack)?.some((h) => h.key && h.f>=tmBounds(c)[0]&&h.f<tmBounds(c)[1]),
    )
    if (words && (state.demo || !p.clips.some((c) => c.rig))) {
      T=tmAt(words,(words.plane?.frames||words.typeTrack).find(h=>h.key&&h.f>=tmBounds(words)[0]&&h.f<tmBounds(words)[1]).f)
    }
    zoom = 1
    pan = [0, 0]
    autoFit = true
    tab = 'media'
    desk.reading?.done()
    desk.filters={}; desk.key=''; textDraft=null
    libraryId = ''
    sel =
      p.clips.find((c) => c.rig && active(c))?.id ||
      (state.demo && words?.text && active(words) && words.id) ||
      p.clips.find((c) => c.kind === 'patch' && active(c))?.id ||
      p.clips.find((c) => c.track === 1)?.id ||
      p.clips.find(c=>c.inside)?.id ||
      ''
    const prior = !state.demo && recentAt(state.path)
    if(prior?.view && prior.revision===p.revision && !p.levels?.length){
      const view=prior.view
      T=view.t
      if(clip(view.id))sel=view.id
      zoom=view.zoom
      pan=view.pan
    }
    mode = 'select'
    original = false
  } else if (!keep && clip(s.id)) sel = s.id
  if (restore && selections.has(p.revision)) sel = selections.get(p.revision)
  if (!clip(sel)) sel = clip(selections.get(p.revision))?.id || ''
  if (mode === 'region' && (current()?.plane || current()?.kind !== 'patch')) mode = 'select'
  if(Number.isFinite(s.seek)){T=s.seek;sel=s.id||layers().find(c=>active(c,T))?.id||''}
  if (seek && current()) T = current().start
  T = clamp(T, 0, Math.max(0, dur() - 1))
  if (prev !== sel || reset) $('#controls').scrollTop = 0
  if(mix){
    // Audio-only changes leave the canvas, decode queue and thumbnails valid.
    header()
    if(labels)timeline()
    if(!soft)inspector()
    if(tab!=='media' && labels)library()
  }else if (!soft) drawAll()
  else {
    if (current()?.usesOriginal!=null) textSourceHint(current())
    header()
    timeline()
    refresh()
    if (tab !== 'media') library()
  }
  if(!soft&&(reset||prev!==sel||Number.isFinite(s.seek))&&current()){
    const lane=$('#sheet [data-track="'+current().track+'"]')
    if(lane){
      const view=$('#timeline'), box=view.getBoundingClientRect(), r=lane.getBoundingClientRect()
      if(r.bottom>box.bottom-8)view.scrollTop+=r.bottom-box.bottom+9
      else if(r.top<box.top+rulerH())view.scrollTop+=r.top-box.top-rulerH()
    }
  }
  if (reset) recordRecent(state.path)
  if (s.verify?.length) checkSources(s)
  ldChanged(reset)
  if (s.notice) toast(s.notice, 7000)
  else if (walked) textFeedback(walked,record.op === 'undo' ? 'redo' : 'undo')
  return true
}
let sourceCheck = null
function checkSources(s) {
  if (sourceCheck?.epoch!==s.epoch) sourceCheck={epoch:s.epoch,queue:new Map()}
  const check=sourceCheck
  for (const id of s.verify) check.queue.set(id,asset(id))
  if (check.busy) return
  check.busy=true
  ;(async()=>{
    while (sourceCheck===check && state.epoch===check.epoch && check.queue.size) {
      const ids=[]
      for(const id of check.queue.keys()){ids.push(id); if(ids.length===8)break}
      const requested = ids.map(id=>check.queue.get(id))
      const offline=await rpc('verifyMedia',{ids,epoch:check.epoch})
      if(!offline || state.epoch!==check.epoch)return
      let changed=false
      ids.forEach((id,i)=>{
        const now=asset(id), before=requested[i]
        if(!now || (now.path===before?.path && now.digest===before?.digest)){
          check.queue.delete(id)
          if(now && offline.includes(id) && !state.missing.includes(id)){
            state.missing.push(id)
            changed=true
          }
        }
      })
      if(changed) {
        if(tab==='media')library()
        timeline()
        refresh()
        toast('部分原片已移动或内容变化，请在画布或素材库重新定位')
      }
    }
  })().catch(fail).finally(()=>{check.busy=false})
}
// A direct gesture belongs to the selected occurrence at the moment it began.
// The generation also distinguishes a seek away and back to the same frame.
let scopeGeneration = 0, scopeView = '', typingTail = null
function observeScope() {
  const view = JSON.stringify([state.epoch, state.editTurn, sel, T, mode, original, playing, agentKey(), ldPreview()])
  if (view !== scopeView) {
    scopeView = view
    scopeGeneration++
  }
  return scopeGeneration
}
function beginDirect() {
  return {
    generation:observeScope(), base:p.revision,
    direct:{epoch:state.epoch, turn:state.editTurn ?? 0, id:sel, t:T},
  }
}
function sameDirect(start, base = start.base) {
  return start.generation === observeScope() && base === p.revision && !!current()
}
function directOp(op) {
  if (!op || !op.id || !clip(op.id) || !isObject(clip(op.id))) return false
  if (op.op === 'set')
    return op.t != null && Object.keys(op.values).some(k => !['hidden','muted'].includes(k))
  return ['typeset','key','unkey','delete','region'].includes(op.op)
}
function allowDirect(start, op, base) {
  if (!sameDirect(start, base) || op.id !== sel || (op.op !== 'matchStyle' && op.t != null && op.t !== T)) return false
  const why = readOnlyReason()
  return !why || (why === 'transparent' && op.op === 'set' &&
    Object.keys(op.values).every(k => ['opacity','fadeIn','fadeOut'].includes(k)))
}
function edit(ops, opt = {}) {
  const list = Array.isArray(ops) ? ops : [ops]
  const op = list[0]
  const direct = list.length === 1 && directOp(op)
  const start = opt.start || (direct ? beginDirect() : null)
  if (start && !allowDirect(start, op)) return Promise.resolve(scopeStopped())
  // Only a previous input from this exact focus group can advance its base.
  // Unrelated selections, revisions or history turns invalidate the queue.
  const typing = start && opt.soft && opt.group
  const previous = typing && typingTail?.group === opt.group &&
    typingTail.generation === start.generation ? typingTail : null
  const token = typing ? {group:opt.group, generation:start.generation} : null
  typingTail = token
  stop()
  return serial(async () => {
    const base = start ? (previous?.committed ?? start.base) : p.revision
    if (start && !allowDirect(start, op, base)) return scopeStopped()
    let update = await rpc('edit', {
      ops:list, base,
      ...(direct ? {direct:start.direct} : {}),
      delta: true,
      group: opt.group || '',
    })
    if ((update?.delta && (p.revision !== update.base || !clip(update.id))) ||
        (start && (state.epoch !== start.direct.epoch || p.revision !== base)))
      update = await rpc('state')
    // A write already sent belongs in history. A late reply must not navigate
    // back, or replace the new selection's inspector with the old one.
    const moved = start && !sameDirect(start, base)
    const applied = accept(update, {
      ...(moved ? {keep:true} : opt),
      group:opt.group,
      record:list.length===1 ? op : {op:'multiple'},
    })
    if (token && !moved && applied) token.committed = p.revision
    return applied
  })
}
const set = (values, options = {}) => edit({ op: 'set', id: sel, t: T, values }, options)
async function change(op, body = {}, opt = {}) {
  stop()
  return serial(async () => {
    const ok=accept(await rpc(op,body),{...opt,record:{op}})
    if(ok && (op==='save' || op==='saveAs'))recordRecent(state.path,true)
    return ok
  })
}
function select(id, seek = false, multiple=false) {
  if(!multiple)timePicked=new Set(id?[id]:[])
  stop()
  mode = 'select'
  candidates = []
  original = false
  if (sel !== id){$('#controls').scrollTop = 0; gradeDesk.before=''}
  sel = id
  const c = current()
  if (c && seek && !active(c)) T = c.start + Math.min(c.fadeIn, Math.floor(c.len / 2))
  if (c?.asset) libraryId = c.asset
  ldFollow()
  drawAll()
}
function header() {
  $('#history').innerHTML =
    btn('undo', 'undo', '', '撤销  Ctrl+Z', '', !state.canUndo) +
    btn('redo', 'redo', '', '重做  Ctrl+Y', '', !state.canRedo) +
    btn('editHistory','history','','编辑记录 · 本次打开')
  $('#project').title=p.name+' · 工程设置'+(state.path?'\n'+state.path:'')
  const disk=state.demo?'示例':state.dirty?'未保存':state.path?'已保存':'新工程'
  $('#project').innerHTML = `${icon('file')}<span class="cut">${esc(p.name)}</span>${icon('down')}<span class="diskState">${icon(state.dirty?'save':'check')}${disk}</span>`
  $('#delivery').innerHTML =
    btn('layoutMenu','layout','','工作区布局') +
    btn('assistant','assistant','','创作助手'+(agent.draft?' · 有待审阅草稿':''), agent.open || agent.draft ? 'on' : '') +
    btn('versions', 'batch', '', '多版本与批量导出') + sep +
    btn('review', 'steps', '审阅', '审阅提案、比较工程或试用审阅示例') +
    btn('export', 'export', '导出', p.levels?.length?'导出完整工程  Ctrl+E':'导出视频  Ctrl+E', 'primary', !dur())
}
function tools() {
  viewerTools()
  $('#instruction').textContent =
    {
      pick: '点击画面元素 · 拖动角点调整 · Esc 退出',
      patch: '框住原字，四周留少量背景 · Esc 退出',
      cuePick:'框选一行完整文字或一个图形 · Esc 退出',
      grOval:'在所选图层内拖出调色范围 · Esc 退出',grSample:'点击画面取色 · Esc 退出',
      cutout: '拖拽以提取画面区域 · Esc 退出',
      scan: '点选文字框 · 也可直接拖出新框',
      region: '原字范围 · 拖动黄框、四角或圆形旋钮 · V 返回',
    }[mode] || (original ? '原片对比 · 再按 O 返回' : '')
  $('#handles').className = ['pick','patch', 'scan', 'cutout','cuePick'].includes(mode) ? 'pick' : ''
}
function transport() {
  $('#transport').innerHTML =
    `<div class="row"><time class="mint" id="now" title="双击输入帧号或时间码${dropCount() ? ' · 丢帧时间码' : ''}">${tc(T, false)}</time><small class="divider">/</small><time id="total" class="hint">${tc(dur(), false)}</time></div><div class="row middle">${btn('prev', 'prev', '', '上一帧  ←')}${btn('play', playing ? 'pause' : 'play', '', playing ? '暂停' : '播放  Space', '', !dur())}${btn('next', 'next', '', '下一帧  →')}</div><div class="row">${btn('sound', previewMute ? 'mute' : 'volume', '', '试听静音')}${`<select id="quality" aria-label="播放分辨率" title="播放分辨率 · 自动最长边 1440 px，暂停和导出始终使用原画">${option(qualityOptions, playbackQuality)}</select><select aria-label="画布缩放" id="zoom">${[1, 1.5, 2, 3].map((z) => `<option value="${z}" ${zoom === z ? 'selected' : ''}>${z === 1 ? '适应' : z * 100 + '%'}</option>`).join('')}</select>`}${btn('focus', 'focus', '', '专注预览  F')}</div>`
  const center=$('#transport .middle')
  center.insertAdjacentHTML('afterbegin',btn('toFirst','inPoint','','回到第一帧  Home','edgeJump',!dur()))
  center.insertAdjacentHTML('beforeend',btn('toLast','outPoint','','定位末帧  End','edgeJump',!dur()))
  $('#quality').onchange = async (e) => {
    if (e.target.value === 'proxy' && !(await rpc('proxies')).length) {
      e.target.value = playbackQuality
      return action('proxy')
    }
    setPlaybackQuality(e.target.value)
  }
  $('#zoom').onchange = (e) => {
    zoom = +e.target.value
    pan = [0, 0]
    layout()
  }
  $('#now').ondblclick = () => action('goto')
}
// Only schedule visible or nearly visible media. The timeline shares this
// cache and takes priority over bin art, including during fast scrolling.
let binObserver
function observeAssets(el) {
  binObserver?.disconnect()
  binObserver = new IntersectionObserver((entries, observer) => {
    for(const {target:item,isIntersecting} of entries) {
      item.near = isIntersecting
      if(!isIntersecting || !item.isConnected || item.queued) continue
      const a = asset(item.dataset.asset)
      if(!a || state.missing.includes(a.id)) continue
      item.queued=true
      const wave = item.querySelector('canvas')
      queueTile(wave||item.querySelector('.poster'),a,0,item,!!wave)
    }
    nextTile()
  }, { root:el, rootMargin:'100px 0px' })
}
function paintBinWave(node,data) {
  const w = (node.width = Math.min(4096, node.clientWidth * 2)),
    h = (node.height = node.clientHeight * 2),
    ctx = node.getContext('2d')
  ctx.fillStyle = '#76d9c3'
  for (let x = 0; x < w; x += 5) {
    const n=(data[Math.floor(x*data.length/w)]||0)/255
    const amp = 2 + Math.sqrt(n) * (h - 6) * 0.88
    ctx.fillRect(x, (h - amp) / 2, 3, amp)
  }
}
function showLayers(el,all,priorY) {
  const search=all.length>10
  el.innerHTML='<div class="layerHead">'+(tab==='layers'
    ? '<div class="between"><b>全部图层 · '+all.length+'</b>'+btn('text','plus','文字','添加文字','small alt')+'</div>'
    : '<div class="row">'+btn('captions','import','导入','导入 SRT / VTT','small alt')+btn('srt','export','导出','导出 SRT','small alt')+space+btn('caption','plus','','添加字幕')+'</div><div class="row captionOps">'+btn('language','caption','字幕与语言','转写、校对、翻译及词时间','small on')+btn('voice','volume','配音','生成配音','small alt')+'</div>')+
    (search?'<input type="search" class="binSearch" aria-label="筛选列表" placeholder="查找名称或文字">':'')+
    '</div><div id="layerList"></div>'
  const host=$('#layerList'), input=el.querySelector('.binSearch'), h=56
  if(input)input.value=desk.filters[tab]||''
  let list=all, slice='',pending
  // Large lists share one window. Preserve the input and the focused row
  // across selection changes; only recycle rows outside the overscan range.
  const draw=()=>{
    if(!host.isConnected)return
    const y=el.scrollTop
    const a=Math.max(0,Math.min(list.length-1,Math.floor(y/h))-6),b=Math.min(list.length,a+14+Math.ceil(el.clientHeight/h))
    if(a+':'+b===slice)return
    slice=a+':'+b
    host.style.paddingBlock=a*h+'px '+(list.length-b)*h+'px'
    host.innerHTML=list.slice(a,b).map(c=>
      '<div class="listitem '+(sel===c.id?'selected':'')+'" data-select="'+esc(c.id)+'">'+icon(kindIcon(c.kind))+
      '<button class="layerPick" title="'+esc(name(c))+'"><span class="cut">'+esc(name(c))+'</span><small>'+tc(c.start,false)+' · '+(isWindow(c)?slotKind[c.slot.role]:c.kind==='patch'?'改字':kinds[c.kind])+'</small></button>'+
      btn('layerHide',c.kind==='audio'?(c.muted?'mute':'volume'):c.hidden?'hide':'eye','','切换可见或静音')+'</div>').join('')||
      '<p class="hint">'+(all.length?'没有匹配的内容':'暂无片段，点击上方按钮添加。')+'</p>'
  }
  const filter=y=>{
    const q=input?.value.toLowerCase().trim()
    if(input)desk.filters[tab]=input.value
    list=q?all.filter(c=>(name(c)+' '+(c.original||'')).toLowerCase().includes(q)):all
    host.style.minHeight=list.length*h+'px'
    slice=''
    el.scrollTop=y
    draw()
  }
  if(input)input.oninput=()=>filter(0)
  el.onscroll=()=>{if(!pending)pending=requestAnimationFrame(()=>{pending=0;draw()})}
  desk.reveal=()=>{
    const i=list.findIndex(c=>c.id===sel)
    if(i<0)return
    const top=host.getBoundingClientRect().top-el.getBoundingClientRect().top+i*h
    if(top<el.firstElementChild.offsetHeight||top+h>el.clientHeight){el.scrollTop+=top-(el.clientHeight-h)/2;draw()}
  }
  filter(priorY)
  desk.reveal()
}
function updateBin(el){
  const media=tab==='media', attr=media?'asset':'select', value=media?libraryId:sel
  if(desk.selection===value)return
  desk.selection=value
  const cls=media?'chosen':'selected'
  el.querySelector('.'+cls)?.classList.remove(cls)
  if(!media)desk.reveal?.()
  el.querySelector('[data-'+attr+'="'+CSS.escape(value||'')+'"]')?.classList.add(cls)
}
function setBinFilter(el){
  if(p.assets.length<10)return
  const field=document.createElement('input')
  field.type='search'
  field.className='binSearch'
  field.placeholder='查找素材'
  field.setAttribute('aria-label','查找素材')
  const items=[...el.querySelectorAll('[data-asset]')]
  field.value=desk.filters.media||''
  field.oninput=()=>{
    desk.filters.media=field.value
    const q=field.value.toLowerCase().trim()
    for(const it of items)it.hidden=!asset(it.dataset.asset)?.name.toLowerCase().includes(q)
  }
  $('#libhead').after(field)
  field.oninput()
}
function library() {
  syncRail()
  const el = $('#assets'), y = desk.tab===tab?el.scrollTop:0
  // Selection is not a change to the bin. In particular it must not
  // disconnect the observer or restart a pending thumbnail request.
  const key = state.epoch+'|'+tab+'|'+(tab==='media'
    ? JSON.stringify([state.missing,p.assets.map(a=>[a.id,a.digest,a.path,a.displayRotation,a.name,a.seconds])])
    : tab==='inspection'?qcKey():p.revision)
  if(key===desk.key){
    if(tab==='objects')objectFocus()
    else if(tab!=='inspection')updateBin(el)
    return
  }
  desk.key=key
  desk.tab=tab
  desk.selection=tab==='media'?libraryId:sel
  desk.reveal=null
  el.onscroll=null
  $('#tabs').innerHTML = [
    ['media', '素材'],
    ['layers', '图层'],
    ['objects', '对象'],
    ['captions', '字幕'],
    ['inspection','检查'],
  ]
    .map(([v, n]) => btn('tab-' + v, '', n, n, tab === v ? 'on' : ''))
    .join('')
  binObserver?.disconnect()
  if (tab==='objects')return objectLoad(el)
  if (tab==='inspection')return qcCheck()
  if (tab === 'media') {
    observeAssets(el)
    el.innerHTML =
      (p.assets.length ? btn('import', 'plus', '导入并开始编辑', '导入媒体并添加到时间线  Ctrl+I', 'alt wide') : '') +
      `<div class="between" id="libhead"><b>项目媒体 <small> ${p.assets.length}</small></b><div class="row">${p.assets.some((a) => a.kind === 'video') ? btn('proxy', '', '代理', '生成短 GOP 预览代理，提升拖动和播放速度', 'small') : ''}${p.assets.length?btn('bin', 'file', '仅入库', '仅添加到素材库，暂不剪入时间线', 'small'):''}</div></div>
        ${state.missing.length>1?btn('relinkFolder','file','从文件夹重连 '+state.missing.length+' 份素材','仅重连文件名与内容均相同的素材','alt wide'):''}
      <div class="grid">${p.assets.map((a) => `<div class="tile ${libraryId === a.id ? 'chosen' : ''}" tabindex="0" draggable="true" data-asset="${esc(a.id)}" title="${esc(a.path)}"><div class="poster ${state.missing.includes(a.id) ? 'offline' : ''}">${state.missing.includes(a.id) ? '重新定位' : `<span class="badge">${icon(kindIcon(a.kind))}</span>${a.kind === 'audio' ? '<canvas></canvas>' : ''}${a.seconds ? `<time>${seconds(a.seconds)}</time>` : ''}`}</div><span class="cut">${esc(a.name)}</span>${btn('place', 'plus', '', '添加到时间线', 'primary')}</div>`).join('')}</div>`
    if (!p.assets.length)
      el.innerHTML += btn('bin','file','仅添加到素材库','只添加到素材库，暂不剪入时间线','alt wide')+'<p class="hint">导入后双击素材或拖至时间线即可开始剪辑。</p>'
    setBinFilter(el)
    for (const item of $$('.tile')) {
      item.onkeydown=e=>{
        if(e.key==='Enter'&&e.target===item){e.preventDefault();item.click()}
      }
      const a = asset(item.dataset.asset)
      binObserver.observe(item)
      item.onclick = (e) => {
        libraryId = a.id
        if (state.missing.includes(a.id)) return relinkAsset(a.id).catch(fail)
        updateBin(el)
        if (e.target.closest('button')) return
        const c = p.clips.find((c) => c.asset === a.id)
        if (c) {
          T = c.start
          select(c.id)
        }
      }
      item.ondblclick = () => place(asset(a.id))
      item.oncontextmenu = (e) => {
        e.preventDefault()
        libraryId = a.id
        updateBin(el)
        menu(e.clientX, e.clientY, [
          ['place', '添加到时间线'],
          ...(a.kind === 'video' ? [['proxy', '预览代理…']] : []),
          ['relink', '重新定位素材'],
          ['forget', '从库中移除'],
        ])
      }
      item.draggable = false
      item.onpointerdown = (e) => {
        if (e.button || e.target.closest('button') || state.missing.includes(a.id)) return
        let ghost, slot
        const estFrames = Math.max(Math.round(hz() * 2), Math.round((a.seconds || 3) * hz()))
        drag(
          e,
          (m) => {
            if (!ghost && Math.hypot(e.clientX - m.clientX, e.clientY - m.clientY) > 7) {
              ghost = document.createElement('div')
              ghost.className = 'ghost'
              ghost.textContent = a.name
              document.body.append(ghost)
            }
            if (ghost) {
              ghost.style.left = m.clientX + 10 + 'px'
              ghost.style.top = m.clientY + 6 + 'px'
              const lane = document.elementFromPoint(m.clientX, m.clientY)?.closest('.lane')
              if (lane) {
                const at = timelineFrame(m.clientX)
                if (!slot) {
                  slot = document.createElement('div')
                  slot.className = 'dropSlot'
                }
                if (slot.parentElement !== lane) lane.append(slot)
                slot.style.left = gutter() + at * ppf + 'px'
                slot.style.width = Math.max(22, estFrames * ppf - 2) + 'px'
                slot.textContent = a.name + ' · ' + tc(at, false)
              } else if (slot) {
                slot.remove()
              }
            }
          },
          (m) => {
            if (!ghost) return
            ghost.remove()
            slot?.remove()
            const lane = document.elementFromPoint(m.clientX, m.clientY)?.closest('.lane')
            if (lane) place(a, timelineFrame(m.clientX), +lane.dataset.track)
          },
        )
      }
    }
  } else {
    let list =
      tab === 'layers'
        ? layers()
        : p.clips.filter((c) => c.kind === 'caption').sort((a, b) => a.start - b.start)
    return showLayers(el,list,y)
  }
  el.scrollTop = y
}
function place(a, t, track) {
  track ??= a.kind === 'audio' ? 0 : 1
  t ??= Math.max(0, ...p.clips.filter((c) => c.track === track).map(end))
  return edit({ op: 'place', asset: a.id, t, track }, { seek: true })
}
