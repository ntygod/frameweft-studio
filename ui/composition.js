// The native input owns IME composition, clipboard and logical selection.
// Only the shaping engine computes advances, line breaks and warped carets.
let typeSession = null,
  letterHitKey = '',
  letterBoxes = {},
  letterPending = '',
  letterTimer
function letterHitRefresh() {
  if (!p || playing || dragging || original || typeSession || (mode !== 'select'&&!p.overscan) || ldPreview() || agentKey())
    return
  const key = p.revision + ':' + T
  if (key === letterHitKey || key === letterPending) return
  if (!p.clips.some((c) => (isType(c)||c.cue||c.camera) && !c.hidden && active(c))) return
  clearTimeout(letterTimer)
  letterPending = key
  letterTimer = setTimeout(async () => {
    try {
      const data = await rpc('letterBoxes', { base: p.revision, t: T })
      if (playing || dragging || key !== p.revision + ':' + T) return
      letterBoxes = data
      letterHitKey = key
      const info=$('#appliedHan')
      if (info && current()?.kind==='text') info.innerHTML=appliedHan(current())
      handles()
    } catch {
    } finally {
      if (letterPending === key) letterPending = ''
    }
  }, 32)
}
function letterBox(c) {
  if (mode !== 'select' || letterHitKey !== p.revision + ':' + T || !c.text || !isType(c)) return
  const q = letterBoxes[c.id]
  if (!q) return
  const [a, b, , d] = q
  const scale = keyAt(c, 'scale')
  return {
    x: (a[0] + q[2][0]) / 2,
    y: (a[1] + q[2][1]) / 2,
    w: Math.max(Math.hypot(b[0] - a[0], b[1] - a[1]), 4),
    h: Math.max(Math.hypot(d[0] - a[0], d[1] - a[1]), 4),
    angle: (Math.atan2(b[1] - a[1], b[0] - a[0]) * 180) / Math.PI,
    scale,
  }
}

