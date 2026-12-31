// The desktop can make a human judgement about a crossing. The workflow
// keeps its original review status and the agent never receives a grant.
async function screenTracking(d) {
  stop()
  const key = d.key, report = d.workflow
  const {windows, gaps, weak} = report.screening
  const target = report.task.requirements.targets[0]
  const name = [clip(target.id)?.text, target.values.text].filter(Boolean).join(' → ')
  const watched = windows.map(() => new Set()), confirmed = new Set()
  const region = (id, label) => '<div class="scrView"><b>' + label + '</b><canvas id="' + id + '" aria-label="' + label + '"></canvas></div>'
  const pending = modal('逐段审片', '<div id="scrTrack">' +
    '<div class="row"><b class="cut" id="scrName">' + esc(name) + '</b>' + space +
    '<div id="scrZoom"><button id="scrArea">局部</button><button id="scrWhole">全画面</button></div></div>' +
    '<div class="scrViews">' + region('scrBefore', '改前') + region('scrAfter', '改后') + '</div>' +
    '<div class="row scrStatus"><strong id="scrFrame"></strong><span id="scrReason"></span>' + space +
    '<small id="scrProgress"></small></div>' +
    '<div id="scrBar"><div id="scrStrip"></div><input type="range" aria-label="对照帧" id="scrSeek"></div>' +
    '<div class="row scrTools"><button id="scrPrev" aria-label="上一帧" title="上一帧 · ←">' + icon('prev') + '</button>' +
    '<button id="scrPlay"></button><button id="scrNext" aria-label="下一帧" title="下一帧 · →">' + icon('next') + '</button>' +
    space + '<small><i class="scrWeak"></i>跟踪较弱</small>' +
    (gaps.length ? '<small><i class="scrGap"></i>缺口保留原片</small>' : '') + '</div>' +
    '<div id="scrWindows"></div><div id="scrHint" role="status"></div></div>',
    [['','返回草稿'], ['watch','确认本段','primary']], true)
  dlg.classList.add('scrDialog')
  const panel = $('#scrTrack'), seekBar = $('#scrSeek'), play = $('#scrPlay')
  const confirm = dlg.querySelector('[data-end=watch]')
  confirm.removeAttribute('data-end')
  confirm.id = 'scrConfirm'
  const views = [$('#scrBefore'), $('#scrAfter')]
  const buttons = windows.map((span, i) => {
    const button = document.createElement('button')
    button.onclick = () => open(i)
    $('#scrWindows').append(button)
    return button
  })
  let full = false, index = 0, frame, timer, running = false, request, loading = false
  const bounds = () => windows[index]
  const label = t => gaps.some(([a,b]) => a <= t && t < b) ? 'scrGap' :
    weak.some(([a,b]) => a <= t && t < b) ? 'scrWeak' : ''
  const current = () => d === agent.draft && key === d.key && report === d.workflow && !workflowStale(d)
  const active = () => panel.isConnected && dlg.open
  const complete = () => watched[index].size === bounds()[1] - bounds()[0]
  const remaining = () => windows.findIndex((_, i) => i !== index && !confirmed.has(i))
  const firstUnseen = () => {
    const [a,b] = bounds()
    for (let t=a; t<b; t++) if (!watched[index].has(t)) return t
    return a
  }
  function update() {
    const [a,b] = bounds(), done = complete()
    $('#scrPrev').disabled = frame <= a
    $('#scrNext').disabled = frame >= b - 1
    $('#scrProgress').textContent = '已看 ' + watched[index].size + ' / ' + (b-a) + ' 帧'
    confirm.disabled = !done || running || !!request
    confirm.textContent = remaining() < 0 ? '人工采纳' : '确认并看下一处'
    const help = !done && !running ? '播放剩余画面后可确认本段。' :
      '检查遮挡前后的字形和位置。' + (gaps.length ? '跟踪缺口保留原画，可能露出原字。' : '') + '采纳后可撤销。'
    if ($('#scrHint').textContent !== help) $('#scrHint').textContent = help
    const text = running ? '暂停' : !done && frame === b - 1 ? '补看' : done && frame === b - 1 ? '重播' : '播放'
    if (play.textContent !== text) play.innerHTML = icon(running ? 'pause' : 'play') + text
  }
  function pause() {
    clearTimeout(timer)
    running = false
  }
  // Dragging replaces a pending seek. Playback advances only after a
  // synchronised pair has been displayed, even on a slow decoder.
  async function paint() {
    if (loading) return
    loading = true
    while (active() && request) {
      const q = request
      try {
        const buf = await rpc('agentTrackPair', q, true)
        if (!active() || q !== request) continue
        if (!current()) throw Error('草稿已改变，请返回重新核对')
        const [w,h] = new Uint32Array(buf, 0, 2)
        for (const [i, canvas] of views.entries()) {
          if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h }
          const data = new Uint8ClampedArray(buf, 8 + i*w*h*4, w*h*4)
          canvas.getContext('2d').putImageData(new ImageData(data, w, h), 0, 0)
        }
        request = null
        $('#scrFrame').textContent = '第 ' + frame + ' 帧'
        const reason = $('#scrReason')
        reason.className = label(frame)
        reason.textContent = ({scrGap:'缺口 · 保留原片', scrWeak:'跟踪较弱'})[reason.className] || '相邻画面'
        if (document.hidden) pause()
        else watched[index].add(frame)
        if (running) {
          if (frame === bounds()[1] - 1 && complete()) pause()
          else timer = setTimeout(() => show(frame + 1 < bounds()[1] ? frame + 1 : firstUnseen()), 65)
        }
        update()
      } catch (err) {
        if (!active() || q !== request) continue
        request = null
        pause()
        update()
        confirm.disabled = true
        $('#scrHint').textContent = err.message
      }
    }
    loading = false
  }
  function show(t) {
    clearTimeout(timer)
    const [a,b] = bounds()
    frame = Math.max(a, Math.min(b-1, t))
    seekBar.value = frame
    confirm.disabled = true
    request = {key, t:frame, full}
    paint()
  }
  function open(i) {
    index = i
    const [a,b] = bounds()
    for (const [j, button] of buttons.entries()) {
      button.setAttribute('aria-pressed', j === i)
      button.innerHTML = (confirmed.has(j) ? icon('check') : '第 ' + (j+1) + ' 处') + '　' + workflowFrame(windows[j]) + ' 帧'
    }
    seekBar.min = a
    seekBar.max = b-1
    $('#scrStrip').innerHTML = Array.from({length:b-a}, (_, j) => '<i class="' + label(a+j) + '"></i>').join('')
    running = !lowMotion() && !complete()
    show(firstUnseen())
    update()
  }
  function zoom(whole) {
    full = whole
    $('#scrArea').setAttribute('aria-pressed', !full)
    $('#scrWhole').setAttribute('aria-pressed', full)
    if (frame != null) show(frame)
  }
  function toggle() {
    if (running) pause()
    else {
      running = true
      show(frame >= bounds()[1]-1 ? firstUnseen() : frame)
    }
    update()
  }
  const step = n => { pause(); show(n) }
  $('#scrArea').onclick = () => zoom(false)
  $('#scrWhole').onclick = () => zoom(true)
  play.onclick = toggle
  $('#scrPrev').onclick = () => step(frame-1)
  $('#scrNext').onclick = () => step(frame+1)
  seekBar.oninput = () => step(+seekBar.value)
  const keys = e => {
    if (!active() || e.altKey || e.metaKey || e.ctrlKey) return
    if (e.key === 'ArrowRight' || e.key === 'ArrowLeft') step(frame + (e.key === 'ArrowRight' ? 1 : -1))
    else if (e.code === 'Space' && !e.target.closest('button')) toggle()
    else return
    e.preventDefault()
    e.stopPropagation()
  }
  confirm.onclick = () => {
    if (!complete() || request || running) return
    confirmed.add(index)
    const next = remaining()
    if (next < 0) closeModal('accept')
    else open(next)
  }
  zoom(false)
  open(0)
  dlg.addEventListener('keydown', keys)
  const answer = await pending
  dlg.removeEventListener('keydown', keys)
  pause()
  return answer === 'accept' && current() && confirmed.size === windows.length && {tracking:windows}
}

