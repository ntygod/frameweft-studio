// The modal owns one uncommitted layout. Only Apply creates a project
// transaction. Rust renders both this isolated plane and the complete shot.
async function artDialog(c, prefill = null, trial = null) {
  stop()
  await chain
  if (!c?.plane || !active(c)) return toast('请把播放头移到这块平面上')
  if(trial){
    if(trial.base!==p.revision || trial.id!==c.id || target()?.id!==c.parent || readOnlyReason(clip(c.parent)))return scopeStopped()
  }else if(current()?.id!==c.id || readOnlyReason(c))return scopeStopped()
  const opened = beginDirect()
  const hits = motionIndex(c).hits
  const observed = (t) => hits.has(tmFrame(c, t))
  if (!observed(T)) return toast('这一帧没有平面跟踪结果，请先调整四角')
  const videos = trial ? [] : p.assets.filter((a) => a.kind === 'video' && !a.preview)
  const media = trial ? [] : p.assets.filter((a) => a.kind === 'image' && !a.preview)
  const base = p.revision,
    locked = ['x', 'y', 'scale', 'angle'].some((k) => c.keys[k]?.length)
  const first = c.start,
    last = end(c) - 1,
    initial = T
  const done = modal(
    '正视编辑',
    `<div class="artDesk">
      <section class="artLeft">
        <div id="artContext" hidden>
          <div class="artTools">
            ${toolButton('artReturn','back',trial?'返回预览':'返回时间线')}
            <b>正视编辑</b>${sep}<span id="artReference"></span>${space}
            <div class="artTabs" role="group" aria-label="镜头内容">
              <button class="small" data-context="source" aria-pressed="true">原片</button>
              <button class="small" data-context="occlusion" aria-pressed="false">遮挡</button>
              <button class="small" data-context="shot" aria-pressed="false">合成</button>
            </div>
            ${toolButton('artFullShot','focus','单独查看镜头 · F')}
          </div>
          <div id="artShot"><canvas aria-label="同一帧的镜头定位"></canvas>
            <svg id="artShotOutline" aria-hidden="true" hidden><polygon/><circle/><circle/><circle/><circle/></svg>
            <span id="artQuad" hidden>${icon('pick')}四角定位</span><small role="status"></small></div>
        </div>
        <div class="artTools" id="artBar">
          <div id="artViews" role="group" aria-label="正视视图">
            <button data-view="result" class="small on">正视排版</button>
            <button data-view="source" class="small" title="正视原字">原字</button>
            <button data-view="occlusion" class="small" title="正视保护区">遮挡</button>
            <button data-view="shot" class="small" title="镜头效果">镜头</button>
          </div>${sep}
          <select id="artSurface" aria-label="排版预览">
            <option value="layers">仅看图层</option><option value="result">带纹理</option>
          </select>
          ${space}
          ${toolButton('artGrid','grid','对齐网格 · G','网格','small')}
          <label class="artBackdrop">
            <i></i>
            <select id="artMat" aria-label="预览底色" title="底色仅用于排版，不写入成片">
              <option value="#eee6d2">浅衬底</option><option value="#72747a">灰衬底</option>
              <option value="#15171b">深衬底</option><option value="transparent">透明</option>
            </select>
          </label>
          ${toolButton('artOutline','eye','显示选框 · H')}
          ${toolButton('artSplit','layout','同时看镜头和正视图')}
        </div>
        <div id="artStage" tabindex="0" aria-label="正视画布，拖动或用方向键移动图层">
          <div id="artPaper" hidden><canvas aria-label="平面预览"></canvas>
            <canvas id="artStroke" hidden></canvas><div id="artRuler" aria-hidden="true"></div>
            <div id="artGuides" hidden></div>
            <div id="artPaintArea" hidden></div>
            <div id="artBox" hidden><i></i><i></i><i></i><i></i><b title="旋转 · 按住 Shift 吸附到 15°"></b></div>
          </div>
          <div id="artMessage" role="status">正在读取平面…</div>
        </div>
        <div class="artTime">
          <div class="taskClock"><time id="artFrame"></time><small>/</small><time id="artLastFrame"></time></div>
          <div class="taskPlay">
            ${toolButton('artStart','skipBack','首帧 · Home')+toolButton('artBack','prev','上一帧')+
              toolButton('artPlay','play','播放静音预览 · Space')+toolButton('artNext','next','下一帧')+
              toolButton('artEndFrame','skipNext','末帧 · End')}
          </div>
          <div class="taskView">
            <span title="静音预览">${icon('mute')}</span>${sep}
            <button id="artZoom" title="放大正视排版" aria-pressed="false">适应</button>
            ${toolButton('artExpand','focus','专注预览 · F')}
          </div>
        </div>
      </section>
      <section class="artSide">
        <div class="taskSectionHead">${icon('layers')}<h3>平面图层</h3>${space}
          ${toolButton('artRaise','back','上移一层')+toolButton('artLower','forward','下移一层')+
            toolButton('artRemove','trash','删除选中图层')}
        </div>
        <div id="artLayers" aria-label="正视排版的图层"></div>
        <div id="artUnavailable" role="status" hidden><span></span><button id="artResume" class="small"></button></div>
        <div id="artLockInfo" hidden>${icon('locked')}<span>本次排版已锁定</span>${space}<button id="artRelease" class="small">解锁</button></div>
        <div id="artFields"></div>
        <div class="artCommands">
          <button class="small" id="artFit">自动排版</button>${space}<span id="artDimensions" class="cut"></span>
        </div>
        <details class="artMeasures"><summary>平面宽高比</summary></details>
        <div class="artNotice"><button class="small" id="artClip" hidden aria-live="polite"></button><span id="artHelp"></span></div>
      </section>
      <section class="artSide" id="artReviewShots" hidden></section>
      <div id="artTape" class="taskTape">
        <div class="tapeHeader"><b>${icon('clock')}生效范围</b><span id="artRange"></span>
          <button id="artAnchor" class="small" title="跳回进入排版时的画面">${icon('key')}<span></span></button>
          ${space}<span id="artFrameIndex"></span>${sep}<span>${rateLabel()} fps</span></div>
        <div class="tapeNames"><div>${icon('film')}<b class="cut"></b></div></div>
        ${frameStripMarkup('artTime','浏览镜头')}
      </div>
    </div>`,
    [['',trial?'返回预览':'取消'],['ok',trial?'生成预览':'应用更改','primary']], true,
  )
  toolWorkspace('artDialog',{
    title:'正视编辑',back:trial?'返回改字预览':'返回时间线',
    left:toolButton('artUndo','undo','撤销排版 · Ctrl+Z')+toolButton('artRedo','redo','重做排版 · Ctrl+Y'),
    rail:toolButton('artLayersTool','layers','定位所选图层')+sep+
      toolButton('artSelect','cursor','选择与移动')+toolButton('artType','text','编辑文字')+
      toolButton('artPen','ink','画一笔 · B')+sep+toolButton('artAddWord','caption','添加文字')+
      toolButton('artAddImage','image','添加图片')+toolButton('artAddVideo','film','添加视频画面')+
      space+toolButton('artAspectTool','tune','调整平面宽高比'),
    help:'<p>上方核对原片或合成。下方正视排版，预览底色不会写入成片。</p>'+
      '<p>拖动文字和笔画调整位置，拖角缩放。拖圆点可旋转，按住 Shift 吸附角度。</p>'+
      '<p>聚焦画布后，B 画笔、G 网格、H 选框。方向键移动一像素，按住 Shift 移动十像素。</p>'+
      '<small>锁只在本次排版生效。单击图层右侧的锁可解锁。</small>',
  })
  const root = $('.artDesk'),
    stage = $('#artStage'),
    paper = $('#artPaper'),
    canvas = $('#artPaper canvas')
  const box = $('#artBox'),
    message = $('#artMessage'),
    layers = $('#artLayers'),
    fields = $('#artFields')
  const submit = $('#dialog [data-end="ok"]')
  let revised, sending=false
  if(trial){
    $('#artAddImage').title=$('#artAddVideo').title='建层后可添加外部素材'
    submit.onclick=async e=>{
      e.stopPropagation()
      if(sending || submit.disabled || !sameDirect(opened) || !live())return
      const cancel=dlg.oncancel
      sending=true
      root.inert=$('.taskRail').inert=$('#dialog footer').inert=$('#dialog .heading').inert=true
      dlg.oncancel=event=>event.preventDefault()
      submit.textContent='正在生成…'
      try{
        const next=await rpc('appearanceArt',{...trialHandle(trial),operation:operation()})
        if(!live()||!sameDirect(opened)){
          rpc('appearanceDismiss',trialHandle(next)).catch(fail)
          if(live())closeModal()
          return
        }
        revised={...next,editedArt:true}
        closeModal('revised')
      }catch(err){
        if(live()){
          hint.textContent=err.message
          submit.textContent='重新生成'
        }
      }finally{
        sending=false
        if(live()){
          root.inert=$('.taskRail').inert=$('#dialog footer').inert=$('#dialog .heading').inert=false
          dlg.oncancel=cancel
        }
      }
    }
  }
  const hint = $('#artHelp'),
    warning = $('#artClip')
  const trail = $('#artStroke')
  let pen = false,
    gesture,
    penColor = c.color,
    penWidth
  const ratios = [
    [3, 1],
    [2, 1],
    [16, 9],
    [4, 3],
    [1, 1],
    [3, 4],
    [9, 16],
  ]
  $('.artMeasures').insertAdjacentHTML(
    'beforeend',
    `<div class="artRatio" title="已知实物尺寸时填写宽高。只校正排版比例，保留原有四角">
      <label for="artAspect">宽高比</label>
      <select id="artAspect">
        <option value="auto">按参考帧</option>
        ${ratios.map(([w, h]) => `<option value="${w / h}">${w} ∶ ${h}</option>`).join('')}
        <option value="custom">自定义</option>
      </select>
      <div id="artMeasure" hidden>
        <input aria-label="实物宽度" type="number" step="any" id="artW">∶<input aria-label="实物高度" type="number" step="any" id="artH">
        <span role="alert" hidden>比例范围 0.05 至 20</span>
      </div>
    </div>`,
  )
  const aspect = $('#artAspect'),
    measure = $('#artMeasure'),
    wField = $('#artW'),
    hField = $('#artH'),
    invalid = $('#artMeasure span')
  const source = {
    artwork: c.plane.artwork || [],
    values: {},
    aspect: c.plane.aspect ? Math.fround(c.plane.aspect) : null,
  }
  // Session-only locks protect layout work without changing project permissions.
  const holds = new Set()
  const held = (i=selected) => holds.has(state.artwork[i]?.key ?? null)
  const history = [],
    future = []
  let state = structuredClone(source),
    selected = !c.text && !c.plane.decal ? state.artwork.findIndex((it) => it.content.kind === 'video') : -1,
    frame = initial,
    view = 'result',
    split = !!c.text && !c.plane.decal,
    context = 'source'
  let info,
    drag,
    sequence = 0,
    running = false,
    timer,
    group,
    grid = false,
    scrub = null,
    ordering = null,
    outline = true
  const live = () => dlg.open && root.isConnected
  let shotOnly=false,zoomed=false,typing=false,lastSeen=initial
  const unavailable=()=>!sameDirect(opened)?'unknown':scopeReason(c,frame)
  const readLayer=()=>!!unavailable() || held() || !!currentItem()?.hidden
  const surface=$('#artSurface'),mat=$('#artMat')
  if (c.plane.decal || !c.text) surface.value='result'
  if (!media.length && !trial) $('#artAddImage').title='请先导入一张图片'
  if (!videos.length && !trial) $('#artAddVideo').title='请先导入视频'
  const currentItem = () => state.artwork[selected]
  const baseValue=key=>key==='tracking'?(c.finish?.tracking??0):key==='weight'?(c.finish?.weight??400):c[key]
  const primary=key=>state.values[key]??(['tracking','weight'].includes(key)?baseValue(key):keyAt(c,key,frame))
  const changeBase = (key, v) => {
    if (v === baseValue(key)) delete state.values[key]
    else state.values[key] = v
  }
  const originalArt=JSON.stringify(source.artwork)
  function operation(){
    // Leave untouched strokes and linked media in the native snapshot.
    // A JS round trip alone can change signed zero in their coordinates.
    const delta={}
    if(JSON.stringify(state.artwork)!==originalArt)delta.artwork=state.artwork
    if(state.aspect!==source.aspect)delta.aspect=state.aspect
    if(Object.keys(state.values).length)delta.values=state.values
    if(Object.keys(delta).length)return {op:'surfaceArt',id:c.id,t:initial,...delta}
  }
  // Words carried from another cut stay a draft until Apply. Keep every
  // layer already on this plane; add only keys it does not have.
  if (prefill) {
    const fresh = (prefill.artwork || []).filter((it) => !state.artwork.some((v) => v.key === it.key))
    state.artwork = [...state.artwork, ...structuredClone(fresh)]
    for (const [k, v] of Object.entries(prefill.values || {})) changeBase(k, v)
  }
  // Link names belong to the current timeline. Reuse a clip's projection and
  // end policy when switching the feed. Never infer a link from a filename.
  const outside = new Map()
  function register(groups, clip, items) {
    for (const { content: v } of items) {
      if (v.kind !== 'video' || !v.link) continue
      if (!groups.has(v.link)) groups.set(v.link, { asset: v.asset, shots: [] })
      groups.get(v.link).shots.push(clip)
    }
  }
  for (const other of p.clips)
    if (other !== c && other.id !== c.id && other.plane?.artwork) register(outside, other, other.plane.artwork)
  const feeds = () => {
    const known = new Map()
    register(known, c, state.artwork)
    for (const [name, value] of outside) {
      if (known.has(name)) known.get(name).shots.push(...value.shots)
      else known.set(name, value)
    }
    return known
  }
  function switches() {
    if (!outside.size) return []
    const ops = new Map()
    for (const { content: v } of state.artwork) {
      if (v.link && outside.has(v.link) && outside.get(v.link).asset !== v.asset)
        ops.set(v.link, { op: 'screenSource', link: v.link, asset: v.asset })
    }
    return [...ops.values()]
  }
  let visit
  const looking = () => view === 'shot' && visit
  const playhead = () => (looking() ? visit.frame : frame)
  const tape=$('#artTape'),play=$('#artPlay')
  const tapeClip=()=>looking()?visit.clip:c
  const shotMedia=()=>clip(tapeClip().parent)
  const film=frameStrip($('#artTime'),{
    live,read:t=>sourceThumbnail(shotMedia(),t),select:t=>go(t),
    paused:()=>!!drag || !!scrub || !!gesture || !!sending || transport.playing(),
  })
  const transport=toolPlay(play,{
    first:()=>tapeClip().start,last:()=>end(tapeClip())-1,
    time:playhead,seek:t=>go(t,true),alive:live,ready:()=>!!root.dataset.ready && !running,
  })
  function tapeStatus(){
    const current=tapeClip(),low=current.start,high=end(current)-1,t=playhead()
    if(tape.dataset.clip!==current.id){
      transport.stop()
      tape.dataset.clip=current.id
      film.setRange(low,high,current.id)
      tape.querySelector('.tapeNames b').textContent=asset(shotMedia()?.asset)?.name||p.name
      $('#artRange').textContent=tc(low,false)+' – '+tc(high,false)
      $('#artLastFrame').textContent=tc(high+1)
      $('#artAnchor').hidden=current!==c
      $('#artAnchor span').textContent='进入时　'+tc(initial)
      play.disabled=low===high
    }
    film.pointAt(t)
    $('#artFrame').textContent=tc(t)
    $('#artFrameIndex').textContent='第 '+t+' 帧'
    $('#artStart').disabled=$('#artBack').disabled=t<=low
    $('#artEndFrame').disabled=$('#artNext').disabled=t>=high
  }
  // When the layout revision or the shot changes, never leave a stale
  // selection box on a frame without a tracked surface.
  function canMove(){
    return !readLayer() && !(selected<0 && locked) && observed(frame)
  }
  function layoutLocks(){
    const why=unavailable(),hidden=!!currentItem()?.hidden
    fields.inert=!!why || held() || hidden
    layers.inert=$('.artMeasures').inert=!!why
    $('#artUnavailable').hidden=!why && !hidden
    $('#artLockInfo').hidden=!!why || !held()
    if(why || hidden){
      $('#artUnavailable span').textContent=why?scopeDescription(c,why)[0]+' · 只读':'图层已隐藏'
      $('#artResume').textContent=why?'回到第 '+lastSeen+' 帧':'显示图层'
      $('#artResume').disabled=why?!sameDirect(opened):held()
    }
    $('#artRaise').disabled=!!why||selected<0||held()||selected>=state.artwork.length-1||held(selected+1)
    $('#artLower').disabled=!!why||selected<=0||held()||held(selected-1)
    $('#artRemove').disabled=!!why||selected<0||held()
    $('#artType').disabled=!$('#artText') || fields.inert
    $('#artSelect').setAttribute('aria-pressed',String(!pen && (held()||!$('#artText'))))
    $('#artType').setAttribute('aria-pressed',String(!pen && !$('#artType').disabled))
    $('#artFit').disabled=!!why || !info?.fit || view!=='result' || !root.dataset.ready || root.dataset.ready==='error' ||
      held(-1) || state.artwork.some((it,i)=>held(i)||it.hidden)
  }
  function screens(v) {
    const groups = feeds(),
      links = [...groups]
    const shots = [...new Set(groups.get(v.link)?.shots || [])]
    const options = (list, current) =>
      list
        .map(
          ([value, label]) =>
            '<option value="' +
            esc(String(value)) +
            '"' +
            (current === value ? ' selected' : '') +
            '>' +
            esc(label) +
            '</option>',
        )
        .join('')
    const assigns = [
      ['', '仅此处独立'],
      ...links.map(([key, g]) => [key, key + ' · ' + g.shots.length + ' 处']),
      ['\n', '新建共享片源…'],
    ]
    return (
      '<div class="artScreen"><label><span>片源</span><select id="artLink" aria-label="片源共享">' +
      options(assigns, v.link || '') +
      '</select></label>' +
      '<select id="artVideo" aria-label="视频素材">' +
      options(
        videos.map((a) => [a.id, a.name + ' · ' + a.w + '×' + a.h]),
        v.asset,
      ) +
      '</select>' +
      '<div class="artEdit"><select id="artCrop" aria-label="视频画幅">' +
      options(
        [
          ['cover', '铺满裁切'],
          ['contain', '完整显示'],
        ],
        v.fit,
      ) +
      '</select><select id="artEnd" aria-label="视频结束后">' +
      options(
        [
          ['hold', '停在末帧'],
          ['loop', '循环播放'],
          ['hide', '到尾隐藏'],
        ],
        v.end,
      ) +
      '</select></div>' +
      '<label id="artFocusRow"><span></span><input id="artFocus" aria-label="视频对齐位置" type="range" min="0" max="100"><output></output></label>' +
      '<div id="artFrameNote" class="cut"></div>' +
      (shots.length > 1
        ? '<button class="small" id="artVisit">' + icon('film') + '核对 ' + shots.length + ' 个镜头</button>'
        : '') +
      '</div>'
    )
  }
  function updateScreen() {
    const it = currentItem(),
      v = it?.content
    if (v?.kind !== 'video') return
    const a = asset(v.asset),
      dims = info?.reference,
      aspect = state.aspect ?? (dims ? dims[0] / dims[1] : 1)
    const fit = v.fit === 'cover',
      axis = a.w / a.h > aspect === fit ? 0 : 1
    const pos = Math.round(100 * v.focus[axis])
    const row = $('#artFocusRow')
    row.hidden = Math.abs(a.w / a.h / aspect - 1) < 0.001
    row.querySelector('span').textContent = (axis ? '上下' : '左右') + (fit ? '取景' : '对齐')
    $('#artFocus').dataset.axis = axis
    $('#artFocus').value = pos
    row.querySelector('output').textContent = pos + '%'
    const s = info?.screens?.[it.key],
      note = $('#artFrameNote')
    const current = view !== 'shot' && s && info.frame === frame && root.dataset.ready
    const progress = current
      ? s.frame === null
        ? '已播完 · 隐藏'
        : '片源 ' + (s.frame + 1) + ' / ' + s.frames + ' 帧'
      : a.w + '×' + a.h
    note.textContent = progress + ' · 仅画面，沿用原声'
    note.title = a.name
    if ($('#artVisit')) $('#artVisit').onclick = () => seeShot(c)
  }
  const reviews = $('#artReviewShots')
  function seeShot(peer, compare = false) {
    stopPen()
    const t = peer === c ? frame : peer.start + Math.floor((peer.len - 1) / 2)
    visit = { clip: peer, frame: visit?.clip === peer ? visit.frame : t, compare }
    const v = currentItem().content
    const group = feeds().get(v.link)
    const cuts = [...new Set(group.shots)].sort((a, b) => a.start - b.start || a.track - b.track)
    const rows = cuts.map((shot, i) => {
      const items = shot === c && !compare ? state.artwork : shot.plane.artwork
      const uses = items.filter(
        (it) =>
          it.content.link === v.link ||
          (compare && shot === c && it.key === currentItem().key && it.content.kind === 'video'),
      )
      const names = uses.map(
        ({ content: m, hidden, opacity }) =>
          (m.fit === 'cover' ? '铺满' : '完整') +
          ' · ' +
          { loop: '循环', hold: '停末帧', hide: '到尾隐藏' }[m.end] +
          (hidden || !opacity || shot.hidden ? ' · 已隐藏' : ''),
      )
      return (
        '<button data-index="' +
        i +
        '" aria-pressed="' +
        (peer === shot) +
        '"><b>' +
        (shot === c ? '本处' : '镜头 ' + (i + 1)) +
        '　' +
        shot.start +
        '–' +
        (end(shot) - 1) +
        ' 帧</b><small>' +
        (names.join(' / ') || '原画面') +
        '</small></button>'
      )
    })
    reviews.innerHTML =
      '<div class="artTools"><h3>核对共享片源</h3>' +
      space +
      '<button class="small" id="artReturn">返回编辑</button></div>' +
      '<div class="artFeed"><b class="cut">' +
      esc(v.link) +
      '</b><span class="cut">' +
      esc(compare ? '打开编辑器时的合成' : asset(v.asset).name) +
      '</span></div>' +
      '<div class="artCompare"><button aria-pressed="' +
      compare +
      '">打开时</button><button aria-pressed="' +
      !compare +
      '">当前预览</button></div>' +
      '<div class="artVisits">' +
      rows.join('') +
      '</div>'
    $('#artReturn').onclick = () => mode('result')
    $('.artCompare').onclick = (e) => {
      if (e.target.tagName === 'BUTTON') seeShot(peer, e.target === e.currentTarget.firstChild)
    }
    $('.artVisits').onclick = (e) => {
      const row = e.target.closest('button')
      if (row) seeShot(cuts[+row.dataset.index], visit.compare)
    }
    mode('shot')
    const current = reviews.querySelector('.artVisits [aria-pressed="true"]')
    current.focus({ preventScroll: true })
    current.scrollIntoView({ block: 'nearest' })
  }
  function switchPlacement(el) {
    const v = currentItem().content
    save()
    if (el.id === 'artLink') {
      const groups = feeds()
      if (el.selectedIndex === el.options.length - 1) {
        let i = 1
        while (groups.has('屏幕 ' + i)) i++
        v.link = '屏幕 ' + i
      } else if (!el.value) delete v.link
      else {
        v.link = el.value
        v.asset = groups.get(v.link).asset
      }
    } else {
      for (const { content: w } of state.artwork) if (w === v || (v.link && v.link === w.link)) w.asset = el.value
    }
    refresh()
  }
  const snapshot = () => ({ state: structuredClone(state), selected })
  function save(groupKey = null) {
    if (!groupKey || groupKey !== group) history.push(snapshot())
    if (history.length > 64) history.shift()
    group = groupKey
    future.length = 0
  }
  function step(from, to) {
    if (unavailable() || !from.length) return
    to.push(snapshot())
    const pick = from.pop()
    state = pick.state
    selected = pick.selected
    syncMeasure()
    group = null
    refresh()
  }
  function syncMeasure() {
    const v = state.aspect
    const preset = ratios.find(([w, h]) => Math.fround(w / h) === Math.fround(v))
    aspect.value = v === null ? 'auto' : preset ? String(preset[0] / preset[1]) : 'custom'
    invalid.hidden = true
    measure.hidden = aspect.value !== 'custom'
    if (!measure.hidden) {
      wField.value = +v.toFixed(6)
      hField.value = 1
    }
  }
  function setAspect(value, key) {
    if (value !== state.aspect) {
      save(key)
      state.aspect = value
    }
    request()
  }
  aspect.onchange = () => {
    group = null
    invalid.hidden = true
    measure.hidden = aspect.value !== 'custom'
    if (measure.hidden) return setAspect(aspect.value === 'auto' ? null : Math.fround(+aspect.value))
    const [w, h] = info?.reference || [1, 1]
    wField.value = +(state.aspect ?? w / h).toFixed(6)
    hField.value = 1
    wField.select()
  }
  measure.oninput = () => {
    const w = wField.valueAsNumber,
      h = hField.valueAsNumber,
      ratio = w / h
    invalid.hidden = w > 0 && h > 0 && ratio >= 0.05 && ratio <= 20
    if (!invalid.hidden) {
      submit.disabled = true
      return
    }
    setAspect(Math.fround(ratio), 'aspect')
  }
  function status() {
    reviews.hidden = !looking()
    $('.artDesk > .artSide').hidden = !!looking()
    $('.artRatio').hidden = !!looking()
    const why=unavailable()
    $('#artUndo').disabled = !!why || !history.length
    $('#artRedo').disabled = !!why || !future.length
    tapeStatus()
    layoutLocks()
    const readonly=!!looking()
    $('.taskRail').inert=readonly || !!why
    surface.disabled=view!=='result'
    mat.disabled=view!=='result'||surface.value!=='layers'
    $('#artZoom').disabled=view==='shot'
    $('#artZoom').textContent=zoomed && view!=='shot'?'150%':'适应'
    $('#artZoom').setAttribute('aria-pressed',String(zoomed && view!=='shot'))
    $('#taskBadge').textContent=readonly?'检查片源':why?'只读':trial?'草稿':'正视编辑'
    $('#artAddVideo').disabled = !!why || !videos.length || state.artwork.length >= 16
    const changes = switches()
    const count = changes.length ? changes.reduce((n, { link }) => n + feeds().get(link).shots.length, 0) : 0
    submit.innerHTML = icon(trial?'play':'check') + (trial ? '生成预览' : count ? '联动更换 ' + count + ' 处' : '应用更改')
    updateScreen()
    $('#artPen').disabled = !!why || state.artwork.length >= 16 || view !== 'result'
    $('#artPen').classList.toggle('on', pen)
    $('#artPen').setAttribute('aria-pressed', String(pen))
    $('#artAddWord').disabled = !!why || state.artwork.length >= 16
    $('#artAddImage').disabled = !!why || !media.length || state.artwork.length >= 16
    $('#artContext').hidden = !split || view !== 'result'
    if ($('#artContext').hidden && shotOnly) focusShot(false)
    $('#artSplit').classList.toggle('on',split && view === 'result')
    $('#artSplit').setAttribute('aria-pressed',split && view === 'result')
    $('#artGrid').disabled = view === 'shot'
    $('#artOutline').disabled = view !== 'result'
    $('#artGrid').classList.toggle('on', grid && view !== 'shot')
    $('#artOutline').classList.toggle('on', outline && view === 'result')
    $('#artGrid').setAttribute('aria-pressed', String(grid))
    $('#artOutline').setAttribute('aria-pressed', String(outline))
    for (const b of root.querySelectorAll('[data-view]')) {
      b.classList.toggle('on', b.dataset.view === view)
      b.setAttribute('aria-pressed', String(b.dataset.view === view))
    }
    hint.textContent = why ? scopeDescription(c,why)[1] : pen
      ? '在画布上画一笔，松开后可调整颜色和粗细。Esc 退出画笔'
      : view === 'occlusion'
        ? '蓝色为估计遮挡，绿色为手绘保护。切到镜头效果检查边缘'
        : view === 'shot'
          ? looking()
            ? visit.compare
              ? '正在查看打开编辑器时的画面'
              : '共享片源预览 · 拖动时间线核对各处镜头'
            : '镜头效果包含其他图层和调色'
          : view === 'source'
            ? '原片取样，切回正视图继续编辑'
            : selected < 0 && locked
              ? '主层的位置带有关键帧，请在时间线上调整'
              : currentItem()?.hidden
                ? '图层已隐藏，点击图层旁的眼睛可显示'
                : prefill && !history.length
                  ? (prefill.values?.text != null ? '已填入旧版主文和副标题' : '已填入旧版副标题，主文保留新片原字') +
                    '。排好后点「应用更改」，取消不改工程'
                  : '拖动图层移动，拉角点缩放，拖圆点旋转'
    hint.classList.toggle('artActionNote',pen||!!prefill||!canMove()||view!=='result'||!!info?.review)
    showClipping()
  }
  function showClipping() {
    const clipped = view === 'result' && !pen && info?.frame === frame && root.dataset.ready ? info.clipped : null
    warning.hidden = !clipped?.length
    hint.hidden = !warning.hidden
    if (warning.hidden) return
    const layer = (item) => (item.key == null ? -1 : state.artwork.findIndex((it) => it.key === item.key))
    const active = clipped.findIndex((it) => layer(it) === selected)
    const entry = clipped[Math.max(0, active)],
      at = layer(entry)
    const title = at < 0 ? '主层' : name(at)
    const sides = ['左', '上', '右', '下'].filter((_, i) => entry.edges[i] > 0.5).join('、')
    const extra = clipped.length > 1 ? ' · 共 ' + clipped.length + ' 层，查看下一层' : ' · 定位图层'
    warning.textContent = '「' + Array.from(title).slice(0, 14).join('') + '」' + sides + '侧会被裁切' + extra
    warning.title = '有内容超出正视画布，可缩小、移动或自动排版'
    warning.onclick = () => {
      pick(layer(clipped[(active + 1) % clipped.length]))
      stage.focus({ preventScroll: true })
    }
  }
  function resize() {
    if (!canvas.width || !live() || paper.hidden) return
    const focus=zoomed && view!=='shot'
    const flat=split && view==='result'
    const ySpace=stage.clientHeight<128?36:flat?51:68
    const fit=Math.max(.01,Math.min((stage.clientWidth-46)/canvas.width,(stage.clientHeight-ySpace)/canvas.height))*(focus?1.5:1)
    stage.classList.toggle('zoomed',focus)
    paper.style.width = canvas.width * fit + 'px'
    paper.style.height = canvas.height * fit + 'px'
    if(info?.reference && view!=='shot')drawRuler(canvas.width*fit)
    outlineBox()
  }
  function drawRuler(width){
    const ruler=$('#artRuler'),[w,h]=info.reference
    const key=[Math.round(width),w,h].join('/')
    if(ruler.dataset.key===key)return
    ruler.dataset.key=key
    $('#artDimensions').textContent=Math.round(w)+' × '+Math.round(h)+' px'
    const base=10**Math.floor(Math.log10(Math.max(1,w*81/width)))
    const step=base*[1,2,5,10].find(n=>n*base*width/w>=81)
    ruler.style.setProperty('--part',Math.max(4,step*width/w/10)+'px')
    ruler.replaceChildren()
    for(let mark=0;mark<w && mark*width/w<width-35;mark+=step){
      const label=document.createElement('span')
      label.style.left=100*mark/w+'%'
      label.textContent=round(mark)
      ruler.append(label)
    }
  }
  const shot = $('#artShot canvas'), shotNote = $('#artShot small')
  function drawContext(sample, picture, raw) {
    if (raw) {
      shot.width = raw.width
      shot.height = raw.height
      const g = shot.getContext('2d')
      g.drawImage(raw,0,0)
      // Draw the overlay outside the source buffer so points at the edge of
      // the image keep their full outline. The SVG and canvas share contain.
      const overlay=$('#artShotOutline'),w=raw.width,h=raw.height
      const q=picture.info.quad.map(([x,y])=>[x*w,y*h])
      overlay.setAttribute('viewBox','0 0 '+w+' '+h)
      overlay.querySelector('polygon').setAttribute('points',q.map(p=>p.join(',')).join(' '))
      for(const [i,node] of [...overlay.querySelectorAll('circle')].entries()){
        node.setAttribute('cx',q[i][0])
        node.setAttribute('cy',q[i][1])
      }
    } else putRepair(shot,picture)
    $('#artShotOutline').toggleAttribute('hidden',!raw)
    shot.dataset.frame = sample
    shot.dataset.context = context
    shot.hidden = shotNote.hidden = false
    shotNote.textContent = ''
    $('#artReference').textContent = ({source:'原片定位',shot:'合成预览',occlusion:'遮挡检查'})[context]
    $('#artQuad').hidden = context!=='source'
    fitContext()
  }
  function fitContext(){
    if(shot.hidden || context!=='source' || !shot.width || !shot.height)return
    const rect=shot.getBoundingClientRect()
    const scale=Math.min(rect.width/shot.width,rect.height/shot.height)
    if(!scale)return
    $('#artQuad').style.left=Math.max(14,12+(rect.width-shot.width*scale)/2+17)+'px'
    for(const node of $('#artShotOutline').querySelectorAll('circle'))node.setAttribute('r',4.5/scale)
  }
  const observer = new ResizeObserver(()=>{resize();fitContext()})
  observer.observe(shot.parentElement)
  observer.observe(stage)
  function request(ms = 0) {
    sequence++
    delete root.dataset.ready
    if (+shot.dataset.frame!==playhead() || shot.dataset.context!==context) {
      shot.hidden = true
      $('#artQuad').hidden = true
      shotNote.textContent = '正在读取镜头…'
      $('#artReference').textContent = ''
    }
    submit.disabled = $('#artFit').disabled = true
    status()
    clearTimeout(timer)
    if (ms) timer = setTimeout(render, ms)
    else if (!running) queueMicrotask(render)
  }
  async function render() {
    if (running || !live()) return
    running = true
    let ticket
    do {
      ticket = sequence
      const why=unavailable()
      try {
        if (why && view!=='shot') throw new Error(scopeDescription(c,why)[1]+'。排版草稿已保留')
        const moving = drag?.changed ? drag : scrub
        const sample = playhead(),
          show = view
        let bound = clamp(
          Math.round(Math.max(stage.clientWidth, stage.clientHeight) * devicePixelRatio),
          640,
          1600,
        )
        if (moving && info && view !== 'shot')
          bound = Math.min(bound, clamp(Math.ceil(2 * Math.max(...info.reference)), 384, 736))
        const display=view==='result'?surface.value:view
        const buffer = await rpc(
          'artView',
          looking() && visit.compare
            ? { id: c.id, t: sample, base, view, bound }
            : { id:c.id,t:sample,base,view:display,bound,...(trial?{session:trial.session}:{sources:switches()}),operation:operation() },
          true,
        )
        if (!live()) return
        // A continuous drag can outpace the renderer. Present completed
        // samples from this gesture only, then always render its exact end.
        if (ticket !== sequence) {
          if (moving && show === view && moving === (drag?.changed ? drag : scrub)) {
            putRepair(canvas, readPicture(buffer))
            paper.dataset.frame = sample
          }
          continue
        }
        const picture = readPicture(buffer)
        if (split && view === 'result' && !moving) {
          let raw
          try {
            if (context === 'source') raw = await frameSource(clip(c.parent),sample)
            const whole = raw ? picture : readPicture(await rpc('artView',{
              id:c.id,t:sample,base,view:context==='occlusion'?'shotOcclusion':'shot',bound,...(trial?{session:trial.session}:{sources:switches()}),operation:operation(),
            },true))
            if (!live() || ticket !== sequence) continue
            drawContext(sample,whole,raw)
          } finally { raw?.close() }
        }
        if (view !== 'shot') info = picture.info
        paper.dataset.surface=display
        paper.style.setProperty('--art-mat',mat.value)
        $('#artRuler').hidden=view==='shot'
        showArtFonts()
        if (view !== 'shot' && info.review) hint.textContent = '这一帧的跟踪不稳，请在镜头效果中核对位置'
        putRepair(canvas, picture)
        paper.hidden = false
        message.hidden = true
        paper.dataset.view = view
        paper.dataset.frame = sample
        paper.dataset.revision = ticket
        if(!looking() && !unavailable())lastSeen=frame
        root.dataset.ready = String(ticket)
        updateScreen()
        showClipping()
        submit.disabled =
          !!unavailable() || typing || !invalid.hidden || !!moving || !!visit?.compare || JSON.stringify(state) === JSON.stringify(source)
        layoutLocks()
        $('#artFit').textContent = info?.paintArea ? '适配漆面' : '自动排版'
        $('#artFit').title = info?.fit
          ? '按平面比例排列图文，只有主层时居中并留出边距'
          : '适用于主层、至多一张图片与一行副标题，主层不能有位置关键帧'
        resize()
      } catch (e) {
        if (!live() || ticket !== sequence) continue
        paper.hidden = true
        shot.hidden = true
        $('#artQuad').hidden=true
        shotNote.textContent = '此帧无可用预览'
        message.hidden = false
        message.textContent = e.message
        root.dataset.ready = 'error'
      }
    } while (live() && ticket !== sequence)
    running = false
  }

  function name(i) {
    const item = state.artwork[i]
    if (!item) return c.plane.decal ? asset(c.plane.decal)?.name : primary('text') || '主文字'
    if (item.content.kind === 'stroke')
      return '笔画 ' + state.artwork.slice(0, i + 1).filter((x) => x.content.kind === 'stroke').length
    return item.content.asset ? asset(item.content.asset)?.name : item.content.text || '文字'
  }
  function layerIcon(i, kind) {
    if (kind === 'video') return icon('film')
    if (kind !== 'stroke') return icon(kind)
    const color = state.artwork[i].content.color
    return `<i class="artColor" title="${esc(color)}" style="background-color:${esc(color)}"></i>`
  }
  function list() {
    const rows = state.artwork.map((item, i) => [i, item.content.kind, item.hidden]).reverse()
    rows.push([-1, c.plane.decal ? 'image' : 'text', false])
    layers.innerHTML = rows.map(([i,kind,hidden])=>{
      const protect=held(i),title=esc(name(i))
      return `<div class="artRow${hidden?' muted':''}${i===selected?' chosen':''}">
        ${i>=0?`<span class="artGrip" data-grip="${i}" aria-hidden="true" title="拖动以调整层次"></span>`:'<i class="artFixed"></i>'}
        <button class="small" title="${title}" data-layer="${i}" aria-pressed="${i===selected}">${layerIcon(i,kind)}<span>${title}</span></button>
        ${i<0?'<small>主层</small>':`<button class="small ico" data-eye="${i}" aria-label="${hidden?'显示':'隐藏'}${title}" title="${hidden?'显示':'隐藏'}" ${protect?'disabled':''}>${icon(hidden?'hide':'eye')}</button>`}
        <button class="small ico" data-hold="${i}" aria-pressed="${protect}" aria-label="${protect?'解锁':'锁定'}${title}"
          title="${protect?'解锁':'锁定'} · 仅本次排版">${icon(protect?'locked':'unlock')}</button>
      </div>`
    }).join('')
    const row=layers.querySelector('.chosen')
    if (row.offsetTop < layers.scrollTop) layers.scrollTop = row.offsetTop
    else if (row.offsetTop + row.offsetHeight > layers.scrollTop + layers.clientHeight)
      layers.scrollTop = row.offsetTop + row.offsetHeight - layers.clientHeight
  }
  function showArtFonts() {
    const label=$('#artFace')
    if (!label || !info?.primary) return
    const face=info.primary, runs=face.fonts || []
    const families=[...new Set(runs.map(run=>run.family||'未确认'))]
    const keep=!!face.kept && face.text===primary('text')
    for(const el of fields.querySelectorAll('#artTracking,#artFaceWeight,#artShadow,#artEdge'))el.disabled=keep
    label.textContent = keep ? '原字留在原片上，修改后显示新字' : families.length ?
      '实际绘制 · '+families.join('、')+(runs.some(run=>run.missing)?' · 有缺字':'') :
      '指定字体 · '+(face.font || '默认')+'，字形待核实'
    label.title=runs.map(run=>face.text.slice(run.start,run.end)+' · '+(run.family||'未确认')).join('\n')
  }
  function props() {
    const it = currentItem(),
      content = it?.content,
      off = !it && locked
    const text = it ? content.kind === 'text' : !c.plane.decal
    let html = ''
    if (text) {
      const bold=it?content.bold:primary('bold')
      const family=it?content.font:primary('font')
      const fonts=[...new Set([family,'Cinzel','Noto Sans SC','Noto Serif SC','Microsoft YaHei UI','SimSun','SimHei','KaiTi','Segoe UI'])].filter(Boolean)
      const color=it?content.color:primary('color')
      html=`<div class="artLabel">${it?'文字':'主文字'}${space}${!it && c.original?
        toolButton('artOriginal','refresh','填入原文','', 'small'):''}</div>
        <input id="artText" aria-label="图层文字" maxlength="${it?128:2048}" value="${esc(it?content.text:primary('text'))}">
        <div class="artEdit">
          <input id="artFont" aria-label="字体" placeholder="默认字体" list="artFonts" maxlength="96" value="${esc(family)}">
          <datalist id="artFonts">${fonts.map(font=>`<option value="${esc(font)}"></option>`).join('')}</datalist>
          ${it ? `<button id="artBold" class="small ${bold?'on':'alt'}" aria-label="加粗" aria-pressed="${bold}">
            ${icon('bold')}${bold?'粗体':'常规'}</button>` :
            `<select id="artFaceWeight" aria-label="字重">${typeWeights(Math.max(bold?700:1,primary('weight')))}</select>`}
        </div>`
      if(!it)html+=`<div class="artNumbers artTypeSize">
        <label class="artValue">Aa<input id="artSize" aria-label="字号" type="number" data-num="size" min="1" max="4096"><small>px</small></label>
        <label class="artValue">${icon('spacing')}<input id="artTracking" aria-label="字距" type="number" data-num="tracking" min="-256" max="256" step=".5"><small>px</small></label>
      </div>`
      html+=`<div class="artEdit artInk">${swatch(color,'id="artColor"')}
        ${it?'':`<div class="artTabs" role="group" aria-label="对齐方式">${
          ['left','center','right'].map((a,i)=>`<button class="ico" data-art-align="${a}" title="${['左对齐','居中','右对齐'][i]}" aria-label="${['左对齐','居中','右对齐'][i]}" aria-pressed="${(primary('align')||'center')===a}">${icon(a)}</button>`).join('')
        }</div>`}</div>`
      if (!it) html += '<small id="artFace"></small>'
    } else if (content?.kind === 'video') {
      html = screens(content)
    } else if (content?.kind === 'stroke') {
      html = `<div class="artLabel">笔画粗细</div>
        <div class="artEdit"><input id="artWeight" type="number" min="0.1" max="4096" step="0.5" aria-label="笔画粗细" value="${round(content.diameter)}">
        <input id="artColor" aria-label="笔画颜色" type="color" value="${esc(content.color)}"></div>`
    } else if (it) {
      html =
        '<div class="artLabel">图片素材</div><select id="artAsset" aria-label="图片素材">' +
        media
          .map(
            (a) =>
              `<option value="${esc(a.id)}"${a.id === content.asset ? ' selected' : ''}>${esc(a.name)}</option>`,
          )
          .join('') +
        '</select>'
    } else html = '<div class="artLabel">主层图片</div><div class="cut">' + esc(name(-1)) + '</div>'
    const field = (k, label, min, max, unit, step = 1) =>
      `<label class="artValue" title="${label}">${{x:'X',y:'Y',width:'宽',scale:icon('scale'),angle:icon('refresh')}[k]}<input aria-label="${label}" type="number" data-num="${k}" min="${min}" max="${max}" step="${step}"${off?' disabled':''}><small>${unit}</small></label>`
    const video = content?.kind === 'video'
    if (video) html += '<details class="artPlacement"><summary>位置与不透明度</summary>'
    else html += '<div class="artLabel artTransform">变换'+space+
      (it?'':toolButton('artReset','refresh','还原主层','', 'small'))+'</div>'
    const range = it ? [0, 100, '%'] : [-100000, 100000, 'px']
    html +=
      '<div class="artNumbers">' +
      field('x', '水平', ...range) +
      field('y', '垂直', ...range) +
      (it ? field('width', '宽度', 0.5, 200, '%') : field('scale', '缩放', 1, 3000, '%')) +
      field('angle', '旋转', -360, 360, '°') +
      '</div>'
    if (it)
      html +=
        '<div class="artAlpha"><span>不透明度</span><input id="artAlpha" type="range" min="0" max="100" aria-label="不透明度"><output></output></div>'
    else{
      if(text)html+=`<details id="artEffects" class="artOptions">
        <summary>笔画与外观</summary>
        <div class="artNumbers">
          <label class="artValue">描边<input type="number" data-num="outline" aria-label="描边宽度" min="0" max="32" id="artEdge"><small>px</small></label>
          <label class="artShadow"><input id="artShadow" type="checkbox" ${primary('shadow')?'checked':''}>投影</label>
        </div></details>`
      html+=`<details id="artBlend" class="artOptions"><summary>合成方式<small></small></summary>
        <div class="artAlpha"><span>平面不透明度</span>
        <input id="artOpacity" type="range" min="0" max="100" aria-label="平面不透明度" ${c.keys.opacity?.length?'disabled':''}><output></output></div>
        <small>${c.keys.opacity?.length?'已有关键帧，请在时间线上调整':'包括补底与附加图文'}</small></details>`
    }
    fields.innerHTML = html + (video ? '</details>' : '')
    showArtFonts()
    numbers()
    updateScreen()
  }
  function numbers() {
    const it = currentItem()
    for (const input of fields.querySelectorAll('[data-num]')) {
      if (input === document.activeElement) continue
      const k = input.dataset.num
      const factor = k === 'angle' || (!it && k !== 'scale') ? 1 : 100
      input.value = round(factor * (it ? it[k] : primary(k)))
    }
    const opacity=it?it.opacity:primary('opacity')
    const control=it?$('#artAlpha'):$('#artOpacity')
    if(control){
      control.value=Math.round(opacity*100)
      $('.artAlpha output').textContent=control.value+'%'
      if(!it)$('#artBlend summary small').textContent=control.value+'%'
    }
  }
  function refresh() {
    visit = null
    stopPen()
    list()
    props()
    outlineBox()
    request()
  }
  function pick(i) {
    const returnHere = !!visit
    visit = null
    stopPen()
    group = null
    selected = i
    outline = true
    list()
    props()
    status()
    outlineBox()
    if (returnHere) request()
  }
  function mode(next) {
    if (next !== 'shot') visit = null
    stopPen()
    view = next
    paper.hidden = true
    message.hidden = false
    message.textContent = '正在读取画面…'
    request()
  }
  function unique(kind) {
    let n = state.artwork.length + 1
    while (holds.has(kind+n) || state.artwork.some((item) => item.key === kind + n)) n++
    return kind + n
  }
  function add(kind) {
    save()
    const image = kind === 'image',
      video = kind === 'video'
    const content = video
      ? {
          kind,
          asset: (videos.find((a) => a.id !== clip(c.parent)?.asset) || videos[0]).id,
          fit: 'cover',
          focus: [0.5, 0.5],
          end: 'hold',
        }
      : image
        ? { kind, asset: media[0].id }
        : { kind, text: '副标题', font: c.font, color: primary('color') || '#ffffff', bold: true }
    selected =
      state.artwork.push({
        key: unique(kind),
        x: video ? 0.5 : image ? 0.2 : 0.55,
        y: image || video ? 0.5 : 0.83,
        width: video ? 1 : image ? 0.3 : 0.24,
        angle: 0,
        opacity: 1,
        hidden: false,
        content,
      }) - 1
    if (view !== 'result') mode('result')
    outline = true
    refresh()
    if (kind === 'text') $('#artText').select()
  }
  function remove() {
    if (unavailable() || selected < 0 || held()) return
    save()
    state.artwork.splice(selected, 1)
    selected = Math.min(selected, state.artwork.length - 1)
    refresh()
  }
  function move(step) { reorder(selected, selected + step) }
  function input(el) {
    if(readLayer() || typing || !el.isConnected)return
    const it = currentItem()
    if (['artVideo', 'artLink'].includes(el.id)) return switchPlacement(el)
    if (['artFocus', 'artCrop', 'artEnd'].includes(el.id)) {
      save(el)
      if (el.id === 'artFocus') it.content.focus[+el.dataset.axis] = +el.value / 100
      else it.content[el.id === 'artCrop' ? 'fit' : 'end'] = el.value
      request()
      return
    }
    const field = el.dataset.num
    if(el.id==='artShadow'){
      save()
      changeBase('shadow',el.checked)
    }else if(el.id==='artOpacity'){
      if(c.keys.opacity?.length)return
      save(el)
      changeBase('opacity',+el.value/100)
    }else if(el.id==='artFaceWeight'){
      save()
      changeBase('bold',+el.value>=700 && c.bold)
      changeBase('weight',+el.value)
    }else if (el.id === 'artWeight') {
      if (!Number.isFinite(el.valueAsNumber)) return
      save(el)
      const path = it.content.points.map((p) => p[0])
      const extent = Math.max(...path) - Math.min(...path)
      const d = clamp(el.valueAsNumber, 0.1, 4096)
      it.width = clamp((it.width * (extent + d)) / (extent + it.content.diameter), 0.005, 2)
      it.content.diameter = penWidth = d
    } else if (field) {
      if (!Number.isFinite(el.valueAsNumber)) return
      save(el)
      const value = clamp(el.valueAsNumber, +el.min, +el.max)
      if (it) it[field] = value / (field === 'angle' ? 1 : 100)
      else changeBase(field, field==='outline'?Math.round(value):value / (field === 'scale' ? 100 : 1))
    } else {
      const key = { artText: 'text', artColor: 'color', artFont: 'font', artAsset: 'asset', artAlpha: 'opacity' }[
        el.id
      ]
      if (!key) return
      save(el)
      if (key === 'opacity') it.opacity = +el.value / 100
      else if (it) it.content[key] = el.value
      else changeBase(key, el.value)
      if (it?.content.kind === 'stroke' && key === 'color') penColor = el.value
      if(key==='color' && el.closest('.swatch'))el.nextElementSibling.textContent=el.value.slice(1).toUpperCase()
      if (key === 'text' || key === 'asset' || key === 'color')
        layers.querySelector('.chosen [data-layer] span').textContent = name(selected)
    }
    numbers()
    outlineBox()
    request(el.id === 'artText' || el.id === 'artFont' ? 80 : 0)
  }
  fields.addEventListener('compositionstart',()=>{
    typing=true
    submit.disabled=true
  })
  fields.addEventListener('compositionend',e=>{
    typing=false
    input(e.target)
  })
  fields.oninput=e=>{if(!e.isComposing)input(e.target)}
  fields.onfocusout = () => {
    group = null
    numbers()
  }
  fields.onclick = (e) => {
    if(readLayer() || typing)return
    const button=e.target.closest('button'),id=button?.id
    if(button?.dataset.artAlign){
      save()
      changeBase('align',button.dataset.artAlign)
    } else if (id === 'artBold') {
      save()
      const content = currentItem()?.content
      if (content) content.bold = !content.bold
      else changeBase('bold',!primary('bold'))
    } else if (id === 'artOriginal') {
      save()
      changeBase('text', c.original)
    } else if (id === 'artReset') {
      save()
      state.values = {}
    } else return
    refresh()
    if(id)$('#'+id)?.focus({preventScroll:true})
    else fields.querySelector('[data-art-align][aria-pressed=true]')?.focus({preventScroll:true})
  }
  function toggleHold(i){
    const key=state.artwork[i]?.key ?? null
    if(held(i))holds.delete(key)
    else holds.add(key)
    list()
    status()
    outlineBox()
    layers.querySelector('[data-hold="'+i+'"]').focus({preventScroll:true})
  }
  $('#artRelease').onclick=()=>toggleHold(selected)
  $('#artResume').onclick=()=>{
    if(unavailable())go(lastSeen)
    else layers.querySelector('[data-eye="'+selected+'"]')?.click()
    stage.focus({preventScroll:true})
  }
  layers.onclick=e=>{
    const b=e.target.closest('button')
    if(!b)return
    if(b.hasAttribute('data-hold'))return toggleHold(+b.dataset.hold)
    const key=b.hasAttribute('data-eye')?'eye':'layer',i=+b.dataset[key]
    if(key==='eye'){
      if(held(i))return
      save()
      const it=state.artwork[i]
      it.hidden=!it.hidden
      list()
      outlineBox()
      request()
    }else pick(i)
    layers.querySelector('[data-'+key+'="'+i+'"]')?.focus({preventScroll:true})
  }
  function reorder(from,to){
    if(unavailable() || from===to || from<0 || to<0 || to>=state.artwork.length)return
    for(let i=Math.min(from,to);i<=Math.max(from,to);i++)if(held(i))return
    save()
    const items=state.artwork
    items.splice(to,0,items.splice(from,1)[0])
    selected=to
    refresh()
    layers.querySelector('.chosen [data-layer]')?.focus({preventScroll:true})
  }
  layers.onpointerdown=e=>{
    if(e.button || ordering || !e.isPrimary || !e.target.matches('[data-grip]'))return
    const from=+e.target.dataset.grip
    if(held(from))return
    e.preventDefault()
    ordering=e.pointerId
    layers.setPointerCapture(e.pointerId)
    let to=-1
    const clear=()=>layers.querySelectorAll('.orderTarget').forEach(el=>el.classList.remove('orderTarget'))
    layers.onpointermove=m=>{
      if(ordering!==m.pointerId)return
      clear()
      const row=document.elementFromPoint(m.clientX,m.clientY)?.closest('#artLayers .artRow')
      to=Number(row?.querySelector('[data-layer]')?.dataset.layer ?? -1)
      for(let i=Math.min(from,to);i<=Math.max(from,to);i++)if(held(i))to=-1
      if(to>=0 && from!==to)row.classList.add('orderTarget')
    }
    layers.onpointercancel=layers.onlostpointercapture=layers.onpointerup=end=>{
      if(ordering!==end.pointerId)return
      ordering=null
      clear()
      layers.onpointermove=layers.onpointercancel=layers.onlostpointercapture=layers.onpointerup=null
      if(end.type==='pointerup')reorder(from,to)
    }
  }
  $('#artViews').onclick = (e) => {
    const b = e.target.closest('button')
    if (b && b.dataset.view !== view) mode(b.dataset.view)
  }
  $('#artSplit').onclick = () => {
    split = view !== 'result' || !split
    mode('result')
  }
  $('#artContext').onclick = e => {
    const next = e.target.closest('[data-context]')?.dataset.context
    if (!next || next===context) return
    context = next
    for (const b of root.querySelectorAll('button[data-context]')) b.setAttribute('aria-pressed',b.dataset.context===next)
    request()
  }
  surface.onchange=()=>request()
  mat.onchange=()=>paper.style.setProperty('--art-mat',mat.value)
  $('#artReturn').onclick=()=>$('#taskBack').click()
  $('#artLayersTool').onclick=()=>layers.querySelector('.chosen [data-layer]')?.focus()
  $('#artSelect').onclick=()=>{
    if(view!=='result')mode('result')
    stopPen()
    status()
    outlineBox()
    stage.focus()
  }
  $('#artType').onclick=()=>{
    if(view!=='result')mode('result')
    stopPen()
    status()
    outlineBox()
    $('#artText')?.select()
  }
  $('#artAspectTool').onclick=()=>{
    $('.artMeasures').open=true
    aspect.focus()
  }
  function focusShot(on){
    shotOnly=on
    dlg.classList.toggle('artFocus',on)
    $('#artExpand').setAttribute('aria-pressed',String(on))
    $('#artFullShot').setAttribute('aria-pressed',String(on))
    $('#artExpand').title=$('#artFullShot').title=on?'返回排版 · Esc':'专注预览 · F'
    if(on)play.focus({preventScroll:true})
  }
  $('#artFullShot').onclick=$('#artExpand').onclick=()=>focusShot(!shotOnly)
  $('#artZoom').onclick=()=>{
    zoomed=!zoomed
    resize()
    status()
    stage.scrollTo((stage.scrollWidth-stage.clientWidth)/2,(stage.scrollHeight-stage.clientHeight)/2)
  }
  $('#artStart').onclick=()=>go(tapeClip().start)
  $('#artEndFrame').onclick=()=>go(end(tapeClip())-1)
  $('#artAnchor').onclick=()=>go(initial)
  // Pause before a click can edit a moving picture. Native slider and
  // text-editing keys remain local to the focused control.
  const press=e=>{
    if(e.target.closest('#artPlay'))return
    if(transport.playing())transport.stop()
  }
  dlg.addEventListener('pointerdown',press,true)
  dlg.addEventListener('focusin',press,true)
  $('#artGrid').onclick = () => {
    grid = !grid
    status()
    outlineBox()
  }
  $('#artOutline').onclick = () => {
    outline = !outline
    status()
    outlineBox()
  }
  $('#artUndo').onclick = () => step(history, future)
  $('#artRedo').onclick = () => step(future, history)
  $('#artAddWord').onclick = () => add('text')
  $('#artAddImage').onclick = () => add('image')
  $('#artAddVideo').onclick = () => add('video')
  $('#artRemove').onclick = remove
  $('#artLower').onclick = () => move(-1)
  $('#artRaise').onclick = () => move(1)
  $('#artFit').onclick = () => {
    if (!info?.fit) return
    save()
    state.artwork = structuredClone(info.fit.artwork)
    for (const [k, v] of Object.entries(info.fit.values)) changeBase(k, v)
    refresh()
  }
  function go(t,automatic=false) {
    if(drag || gesture || scrub?.checkpoint || ordering!=null || typing)return
    if(!automatic)transport.stop()
    if (looking()) visit.frame = clamp(t, visit.clip.start, end(visit.clip) - 1)
    else {
      frame = clamp(t, first, last)
      if(unavailable())stopPen()
    }
    if ((locked||c.keys.opacity?.length) && !currentItem()) numbers()
    request()
  }
  $('#artBack').onclick = () => go(playhead() - 1)
  $('#artNext').onclick = () => go(playhead() + 1)

  // Placement boxes are derived from the same raster advances used by the
  // renderer. Extrapolate the selection during a drag until fresh pixels arrive.
  function bounds(i) {
    if (!info) return
    const [rw, rh] = info.reference
    if (i >= 0) {
      const it = state.artwork[i]
      if (!it || it.hidden || !it.opacity) return
      const rect = info.bounds[it.key]
      if (!rect) return
      return { ...it, height: (it.width * rect.height) / rect.width }
    }
    const old = info.primary,
      r = old.bounds
    if (!r) return
    const ratio = primary('scale') / old.scale,
      angle = primary('angle')
    const rad = ((angle - old.angle) * Math.PI) / 180,
      si = Math.sin(rad),
      co = Math.cos(rad)
    const x = (r.x - 0.5) * rw - old.x,
      y = (r.y - 0.5) * rh - old.y
    return {
      width: r.width * ratio,
      height: r.height * ratio,
      angle,
      x: 0.5 + (primary('x') + ratio * (x * co - y * si)) / rw,
      y: 0.5 + (primary('y') + ratio * (x * si + y * co)) / rh,
    }
  }
  function outlineBox() {
    $('#artGuides').hidden = !grid || view === 'shot'
    const area=$('#artPaintArea')
    area.hidden = !grid || view==='shot' || !info?.paintArea
    if(!area.hidden){
      const [l,t,r,b]=info.paintArea
      Object.assign(area.style,{left:l*100+'%',top:t*100+'%',width:(r-l)*100+'%',height:(b-t)*100+'%'})
    }
    const r = bounds(selected)
    box.hidden = pen || !r || !outline || view !== 'result'
    if (box.hidden) return
    box.classList.toggle('locked', !canMove())
    box.style.cssText = `left:${100 * r.x}%;top:${100 * r.y}%;width:${r.width * 100}%;height:${r.height * 100}%;transform:translate(-50%,-50%) rotate(${r.angle}deg)`
  }
  function locate(event, rect) {
    const x = event.clientX - rect.left,
      y = event.clientY - rect.top
    for (let i = state.artwork.length - 1; i >= -1; i--) {
      const r = bounds(i)
      if (!r) continue
      const theta = (r.angle * Math.PI) / 180,
        dx = x - r.x * rect.width,
        dy = y - r.y * rect.height
      const u = dx * Math.cos(theta) + dy * Math.sin(theta)
      const v = dy * Math.cos(theta) - dx * Math.sin(theta)
      if (
        Math.abs(u) <= Math.max(5, (r.width * rect.width) / 2) &&
        Math.abs(v) <= Math.max(5, (r.height * rect.height) / 2)
      )
        return i
    }
    return null
  }
  function adjust(key, value) {
    if (currentItem()) currentItem()[key] = value
    else changeBase(key, value)
  }
  function position(x, y) {
    if (currentItem()) {
      adjust('x', clamp(x, 0, 1))
      adjust('y', clamp(y, 0, 1))
    } else {
      adjust('x', x)
      adjust('y', y)
    }
  }
  function stopPen() {
    pen = false
    gesture = null
    trail.hidden = true
    paper.classList.remove('drawing')
  }
  $('#artPen').onclick = () => {
    if (pen) stopPen()
    else {
      pen = true
      paper.classList.add('drawing')
      stage.focus({ preventScroll: true })
    }
    status()
    outlineBox()
  }
  function beginStroke(e, rect) {
    if (e.clientX < rect.left || e.clientY < rect.top || e.clientX > rect.right || e.clientY > rect.bottom) return
    const [w, h] = info.reference
    const diameter = penWidth ?? Math.max(0.1, w * 0.005, Math.min(w, h) * 0.038)
    trail.width = canvas.width
    trail.height = canvas.height
    trail.hidden = false
    const ctx = trail.getContext('2d')
    ctx.scale(trail.width / w, trail.height / h)
    ctx.strokeStyle = ctx.fillStyle = penColor
    ctx.lineWidth = diameter
    ctx.lineCap = ctx.lineJoin = 'round'
    gesture = { rect, ctx, points: [], diameter, w, h, id:e.pointerId }
    stage.setPointerCapture(e.pointerId)
    strokeMove(e)
    e.preventDefault()
  }
  function strokeMove(e) {
    const { rect, ctx, diameter, w, h } = gesture
    const events = e.getCoalescedEvents?.()
    for (const p of events?.length ? events : [e]) {
      const x = clamp(((p.clientX - rect.left) * w) / rect.width, 0, w)
      const y = clamp(((p.clientY - rect.top) * h) / rect.height, 0, h)
      const points = gesture.points,
        last = points.at(-1)
      if (last && Math.hypot(x - last[0], y - last[1]) < (0.7 * w) / rect.width) continue
      ctx.beginPath()
      if (last) {
        ctx.moveTo(...last)
        ctx.lineTo(x, y)
        ctx.stroke()
      } else {
        ctx.arc(x, y, diameter * 0.5, 0, 2 * Math.PI)
        ctx.fill()
      }
      if (points.length === 1024) gesture.points = points.filter((_, i) => i % 2 === 0 || i === 1023)
      gesture.points.push([x, y])
    }
  }
  stage.onpointerup = (e) => {
    if(drag?.id===e.pointerId)return endDrag()
    if(gesture?.id!==e.pointerId)return
    strokeMove(e)
    const { points, diameter, w, h } = gesture
    const xs = points.map((p) => p[0]),
      ys = points.map((p) => p[1])
    const l = Math.min(...xs),
      r = Math.max(...xs),
      a = Math.min(...ys),
      b = Math.max(...ys)
    save()
    selected =
      state.artwork.push({
        key: unique('ink'),
        x: (l + r) / (2 * w),
        y: (a + b) / (2 * h),
        width: clamp((r - l + diameter) / w, 0.005, 2),
        angle: 0,
        opacity: 1,
        hidden: false,
        content: { kind: 'stroke', diameter, points, color: penColor },
      }) - 1
    outline = true
    refresh()
  }
  // Temporary pointer edits must not consume an earlier redo, even when the
  // local history is at its limit. History entries are immutable snapshots.
  const checkpoint=()=>({ ...snapshot(),undo:history.slice(),redo:future.slice() })
  function cancelGesture(id){
    if(id==null)return
    if(ordering===id){
      layers.onpointercancel({pointerId:id,type:'pointercancel'})
      if(layers.hasPointerCapture(id))layers.releasePointerCapture(id)
      return
    }
    const action=[drag,gesture,scrub].find(item=>item?.id===id)
    if(!action)return
    const target=action.target||stage
    if(action===scrub)scrub=null
    if(action===drag)drag=null
    if(action===gesture)stopPen()
    if(action.checkpoint){
      const saved=action.checkpoint
      state=saved.state
      selected=saved.selected
      history.splice(0,history.length,...saved.undo)
      future.splice(0,future.length,...saved.redo)
      group=null
      const expanded=[...fields.querySelectorAll('details[open][id]')].map(el=>el.id)
      refresh()
      for(const id of expanded){
        const panel=fields.querySelector('#'+id)
        if(panel)panel.open=true
      }
    }else{
      status()
      outlineBox()
    }
    if(target.hasPointerCapture(id))target.releasePointerCapture(id)
    if(action.target?.id)fields.querySelector('#'+action.target.id)?.focus({preventScroll:true})
  }
  function endDrag() {
    const changed = drag?.changed
    drag = null
    if (changed) request()
  }
  root.addEventListener(
    'pointerdown',
    (e) => {
      if(e.button===0 && e.isPrimary && !scrub && e.target.matches('input[type="range"]')){
        e.target.setPointerCapture(e.pointerId)
        scrub = { id:e.pointerId, target:e.target, checkpoint:fields.contains(e.target)?checkpoint():null }
        if(scrub.checkpoint)group=null
      }
    },
    true,
  )
  const endSlide = (e) => {
    if (scrub?.id !== e.pointerId) return
    if(scrub.checkpoint && e.type!=='pointerup')return cancelGesture(e.pointerId)
    if(scrub.checkpoint)group=null
    scrub = null
    request()
  }
  root.addEventListener('pointerup', endSlide, true)
  root.addEventListener('pointercancel', endSlide, true)
  root.addEventListener('lostpointercapture', endSlide, true)
  stage.onpointercancel=stage.onlostpointercapture=e=>{
    if(stage===e.target)cancelGesture(e.pointerId)
  }
  stage.onpointerdown = (e) => {
    if (!e.isPrimary || drag || gesture || e.button !== 0 || !info || view !== 'result' || paper.hidden || unavailable() || +paper.dataset.frame!==frame) return
    stage.focus({ preventScroll: true })
    const rect = paper.getBoundingClientRect()
    if (pen) return beginStroke(e, rect)
    const handle = e.target.closest('#artBox i,#artBox b')
    if (!handle) {
      const i = locate(e, rect)
      if (i == null) {
        outline = false
        status()
        outlineBox()
        return
      }
      pick(i)
    }
    if (!canMove()) return
    const r = bounds(selected)
    if(!r)return
    const cx = rect.left + r.x * rect.width,
      cy = rect.top + r.y * rect.height
    drag = {
      id:e.pointerId,
      mode: handle?.tagName,
      x: e.clientX,
      y: e.clientY,
      rect,
      cx,
      cy,
      width: currentItem()?.width ?? primary('scale'),
      angle: r.angle,
      ox: currentItem()?.x ?? primary('x'),
      oy: currentItem()?.y ?? primary('y'),
    }
    stage.setPointerCapture(e.pointerId)
    e.preventDefault()
  }
  stage.onpointermove = (e) => {
    if (gesture?.id===e.pointerId) return strokeMove(e)
    if (drag?.id!==e.pointerId) return
    const { mode, x, y, cx, cy, ox, oy, width, angle, rect } = drag
    const dx = e.clientX - x,
      dy = e.clientY - y
    if (!drag.changed) {
      if (Math.hypot(dx, dy) < 2) return
      drag.checkpoint=checkpoint()
      save()
      drag.changed = true
    }
    if (mode === 'B') {
      const turn = Math.atan2(e.clientY - cy, e.clientX - cx) - Math.atan2(y - cy, x - cx)
      const value = ((angle + (turn * 180) / Math.PI + 900) % 360) - 180
      adjust('angle', e.shiftKey ? Math.round(value / 15) * 15 : round(value))
    } else if (mode === 'I') {
      const k = Math.hypot(e.clientX - cx, e.clientY - cy) / Math.max(1, Math.hypot(x - cx, y - cy))
      if (currentItem()) adjust('width', clamp(k * width, 0.005, 2))
      else adjust('scale', clamp(k * width, 0.01, 30))
    } else {
      const [w, h] = currentItem() ? [1, 1] : info.reference
      position(ox + (dx * w) / rect.width, oy + (dy * h) / rect.height)
    }
    numbers()
    outlineBox()
    request()
  }
  stage.ondblclick = () => {
    if (view === 'result' && outline && !readLayer()) $('#artText')?.select()
  }
  const shortcut = (e) => {
    if (e.isComposing || typing || sending || !live() || $('#taskHelp').matches(':popover-open'))return
    const pointer=drag?.id??gesture?.id??ordering??(scrub?.checkpoint?scrub.id:null)
    if(pointer!=null){
      if(e.key!=='Shift')e.preventDefault()
      if(e.key==='Escape')cancelGesture(pointer)
      return
    }
    if (e.key==='Escape' && shotOnly){
      e.preventDefault()
      focusShot(false)
      $('#artExpand').focus()
      return
    }
    if(e.target.matches('input,select,textarea'))return
    const key = e.key.toLowerCase()
    if (key === 'escape' && visit) {
      e.preventDefault()
      mode('result')
      $('#artVisit')?.focus()
      return
    }
    if (key === 'escape' && pen) {
      e.preventDefault()
      stopPen()
      status()
      outlineBox()
      return
    }
    if (!e.ctrlKey && !e.metaKey && !e.altKey){
      if(key==='f' || key==='home' || key==='end'){
        e.preventDefault()
        return $({f:'#artExpand',home:'#artStart',end:'#artEndFrame'}[key]).click()
      }
      if(key===' ' && !e.target.closest('button,summary')){
        e.preventDefault()
        return play.click()
      }
    }
    if(shotOnly || looking() || unavailable())return
    if ((e.ctrlKey || e.metaKey) && (key === 'z' || key === 'y')) {
      e.preventDefault()
      if (key === 'y' || e.shiftKey) step(future, history)
      else step(history, future)
      return
    }
    if(!e.target.closest('#artStage')||e.ctrlKey||e.metaKey||e.altKey)return
    if(key==='b')return $('#artPen').click()
    if (view === 'result' && key === 'delete') {
      e.preventDefault()
      remove()
      return
    }
    if (key === 'g' || key === 'h') return $(key === 'g' ? '#artGrid' : '#artOutline').click()
    const dir = { arrowleft: [-1, 0], arrowright: [1, 0], arrowup: [0, -1], arrowdown: [0, 1] }[key]
    if (!dir || view !== 'result' || !info || !canMove() || paper.hidden) return
    e.preventDefault()
    save('arrows')
    const moveBy = e.shiftKey ? 10 : 1,
      it = currentItem()
    const [w, h] = it ? info.reference : [1, 1]
    position((it?.x ?? primary('x')) + (dir[0] * moveBy) / w, (it?.y ?? primary('y')) + (dir[1] * moveBy) / h)
    numbers()
    outlineBox()
    request()
  }
  dlg.addEventListener('keydown',shortcut)
  root.onkeyup = (e) => {
    if (e.key.startsWith('Arrow')) group = null
  }
  syncMeasure()
  refresh()
  stage.focus({preventScroll:true})
  const answer = await done
  dlg.removeEventListener('keydown',shortcut)
  dlg.removeEventListener('pointerdown',press,true)
  dlg.removeEventListener('focusin',press,true)
  transport.stop()
  film.close()
  clearTimeout(timer)
  observer.disconnect()
  if(trial)return revised
  if (answer === 'ok') {
    if (!sameDirect(opened) || readOnlyReason(current()) || unavailable()) return scopeStopped()
    const op=operation()
    if(!op)return
    await edit([...switches(),op])
    if (frame !== T) seek(frame)
  }
}
