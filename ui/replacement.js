// Timings contain neither text nor filenames. "paint" is the first completed
// draw of this candidate, never a spinner, source picture or older response.
const canvasTimings=[]
function beginGesture(kind) {
  const mark={kind,seq:(canvasTimings.at(-1)?.seq||0)+1,start:performance.now(),skipped:0}
  canvasTimings.push(mark)
  if(canvasTimings.length>96)canvasTimings.shift()
  return mark
}
function markGesture(mark,phase) {
  if(mark)mark[phase]??=+(performance.now()-mark.start).toFixed(1)
}
function trialHandle({session,id,base}){return {session,id,base}}

// The preview and the independent full-frame checks run on separate renderers.
// The UI may discard a stale session without waiting for its measurements.
async function canvasProof(root,trial,jump,sync,valid) {
  root.hidden=false
  delete root.dataset.state
  root.textContent='正在核对所选时段和相邻画面…'
  try {
    const proof=await rpc('appearanceCheck',trialHandle(trial))
    if(!valid())return
    trial.proof=proof
    const problems=[...proof.issues,...proof.risks], problem=problems[0]
    const preserve=proof.level==='preserve'
    const unchanged=proof.samples.filter(s=>s.expect==='same'&&s.pixels===0).length
    const details=proof.samples.map(s=>'<button class="small" data-frame="'+s.frame+'" title="第 '+s.frame+' 帧 · '+(s.pixels==null?'无法比较':s.pixels+' 像素变化')+'">'+
      s.frame+(!preserve&&s.expect==='same'?' 邻帧':'')+'</button>').join('')
    const anchor=proof.anchor
    const source=anchor?'<p>第 '+anchor.frame+' 帧原片补底 · '+esc(repairSource(anchor))+'</p>':''
    const summary=proof.uniqueFrames+' 帧抽查'+(unchanged?' · '+unchanged+(preserve?' 帧未变':' 个邻帧未变'):'')
    root.dataset.state=proof.status
    const rest=problems.slice(1).map(issue=>'<button class="canvasRisk" data-frame="'+issue.frame+'">'+esc(issue.label)+' · 第 '+issue.frame+' 帧</button>').join('')
    root.innerHTML=(problem?'<button class="canvasRisk" data-frame="'+problem.frame+'">'+
      esc(problem.label)+' · 第 '+problem.frame+' 帧 '+icon('forward')+'</button>':'')+
      '<details><summary>'+summary+(rest?' · 另有 '+(problems.length-1)+' 项':'')+'</summary>'+source+rest+'<div class="row">'+details+'</div>'+
      '<small>'+(preserve?'抽查的是建层后的原画面。重绘试样只用于比对字形。':
        (proof.level==='appearance'?'单段文字贡献与切点前后对照。':'整组操作的合成对照。')+'仍需看文字、补底和边缘。')+
      (proof.untested.length?' 未逐帧检查 '+proof.untested.slice(0,5).map(workflowFrame).join('、')+(proof.untested.length>5?'…':'')+' 帧。':'')+
      '</small></details>'+
      (proof.status==='review'?'<label><input type="checkbox"> '+(preserve?'我已核对字形与时段':'我已复核提示，保留此预览')+'</label>':'')
    root.onclick=e=>{
      const b=e.target.closest('[data-frame]')
      if(b)jump(+b.dataset.frame)
    }
    root.onchange=e=>{trial.acknowledge=e.target.checked;sync()}
  } catch(e) {
    if(!valid())return
    root.dataset.state='review'
    root.innerHTML=esc(e.message)+' <button class="small alt">重新核对</button>'
    root.querySelector('button').onclick=()=>canvasProof(root,trial,jump,sync,valid)
  }
  sync()
}
const reviewedCanvas=d=>!d?.verify || d.proof?.status==='ready' || (d.proof?.status==='review'&&d.acknowledge)
function commitTrial(d){
  return rpc('appearanceCommit',{...trialHandle(d),acknowledge:!!d.acknowledge})
}