async function trackingRecord(r, current) {
  const {windows, gaps, weak} = r.reviewedTracking
  const {scope, targets} = r.requirements
  const target = targets[0]
  const rows = (name, spans) => spans.length ? '<h3>' + name + '</h3><div class="scrHistory">' +
    spans.map(s => '<button data-end="at-' + s[0] + '">' + workflowFrame(s) + ' 帧' + icon('forward') + '</button>').join('') + '</div>' : ''
  const title = [target.before?.text, target.values.text].filter(Boolean).join(' → ')
  const action = await modal('本机审片记录 · ' + workflowFrame(r.range) + ' 帧',
    '<div class="wfIntent">' + esc(title) + '</div><div class="scroll wfDetail">' +
    '<p>曾逐帧核对 ' + workflowFrame(scope) + ' 帧，人工采纳。风险仍保留。</p>' +
    rows('看过的过渡', windows) + rows('跟踪缺口 · 保留原片', gaps) + rows('跟踪较弱', weak) + '</div>' +
    '<small>记录只说明当时的决定。点击帧段可查看当前画面。</small>',
    [['','关闭'], ...(current && isType(current) ? [['edit','继续改字','primary']] : [])], true)
  if (!action) return
  if (current) select(current.id)
  seek(action === 'edit' ? r.range[0] : +action.slice(3))
  if (action === 'edit') return workflowEdit(false,current.id)
}