function typeStart(e, entry) {
  const c = current()
  if (!isType(c) || c.plane?.decal || typeSession || ldPreview() || agentKey()) return
  if (readOnlyReason(c)) return scopeStopped()
  if (screenArtwork(c)) return artDialog(c)
  stop()
  mode = 'select'
  const start = beginDirect()
  const t = T,
    id = c.id,
    base = p.revision,
    hit = e ? point(e) : null
  const title = c.kind==='text'&&!isWindow(c)
  const root = $('#screen'),
    viewer = $('#viewer')
  const side = document.createElement('section'),
    bar = document.createElement('div'),
    layer = document.createElement('div')
  bar.id = 'tyBar'
  bar.className = 'bar'
  bar.innerHTML =
    '<b>编辑文字</b><button id="tyUndo" aria-label="撤销草稿" title="撤销草稿 · Ctrl+Z">' +
    icon('undo') +
    '</button><button id="tyRedo" aria-label="重做草稿" title="重做草稿 · Ctrl+Y">' +
    icon('redo') +
    '</button>'+space+
    '<div id="tyCompare" role="group" aria-label="文字对照">'+
    '<button data-view="source" aria-pressed="false">原片</button>'+
    '<button data-view="prior" aria-pressed="false">上稿</button>'+
    '<button data-view="draft" aria-pressed="true">草稿</button></div>'+space+
    '<span class="tyTip" id="tyStatus" role="status"></span>'
  side.id = 'tySide'
  side.className = title ? 'scroll titleDraft' : 'scroll'
  const opt = (value, txt) => '<option value="' + value + '">' + txt + '</option>'
  const numeric = (name, label, min, max, step = 1) =>
    '<label>' +
    label +
    '<input type="number" data-ink="' +
    name +
    '" min="' +
    min +
    '" max="' +
    max +
    '" step="' +
    step +
    '"></label>'
  side.innerHTML = title ? titleDraftPanel(c) :
    '<header><b>'+scopeKind(c)+'</b><span id="tyCount"></span></header>' +
    '<div class="tyBounds">有效帧 <span>'+scopeRange(c)+'</span></div>'+
    '<textarea id="tyCopy" spellcheck="false" aria-label="文字草稿" rows="2"></textarea>' +
    '<div id="tyMeasure"></div><div id="tyAlert" role="status"></div>' +
    (c.kind === 'patch'
      ? '<label class="tyRestore">修复范围<select data-flow="restore">' +
        opt('auto', '自动保留原字') +
        opt('glyph', '按原字位替换 · 单行等字数') +
        opt('word', '限于原词宽度') +
        opt('line', '重排整行') +
        '</select></label><div id="tyImpact"></div>'
      : '') +
    '<div class="tyLine"><span>选字样式</span>' +
    space +
    '<button id="tyClear" class="small" title="恢复选区的图层样式">重置</button></div>' +
    '<input aria-label="局部字体" data-ink="font" list="fonts" placeholder="字体">' +
    '<div id="tyFonts"></div>' +
    '<div class="tyLine tyBasic"><input aria-label="局部字号" data-ink="size" type="number" min="1" max="4096" title="字号">' +
    '<button id="tyBold" title="粗体 · Ctrl+B">B</button><button id="tyItalic" title="倾斜 · Ctrl+I"><i>I</i></button><input type="color" data-ink="color" title="填色" aria-label="填色"></div>' +
    '<details><summary>字距、基线和描边</summary><div class="tyGrid">' +
    numeric('spacing', '字距', -128, 512, 0.25) +
    numeric('rise', '基线偏移', -2048, 2048, 0.5) +
    numeric('weight', '字重', 1, 999, 1) +
    numeric('opacity', '不透明度', 0, 1, 0.05) +
    numeric('outline', '描边宽度', 0, 32, 0.5) +
    '<label>描边颜色<input type="color" data-ink="stroke"></label></div></details>' +
    '<hr><div class="tyLine"><b>段落</b>' +
    space +
    '<span id="tyFit"></span></div>' +
    '<label>宽度适配<select data-flow="adapt">' +
    opt('auto', '跟随图层') +
    opt('one', '只缩小，不自动换行') +
    opt('balance', '均衡换行') +
    opt('locked', '固定字号与字距') +
    '</select></label>' +
    '<div class="tyGrid"><label>最多行数<input data-flow="lines" type="number" min="1" max="12"></label><label>行距倍数<input data-flow="leading" type="number" min="0.55" step="0.05" max="3"></label></div>'
  layer.id = 'tyLayer'
  layer.innerHTML =
    '<svg preserveAspectRatio="none" viewBox="0 0 ' +
    p.width +
    ' ' +
    p.height +
    '"></svg><textarea id="tyInput" aria-label="画布文字" wrap="off" autocapitalize="off" autocomplete="off" spellcheck="false"></textarea>'
  const footer = document.createElement('div')
  footer.id = 'tyActions'
  footer.innerHTML = '<button id="tyCancel" title="取消修改 · Esc">取消</button><button id="tySave" class="primary" title="应用修改 · Ctrl+Enter">应用修改</button>'
  if(c.kind==='patch' && !c.cue?.capture){
    footer.querySelector('#tySave').insertAdjacentHTML('beforebegin',
      '<button id="tyReview" class="alt" aria-keyshortcuts="Control+Shift+Enter" title="逐帧核对原片、底图和草稿 · Ctrl+Shift+Enter">复核</button>')
  }
  viewer.before(bar)
  $('#inspector').append(side,footer)
  root.append(layer)
  const input = $('#tyInput'),
    mirror = $('#tyCopy'),
    svg = layer.querySelector('svg')
  document.body.classList.add('typesetting')
  if($('#toast').dataset.feedback)$('#toast').hidden=true
  surfaceEnter(side,'inspector')
  const ctrl = new AbortController(),
    signal = ctrl.signal
  if(title)placeDraftFonts(side,signal)
  const session = (typeSession = {
    id, render:paint, cancel:()=>finish(false), apply:()=>finish(true),
    get busy(){return closing}, get composing(){return ime}, get changed(){return index > 0},
    focus:()=>focus.focus({preventScroll:true}),
  })
  const items = [{text:c.text, range:[0,c.text.length]}]
  let index = 0,
    version = 0,
    queue = Promise.resolve(),
    source = c.text,
    focus = entry ? mirror : input,
    before, failure = '', view = 'draft',
    ime = false,
    moving = false,
    undoAfterApply = false,
    closing = false
  const live = () => typeSession === session && sameDirect(start) && !readOnlyReason()
  const doc = () => items[index],
    layoutInfo = () => doc()?.layout
  const alert = (msg) => {
    $('#tyAlert').textContent = msg || ''
    if (msg && $('#tyAlert').getBoundingClientRect().bottom > side.getBoundingClientRect().bottom)
      side.scrollTop = 0
  }
  const edge = (k, tail) => {
    const right = !!k.rtl !== !!tail
    return [k.q[right ? 1 : 0], k.q[right ? 2 : 3]]
  }
  let affinity = null
  const caretPos = (off) => {
    let m = layoutInfo(),
      cells = m.cells
    if (affinity?.at === off && affinity.page === m) return edge(affinity.cell, affinity.tail)
    const k = cells.find((k) => k.start === off)
    const prev = cells.find((k) => k.end === off)
    if (k) return edge(k, false)
    if (prev) return edge(prev, true)
    return m.fallback
  }
  const pick = ([x, y]) => {
    let best = Infinity,
      answer = { at: 0, pair: [0, 0] }
    for (const k of layoutInfo()?.cells || []) {
      for (const tail of [false, true]) {
        const [[x0, y0], [x1, y1]] = edge(k, tail)
        const u = x1 - x0,
          v = y1 - y0,
          h = u * u + v * v
        const a = clamp(((x - x0) * u + (y - y0) * v) / Math.max(1, h), 0.06, 0.94)
        const d = (x - x0 - u * a) ** 2 + (y - y0 - v * a) ** 2 + (a - 0.5) ** 2 * h * 0.09
        if (d < best) {
          best = d
          affinity = { page: layoutInfo(), cell: k, tail, at: tail ? k.end : k.start }
          answer = { at: tail ? k.end : k.start, pair: k.word || [k.start, k.end] }
        }
      }
    }
    return answer
  }
  const range = () => [focus.selectionStart, focus.selectionEnd]
  const selectRange = (start, end = start, refocus = true) => {
    if (refocus) {
      focus = input
      input.focus({ preventScroll: true })
    }
    focus.setSelectionRange(Math.min(start, end), Math.max(start, end), end < start ? 'backward' : 'forward')
    paint()
  }
  function paint() {
    if (!live() || !layoutInfo()) return
    let [a, b] = range(),
      m = layoutInfo(),
      at = focus.selectionDirection === 'backward' ? a : b
    if (focus.value !== doc().state.text) return
    const selected = m.cells.filter((k) => k.start < b && k.end > a)
    let points = selected
      .map((k) => '<polygon points="' + k.q.map((v) => v.join(',')).join(' ') + '"/>')
      .join('')
    const [[x0, y0], [x1, y1]] = caretPos(at)
    const path = 'M' + x0 + ' ' + y0 + 'L' + x1 + ' ' + y1
    if (a === b && document.activeElement === input) points += '<path d="' + path + '"/><path d="' + path + '"/>'
    svg.innerHTML = (view==='draft' ? (title?draftOutline(m):doc().outlines || '') : '') + points
    input.style.left = 100 * clamp(x0 / p.width, 0, 0.997) + '%'
    input.style.top = 100 * clamp(y0 / p.height, 0, 0.97) + '%'
    const other = focus === input ? mirror : input
    if (other.value !== focus.value) other.value = focus.value
    if (other.selectionStart !== a || other.selectionEnd !== b) other.setSelectionRange(a, b)
    doc().range = [a, b]
    const n = a === b ? '整层样式' : '已选 '+selected.length+' 字'
    $('#tyCount').textContent = n
    const spec = doc().state.typeset,
      f = c.finish || {}
    const v = Object.assign(
      {
        color: c.color,
        font: c.font,
        size: c.size,
        weight: Math.max(c.bold?700:1, f.weight??400),
        italic: !!f.italic,
        spacing: f.tracking || 0,
        outline: c.outline,
        stroke: f.strokeColor || '#101010',
        rise: 0,
        opacity: 1,
      },
      spec.runs.find((r) => r.start <= a && r.end > a)?.style,
    )
    if(title)currentTitleStyle(side,c,doc().transform,v)
    for (const el of side.querySelectorAll('[data-ink]')) {
      if (document.activeElement !== el) {
        let val = v[el.dataset.ink]
        el.value = typeof val === 'number' ? Number(val.toFixed(2)) : val
      }
    }
    for (const el of side.querySelectorAll('[data-flow]'))
      if (document.activeElement !== el) el.value = spec[el.dataset.flow]
    $('#tyBold').classList.toggle('on', v.weight >= 600)
    $('#tyItalic').classList.toggle('on', v.italic)
    $('#tyFit').textContent = c.kind === 'patch'
      ? (m.local ? '局部修复' : m.cells.some(k=>k.redrawn) ? '整行重排' : '原字')
      : m.lines + ' 行'
    $('#tyMeasure').textContent =
      Math.round(m.width) +
      ' / ' +
      Math.round(m.maxWidth) +
      ' px　字号 ' +
      Number(m.size.toFixed(1)) +
      (m.compression < 0.995 ? '　字宽 ' + Math.round(m.compression * 100) + '%' : '')
    alert(failure || m.notes.join(' · '))
  }
  function preview() {
    if (!live()) return
    const draft = { op: 'lettering', id, base, state: doc().state }
    pending = { t, rev: base, id: ++renderId, original:view==='source', draft:view==='draft'?draft:undefined }
    pump()
  }
  function showVersion(which) {
    if (ime || closing || !live() || !layoutInfo()) return
    view=which
    const comparing=view!=='draft'
    for(const b of $$('#tyCompare button'))b.setAttribute('aria-pressed',b.dataset.view===view)
    layer.hidden=side.inert=comparing
    $('#tySave').disabled=comparing
    if(review)review.disabled=comparing
    $('#tyUndo').disabled=comparing || index===0
    $('#tyRedo').disabled=comparing || index===items.length-1
    if(!comparing)session.focus()
    paint()
    preview()
  }
  $('#tyCompare').onclick=e=>{
    if(e.target.dataset.view)showVersion(e.target.dataset.view)
  }

  function renderDraft() {
    const target = doc(), ticket = ++version
    failure = ''
    pending = null
    renderId++
    markTextDraft(id,session.changed,source)
    $('#tyUndo').disabled = !index
    $('#tyRedo').disabled = index === items.length - 1
    $('#history [data-do=undo]').disabled = !index
    $('#history [data-do=redo]').disabled = index === items.length - 1
    const delayed = setTimeout(()=>{
      if(live() && ticket===version && !target.layout)$('#tyStatus').textContent='正在预览…'
    },300)
    $('#tyStatus').textContent = index ? '草稿' : ''
    const ready = () => {
      clearTimeout(delayed)
      $('#tyStatus').textContent = index ? '文字草稿 · 未应用' : ''
      target.outlines=showGlyphs(c,target.state,target.layout)
      paint()
      preview()
    }
    if (target.layout) {
      ready()
      return Promise.resolve(true)
    }
    // A complete prefix of local edits may already have a native layout.
    // Replay just the tail on that state. Different previews need not wait
    // for each other and only the latest can reach the canvas.
    let n = index
    while (n > 0 && !items[n].state) n--
    const steps = items.slice(n+1,index+1).flatMap(q=>q.steps)
    const body = {t,id,base,direct:start.direct,state:items[n].state}
    if(title && (target.transform||items[n].state?.transform))body.transform=target.transform||null
    if (steps.length === 1) body.step = steps[0]
    else if (steps.length) body.steps = steps
    const currentRequest = () => live() && ticket === version
    return rpc('letterView',body).then(next=>{
      if (!currentRequest()) return false
      if (next.id !== id || next.t !== t || next.epoch !== start.direct.epoch ||
          next.editTurn !== start.direct.turn || next.base !== base || next.state.text !== target.text)
        throw Error('预览与当前草稿不一致，请重试')
      Object.assign(target,next)
      if (!index && hit && document.activeElement === input) selectRange(...pick(hit).pair)
      ready()
      return true
    }).catch(err=>{
      clearTimeout(delayed)
      if (currentRequest()) {
        $('#tyStatus').textContent = '预览失败'
        alert(err.message)
      }
      return false
    })
  }
  function issue(step, after, transform=doc().transform) {
    if (closing || view!=='draft' || ime) return
    items.splice(++index)
    items.push({text:source,range:after,steps:Array.isArray(step)?step:[step],transform})
    if (index > 84) delete items[index-84].layout
    queue = renderDraft()
  }
  const updateText = () => {
    const value = focus.value
    if (source === value) return
    let a = before?.[0] ?? 0,
      b = before?.[1] ?? source.length
    if (
      !before ||
      !value.startsWith(source.slice(0, a)) ||
      !value.endsWith(source.slice(b)) ||
      a + source.length - b > value.length
    ) {
      a = 0
      b = source.length
      while (a < source.length && source[a] === value[a]) a++
      while (
        b > a &&
        value.length - source.length + b > a &&
        source[b - 1] === value[value.length - source.length + b - 1]
      )
        b--
    }
    // DOM edits can combine a base with a new accent or a family emoji.
    // Normalize the actual change at grapheme boundaries in the engine.
    // A native edit may replace just the modifier of an emoji. Include
    // the unchanged parts of that grapheme on both sides of the edit.
    if (layoutInfo() && doc().state.text === source) {
      const cells = layoutInfo().cells
      a = cells.find((k) => k.start < a && k.end > a)?.start ?? a
      b = cells.find((k) => k.start < b && k.end > b)?.end ?? b
    }
    if (a > 0 && /[\uDC00-\uDFFF]/.test(source[a] || '')) a--
    if (b < source.length && /[\uDC00-\uDFFF]/.test(source[b])) b++
    const step = { start: a, end: b, text: value.slice(a, value.length - source.length + b) }
    before = null
    source = value
    const other = focus === input ? mirror : input
    other.value = source
    other.setSelectionRange(...range())
    issue(step, range())
  }
  function travel(delta) {
    if (closing || view!=='draft' || !items[index+delta]) return
    index += delta
    input.value = mirror.value = source = doc().text
    before = null
    focus.focus({preventScroll:true})
    selectRange(...doc().range,false)
    queue = renderDraft()
  }
  function style(fields) {
    const [a, b] = range()
    issue({ start: a === b ? 0 : a, end: a === b ? source.length : b, ...fields }, [a, b])
    session.focus()
  }
  function release() {
    ctrl.abort()
    typeSession = null
    markTextDraft(id,false)
    layer.remove()
    side.remove()
    footer.remove()
    bar.remove()
    document.body.classList.remove('typesetting')
    pending = null
    renderId++
  }
  async function finish(save,repair=null) {
    if (closing || ime) return false
    if (save && view!=='draft') {
      showVersion('draft')
      return false
    }
    if (!save || (!session.changed && !repair)) {
      release()
      drawAll()
      return true
    }
    closing = true
    side.inert = layer.inert = footer.inert = true
    try {
      if (!live()) {
        alert('画面或图层已变化。可复制草稿，取消后重新选择。')
        return false
      }
      if (!await queue && live()) queue = renderDraft()
      if (!await queue || !live()) return false
      const steps = items.slice(1,index+1).flatMap(q=>q.steps)
      if (!steps.length && !doc().transform && !repair) {
        release()
        drawAll()
        return true
      }
      const update = await rpc('edit', {
        ops:[{op:'typeset',id,t,steps,...(doc().transform?{transform:doc().transform}:{}),...(repair?{repair}:{})}],
        base, direct:start.direct,
        expected:repair?{...doc().state,repair}:doc().state, delta:!repair, group:'',
      })
      const moved = !live()
      release()
      const sameProject = state.epoch === start.direct.epoch && p.revision === base
      accept(sameProject ? update : await rpc('state'),{
        keep:moved, record:sameProject ? {op:'typeset',id,repair:!!repair} : null,
      })
      if (!moved && update.unchanged) toast('文字没有变化')
      else if (!moved && p.revision !== base) {
        textFeedback(repair?'已应用文字与修复':'已修改'+scopeKind(c),'undo')
        if (undoAfterApply) await action('undo')
      }
      return true
    } catch (err) {
      failure=err.message
      alert(failure)
      return false
    } finally {
      closing = false
      undoAfterApply = false
      side.inert = layer.inert = footer.inert = false
      if (typeSession === session) session.focus()
    }
  }
  for (const el of [input, mirror]) {
    el.addEventListener('focus', () => {
      focus = el
      paint()
    })
    el.addEventListener('beforeinput', (evt) => {
      if (evt.inputType === 'historyUndo' || evt.inputType === 'historyRedo') {
        evt.preventDefault()
        travel(evt.inputType === 'historyUndo' ? -1 : 1)
        return
      }
      if (!ime) before = range()
    })
    el.addEventListener('input', () => {
      if (!ime && !closing) updateText()
    })
    el.addEventListener('compositionstart', () => {
      before = range()
      ime = true
      layer.classList.toggle('tyComposing',el === input)
    })
    el.addEventListener('compositionend', () => {
      ime = false
      layer.classList.remove('tyComposing')
      updateText()
    })
    el.addEventListener('selectionchange', () => {
      if (focus === el && !ime && !moving) paint()
    })
  }
  const keydown = (e) => {
    if (dlg.open) return
    e.stopPropagation()
    if (e.isComposing || ime) return
    const key = e.key.toLowerCase(),
      ctrl = e.ctrlKey || e.metaKey
    if (closing) {
      if (ctrl && key === 'z') undoAfterApply = true
      e.preventDefault()
      return
    }
    if (key === 'escape') {
      e.preventDefault()
      if(view!=='draft')return showVersion('draft')
      finish(false)
      return
    }
    if (ctrl && key === 'enter') {
      e.preventDefault()
      if(e.target.matches('[data-pose], input[data-ink], input[data-flow]')){
        if(!e.target.value.trim() || !e.target.reportValidity())return
        e.target.blur()
      }
      if (e.shiftKey && review)review.click()
      else finish(true)
      return
    }
    if (ctrl && ['s','e','o','n'].includes(key)) {
      e.preventDefault()
      const command = {s:e.shiftKey?'saveAs':'save',e:'export',o:'open',n:'new'}[key]
      leaveFor(command).catch(fail)
      return
    }
    if (view!=='draft')return
    if (ctrl && ['z', 'y', 'b', 'i'].includes(key)) {
      e.preventDefault()
      if (key === 'z' || key === 'y') travel(key === 'z' && !e.shiftKey ? -1 : 1)
      else $(key === 'b' ? '#tyBold' : '#tyItalic').click()
      return
    }
    if (e.target !== input || ctrl || !layoutInfo() || source !== doc().state.text) return
    if (['arrowup', 'arrowdown', 'home', 'end', 'arrowleft', 'arrowright'].includes(key)) {
      let [a, b] = range(),
        at = input.selectionDirection === 'backward' ? a : b,
        anchor = at === a ? b : a
      const cells = layoutInfo().cells
      let curr = cells.find((k) => k.start === at) || cells.at(-1)
      if (!curr) return
      const all = cells.filter((k) => k.line === curr.line)
      let next
      if (key === 'home' || key === 'end') next = key === 'home' ? all[0].start : all.at(-1).end
      else if (key === 'arrowleft' || key === 'arrowright') {
        const dir = key === 'arrowright' ? 1 : -1
        if (a !== b && !e.shiftKey) next = dir === 1 ? b : a
        else {
          const m = layoutInfo(),
            order = m.order
          let i =
            affinity?.page === m && affinity.at === at
              ? order.findIndex(
                  ([pos, j, tail]) => pos === at && cells[j] === affinity.cell && !!tail === affinity.tail,
                )
              : -1
          if (i < 0) i = order.findIndex(([pos, j, tail]) => pos === at && cells[j] === curr && !tail)
          if (i < 0) i = order.findIndex(([pos]) => pos === at)
          const prev = caretPos(at)[0]
          for (let n = i + dir; n >= 0 && n < order.length; n += dir) {
            const [pos, j, tail] = order[n],
              cell = cells[j],
              q = edge(cell, !!tail)[0]
            if (Math.abs(prev[0] - q[0]) + Math.abs(prev[1] - q[1]) < 0.02) continue
            next = pos
            affinity = { at: pos, cell, tail: !!tail, page: m }
            break
          }
          if (next == null) next = at
        }
      } else {
        const row = curr.line + (key === 'arrowdown' ? 1 : -1)
        const x = caretPos(at)[0][0]
        const matches = cells.filter((k) => k.line === row)
        let dist = Infinity
        for (const k of matches)
          for (const tail of [false, true]) {
            let d = Math.abs(edge(k, tail)[0][0] - x)
            if (d < dist) {
              dist = d
              next = tail ? k.end : k.start
            }
          }
      }
      if (next != null) {
        e.preventDefault()
        selectRange(e.shiftKey ? anchor : next, next)
      }
    }
  }
  window.addEventListener('keydown', keydown, { capture: true, signal })
  async function leaveFor(command,b,evt) {
    if (command === 'undo' || command === 'redo') return travel(command === 'undo' ? -1 : 1)
    const task = {save:'保存工程', saveAs:'另存工程', open:'打开工程', export:'导出视频', editHistory:'查看工程编辑记录'}[command]
    const next = evt?.target.closest('.clip')?.dataset.id || evt?.target.closest('[data-select]')?.dataset.select
    const time = evt?.target.closest('#sheet') ? timelineFrame(evt.clientX) : null
    if (!await resolveTextDraft(task || (next?'切换图层':'离开编辑'))) return
    if (time != null) seek(time)
    if (next) select(next)
    else if (command) await action(command,b,evt)
  }
  const outside = e => !dlg.open && ![bar,viewer,side,footer].some(el=>el.contains(e.target))
  window.addEventListener('pointerdown',e=>{
    if (outside(e)) e.stopImmediatePropagation()
  },{capture:true,signal})
  window.addEventListener('click',e=>{
    if (!outside(e)) return
    e.preventDefault()
    e.stopImmediatePropagation()
    const b=e.target.closest('[data-do]')
    leaveFor(b?.dataset.do,b,e).catch(fail)
  },{capture:true,signal})
  window.addEventListener('contextmenu',e=>{
    if (outside(e)) {
      e.preventDefault()
      e.stopImmediatePropagation()
    }
  },{capture:true,signal})
  layer.onpointerdown = (e) => {
    if (!layoutInfo() || !live() || closing) return
    e.preventDefault()
    if (e.altKey || e.button === 1) {
      const start = pan
      drag(e, (v) => {
        pan = [start[0] + v.clientX - e.clientX, start[1] + v.clientY - e.clientY]
        layout()
      })
      return
    }
    const k = pick(point(e))
    if (e.detail >= 2) return selectRange(...k.pair)
    const a = e.shiftKey
      ? focus.selectionDirection === 'backward'
        ? focus.selectionEnd
        : focus.selectionStart
      : k.at
    moving = true
    selectRange(a, k.at)
    layer.setPointerCapture(e.pointerId)
    layer.onpointermove = (v) => {
      if (moving) selectRange(a, pick(point(v)).at, false)
    }
  }
  layer.ondblclick = (e) => selectRange(...pick(point(e)).pair)
  layer.onpointerup = layer.onpointercancel = () => {
    moving = false
    layer.onpointermove = null
  }
  for (const el of side.querySelectorAll('[data-ink],[data-flow]')) {
    el.onchange = () => {
      if (!el.checkValidity() || !el.value.trim()) return
      const val = el.type === 'number' || el.dataset.ink==='weight' ? +el.value : el.value
      if (el.dataset.ink) style({ style: { [el.dataset.ink]: val } })
      else {
        issue({ [el.dataset.flow]: val }, range())
        session.focus()
      }
    }
  }
  if(title){
    const poseChange=(key,value)=>{
      const prev=doc().transform||{}
      const initial=key==='align'?c.align:keyAt(c,key)
      if(value===(prev[key]??initial))return
      const pose={...prev,[key]:value}
      if(value===initial)delete pose[key]
      issue([],range(),Object.keys(pose).length?pose:null)
    }
    for(const el of side.querySelectorAll('[data-pose]')){
      el.onchange=()=>{
        if(!el.value.trim()||!el.checkValidity()){el.reportValidity();return}
        poseChange(el.dataset.pose,+el.value/(el.dataset.pose==='scale'?100:1))
      }
    }
    for(const el of side.querySelectorAll('[data-place]')){
      el.onclick=()=>poseChange('align',el.dataset.place)
    }
    $('#tyResetPose').onclick=()=>issue([],range(),null)
    $('#tyHan select').onchange=e=>{
      const font=e.target.value
      if(!font)return
      const spans=Array.from(source.matchAll(/(?:\p{Script=Han}\p{Mark}*)+/gu),
        match=>({start:match.index,end:match.index+match[0].length,style:{font}}))
      if(spans.length)issue(spans,range())
      session.focus()
    }
  }
  if ($('#tyImpact')) $('#tyImpact').onclick=e=>{
    const k=e.target.closest('button')
    if (k) selectRange(+k.dataset.start,+k.dataset.end)
  }
  $('#tyBold').onclick = () => style({ style: { weight: $('#tyBold').classList.contains('on') ? 400 : 700 } })
  $('#tyItalic').onclick = () => style({ style: { italic: !$('#tyItalic').classList.contains('on') } })
  $('#tyClear').onclick = () => style({ clear: true })
  $('#tyUndo').onclick = () => travel(-1)
  $('#tyRedo').onclick = () => travel(1)
  $('#tyCancel').onclick = () => finish(false)
  $('#tySave').onclick = () => finish(true)
  const review=$('#tyReview')
  if(review)review.onclick=async()=>{
    if(closing || ime || !live() || job || view!=='draft')return
    const target=doc()
    review.disabled=true
    try{
      if(!await queue || !live() || target!==doc())return
      const proposal={draft:{op:'lettering',id,base,state:structuredClone(target.state)},
        layout:target.layout,changed:session.changed,
        valid:()=>live() && doc()===target && !ime && !closing}
      if(await localReview(c,t,proposal) && proposal.valid())await finish(true,proposal.draft.repair)
    }catch(e){if(live())alert(e.message)}
    finally{
      if(live()){
        review.disabled=false
        session.focus()
      }
    }
  }
  input.value = mirror.value = entry?.text ?? source
  layout()
  focus.focus({preventScroll:true})
  selectRange(...(entry?.range || [0,source.length]),false)
  if (entry && entry.text !== source) updateText()
  else queue = renderDraft()
  if (entry?.han) queue.then(ready=>{
    if (ready && live() && document.activeElement===mirror && !ime)
      side.querySelector('#tyHan:not([hidden]) select')?.focus()
  })
}