// The first view is the selected clip in source coordinates. Once matched, both
// views come from the compositor at the same instant and the same tracked crop.
async function replaceDialog(candidate) {
  const c = target(), t = T, old = candidate.original ?? candidate.text ?? ''
  const direct = !!candidate.direct, key = observeScope(), base = p.revision
  const currentTarget = () => key === observeScope() && base === p.revision && target()?.id === c.id
  if (!c || job) return
  const gesture=candidate.gesture || beginGesture('text')
  const video = c.kind === 'video', last = end(c) - 1
  const number = (id, value) => `<input type="number" id="${id}" min="${c.start}" max="${last}" value="${value}">`
  const prompt = modal('替换画面文字', `
    <div id="repBoard">
      <div id="repViewer">
        <div class="repBar">
          ${toolMedia(c)}${space}
          <div class="repTabs">
            <button id="repBefore" aria-keyshortcuts="O" title="原片对照 · O">原片</button>
            <button id="repAfter" disabled>预览结果</button>
            <button id="repCompare" disabled title="拖动滑杆左右对比修改前后的残留与边缘">分屏对比</button>
          </div>
          ${sep}
          <div class="repTabs">
            <button id="repDetail">局部</button>
            <button id="repFull">全画面</button>
          </div>
        </div>
        <div class="repBar" id="repMarkBar" hidden>
          ${icon('pick')}<span role="status" id="repDirection"></span>
          ${toolButton('repMarkUndo','undo','撤销一个角点 · Ctrl+Z')}
          ${toolButton('repMarkRedo','redo','重做角点 · Ctrl+Y')}
          <button class="alt" id="repRedraw">重标</button>
          <button id="repDiscard">取消定位</button>
          <button class="primary" id="repUse">使用四角</button>
        </div>
        <div class="repStage" tabindex="0" aria-label="原片与替换效果预览">
          <canvas id="repCanvas" aria-label="当前帧"></canvas>
          <div id="repContour" hidden>
            <svg viewBox="0 0 1 1" preserveAspectRatio="none"><polygon vector-effect="non-scaling-stroke"/></svg>
            <i></i><i></i><i></i><i></i>
            <span class="sourceTag">${icon('film')}原片</span>
            <button id="repInline">${icon('pick')}四角定位</button>
          </div>
          <div id="repCorners" hidden>
            <svg viewBox="0 0 1 1" preserveAspectRatio="none"><polygon vector-effect="non-scaling-stroke"/></svg>
            ${['左上','右上','右下','左下'].map((side,i)=>
              `<button data-corner="${i}" title="${side}角 · 方向键微调" aria-label="${side}角 · 方向键微调">${i+1}</button>`).join('')}
          </div>
          <div id="repWipe" hidden>
            <span class="wipeTag l">修改前</span><span class="wipeTag r">修改后</span>
            <i class="wipeLine" role="slider" tabindex="0" aria-label="左右拖动对比修改前后" aria-valuemin="4" aria-valuemax="96" aria-valuenow="50"></i>
          </div>
        </div>
        <div class="repScrub">
          <div class="row taskClock"><time id="repTime"></time><small>/</small><time>${tc(c.len)}</time></div>
          <div class="row taskPlay" ${last===c.start?'hidden':''}>
            ${toolButton('repHead','skipBack','片段首帧 · Home')+toolButton('repPrev','prev','上一帧 · ←')+
              toolButton('repPlay','play','播放预览 · Space')+toolButton('repNext','next','下一帧 · →')+
              toolButton('repTail','skipNext','片段末帧 · End')}
          </div>
          <div class="row taskView"><span title="预览静音">${icon('mute')}</span>${sep}
            <button id="repFit" title="切换局部和全画面">适应</button>${toolButton('repExpand','focus','专注预览 · F')}</div>
        </div>
      </div>
      <div id="repSettings">
        <div class="taskSectionHead">${icon('scan')}<h3>替换画面文字</h3>${space}<small id="repDraftState">草稿</small></div>
        <div id="repInputs">
          <section class="repStep" data-step="1">
            <div class="between">
              <label for="srcText">原片文字</label><small id="repOrigin" class="cut"></small>
              <button data-end="readRegion" class="ico" title="识读此框" aria-label="识读此框">${icon('scan')}</button>
            </div>
            <input autocomplete="off" id="srcText" placeholder="输入原文，或识读此框" value="${esc(old)}">
            <div id="repGuesses" role="status" hidden></div>
          </section>
          <section class="repStep" data-step="2">
            <div class="between">
              <label id="repDestLabel" for="newText">替换为</label>
              <label class="repKeep"><input type="checkbox" id="repKeep"> 只建文字层</label>
            </div>
            <textarea rows="2" placeholder="留空只擦除" id="newText">${esc(candidate.replacement ?? old)}</textarea>
            <div id="repKeepNote" hidden>保留原片。更改文字或样式后才会重绘。</div>
          </section>
          <section class="repStep">
            <div class="between">
              <label for="scope"><b>生效范围</b></label>
              <select id="scope">
                <option value="clip">整个片段</option><option value="frame">仅当前帧</option>
                <option value="tail">从此帧到片尾</option><option value="range">指定区间</option>
              </select>
            </div>
            <div class="repMarks">
              <button id="repStart" title="定位到生效首帧"><time></time>${icon('back')}</button>${icon('timeArrow')}
              <button id="repEnd" title="定位到生效末帧">${icon('forward')}<time></time></button>
            </div>
            <div class="pair" id="range" hidden><label>开始帧${number('in',t)}</label><label>末帧（含）${number('out',last)}</label></div>
            <div id="repSource" role="status" hidden></div>
          </section>
          <section class="repStep">
            <div class="between"><b id="repTracking">位置与跟踪</b><small id="repTrackState"></small></div>
            <div class="between"><label for="repAnchor">参考帧</label>
              <button id="repAnchor" title="回到定位帧"><time>${tc(t,false)}</time><i></i></button></div>
            <div class="row repTrackControls">
              ${toolButton('repMark','pick','在参考帧手动校准文字位置','调整四角')}
              <button id="repFind" class="alt" title="从参考帧向前后搜索，结果可手动调整" ${video?'':'hidden'}>${icon('refresh')}定位时段</button>
            </div>
            <small id="repHint"></small>
          </section>
          <button id="repArt" hidden>${icon('layout')}正视编辑${space}<small>排版与图层</small>${icon('forward')}</button>
          <details id="repMore">
            <summary>字形与透视<span id="repMethodName"></span></summary>
            <div class="repChecks">
              <label><input type="checkbox" id="autoStyle"> 匹配原字字体、字距与阴影</label>
              <label><input type="checkbox" id="fitWord"> 匹配倾斜平面与透视</label>
              <label id="repTrackRow"><input type="checkbox" id="repTrack"> 从参考帧双向跟踪</label>
            </div>
          </details>
          <details id="repBackground">
            <summary>背景修复<span id="repRepairName"></span></summary>
            <label id="repRepair">修复方式<select id="method">${option([
              ['detail', '笔画修复 · 保留字间纹理'], ['surface', '四边融合 · 平滑背景'],
              ['flat', '采样底色 · 纯色背景'], ['vertical', '上下插值'],
              ['horizontal', '左右插值'], ['ink', '按字色修复'], ['blur', '模糊遮挡'],
            ], 'detail')}</select></label>
            <label id="repPlane">修复方式<select id="planeMethod">${option([
              ['auto', '自动分离笔画与背景'], ['light', '浅色字 · 深色背景'], ['dark', '深色字 · 浅色背景'],
            ], 'auto')}</select></label>
          </details>
        </div>
        <section class="repStep repConfirmStep" data-step="3">
          <div id="repNoteWrap"><div id="repNote" role="status"></div><div id="repBgStatus" hidden></div></div>
          <div id="repProof" class="canvasProof" role="status" hidden></div>
          <div id="repRevert" hidden><b>放弃这次正视排版？</b>
            <div class="row"><button id="repResume" class="alt">继续保留</button><button id="repDrop">放弃排版</button></div>
          </div>
        </section>
      </div>
      <div id="repTape" class="taskTape">
        <div class="tapeHeader"><b>时间线</b>${space}<span id="repTapeInfo"></span>${sep}<span>${rateLabel()} fps</span></div>
        <div class="tapeNames">
          <div>${icon('text')}画面文字</div>
          <div>${icon('film')}<b class="cut">${esc(asset(c.asset)?.name||name(c))}</b></div>
        </div>
        ${frameStripMarkup('repSeek','预览帧')}
      </div>
    </div>`, [['', '取消'], ['go', '应用预览', 'primary']], true)
  toolWorkspace('repWorkspace',{
    title:'替换画面文字', rail:toolButton('repSelectTool','cursor','选择文字')+toolButton('repQuadTool','pick','四角定位')+
      toolButton('repEditTool','text','编辑替换文字')+sep+toolButton('repLookTool','compare','分屏对比')+
      toolButton('repZoomTool','scale','局部预览')+space+toolButton('repOptionsTool','tune','字形与透视'),
    help:'<p>先确认原片文字和范围。透视招牌可用四角定位，方向键每次移动一像素，按住 Shift 移动十像素。</p>'+
      '<p>按 Ctrl+Enter 生成预览。可按 O 切换原片，或拖动分屏滑杆。核对检查项后再应用。</p>'+
      '<small>此处的播放头只用于检查。Esc 取消当前操作。</small>',
  })
  const go = dlg.querySelector('[data-end=go]')
  go.insertAdjacentHTML('beforebegin', '<button type="button" id="repBlocker" class="repBlocker" hidden></button><button class="alt" id="repTry"></button>')
  const test = $('#repTry'), blocker = $('#repBlocker'), canvas = $('#repCanvas'), settings = $('#repSettings')
  const src = $('#srcText'), dest = $('#newText'), scope = $('#scope')
  const guesses = $('#repGuesses')
  const style = $('#autoStyle'), fit = $('#fitWord'), track = $('#repTrack')
  const note = $('#repNote'), bgStatus = $('#repBgStatus'), hint = $('#repHint')
  const wipe = $('#repWipe'), wipeLine = wipe.querySelector('.wipeLine')
  const saved = candidate.form, known = candidate.start <= t && t < candidate.end
  let explicitScope = !!saved?.explicitScope || known, auto = !saved
  let draft=candidate.previewTrial, detail=false, before=!draft, compare=false, wipePos=.5, f=t, showing=false
  if(draft)candidate={...candidate,previewTrial:null}
  let pairBefore = null, pairAfter = null
  const clearPair = () => { pairBefore?.close(); pairAfter?.close(); pairBefore = pairAfter = null }
  const status = $('#repSource'), proof=$('#repProof'), reserve=$('#repKeep')
  let indexed = candidate.evidence === 'index' && candidate.param && known
  let sourceKind = candidate.origin || (indexed ? '文字索引' : old ? '已有候选' : '')
  let marking = false, reading = 0
  let origin = indexed ? '已保存的文字索引' : known ? '已定位字行' : '字行轮廓'
  let caution = candidate.review, locating = false, stopped = false, linked
  let motionHint = !!candidate.moving, openEdge = false, motion=candidate
  let near=false, incomplete=false, renderingAt=null, queued=false, located=null
  let closed = false, working = false, busyFrame = false, ticket = 0
  let adjusted = !!saved?.adjusted, typed = false, trackEdited = false
  if (direct) {
    status.hidden = false
    settings.classList.add('direct')
    // Only copy the two literal strings when the editor selects a previous
    // change. The new hit keeps its own span, motion, repair and identity.
    if(video && !indexed){
      const choices=new Map()
      for(const o of p.clips){
        if(o.kind!=='patch'||o.hidden||o.parent!==c.id||!o.original?.trim()||
           o.original.includes('\n')||o.start<=t&&t<end(o)||old&&o.original!==old)continue
        choices.set(JSON.stringify([o.original,o.text]),o)
      }
      if(choices.size){
        const reuse=document.createElement('select')
        reuse.id='repReuse'
        reuse.setAttribute('aria-label','从本片其他位置填入文字')
        reuse.title='只填入原文与新文。时段、字形与运动按当前镜头重新求解，不会自动关联对象。'
        reuse.add(new Option('从本片其他位置填入文字…',''))
        for(const o of choices.values())
          reuse.add(new Option('第 '+o.start+' 帧 · '+o.original+' → '+(o.text||'擦除'),o.id))
        reuse.oninput=e=>{
          e.stopPropagation()
          const o=clip(reuse.value)
          if(!o)return
          reuse.value=''
          src.value=o.original
          dest.value=o.text||''
          src.dispatchEvent(new Event('input',{bubbles:true}))
          dest.select()
          note.textContent='已填入第 '+o.start+' 帧的文字 · 仅改当前范围，未关联对象'
        }
        dest.parentElement.before(reuse)
      }
    }
    go.insertAdjacentHTML('beforebegin','<button id="repLinked" data-end="linked" class="primary" hidden>编辑已有图层</button>')
    if (candidate.fromPick === tap.ticket)
      settings.querySelector('[data-end=readRegion]').insertAdjacentHTML('beforebegin','<button id="repChoose" data-end="choose">重新选框</button>')
  }
  function setRange(a,b) {
    scope.value = 'range'
    $('#in').value = a
    $('#out').value = b - 1
    explicitScope = true
  }
  scope.value = video ? 'frame' : 'clip'
  if (known) setRange(candidate.start,candidate.end)
  const keep = ['scope','in','out','method','planeMethod']
  if (saved) for (const key of keep) $('#'+key).value = saved[key]
  fit.checked = saved?.fitWord ?? !!candidate.projected
  style.checked = saved?.autoStyle ?? (!!old && !old.includes('\n'))
  track.checked = saved?.track ?? false
  reserve.checked = !!(saved?.reserve ?? candidate.reserve)
  const monitor=$('#repViewer'), board=$('#repBoard'), inputs=$('#repInputs')
  const outline=$('#repContour'), art=$('#repArt')
  const open=()=>!closed && dlg.open && board.isConnected
  const transport=toolPlay($('#repPlay'),{
    first:c.start,last,time:()=>f,seek:show,alive:open,ready:()=>!busyFrame && !marking && !working,
  })
  const film=frameStrip($('#repSeek'),{
    read:frame=>sourceThumbnail(c,frame),live:open,
    select:frame=>{transport.stop();show(frame)},paused:()=>busyFrame||transport.playing()||working,
  })
  const band=$('#repTape .frameBand')
  band.insertAdjacentHTML('beforebegin','<div class="draftTrack"><span>'+icon('text')+'<b class="cut"></b><small>草稿</small></span></div>')
  const stripText=$('#repTape .draftTrack span')
  film.setRange(c.start,last)
  blocker.classList.add('reviewBlock')
  $('#repProof').before(blocker)
  function drawDraftSpan(start,end,error) {
    const from=src.value.trim()||'原片文字'
    const name=reserve.checked?from:from+' → '+(dest.value||'擦除')
    stripText.querySelector('b').textContent=name
    stripText.title=name
    stripText.hidden=!!error
    $('#repTapeInfo').textContent=error?'范围待确认':(end-start)+' 帧 · '+((end-start)/hz()).toFixed(2)+' 秒'
    if(error)return
    $('#repStart time').textContent=tc(start,false)
    $('#repEnd time').textContent=tc(end-1,false)
    stripText.style.left=(start-c.start)*100/c.len+'%'
    stripText.style.width=(end-start)*100/c.len+'%'
    stripText.classList.toggle('short',stripText.offsetWidth<60)
  }

  function config() {
    const sc = scope.value
    const start = sc === 'clip' ? c.start : sc === 'range' ? $('#in').valueAsNumber : t
    const end = sc === 'frame' ? t + 1 : sc === 'range' ? $('#out').valueAsNumber + 1 : last + 1
    const fitStyle = (style.checked || reserve.checked) && !!src.value.trim()
    const projected = fit.checked && fitStyle
    const follow = video && end > start + 1 && !projected
    const tracking = follow && track.checked
    let error = ''
    if (!Number.isInteger(start) || !Number.isInteger(end) || start < c.start || end > last+1 || start >= end)
      error = '请在片段内指定首末帧'
    else if (reserve.checked && !src.value.trim()) error = '建层需要原片文字，请填写或识读此框'
    else if ((tracking || fit.checked || fitStyle) && !(start <= t && t < end))
      error = '匹配和跟踪需要包含参考帧 ' + t
    return {start,end,fitStyle,projected,follow,tracking,error}
  }
  function showGuesses() {
    guesses.hidden = !!(src.value || linked || draft || !guesses.childNodes.length)
  }
  async function suggestLine() {
    const quad = candidate.quad || rectCorners(candidate.rect), query = ++reading
    const active = () => query === reading && !closed && src.isConnected && currentTarget()
    const take = text => {
      if (!active() || guesses.hidden) return
      src.value = text
      src.dispatchEvent(new Event('input', {bubbles: true}))
      sourceKind = '本机识读 · 已选候选'
      sync()
      if (reserve.checked) src.select()
      else dest.select()
    }
    guesses.textContent = '本机识读中，可直接输入'
    showGuesses()
    const result = await rpc('readLine', {id: c.id, t, base, quad}).catch(() => null)
    if (!active()) return
    guesses.replaceChildren()
    if (result?.candidates.length) {
      const [first, ...rest] = result.candidates
      const word = document.createElement('button')
      word.id = 'repWord'
      word.className = 'small'
      word.textContent = first.text
      word.title = `填入「${first.text}」 · 同帧 ${result.variants} 种处理里 ${first.votes} 次读到，请对照原片`
      word.onclick = () => take(first.text)
      guesses.append(result.status === 'review' ? '核对候选' : '本机候选', word)
      if (rest.length) {
        const more = document.createElement('select')
        more.id = 'repAlternates'
        more.setAttribute('aria-label', '其他本机候选')
        more.add(new Option('另 ' + rest.length + ' 项', ''))
        for (const r of rest) more.add(new Option(r.text, r.text))
        more.oninput = e => {
          e.stopPropagation()
          if (more.value) take(more.value)
          more.value = ''
        }
        guesses.append(more)
      }
    }
    showGuesses()
  }
  function sync() {
    const {start,end,projected,follow,tracking,error} = config()
    showGuesses()
    const empty = direct && !src.value.trim() && !dest.value.trim()
    $('#repOrigin').textContent = [src.value.trim() && sourceKind,
      candidate.manualQuad && fit.checked ? '手动四角' : candidate.manualBox ? '手动框选' : ''].filter(Boolean).join(' · ')
    $('#repMark').disabled = $('#repQuadTool').disabled = $('#repInline').disabled = !!draft || working
    $('#repLookTool').disabled=!draft
    $('#repSelectTool').disabled=$('#repEditTool').disabled=$('#repOptionsTool').disabled=working||!!draft?.editedArt
    $('#repTracking').textContent=projected?'透视跟踪':'位置与跟踪'
    $('#repTrackState').textContent=working?(locating?'定位中…':'生成中…'):
      draft?.planeClip?'已生成平面':draft?'已生成预览':projected?(end-start>1?'预览时跟踪':'四角定位'):tracking?'预览时跟踪':'固定位置'
    $('#repTrackState').classList.toggle('mint',!!draft)
    $('#repDraftState').textContent=draft?'预览':'草稿'
    $('#taskBadge').textContent=working?(locating?'定位中':'生成预览中'):draft?'待应用':'草稿'
    $('#repMethodName').textContent=projected?'透视贴合':style.checked?'匹配原字':'手动'
    const method=$(projected?'#planeMethod':'#method')
    $('#repRepairName').textContent=method.selectedOptions[0].textContent.split(' · ')[0]
    drawDraftSpan(start,end,error)
    if (direct) {
      status.textContent = linked ? '已找到已有改字层，可在原位继续修改。'
        : locating ? (near ? '先看第 '+start+'–'+(end-1)+' 帧 · 正在确认首尾…' : '正在定位时段，可以先输入文字…')
        : origin + (error ? '' : ' · 第 ' + start + '–' + (end - 1) + ' 帧') +
          (motionHint ? (projected?' · 透视跟踪':tracking?' · 有运动轨迹':' · 有运动，未跟随') : '') +
          (openEdge ? ' · 可能超出分析时段，请核对首尾' : caution ? ' · 请核对首尾' : '') +
          (src.value.trim() ? '' : '。可手填原文或识读。')
      status.classList.toggle('pending', locating)
      $('#repLinked').hidden = !linked
      if ($('#repChoose')) $('#repChoose').disabled = working
    }
    $('#range').hidden = scope.value !== 'range'
    $('#repTrackRow').hidden = !follow
    $('#repRepair').hidden = projected
    $('#repPlane').hidden = !projected
    dest.hidden = reserve.checked
    const leftLabel = reserve.checked ? '原片' : '修改前'
    const rightLabel = reserve.checked ? '重绘试样' : '修改后'
    wipe.querySelector('.wipeTag.l').textContent = leftLabel
    wipe.querySelector('.wipeTag.r').textContent = rightLabel
    wipeLine.setAttribute('aria-label', '左右拖动对比' + leftLabel + '与' + rightLabel)
    $('#repDestLabel').textContent = reserve.checked ? '建层方式' : '替换为'
    $('#repKeepNote').hidden = !reserve.checked
    style.disabled = !src.value.trim() || reserve.checked
    $('#repAfter').textContent = reserve.checked ? '重绘试样' : '预览结果'
    hint.textContent = error || (incomplete?'局部范围尚未核实，请重新定位或手选时段。':'') ||
      (fit.checked&&!src.value.trim()?'填入原文后可匹配透视。':video && end > start+1 && (projected || tracking)
      ? '从参考帧双向跟踪，缺口保留原片。':'')
    hint.hidden=!hint.textContent
    hint.classList.toggle('warn', !!error || incomplete)
    $('#repBefore').textContent = draft && !reserve.checked ? '修改前' : '原片'
    $('#repAfter').disabled = !draft
    $('#repCompare').disabled = !draft
    $('#repStart').disabled = $('#repEnd').disabled = !!error || start+1 === end
    settings.querySelector('[data-end=readRegion]').disabled = working || !!error || !!draft?.editedArt
    settings.inert = marking || (working && !locating)
    for(const node of inputs.children)if(node!==art)node.inert=!!draft?.editedArt
    inputs.classList.toggle('reviewedArt',!!draft?.editedArt)
    $('#repFind').disabled = working
    go.hidden = !draft || !!linked
    go.disabled = working || !!error || (!!draft && !showing) || go.hidden || !reviewedCanvas(draft)
    go.textContent = reserve.checked ? '保留原片建层' : draft ? '应用预览' : '生成改字层'
    test.hidden = !!linked
    if(draft && test.parentNode!==settings){
      settings.append(test)
    }else if(!draft && test.parentNode===settings)go.before(test)
    test.className = go.hidden && !working && !draft ? 'primary' : 'alt'
    test.textContent = working ? (stopped ? '正在停止…' : queued ? '取消等待' : locating ? '停止定位' : '停止') :
      draft ? '重新设置' : reserve.checked ? '核对字形' : dest.value || empty ? '生成预览' : '预览擦除'
    if(!working && !draft)test.insertAdjacentHTML('afterbegin',icon('play'))
    test.disabled = working ? stopped : !!error || empty || incomplete
    art.hidden=draft?!draft.planeClip:!projected||reserve.checked||!dest.value.trim()||!!linked
    art.disabled=working||test.disabled||(!draft && !src.value.trim())
    art.title=draft?'继续正视排版':'先生成平面预览，再正视排版'
    const needReview = !!draft?.verify && draft.proof?.status === 'review' && !draft.acknowledge
    const blockedProof = !!draft?.verify && draft.proof?.status === 'blocked'
    const checkingProof = !!draft?.verify && !draft.proof
    let blockerText = ''
    if (!go.hidden && go.disabled && !working) {
      if (error) blockerText = error
      else if (checkingProof) blockerText = '正在核对修改范围与相邻帧…'
      else if (blockedProof) blockerText = '存在阻断项，请先查看右侧提示'
      else if (needReview) blockerText = '请先复核下方提示'
      else if (draft && !showing) blockerText = '请先查看预览结果画面'
    }
    blocker.hidden = !blockerText
    blocker.textContent = blockerText
    blocker.classList.toggle('actionable', needReview)
    const anchor = draft?.proof?.anchor
    if (draft && !before && reserve.checked) {
      bgStatus.textContent = '只核对字形，建层后仍显示原片'
      bgStatus.dataset.level = 'ok'
      bgStatus.hidden = false
    } else if (draft && !before && anchor) {
      const kind = repairKinds[anchor.method] || '背景处理'
      const est = anchor.estimatedPixels ? ' · 含推算区域，建议核对边缘' : ' · 来自实帧参考'
      bgStatus.textContent = '背景修复：' + kind + est
      bgStatus.dataset.level = anchor.estimatedPixels || anchor.method !== 'plate' ? 'warn' : 'ok'
      bgStatus.hidden = false
    } else if (draft && !before && draft.proof) {
      const hasRisk = draft.proof.issues.length + draft.proof.risks.length > 0
      bgStatus.textContent = hasRisk ? '请复核背景与边缘' :
        projected ? '范围已抽查，请分屏核对底色和两端残影' : '已抽查相邻帧，请核对底图'
      bgStatus.dataset.level = hasRisk || projected ? 'warn' : 'ok'
      bgStatus.hidden = false
    } else {
      bgStatus.hidden = true
    }
    settings.querySelector('[data-step="1"]')?.classList.toggle('active', !draft && !src.value.trim())
    settings.querySelector('[data-step="2"]')?.classList.toggle('active', !draft && !!src.value.trim())
    settings.querySelector('[data-step="3"]')?.classList.toggle('active', !!draft)
    settings.classList.toggle('hasResult',!!draft)
    $('#repZoomTool').setAttribute('aria-pressed',detail)
    $('#repQuadTool').setAttribute('aria-pressed',!draft && !detail)
    $('#repLookTool').setAttribute('aria-pressed',compare)
    $('#repFit').textContent=detail?'局部':'适应'
    const marks=draft?.proof?[...draft.proof.issues,...draft.proof.risks]:[]
    const markId=marks.map(k=>k.frame).join(',')
    if(board.dataset.marks!==markId) {
      board.dataset.marks=markId
      film.setMarks(marks.map(k=>({t:k.frame,label:k.label})))
    }
  }
  function request(preview) {
    const {start,end,fitStyle,projected,tracking} = config()
    const args = {base, id:c.id, t, preview}
    if(preview)args.selection={sourceId:c.id, frame:t, rect:candidate.rect,
      evidence: candidate.evidence || 'manual', goal:reserve.checked
        ? {kind:'keepText',range:[start,end],original:src.value.trim()}
        : {kind:'text', range:[start,end],original:src.value,text:dest.value}}
    if (!reserve.checked && indexed && !adjusted && src.value === old && start === candidate.start && end === candidate.end) {
      const reading = {op:'reading', id:c.id, param:candidate.param, visit:t, text:dest.value}
      return ['typeset',{...args, items:[reading]}]
    }
    const patch = {
      op:'patch', id:c.id, rect:candidate.rect, t, start,end,
      original:src.value, text:dest.value, repair:$('#method').value, fitStyle,
    }
    if(reserve.checked) Object.assign(patch,{keepOriginal:true,original:src.value.trim(),text:src.value.trim()})
    // Only locally authorized, located edges are possible clean donors.
    // The engine decides whether the pixels can actually be used.
    if(direct && video && located && start===located[0] && end===located[1] &&
        fitStyle && patch.repair==='detail' && !projected){
      patch.neighbors=[start-1,end].filter(f=>c.start<=f && f<c.start+c.len)
    }
    if (projected) {
      patch.projected = true
      patch.quad = candidate.quad || rectCorners(candidate.rect)
      if (candidate.readId) patch.readId = candidate.readId
      if ($('#planeMethod').value !== 'auto') patch.method = $('#planeMethod').value
    }
    if (tracking && fitStyle && motion?.moving && motion.path?.length &&
        motion.start<=start && end<=motion.end && start<=t && t<end) {
      // Keep the solver's anchor and measured motion in source coordinates.
      Object.assign(patch,{moving:true,path:motion.path.filter(([f])=>start<=f&&f<end),motionScore:motion.motionScore})
    } else if (tracking) return ['lettering',{...args, create:patch, fit:fit.checked}]
    // Overlapping geometry does not identify an existing text object.
    // An existing layer is edited through the explicit linked-layer action.
    return ['typeset',{...args, items:[patch], fit:fit.checked && !fitStyle}]
  }
  function draw(im) {
    let x=0, y=0, w=im.width, h=im.height
    const [l,b,r,d] = candidate.rect.map((v,i) => v * (i%2 ? h : w))
    if (!draft && detail) {
      w = Math.min(im.width, Math.max(1, Math.round(r * 1.55)))
      h = Math.min(im.height, Math.max(1, Math.round(d * 2.4)))
      x = clamp(Math.round(l + (r-w)/2), 0, im.width-w)
      y = clamp(Math.round(b + (d-h)/2), 0, im.height-h)
    }
    canvas.width = w
    canvas.height = h
    const g = canvas.getContext('2d')
    g.drawImage(im,x,y,w,h,0,0,w,h)
  }
  function stageRect() {
    const r = canvas.getBoundingClientRect()
    const cw = canvas.width, ch = canvas.height
    if (!r.width || !r.height || !cw || !ch) return { left: r.left, top: r.top, width: r.width, height: r.height, offsetLeft: 0, offsetTop: 0 }
    const s = Math.min(r.width / cw, r.height / ch)
    const rw = cw * s, rh = ch * s
    return {
      left: r.left + (r.width - rw) / 2,
      top: r.top + (r.height - rh) / 2,
      width: rw,
      height: rh,
      offsetLeft: (r.width - rw) / 2,
      offsetTop: (r.height - rh) / 2,
    }
  }
  function contour(){
    const show=!draft && f===t && !marking && !detail && !transport.playing() &&
      canvas.dataset.frame===String(t) && canvas.dataset.zoom==='full'
    const enter=outline.hidden
    outline.hidden=!show
    if(!show)return
    const r=stageRect()
    const q=fit.checked && candidate.quad || rectCorners(candidate.rect)
    Object.assign(outline.style,{left:r.offsetLeft+'px',top:r.offsetTop+'px',width:r.width+'px',height:r.height+'px'})
    outline.querySelector('polygon').setAttribute('points',q.map(a=>a.join(',')).join(' '))
    ;[...outline.querySelectorAll('i')].forEach((pin,i)=>{
      pin.style.left=100*q[i][0]+'%'
      pin.style.top=100*q[i][1]+'%'
    })
    const button=$('#repInline')
    const l=Math.min(...q.map(x=>x[0]))*r.width,h=Math.max(...q.map(x=>x[1]))*r.height
    const x=l>button.offsetWidth+20?l-button.offsetWidth-12:l
    button.style.left=clamp(x,4,r.width-button.offsetWidth-4)+'px'
    button.style.top=clamp(h+(x===l?10:-9),6,r.height-button.offsetHeight-8)+'px'
    if(enter)surfaceEnter(button,'shelf')
  }
  function syncWipeLine() {
    if (wipe.hidden) return
    const sr = stageRect()
    const pct = Math.round(wipePos * 100)
    wipeLine.style.left = (sr.offsetLeft + sr.width * wipePos).toFixed(1) + 'px'
    wipeLine.style.top = sr.offsetTop.toFixed(1) + 'px'
    wipeLine.style.height = sr.height.toFixed(1) + 'px'
    wipeLine.setAttribute('aria-valuenow', String(pct))
  }
  function drawCompare() {
    if (!pairBefore || !pairAfter) return
    const w = pairAfter.width, h = pairAfter.height
    canvas.width = w
    canvas.height = h
    const g = canvas.getContext('2d')
    const split = Math.round(w * wipePos)
    g.drawImage(pairAfter, 0, 0, w, h)
    if (split > 0) {
      g.save()
      g.beginPath()
      g.rect(0, 0, split, h)
      g.clip()
      g.drawImage(pairBefore, 0, 0, w, h)
      g.restore()
    }
    syncWipeLine()
  }
  function describe() {
    if (!draft) return '原片素材 · 第 '+t+' 帧选取'
    if (compare) return reserve.checked
      ? '分屏对比 · 左侧原片 / 右侧重绘试样'
      : '分屏对比 · 左侧修改前 / 右侧修改后（拖动竖线）'
    if (before) return '修改前 · 当前工程'
    const {ranges, font, weight, size, similarity} = draft.text
    if (!ranges.some(([a,b]) => a <= f && f < b)) return '当前帧保留原画面'
    if (!dest.value && !reserve.checked) return '擦除预览 · 检查背景与边缘'
    const match = similarity == null ? '' : ' · 字形匹配度 '+Math.round(100*similarity)+'%'
    return (reserve.checked?'试样 · ':'')+font+' · '+weight+' · '+Math.round(size)+' px'+match
  }
  // Keep at most one native render in flight, even when dragging across long footage.
  async function render() {
    if (busyFrame || closed) return
    busyFrame = true
    let id
    do {
      id = ticket
      try {
        if (draft && compare) {
          const [imB, imA] = await Promise.all([
            previewBitmap('appearanceFrame', {session:draft.session, base:draft.base, id:draft.id, t:f, before:true, detail}, 1160),
            previewBitmap('appearanceFrame', {session:draft.session, base:draft.base, id:draft.id, t:f, before:false, detail, specimen:reserve.checked}, 1160),
          ])
          if (!closed && id === ticket) {
            clearPair()
            pairBefore = imB
            pairAfter = imA
            wipe.hidden = false
            drawCompare()
            canvas.dataset.frame = f
            canvas.dataset.view = 'result'
            canvas.dataset.zoom = detail ? 'detail' : 'full'
            showing = true
            markGesture(gesture, 'paint')
            if (!working) note.textContent = describe()
            sync()
          } else {
            imB.close(); imA.close()
          }
        } else {
          wipe.hidden = true
          clearPair()
          const im = draft
            ? await previewBitmap('appearanceFrame', {session:draft.session, base:draft.base, id:draft.id, t:f, before,detail,specimen:reserve.checked},1160)
            : await frameSource(c,f)
          if (!closed && id === ticket) {
            draw(im)
            canvas.dataset.frame = f
            canvas.dataset.view = draft ? before ? 'before' : 'result' : 'source'
            canvas.dataset.zoom = detail ? 'detail' : 'full'
            if (draft && !before) {
              showing = true
              markGesture(gesture,'paint')
              if(renderingAt!=null){
                const seeks=gesture.seekMs??=[]
                seeks.push(+(performance.now()-renderingAt).toFixed(1))
                renderingAt=null
              }
            }
            if (!working) note.textContent = describe()
            sync()
            if (marking) updateCornerView()
            else contour()
          }
          if(id!==ticket)gesture.skipped++
          im.close()
        }
      } catch (e) {
        if (!closed && id === ticket) note.textContent = e.message
      }
    } while (!closed && id !== ticket)
    busyFrame = false
    canvas.removeAttribute('aria-busy')
  }
  function show(at=f) {
    f = clamp(at,c.start,last)
    outline.hidden=true
    film.pointAt(f)
    $('#repTime').textContent = tc(f)
    $('#repTime').title='第 '+f+' 帧'
    $('#repPrev').disabled = f <= c.start
    $('#repNext').disabled = f >= last
    for (const [id,on] of Object.entries({Before:before && !compare,After:!before && !compare,Compare:compare,Detail:detail,Full:!detail})) {
      const el = $('#rep'+id)
      el.classList.toggle('on',on)
      el.setAttribute('aria-pressed',on)
    }
    ticket++
    canvas.setAttribute('aria-busy','true')
    render()
  }
  function invalidate() {
    if (!draft) return
    rpc('appearanceDismiss',trialHandle(draft)).catch(fail)
    proof.hidden=true
    proof.replaceChildren()
    clearPair()
    wipe.hidden = true
    compare = false
    draft = null
    showing = false
    before = true
    show()
  }
  async function prepare(find) {
    transport.stop()
    if (working) {
      if(queued){queued=false;sync();note.textContent='正在定位文字时段…';return}
      stopped = true
      sync()
      return rpc('cancel').catch(fail)
    }
    if (!currentTarget()) return note.textContent = '工程或播放头已改变，请重新点选'
    if (job) return
    if (!find && draft) {
      if(draft.editedArt){
        $('#repRevert').hidden=false
        return $('#repResume').focus()
      }
      invalidate()
      sync()
      return
    }
    const shouldLocate = find && !explicitScope
    near=false
    let rangeChanged = false
    const onRange = e => { if (['scope','in','out'].includes(e.target.id)) rangeChanged = true }
    settings.addEventListener('input',onRange)
    locating = find
    stopped = false
    working = job = true
    sync()
    note.textContent = find ? '正在定位文字时段…' : '正在生成预览…'
    try {
      if (find) {
        const quad = candidate.projected ? candidate.quad : undefined
        const locate = near => rpc('textSpan',{base,id:c.id,t,rect:candidate.rect,quad,near})
        const hasEdge = q=>Array.isArray(q.openEdge)?q.openEdge.some(Boolean):!!q.openEdge
        let q=await locate(shouldLocate)
        if (closed || stopped || !currentTarget())return
        markGesture(gesture,'hint')
        // The bounded matcher can close both ends at an occluder. An
        // unindexed line needs the complete solver before accepting a cut
        // or considering either neighbor for clean pixels.
        if(shouldLocate && !rangeChanged && (hasEdge(q) ||
            (q.needsReview && !q.linked && ['motion','pixels','staleIndex','ambiguous'].includes(q.reason)))) {
          invalidate()
          setRange(q.start,q.end)
          near=incomplete=true
          sync()
          q=await locate(false)
        }
        markGesture(gesture,'span')
        if (closed || stopped) return
        if (rangeChanged) {
          note.textContent = '已保留手动范围'
          return
        }
        if (!currentTarget() || q.base !== base || q.id !== c.id || q.frame !== t)
          throw Error('工程已改变，请重新点选')
        invalidate()
        setRange(q.start,q.end)
        incomplete=false
        motion=q
        located=!hasEdge(q)?[q.start,q.end]:null
        if (!typed && !src.value && q.original) {
          src.value = q.original
          sourceKind = '片内检索'
          if (auto) style.checked = true
          if (document.activeElement === src) dest.focus()
        }
        if (q.linked && isType(clip(q.linked))) linked = q.linked
        if (q.readId != null) candidate.readId = q.readId
        motionHint = !!q.moving
        openEdge = Array.isArray(q.openEdge) ? q.openEdge.some(Boolean) : !!q.openEdge
        if (!trackEdited && !saved) track.checked = motionHint
        origin = q.original ? '已有原文' : candidate.projected ? '倾斜字行' : '已定位字行'
        caution = q.needsReview
        const reason = typeof q.reason === 'string' && !/^[a-z0-9_-]+$/i.test(q.reason) ? q.reason : ''
        note.textContent = reason || (direct ? describe() : '已定位第 '+q.start+'–'+(q.end-1)+' 帧 · 请复核首尾')
      } else {
        markGesture(gesture,'requested')
        const result = await rpc(...request(true))
        if (closed || stopped || !currentTarget() || result.base !== base) {
          if (!closed) note.textContent = stopped ? '已停止预览' : '工程已改变，请重新点选'
          return rpc('appearanceDismiss',result).catch(fail)
        }
        loadTrial(result)
      }
    } catch (e) {
      if (!closed) {
        queued=false
        if (shouldLocate && !rangeChanged) origin = '未定位，请手动指定范围'
        note.textContent = e.message
        note.scrollIntoView({block:'nearest'})
      }
    } finally {
      settings.removeEventListener('input',onRange)
      if (stopped && !closed) {
        note.textContent = find ? '已停止定位，保留原范围' : '已停止预览'
        if (find && !explicitScope) origin = '已停止定位'
      }
      locating = working = job = false
      if (!closed) {
        sync()
        if(queued && !stopped && !incomplete && explicitScope && !test.disabled && !linked && !draft)prepare(false)
        queued=false
      }
    }
  }
  function loadTrial(result){
    draft=result
    before=false
    show(t)
    sync()
    settings.scrollTop=settings.scrollHeight
    if(result.verify)canvasProof(proof,result,at=>{transport.stop();before=false;show(at)},sync,
      ()=>!closed && draft===result && currentTarget()).then(()=>{
        if(open() && draft===result && result.proof){
          gesture.anchorMs=result.proof.cost?.anchorMs
          gesture.anchorReused=result.proof.anchor?.reused
          markGesture(gesture,'checked')
          if(result.proof.status!=='ready')proof.scrollIntoView({block:'nearest'})
        }
      })
  }
  settings.oninput = ({target}) => {
    if (proof.contains(target)) return
    transport.stop()
    if (target === scope || target === $('#in') || target === $('#out')) {
      explicitScope = true
      origin = '手动范围'
      openEdge = caution = incomplete = false
      located=null
    }
    if (target === reserve && reserve.checked) style.checked = true
    if (target === src) { typed = true; sourceKind = '手动输入' }
    if (target === track) trackEdited = true
    if (target !== dest) adjusted = true
    if (target === style) auto = false
    if (target === src && auto) style.checked = !!src.value.trim()
    invalidate()
    sync()
    contour()
  }
  $('#repBefore').onclick = () => { compare=false; before=true; show() }
  $('#repAfter').onclick = () => { compare=false; before=false; show() }
  $('#repCompare').onclick = () => { if (!draft) return; compare=!compare; before=false; show() }
  const setWipeFromClient = (clientX) => {
    const sr = stageRect()
    if (!sr.width) return
    wipePos = clamp((clientX - sr.left) / sr.width, 0.04, 0.96)
    drawCompare()
  }
  // Adjust the anchor on the original frame. The stored contour, text and
  // span remain intact until the user accepts these four source coordinates.
  const corners = $('#repCorners'), pins = [...corners.querySelectorAll('button')]
  const views = $('#repViewer .repBar'), markBar = $('#repMarkBar'), cancel = dlg.oncancel
  let points, wasDetail, wasFrame
  const cornersPast=[],cornersFuture=[]
  function savePoints(){
    cornersPast.push(structuredClone(points))
    if(cornersPast.length>60)cornersPast.shift()
    cornersFuture.length=0
  }
  function restorePoints(past,future){
    if(!marking || !past.length)return
    const focused=pins.indexOf(document.activeElement)
    future.push(structuredClone(points))
    points=past.pop()
    updateCornerView()
    // Undo may remove the focused corner or disable the invoking button.
    // Keep subsequent redo and nudges inside the same modal.
    if(focused>=0 || !dlg.contains(document.activeElement) || document.activeElement.disabled)
      (pins[Math.min(focused<0?3:focused,points.length-1)]||$('#repRedraw')).focus({preventScroll:true})
  }
  function updateCornerView() {
    if (!marking || canvas.dataset.frame !== String(t) || canvas.dataset.zoom !== 'full') return
    const r = stageRect()
    Object.assign(corners.style,{left:r.offsetLeft+'px',top:r.offsetTop+'px',width:r.width+'px',height:r.height+'px'})
    corners.hidden = false
    $('#repMarkUndo').disabled=!cornersPast.length
    $('#repMarkRedo').disabled=!cornersFuture.length
    const valid = validChart(points)
    $('#repUse').disabled = !valid
    corners.classList.toggle('invalid',points.length === 4 && !valid)
    $('#repDirection').textContent = valid ? '拖动角点或用方向键微调'
      : points.length === 4 ? '四角不能交叉，请顺时针调整' : '依次标记 · '+['左上','右上','右下','左下'][points.length]+'角'
    corners.querySelector('polygon').setAttribute('points',points.map(a=>a.join(',')).join(' '))
    pins.forEach((b,i)=>{
      b.hidden = !points[i]
      if (b.hidden) return
      b.style.left = points[i][0]*100+'%'
      b.style.top = points[i][1]*100+'%'
    })
  }
  function markView(active) {
    marking = views.hidden = active
    markBar.hidden = !active
    for (const part of [settings,$('#dialog footer'),$('#repViewer .repScrub'),$('#repTape'),$('.taskRail')])
      part.inert = active
    dlg.oncancel = active ? e => { e.preventDefault(); finishMark(false) } : cancel
  }
  function finishMark(save) {
    if (save && !currentTarget()) return scopeStopped()
    markView(false)
    corners.hidden = true
    if (save) {
      candidate = {...candidate, quad:points, rect:quadBox(points), evidence:'manual', projected:true,
        manualQuad:true, readId:null, linked:null, path:null}
      indexed = linked = motion = located = null
      adjusted = style.checked = fit.checked = true
      motionHint = track.checked = openEdge = incomplete = false
      caution = true
      origin = '手动四角 · 请核对范围'
      guesses.replaceChildren()
      reading++
    }
    detail = !save && wasDetail
    sync()
    show(save ? t : wasFrame)
    if(save && !src.value) src.focus()
    else $('#repMark').focus()
  }
  $('#repMark').onclick = () => {
    transport.stop()
    cornersPast.length=cornersFuture.length=0
    wasDetail = detail
    wasFrame = f
    points = structuredClone(candidate.quad || rectCorners(candidate.rect))
    detail = false
    markView(true)
    $('#repUse').disabled = true
    $('#repRedraw').focus()
    show(t)
  }
  $('#repRedraw').onclick = () => { savePoints(); points=[]; updateCornerView() }
  $('#repMarkUndo').onclick=()=>restorePoints(cornersPast,cornersFuture)
  $('#repMarkRedo').onclick=()=>restorePoints(cornersFuture,cornersPast)
  $('#repUse').onclick = () => finishMark(true)
  $('#repDiscard').onclick = () => finishMark(false)
  corners.onpointerdown = e => {
    if (e.button || !e.isPrimary || dragging) return
    e.preventDefault()
    const i = e.target.dataset.corner == null ? points.length : +e.target.dataset.corner
    if (i >= 4) return
    const was=structuredClone(points),past=cornersPast.slice(),future=cornersFuture.slice()
    let changed=false
    const r = corners.getBoundingClientRect()
    const move = m => {
      if (!marking) return
      if(!changed){
        if(points[i] && Math.hypot(m.clientX-e.clientX,m.clientY-e.clientY)<2)return
        savePoints()
        changed=true
      }
      points[i] = [clamp((m.clientX-r.left)/r.width,0,1),clamp((m.clientY-r.top)/r.height,0,1)]
      updateCornerView()
    }
    if (i === points.length) move(e)
    pins[i].focus()
    drag(e,move,end=>{
      if(end.type==='pointercancel' && marking && changed){
        points=was
        cornersPast.splice(0,cornersPast.length,...past)
        cornersFuture.splice(0,cornersFuture.length,...future)
        updateCornerView()
        ;(pins[Math.min(i,points.length-1)]||$('#repRedraw')).focus({preventScroll:true})
      }else updateCornerView()
    },true)
  }
  corners.onkeydown = e => {
    if(dragging)return
    const delta = {ArrowLeft:[-1,0],ArrowRight:[1,0],ArrowUp:[0,-1],ArrowDown:[0,1]}[e.key]
    if (!delta) return
    e.preventDefault()
    const i = +e.target.dataset.corner
    savePoints()
    points[i] = points[i].map((v,k)=>clamp(v+delta[k]*(e.shiftKey?10:1)/(k?canvas.height:canvas.width),0,1))
    updateCornerView()
  }
  const wipeResize = new ResizeObserver(() => { if(open()){syncWipeLine();updateCornerView();contour()} })
  wipeResize.observe(canvas)
  wipe.onpointerdown = (e) => {
    if (e.button !== 0) return
    e.preventDefault()
    const initial=wipePos
    setWipeFromClient(e.clientX)
    drag(e,m=>setWipeFromClient(m.clientX),end=>{
      if(end.type==='pointercancel'){wipePos=initial;drawCompare()}
    },true)
  }
  wipeLine.onkeydown = (e) => {
    if (!['ArrowLeft', 'ArrowRight'].includes(e.key)) return
    e.preventDefault()
    wipePos = clamp(wipePos + (e.key === 'ArrowLeft' ? -0.05 : 0.05), 0.04, 0.96)
    drawCompare()
  }
  blocker.onclick = () => {
    const box = proof.querySelector('input[type=checkbox]')
    if (box) {
      box.scrollIntoView({ behavior:lowMotion()?'instant':'smooth', block: 'center' })
      box.focus()
      proof.classList.remove('pulseWarn')
      void proof.offsetWidth
      proof.classList.add('pulseWarn')
    }
  }
  $('#repDetail').onclick = () => { detail=true; show() }
  $('#repFull').onclick = () => { detail=false; show() }
  const goFrame=at=>{transport.stop();show(at)}
  $('#repPrev').onclick = () => goFrame(f-1)
  $('#repNext').onclick = () => goFrame(f+1)
  $('#repHead').onclick=()=>goFrame(c.start)
  $('#repTail').onclick=()=>goFrame(last)
  $('#repSeek').onchange = e => {
    if(draft && !before){
      renderingAt=performance.now()
      if(canvas.dataset.frame==f && !busyFrame){
        gesture.seekMs??=[]
        gesture.seekMs.push(0)
        renderingAt=null
      }
    }
  }
  $('#repStart').onclick = () => goFrame(config().start)
  $('#repAnchor').onclick = () => goFrame(t)
  $('#repEnd').onclick = () => goFrame(config().end-1)
  $('#repFind').onclick = () => prepare(true)
  test.onclick = () => prepare(false)
  $('#repInline').onclick=$('#repQuadTool').onclick=()=>$('#repMark').click()
  $('#repZoomTool').onclick=$('#repFit').onclick=()=>$(detail?'#repFull':'#repDetail').click()
  $('#repLookTool').onclick=()=>$('#repCompare').click()
  $('#repSelectTool').onclick=()=>src.select()
  $('#repEditTool').onclick=()=>(dest.hidden?src:dest).focus()
  $('#repOptionsTool').onclick=()=>{
    $('#repMore').open=true
    $('#repMore summary').focus()
    $('#repMore').scrollIntoView({block:'nearest'})
  }
  $('#repExpand').onclick=()=>{
    const wide=dlg.classList.toggle('repWide')
    $('#repExpand').setAttribute('aria-pressed',wide)
    $('#repExpand').title=wide?'返回改字 · Esc':'专注预览 · F'
  }
  art.onclick=async()=>{
    if(!draft)await prepare(false)
    if(!open() || !currentTarget() || !draft)return
    if(draft.planeClip)return closeModal('artTrial')
    note.textContent='当前预览没有可编辑的透视平面，请核对原文和四角。'
    note.scrollIntoView({block:'nearest'})
  }
  $('#repResume').onclick=()=>{$('#repRevert').hidden=true;art.focus()}
  $('#repDrop').onclick=()=>{
    $('#repRevert').hidden=true
    invalidate()
    sync()
    dest.focus()
  }
  const shortcuts=e=>{
    if(e.isComposing || $('#taskHelp').matches(':popover-open') || !open())return
    if(marking){
      if(dragging){e.preventDefault();return}
      if((e.ctrlKey||e.metaKey) && ['z','y'].includes(e.key.toLowerCase())){
        e.preventDefault()
        $(e.key.toLowerCase()==='y'||e.shiftKey?'#repMarkRedo':'#repMarkUndo').click()
      }
      return
    }
    if(e.key==='Escape' && dlg.classList.contains('repWide')){
      e.preventDefault()
      return $('#repExpand').click()
    }
    if(e.defaultPrevented||e.target.closest('input,select,textarea,[role=slider],summary'))return
    if(e.ctrlKey||e.metaKey||e.altKey)return
    const target={arrowleft:'#repPrev',arrowright:'#repNext',home:'#repHead',end:'#repTail',
      f:'#repExpand',o:draft?(before?'#repAfter':'#repBefore'):null,
      ' ':e.target.closest('button')?null:'#repPlay'}[e.key.toLowerCase()]
    if(target){e.preventDefault();$(target).click()}
  }
  dlg.addEventListener('keydown',shortcuts)
  if(draft){
    loadTrial(draft)
    monitor.querySelector('.repStage').focus()
  }else{
    sync()
    show()
    if(!old || reserve.checked)src.focus()
    else dest.select()
  }
  if (direct && video && !known && !saved) prepare(true)
  if (!old && !indexed && !saved) suggestLine()
  settings.onkeydown = e => {
    if (e.isComposing || e.key !== 'Enter') return
    if(e.ctrlKey && locating && !stopped && !linked){
      e.preventDefault()
      queued=true
      note.textContent='首尾确认后将按当前输入生成预览'
      sync()
    } else if (e.ctrlKey && !working) {
      e.preventDefault()
      if (!linked) (draft ? go : test).click()
    } else if (e.target === src) {
      e.preventDefault()
      if (reserve.checked) test.click()
      else dest.select()
    }
  }

  const action = await prompt
  closed = true
  transport.stop()
  film.close()
  dlg.removeEventListener('keydown',shortcuts)
  wipeResize.disconnect()
  clearPair()
  if (working && !stopped) rpc('cancel').catch(fail)
  if (draft && action !== 'go' && action!=='artTrial') rpc('appearanceDismiss',trialHandle(draft)).catch(fail)
  if(action!=='go' && action!=='artTrial')markGesture(gesture,'cancelled')
  if (!currentTarget()) return
  if(action==='artTrial' && draft?.planeClip){
    const form=Object.fromEntries(keep.map(k=>[k,$('#'+k).value]))
    Object.assign(form,{autoStyle:style.checked,fitWord:fit.checked,track:track.checked,
      reserve:false,explicitScope,adjusted})
    const updated=await artDialog(draft.planeClip,null,draft)
    const next=updated || draft
    if(!currentTarget()){
      rpc('appearanceDismiss',trialHandle(next)).catch(fail)
      return scopeStopped()
    }
    delete next.proof
    delete next.acknowledge
    return replaceDialog({...candidate,form,gesture,original:src.value,origin:sourceKind,
      replacement:next.planeClip.text,previewTrial:next})
  }
  if (action === 'choose' && candidate.fromPick === tap.ticket && tapData()) {
    tap.pendingText={original:src.value,replacement:dest.value,reserve:reserve.checked,origin:sourceKind}
    mode = 'pick'
    tools()
    inspector()
    handles()
    return
  }
  if (action === 'linked' && linked) return tapEditLayer(linked)
  if (action === 'readRegion') {
    const {start,end} = config()
    const form = Object.fromEntries(keep.map(k => [k,$('#'+k).value]))
    Object.assign(form,{autoStyle:style.checked, fitWord:fit.checked, track:track.checked, reserve:reserve.checked, explicitScope, adjusted})
    const span = explicitScope ? [start,end-1] : null
    let row
    try { row = await readRegion(c,candidate.rect,t,candidate.quad,span) }
    catch (e) { fail(e) }
    if (!currentTarget()) return
    if (!row) return replaceDialog({...candidate,form,original:src.value,replacement:dest.value,origin:sourceKind})
    if (!explicitScope) Object.assign(form,{scope:'range',in:row.start,out:row.end-1})
    if (!old) form.autoStyle = true
    form.fitWord ||= row.projected
    return replaceDialog({...row,direct,fromPick:candidate.fromPick,origin:'识读此框',form,replacement:dest.value && dest.value !== old ? dest.value : row.text})
  }
  if (!action) {
    mode = 'select'
    tools()
    refresh()
    return
  }
  const {start,end:stopAt} = config()
  try {
    await chain
    if (!currentTarget()) throw Error('工程已改变，请重新点选')
    // Capture form values before busy() replaces this dialog.
    const apply = draft ? null : request(false)
    const response = draft ? await commitTrial(draft)
      : await busy('生成改字层', () => rpc(...apply))
    mode = 'select'
    accept(response, {seek:!(start <= t && t < stopAt)})
    markGesture(gesture,'committed')
  } catch (e) {
    tools()
    refresh()
    fail(e)
  }
}
