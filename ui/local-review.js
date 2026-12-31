// Reports and manual annotations are review aids. Only an explicit Apply
// submits a text edit or the separate, verified repair transaction.
const reviewPoints = new WeakMap()
const reviewTitles = {left:'左侧纹理',right:'右侧纹理',middle:'中间纹理',fade:'渐显残影',cut:'切镜边界',flash:'帧间突变',outside:'范围外笔画'}
function reviewContents(c, draft) {
  const parent=clip(c.parent),word=draft?.state.text??c.text
  const tab=(id,label)=>`<button class="small" data-view="${id}">${label}</button>`
  const pane=(id,label)=>`<figure id="${id}"><div class="reviewPicture">
    <canvas aria-label="${label}"></canvas><span class="reviewPin" hidden></span>
    <div class="reviewArea" hidden><i></i><i></i><i></i><i></i><button title="放大这个区域">${icon('scan')}<span>原片文字</span><span>放大查看</span>${icon('scale')}</button></div>
  </div><figcaption>${icon(id==='reviewA'?'film':'layers')}<span>${label}</span></figcaption></figure>`
  return `<div id="localReview">
    <section class="reviewBody">
      <div class="reviewMedia">
        ${toolMedia(parent)}${space}
        <button id="reviewOriginal" title="原片对照 · O">${icon('compare')}原片 <kbd>O</kbd></button>
        ${sep+toolButton('reviewExpand','focus','专注预览 · F')}
      </div>
      <div class="reviewNav">
        <b>${icon('scan')}局部对比</b>
        <div class="reviewViews" role="group" aria-label="对照内容">
          ${tab('source','原片')+tab('result','修改后')+tab('pair','分屏对比')+tab('erase','去字底图')}
        </div>${space}
        <select id="reviewCrop" aria-label="同步查看位置">
          <option value="frame">全画面</option><option value="detail">文字区域</option>
          <option value="stop" disabled>提示位置</option>
          ${c.plane?'<option value="left">左端</option><option value="right">右端</option>':''}
        </select>
        <span id="reviewSync" title="两幅画面保持相同时间和位置">${icon('link')}同步缩放</span>
        <div id="reviewLens">
          ${toolButton('reviewMinus','minus','缩小')}
          <button id="reviewZoom" title="重置缩放">100%</button>
          ${toolButton('reviewPlus','plus','放大')}
        </div>
      </div>
      <div class="reviewStage" tabindex="0" aria-label="对照画面">
        ${pane('reviewA','原片')+pane('reviewB','修改后')}
        <span id="reviewError" role="alert" hidden></span>
        <span id="reviewPinTip" role="status" hidden>单击画面标记位置，Esc 取消</span>
      </div>
      <div class="reviewTime">
        <div class="taskClock"><time></time><small>/</small><time>${tc(dur())}</time></div>
        <div class="taskPlay">
          ${toolButton('reviewStart','skipBack','图层首帧 · Home')+toolButton('reviewPrev','prev','上一帧 · ←')+
            toolButton('reviewPlay','play','逐帧播放 · 空格')+toolButton('reviewNext','next','下一帧 · →')+
            toolButton('reviewEnd','skipNext','图层末帧 · End')}
        </div>
        <div class="taskView"><span title="静音预览">${icon('mute')}</span>${sep}
        <select id="reviewRate" aria-label="逐帧回放速度" title="逐帧回放，解码较慢时会降速"><option value="1">1×</option><option value=".5">0.5×</option><option value=".25">0.25×</option></select>
        <button id="reviewFit" title="切换全画面与局部检查">适应</button>${toolButton('reviewDetail','scale','放大查看')}</div>
      </div>
    </section>
    <aside class="reviewNotes">
      <div class="taskSectionHead">${icon('scan')}<h3>复核画面</h3>${space}<small id="reviewCount"></small></div>
      <section id="reviewTrial" hidden>
        <div class="between"><b id="trialName"></b><small>尚未写入</small></div>
        <div id="trialRanges"></div>
        <div id="trialDetail" role="status"></div>
        <button id="trialReturn" class="alt" hidden></button>
      </section>
      <section class="reviewWords">
        <div class="between"><small>原片文字</small>
          <button id="reviewEdit" class="ico" title="${draft?'返回编辑草稿':'返回图层'}" aria-label="返回编辑">${icon('edit')}</button></div>
        <div class="cut" title="${esc(c.original||'未识别')}">${esc(c.original||'未识别')}</div>
        <small>替换为</small>
        <b class="cut" title="${esc(word||'擦除文字')}">${esc(word||'擦除文字')}</b>
      </section>
      <section class="reviewInfo">
        <div class="between"><span>${icon('clock')}生效范围</span><time>${tc(c.start,false)} <em>→</em> ${tc(end(c)-1,false)}</time></div>
        <div class="between reviewFamily"><span>图层字体</span><b class="cut">${esc(c.font||'默认')}</b></div>
      </section>
      <section id="reviewType" ${!word?'hidden':''}>
        <div class="reviewSample" aria-label="字样预览，未合成"></div><div class="between"><small>字样预览</small><small>仅文字</small></div>
      </section>
      <section id="reviewNavigator" hidden>
        <div class="between"><h3>查看位置</h3>${toolButton('reviewWide','pick','返回全画面','全画面','small')}</div>
        <div id="reviewMap"><canvas aria-label="检查位置"></canvas><i></i></div>
      </section>
      <section id="reviewHere">
        <div class="between"><b id="reviewHeadline">检查位置</b>
          <div class="row">${toolButton('reviewEarlier','back','上一处 · [')+toolButton('reviewLater','forward','下一处 · ]')}</div>
        </div>
        <button id="reviewAt" title="定位到当前核对项"><canvas></canvas><div><b></b><time></time></div>${space+icon('locate')}</button>
        <div id="reviewLocation" role="status"></div>
        <div id="reviewSteps"><button id="reviewStepBack" class="small">${icon('back')}上一帧</button><button class="small" id="reviewStepNext">下一帧${icon('forward')}</button></div>
        <div id="reviewMarker">
          <div class="between"><small id="reviewPointText">手动标记</small>
            <button class="small" id="reviewFlag">标记本帧</button></div>
          <div id="reviewPointForm" hidden>
            <input id="reviewPointName" maxlength="44" placeholder="标记名称" aria-label="标记名称">
            <textarea id="reviewPointNote" rows="2" maxlength="160" placeholder="记录需要核对的位置" aria-label="标记说明"></textarea>
            <div class="row"><button id="reviewPinCancel">取消</button>${space}<button id="reviewPinDelete">移除</button><button id="reviewPinSave" class="alt">保存标记</button></div>
          </div>
        </div>
        ${draft && canReviewFix(c)?`<div id="reviewFix">
          <div class="row">${toolButton('reviewAdjust','pick','调整修复区','调整修复区','alt')+
            toolButton('reviewPlate','film','换参考帧','换参考帧','alt')}</div>
          <div class="between" id="reviewFixSummary" hidden><small></small>
            <button id="reviewRestore" class="small">放弃试修</button></div>
          <small role="alert" id="reviewFixProblem" hidden></small>
        </div>`:''}
      </section>
      <section id="reviewReport">
        <div class="between"><h3>合成检查</h3><button class="small" id="reviewScan">重新检查</button></div>
        <small id="reviewStatus" role="status"></small><div id="reviewStops"></div>
        <div id="reviewOutside" hidden></div>
        <div id="reviewFlags"></div>
      </section>
      <section id="reviewRepair" hidden>
        <h3>校正旧字残影</h3>
        <label>清晰参考帧<input type="number" id="reviewReference" min="${c.start}" max="${end(c)-1}"></label>
        <label id="reviewFadeRow"><input type="checkbox" id="reviewFade"> 新字也跟随原片渐显</label>
        <small id="reviewBound"></small><button id="reviewTry" class="alt">预览修复</button>
      </section>
      ${draft?'':`<section class="reviewActions">
        <button data-end="loop" class="alt">连续核对与来源</button>
        <button data-end="adjust" class="alt">${c.plane?'四角与补底':'调整修复区'}</button>
        ${!c.plane && c.repair==='detail'?'<button data-end="plate" class="alt">补背景参考</button>':''}
      </section>`}
    </aside>
    <div id="reviewTape" class="taskTape">
      <div class="tapeHeader"><b>时间线</b>${sep}
        <div id="reviewEdges">${repairStops(c.start,end(c),T).map(q=>`<button class="small" data-at="${q.at}" title="${q.at} 帧">${q.label}</button>`).join('')}</div>
        ${space}<span id="reviewSequenceTime"></span>${sep}<span>${rateLabel()} fps</span></div>
      <div class="tapeNames"><div>${icon('text')}画面文字</div><div>${icon('film')}<b class="cut">${esc(asset(parent.asset)?.name||'画面')}</b></div></div>
      ${frameStripMarkup('reviewSeek','检查帧')}
    </div>
  </div>`
}

// Use the measured plane at this instant. Do not guess a corner when the
// parent has a dynamic crop or when the solver did not observe this frame.
function reviewEnd(c, t, side) {
  const src=clip(c.parent), q=motionIndex(c).hits.get(tmFrame(c,t))?.q
  if (!q || !src || src.camera || src.cue || src.inside) return
  const {w,h,scale}=geom(src)
  const ratio=keyAt(src,'scale',t)/scale, angle=keyAt(src,'angle',t)*Math.PI/180
  const points=(side==='left'?[q[0],q[3]]:[q[1],q[2]]).map(([x,y])=>{
    const u=(x-.5)*w*ratio, v=(y-.5)*h*ratio
    return [(keyAt(src,'x',t)+u*Math.cos(angle)-v*Math.sin(angle))/p.width,
      (keyAt(src,'y',t)+v*Math.cos(angle)+u*Math.sin(angle))/p.height]
  })
  const [a,b]=points
  const cx=(a[0]+b[0])/2, cy=(a[1]+b[1])/2
  const height=clamp(2.6*Math.hypot((a[0]-b[0])*p.width/p.height,a[1]-b[1]),.12,1)
  return [cx-height*.5,cy-height*.5,height,height]
}

async function localReview(c, initial=T, proposal=null) {
  stop()
  await chain
  if (!c || c.kind!=='patch' || job || current()?.id!==c.id || agentKey() || ldPreview() ||
      (proposal && !proposal.valid())) return
  const {id}=c, opened=beginDirect(), base=p.revision
  const draft=proposal?.draft, word=draft?.state.text??c.text
  const lo=0, hi=dur()-1, parent=clip(c.parent)
  const answer=modal('复核画面',reviewContents(c,draft),[
    ['',draft?'返回调整':'返回编辑'],['locate','定位到此帧','alt'],['apply',draft?'应用修改':'应用修复','primary'],
  ],true)
  toolWorkspace('reviewDialog',{
    title:'复核画面',back:draft?'返回文字草稿':'返回编辑',badge:draft?'草稿':'复核',
    right:'<span class="reviewMode">'+icon('review')+'审阅</span>',
    rail:toolButton('reviewStopsTool','review','合成检查')+toolButton('reviewFrameTool','layout','全画面')+sep+
      toolButton('reviewPointer','cursor','浏览与平移')+toolButton('reviewLocalTool','pick','放大查看')+
      toolButton('reviewWipeTool','compare','上下分屏')+toolButton('reviewInkTool','patch','去字底图')+sep+
      toolButton('reviewPinTool','pin','在画面上标记位置 · M')+space+toolButton('reviewSettings','tune',draft?'查看复核条件':'修复与来源'),
    help:'<p>原片仅隐去当前文字层。点选复核项查看实帧，O 对照原片，方向键逐帧，空格循环检查。</p>'+
      '<p>放大后拖动画面，两幅画面同步移动。M 标记位置。手动标记仅在当前工程修订内保留，不写入影片。</p>'+
      '<p>[ 和 ] 切换复核项，画面上按 Enter 选中确认框，空格勾选。Ctrl+Enter 应用，Esc 返回。</p>'+
      '<small>自动检查只用于定位。仅确认自己看过的提示。</small>',
  })
  const root=$('#localReview'),bar=$('#reviewSeek'),crop=$('#reviewCrop'),status=$('#reviewStatus')
  const figures=[$('#reviewA'),$('#reviewB')],scan=$('#reviewScan'),test=$('#reviewTry')
  const apply=dlg.querySelector('[data-end=apply]'),locate=dlg.querySelector('[data-end=locate]')
  const reference=$('#reviewReference'),fade=$('#reviewFade'),map=$('#reviewMap')
  const stage=$('.reviewStage'),notes=$('.reviewNotes'),focusItem=$('#reviewAt')
  const footer=$('#dialog footer')
  footer.insertAdjacentHTML('afterbegin',`<div id="reviewGate" hidden>
    <label><input type="checkbox" id="reviewAccept"><span>我已检查此处</span></label>
    <button class="small" id="reviewOutstanding"></button></div>`)
  const back=footer.querySelector('[data-end=""]'),fix=$('#reviewFix')
  const gate=$('#reviewGate'),acceptItem=$('#reviewAccept'),remaining=$('#reviewOutstanding')
  apply.setAttribute('aria-keyshortcuts','Control+Enter')
  stage.setAttribute('aria-keyshortcuts','ArrowLeft ArrowRight Home End O F M Enter')
  if(draft)acceptItem.title='在复核画面按 Enter 跳到此处'
  $('#reviewEarlier').setAttribute('aria-keyshortcuts','[')
  $('#reviewLater').setAttribute('aria-keyshortcuts',']')
  const flags=reviewFlags(id)
  if(!reviewPoints.has(flags))reviewPoints.set(flags,new Map())
  const points=reviewPoints.get(flags),checked=new Set()
  let t=clamp(initial,lo,hi),first=Math.max(0,c.start-2),last=Math.min(hi,end(c)+1),view='source',zoom=1
  let report,trial,pending,selected,closed=false,stopped=false,ready=false
  let ticket=0,drawing=false,playing=false,tick,center=[.5,.5],marking=false,annotating=false,placing
  let originalView='result'
  const live=()=>!closed && root.isConnected && sameDirect(opened) && (!proposal||proposal.valid())
  const text=(el,value)=>{el.textContent=value;el.hidden=!value}
  const ranges=a=>a.map(([l,r])=>qcRange(l,r)).join('、')
  const currentRange=()=>fade.checked && report.repair.fadeRange || report.repair.range
  const hasPoint=()=>selected?.rect && selected.start<=t && t<selected.end
  const full=()=>crop.value==='frame' && view!=='pair' && zoom===1
  const issue=()=>report?.stops.find(q=>q.t===t)
  const trialPanel=$('#reviewTrial'),trialReturn=$('#trialReturn')
  let origin,displayedTrial
  const neighbors=draft?null:reviewNeighbors(c,parent,()=>t,at=>go(at),opt=>process('neighbor',opt),
    async previous=>{
      if(pending || trial || !ready || !live())return
      pause()
      const at=t,op=await reviewFixSheet(c,t,'still',previous,report?.stops,live)
      if(live() && at===t)return op
    })
  const unchecked=()=>report?.stops.filter(q=>!checked.has(q)) || []
  const stopAt=()=>report?.stops.find(q=>q===selected) || issue()
  const film=frameStrip(bar,{
    live,select:t=>go(t),paused:()=>playing||drawing||!!pending,
    read:q=>active(parent,q)?sourceThumbnail(parent,q):previewBitmap('focusFrame',{id,base,t:q,before:true},1160),
  })
  film.setRange(lo,hi,id)
  const strip=bar.closest('.frameStrip')
  strip.querySelector('.frameBand').insertAdjacentHTML('beforebegin',`<div class="draftTrack"><span>
    ${icon('text')}<b class="cut">${esc(word||'擦除文字')}</b>${draft?'<small>草稿</small>':''}${space}<i></i></span></div>`)
  const span=strip.querySelector('.draftTrack span')
  span.style.left=(c.start/(hi+1))*100+'%'
  span.style.width=(c.len/(hi+1))*100+'%'
  span.classList.toggle('short',c.len/(hi+1)<.055)
  span.title=word+' · '+qcRange(c.start,end(c))
  const sample=$('.reviewSample')
  sample.textContent=word
  const families=[...new Set((proposal?.layout?.fonts||[]).map(run=>run.family).filter(Boolean))]
  if(families.length){
    $('.reviewFamily span').textContent='实际字体'
    $('.reviewFamily b').textContent=$('.reviewFamily b').title=families.join('、')
  }
  sample.style.fontFamily=[...(families.length?families:[c.font]).filter(Boolean).map(x=>JSON.stringify(x)),'sans-serif'].join(',')
  sample.style.fontWeight=c.bold?'700':'450'
  sample.title='仅供字样参考，实际效果以合成预览为准'
  crop.value='frame'
  locate.hidden=!!draft
  function pins(){
    const items=new Map([...flags].map(([t,s])=>[t,{t,label:points.get(t)?.name||[...s].join('、')}]))
    for(const s of report?.stops||[])items.set(s.t,{t:s.t,label:reviewTitles[s.kind]||'检查画面'})
    film.setMarks([...items.values()])
  }
  function selectedText(){
    const q=hasPoint()?selected:issue()
    if(trial?.neighbor)return trial.observation?.removed?'正在预览移除邻帧补底':'正在预览邻帧补底，请检查细节'
    if(trial)return '正在试修，核对后才会写入工程'
    if(!active(c,t))return '图层范围外 · 保留原画面'
    if(scopeReason(c,t)==='gap')return '此帧无跟踪结果，保留原片'
    return points.get(t)?.note||q?.reason||(report?'未发现重点提示，可核对相邻帧。':'正在读取画面…')
  }
  function gateState(){
    const todo=unchecked(),q=issue()
    const reviewing=!!(draft && report?.stops.length)
    gate.hidden=!reviewing
    footer.classList.toggle('needsReview',reviewing)
    acceptItem.checked=!!q && checked.has(q)
    acceptItem.disabled=!q||playing||!!pending||!ready||!live()||annotating
    gate.querySelector('span').textContent=q?'我已检查'+(reviewTitles[q.kind]||'此处'):'已检查 '+checked.size+' / '+(report?.stops.length||0)+' 处'
    remaining.hidden=!todo.length
    remaining.textContent=todo[0]===q?'余 '+todo.length+' 处':'待查 '+todo.length+' 处 →'
    remaining.disabled=!!pending
    const activeTask=trial||draft
    apply.hidden=!activeTask
    apply.disabled=!activeTask || !live() || !ready || !!pending || playing || marking || annotating ||
      (draft?((!proposal.changed && !draft.repair) || !report?.draft || (draft.repair && !report.repairDraft) ||
        !!todo.length || !active(c,t) || !!scopeReason(c,t)):
        !['pair','result'].includes(view) || !trial?.ranges.some(([a,b])=>a<=t && t<b))
    apply.title=draft && !proposal.changed && !draft.repair?'未修改文字':(!active(c,t)?'先回到文字生效范围':
      todo.length && draft?'先查看待复核的位置':activeTask?'应用 · Ctrl+Enter':'')
    const label=draft && report?.stops.length?todo.length?'待复核':report.unseen?.length?'部分核对':'已核对':trial?'待应用':draft?'草稿':'复核'
    $('#taskBadge').textContent=label
    $('#taskBadge').classList.toggle('reviewWarn',label==='待复核')
    span.querySelector('i').innerHTML=!report?.stops.length?'':icon(draft && !todo.length?'check':'caution')
    span.classList.toggle('approved',!!draft && !todo.length)
  }
  function showTrial(){
    if(displayedTrial!==trial){
      displayedTrial=trial
      trialPanel.hidden=!trial
      locate.hidden=!!draft || !!trial
      if(trial){
        root.dataset.trial=trial.neighbor?'neighbors':'ink'
        $('#trialName').textContent=trial.neighbor?(trial.observation?.removed?'移除邻帧补底':'邻帧补底'):'校正旧字残影'
        $('#trialRanges').textContent='实际影响　'+ranges(trial.ranges)
        for(const [a,b] of trial.ranges){
          const band=document.createElement('i')
          band.className='trialBand'
          band.style.left=a*100/(hi+1)+'%'
          band.style.width=(b-a)*100/(hi+1)+'%'
          band.title='试修 · '+qcRange(a,b)
          span.parentElement.append(band)
        }
        notes.scrollTop=0
        stage.focus({preventScroll:true})
      }else{
        delete root.dataset.trial
        for(const el of strip.querySelectorAll('.trialBand'))el.remove()
      }
    }
    if(!trial)return
    const inside=trial.ranges.some(([a,b])=>a<=t&&t<b)
    trialReturn.hidden=inside
    trialReturn.disabled=!!pending
    const compared=['pair','result'].includes(view)
    const message=!inside?'第 '+t+' 帧在范围外，保持原画。':
      !compared?'切到分屏或修改后，再核对效果。':
      trial.neighbor&&!trial.observation?.removed?'请逐帧检查模糊和遮挡。':'逐帧检查纹理、遮挡和轮廓。'
    const detail=$('#trialDetail')
    if(detail.textContent!==message)detail.textContent=message
    detail.classList.toggle('warning',!inside||!compared)
    if(!inside){
      const nearest=trial.ranges.map(([a,b])=>clamp(t,a,b-1)).sort((a,b)=>Math.abs(a-t)-Math.abs(b-t))[0]
      trialReturn.textContent='回到第 '+nearest+' 帧'
      trialReturn.onclick=()=>{
        stage.focus({preventScroll:true})
        go(nearest)
      }
      apply.title='回到试修范围后可应用'
    }
  }
  function controls(){
    gateState()
    showTrial()
    neighbors?.sync(pending,trial)
    if(neighbors){
      apply.textContent=trial?.observation?.removed?'移除补底':'应用修复'
      $('#reviewRepair').hidden=!!trial?.neighbor || !report?.repair
    }
    locate.disabled=!!pending || !!trial || annotating || !ready
    if(fix){
      const op=draft.repair
      $('#reviewAdjust').disabled=$('#reviewPlate').disabled=!!pending || playing || marking || annotating || !ready || !!scopeReason(c,t)
      $('#reviewRestore').disabled=!!pending
      $('#reviewFixSummary').hidden=!op
      if(op)$('#reviewFixSummary small').textContent=(op.op==='region'?'修复区':'参考帧 '+op.t)+' · '+qcRange(c.start,end(c))
      back.textContent=op?(pending?'停止检查':'放弃试修'):'返回调整'
      $('#reviewEdit').title=op?'放弃试修':'返回文字草稿'
      $('#reviewEdit').setAttribute('aria-label',$('#reviewEdit').title)
      apply.textContent=op?'一起应用':'应用修改'
    }
    for(const b of root.querySelectorAll('[data-end]'))b.disabled=!!pending || !!trial || annotating ||
      (['adjust','plate'].includes(b.dataset.end) && !!scopeReason(c,t))
    for(const b of root.querySelectorAll('[data-view]'))b.setAttribute('aria-pressed',String(b.dataset.view===view))
    for(const b of root.querySelectorAll('[data-at]'))b.setAttribute('aria-pressed',String(+b.dataset.at===t))
    dlg.classList.toggle('reviewFull',full())
    dlg.classList.toggle('reviewPair',view==='pair')
    dlg.classList.toggle('reviewDraft',!!draft)
    dlg.classList.toggle('reviewMarking',marking)
    $('.reviewTime time').textContent=tc(t)
    $('#reviewSequenceTime').textContent='第 '+t+' 帧'
    film.pointAt(t)
    $('#reviewPrev').disabled=$('#reviewStepBack').disabled=t<=lo
    $('#reviewNext').disabled=$('#reviewStepNext').disabled=t>=hi
    const play=$('#reviewPlay')
    if (play.dataset.playing!==String(playing)) {
      play.dataset.playing=String(playing)
      play.innerHTML=icon(playing?'pause':'play')
      play.setAttribute('aria-label',playing?'暂停':'逐帧播放')
      play.setAttribute('aria-pressed',String(playing))
    }
    $('#reviewSync').hidden=view!=='pair'
    $('#reviewZoom').textContent=Math.round(zoom*100)+'%'
    $('#reviewMinus').disabled=zoom<=1
    $('#reviewPlus').disabled=zoom>=4
    $('#reviewOriginal').setAttribute('aria-pressed',String(view==='source'))
    $('#reviewFrameTool').setAttribute('aria-pressed',String(full()))
    $('#reviewLocalTool').setAttribute('aria-pressed',String(!full()))
    $('#reviewInkTool').setAttribute('aria-pressed',String(view==='erase'))
    $('#reviewWipeTool').setAttribute('aria-pressed',String(view==='pair'))
    $('#reviewPinTool').setAttribute('aria-pressed',String(marking||annotating))
    $('#reviewPinTip').hidden=!marking
    $('#reviewFlag').setAttribute('aria-pressed',String(!!flags.get(t)?.has('需调整')))
    $('#reviewFlag').textContent=points.has(t)?'编辑标记':flags.get(t)?.has('需调整')?'取消标记':'标记本帧'
    $('#reviewFlag').disabled=$('#reviewPinTool').disabled=!!trial||!ready||playing
    $('#reviewDetail').disabled=!ready
    $('#reviewFit').textContent=full()?'适应':'全画面'
    $('#reviewDetail').title=full()?'放大查看':'返回全画面'
    const q=stopAt()||selected,index=report?.stops.indexOf(q)??-1
    const count=report?.stops.length || 0
    const where=points.get(t)
    $('#reviewEarlier').disabled=$('#reviewLater').disabled=!count || !!pending
    $('#reviewCount').textContent=trial?'试修预览':count?(index<0?count+' 处':(index+1)+' / '+count):report?'已检查':'检查中'
    const headline=$('#reviewHeadline'),title=where?.name || (hasPoint()||issue()?reviewTitles[q?.kind]||'检查画面':'当前位置')
    const marker=where?'<span data-number>1</span>':issue()?icon('caution'):''
    headline.classList.toggle('hasTarget',!!q && !where)
    headline.innerHTML=`<span class="reviewMainName">检查位置</span>
      <span class="reviewFocusName">${marker}<span class="cut" title="${esc(title)}">${esc(title)}</span></span>`
    notes.querySelector('.taskSectionHead h3').textContent=!full()?'局部复核':draft?'替换画面文字':'复核画面'
    $('#reviewPointText').textContent=where?'手动标记 · '+tc(t,false):'手动标记'
    $('#reviewAt b').textContent=reviewTitles[q?.kind]||'当前画面'
    $('#reviewAt time').textContent=tc(q?.t??t,false)
    focusItem.disabled=!q
    text($('#reviewLocation'),selectedText())
    scan.disabled=!!trial || stopped
    scan.textContent=pending?(stopped?'正在停止':'停止'):report?'重新检查':'检查'
    reference.disabled=fade.disabled=!!pending || !!trial
    test.disabled=!!pending || !!trial?.neighbor || (!trial && (!reference.value || !reference.validity.valid))
    test.textContent=trial?'放弃预览':'预览修复'
    if(report?.repair)$('#reviewBound').textContent=trial?'本次影响 '+ranges(trial.ranges):
      qcRange(...currentRange())+(fade.checked?' · 去字并写入新字不透明度关键帧':' · 只修底图，保留新字显现方式')
  }
  function flagsList(){
    $('#reviewFlags').innerHTML=[...flags.keys()].sort((a,b)=>a-b).map(f=>
      `<button class="small alt" data-at="${f}">${f} · ${esc(points.get(f)?.name||[...flags.get(f)].join('、'))}</button>`).join('')
    pins()
  }
  function list(){
    status.textContent='已查 '+report.checked+' / '+report.total+' 帧'+
      (report.unseen?.length?' · 未查 '+ranges(report.unseen):'')+
      (report.stops.length?' · 仅供定位':' · 无重点提示，仍可查看首尾')
    const row=(q,i,outside=false)=>`<button class="reviewStop" data-at="${q.t}" data-stop="${i}" data-outside="${outside}">
      <b>${reviewTitles[q.kind]||'检查画面'}</b><time>${tc(q.t,false)}</time>
      <span>${esc(q.reason)}</span></button>`
    $('#reviewStops').innerHTML=report.stops.map((q,i)=>row(q,i)).join('')
    const extra=$('#reviewOutside')
    extra.hidden=!report.outside.length
    extra.innerHTML=report.outside.map((q,i)=>row(q,i,true)).join('')+
      '<div class="row"><button id="reviewKeep" class="small alt">回到范围内</button>'+
        (draft?'':'<button class="small" data-end="range">调整范围</button>')+'</div>'
    $('#reviewKeep').onclick=()=>{extra.hidden=true;selected=null;go(c.start)}
    const repair=report.repair
    $('#reviewRepair').hidden=!repair || !!draft
    if(repair && !draft){
      reference.value=repair.reference
      fade.checked=false
      $('#reviewFadeRow').hidden=!repair.canMatchFade
    }
    pins()
  }
  function choose(q,detail=false,focus=true){
    selected=q||null
    first=Math.max(lo,(q?.start??c.start)-2)
    last=Math.min(hi,(q?.end??end(c))+1)
    if(detail){view='pair';crop.value=q?.rect?'stop':'detail'}
    else if(crop.value==='stop' && !q?.rect)crop.value='frame'
    center=[.5,.5]
    zoom=1
    go(q?.t??t)
    if(focus){notes.scrollTop=0;stage.focus({preventScroll:true})}
  }
  function cycle(dir){
    const arr=report?.stops
    if(!arr?.length)return
    const index=arr.indexOf(stopAt())
    choose(arr[index<0?0:(index+dir+arr.length)%arr.length],view==='pair')
  }
  // Store marker coordinates relative to real image pixels. A crop is the
  // same for both pictures; reflowing a pane cannot move the observation.
  let rendered
  const observer=new ResizeObserver(()=>{if(ready && rendered)present()})
  observer.observe(stage)
  function windowFor(image,rect){
    let [x,y,w,h]=rect||[0,0,1,1]
    if(rect){
      const pad=1.35
      x-=w*(pad-1)/2
      y-=h*.48
      w*=pad
      h*=1.96
      const aim=stage.clientWidth/Math.max(1,(stage.clientHeight-(view==='pair'?7:0))/(view==='pair'?2:1))*image.height/image.width
      if(w/h<aim){const iw=Math.min(1,h*aim);x-=(iw-w)/2;w=iw}
      else {const ih=Math.min(1,w/aim);y-=(ih-h)/2;h=ih}
    }
    const dw=Math.min(1,w)/zoom,dh=Math.min(1,h)/zoom
    x=clamp(x+w*center[0]-dw/2,0,1-dw)
    y=clamp(y+h*center[1]-dh/2,0,1-dh)
    return [Math.round(x*image.width),Math.round(y*image.height),
      Math.max(1,Math.round(dw*image.width)),Math.max(1,Math.round(dh*image.height))]
  }
  function marker(figure,image,region){
    const [x,y,w,h]=region,pin=figure.querySelector('.reviewPin')
    const point=placing||points.get(t)
    pin.hidden=!point || point.detail!==(crop.value==='detail')
    if(pin.hidden)return
    const u=(point.x*image.width-x)/w,v=(point.y*image.height-y)/h
    pin.hidden=u<0 || u>1 || v<0 || v>1
    Object.assign(pin.style,{left:u*100+'%',top:v*100+'%'})
    pin.title=point.name||'标记位置'
  }
  function paint(figure,image,rect,label){
    const canvas=figure.querySelector('canvas'),box=figure.querySelector('.reviewPicture')
    const region=windowFor(image,rect),[x,y,w,h]=region
    const fit=Math.min(figure.clientWidth/w,figure.clientHeight/h)
    box.style.width=Math.max(1,w*fit)+'px'
    box.style.height=Math.max(1,h*fit)+'px'
    canvas.width=w
    canvas.height=h
    canvas.getContext('2d').drawImage(image,x,y,w,h,0,0,w,h)
    canvas.dataset.frame=t
    figure.querySelector('figcaption span').textContent=label
    const area=figure.querySelector('.reviewArea'),q=hasPoint()?selected:issue()
    area.hidden=marking||playing||!full()||!q?.rect||q.t!==t||!active(c,t)||!!scopeReason(c,t)
    if(!area.hidden){
      area.querySelector('button span').textContent=label==='原片'?'原片文字':label
      const [l,b,r,d]=q.rect
      Object.assign(area.style,{left:l*100+'%',top:b*100+'%',width:r*100+'%',height:d*100+'%'})
      area.classList.toggle('below',b*h*fit<47)
      area.classList.toggle('alignRight',l>.6)
    }
    marker(figure,image,region)
  }
  function present(){
    if(!rendered || !live() || rendered.ticket!==ticket)return
    const {images,rect,useTrial}=rendered
    const im=images[0]||images[1]
    figures[0].hidden=!images[0]
    figures[1].hidden=!images[1]
    if(images[0])paint(figures[0],images[0],rect,useTrial?'修复前':'原片')
    if(images[1])paint(figures[1],images[1],rect,view==='erase'?'去字底图':trial?'修复预览':'修改后')
    $('#reviewNavigator').hidden=full() || crop.value==='detail'
    if(!$('#reviewNavigator').hidden){
      const canvas=map.querySelector('canvas')
      canvas.width=480
      canvas.height=Math.round(480*im.height/im.width)
      canvas.getContext('2d').drawImage(im,0,0,canvas.width,canvas.height)
      const [x,y,w,h]=windowFor(im,rect)
      Object.assign(map.querySelector('i').style,{left:100*x/im.width+'%',top:100*y/im.height+'%',
        width:100*w/im.width+'%',height:100*h/im.height+'%'})
    }
    const sample=focusItem.querySelector('canvas'),q=stopAt()||selected
    if(!q||q.t===t){
      sample.width=160
      sample.height=90
      sample.getContext('2d').drawImage(im,0,0,160,90)
      sample.dataset.frame=t
    }
    sample.hidden=+sample.dataset.frame!==(q?.t??t)
  }
  function free(){
    rendered?.images.forEach(im=>im?.close())
    rendered=null
  }
  async function draw(){
    if(drawing)return
    drawing=true
    let seq
    do{
      seq=ticket
      const start=performance.now(),at=t,pair=view==='pair'
      const mode=crop.value,detail=mode==='detail'
      const useTrial=trial && view!=='source'
      const bound=!playing && (mode!=='frame'||zoom>1)?1920:1160
      const params={id,base,t:at,detail,bound,...(draft?{draft}:{})}
      const source=()=>previewBitmap('focusFrame',{...params,before:!useTrial},bound)
      const after=()=>previewBitmap(useTrial?'appearanceFrame':'focusFrame',{
        ...params,...(useTrial?trialHandle(trial):{}),erase:view==='erase',
      },bound)
      const images=[]
      try{
        const rect=['left','right'].includes(mode)?reviewEnd(c,at,mode):mode==='stop'?selected?.rect:null
        if(!rect && !['detail','frame'].includes(mode))throw Error('这一帧没有可核实的位置，请查看全画面')
        if(pair || view==='source')images[0]=await source()
        if(!live() || seq!==ticket)continue
        if(view!=='source')images[1]=await after()
        if(!live() || seq!==ticket)continue
        free()
        rendered={images,rect,useTrial,ticket:seq}
        present()
        root.dataset.frame=at
        root.dataset.view=view
        root.dataset.test=trial?'preview':draft?'draft':'current'
        root.dataset.position=mode
        ready=true
        const delay=1000/hz()/+$('#reviewRate').value
        if(playing)tick=setTimeout(()=>go(t<first||t>=last?first:t+1,true),Math.max(0,delay+start-performance.now()))
      }catch(e){
        if(seq!==ticket || !live())continue
        playing=false
        $('#reviewNavigator').hidden=true
        for(const panel of figures)panel.hidden=true
        text($('#reviewError'),e.message)
      }finally{
        if(rendered?.images!==images)images.forEach(im=>im?.close())
      }
    }while(live() && seq!==ticket)
    drawing=false
    if(!closed){
      root.removeAttribute('aria-busy')
      controls()
    }
  }
  function pause(){
    clearTimeout(tick)
    playing=false
  }
  function go(frame,run=false){
    if(closed)return
    if(!run)pause()
    if(!live()){
      text($('#reviewError'),'工程已变化，请返回重新复核')
      return gateState()
    }
    if(marking||annotating)endMark()
    t=clamp(frame,lo,hi)
    const point=issue()
    if(point && !trial)selected=point
    crop.querySelector('[value=stop]').disabled=!hasPoint()
    if(crop.value==='stop' && !hasPoint())crop.value=view==='pair'?'detail':'frame'
    ready=false
    ++ticket
    delete root.dataset.frame
    root.setAttribute('aria-busy','true')
    text($('#reviewError'),'')
    controls()
    draw()
  }
  function toggle(){
    if(playing){pause();controls();return}
    if(marking||annotating||pending)return
    playing=true
    go(t<first||t>last?first:t,true)
  }
  function dismiss(){
    const old=trial
    trial=null
    return rpc('appearanceDismiss',trialHandle(old)).catch(fail)
  }
  async function process(correct,config=null){
    const nearby=correct==='neighbor'
    if(pending){
      stopped=true
      controls()
      return rpc('cancel').catch(fail)
    }
    if((draft && correct) || !live())return
    pause()
    if(trial){
      const wasNearby=trial.neighbor
      const cleanup=dismiss()
      if(report)list()
      if(origin){
        ;({first,last,view,originalView,selected,center,zoom}=origin)
        crop.value=origin.crop
      }
      go(origin?.frame??t)
      origin=null
      const button=wasNearby?$('#nearTest'):test
      if(!button.hidden)reveal(button)
      else reveal($('#reviewNeighbors summary'))
      return cleanup
    }
    const label=nearby?(config.remove?'预览移除邻帧补底':'试算邻帧补底'):correct?'试修旧字':'检查合成'
    const range=nearby?config.range:correct && currentRange()
    const requested=t
    if(correct)origin={frame:t,first,last,view,originalView,selected,crop:crop.value,center:[...center],zoom}
    const task=nearby?()=>rpc('revealPreview',{id,base,t:requested,...config}):
      correct ? ()=>rpc('inkPreview',{id,base,range,t:range[0],reference:reference.valueAsNumber,matchFade:fade.checked}) :
      ()=>rpc('inspectResult',{id,base,range:[c.start,end(c)],...(draft?{draft}:{})})
    status.textContent=label+'…'
    stopped=false
    pending=backgroundTask(label,task,false,'',root)
    controls()
    try{
      const result=await pending
      if(stopped || !live()){
        if(correct)await rpc('appearanceDismiss',trialHandle(result))
        if(!closed)status.textContent=stopped?'已停止，工程未变':'工程已改变，请重新进入检查'
        return
      }
      if(correct){
        if(nearby && config.still!=null && (result.observation?.still!==config.still ||
          !Number.isSafeInteger(result.observation.stillPixels))){
          await rpc('appearanceDismiss',trialHandle(result))
          throw Error('无法核实无字帧的取样，已放弃本次预览。')
        }
        trial=nearby?{...result,neighbor:true}:result
        view=originalView='pair'
        const stop=nearby && report?.stops.find(q=>q.t===requested && q.rect)
        if(stop)selected=stop
        crop.value=stop?'stop':'detail'
        center=[.5,.5]
        zoom=1
        first=Math.max(lo,range[0]-2)
        last=Math.min(hi,range[1]+2)
        status.textContent='正在预览，尚未写入工程'
        if(nearby){
          const inside=result.ranges.some(([a,b])=>a<=requested && requested<b)
          go(inside?requested:(result.ranges[0]?.[0]??range[0]))
        }else go(report.stops.find(s=>s.kind==='fade' && s.t>=range[0] && s.t<range[1])?.t ?? range[0])
      }else{
        if(draft && result.draft!==true)throw Error('未能核对当前草稿，请返回重试')
        if(draft?.repair && result.repairDraft!==true)throw Error('未能确认试修结果，可以放弃试修或重新检查')
        if(fix)text($('#reviewFixProblem'),'')
        report=result
        checked.clear()
        selected=issue()
        list()
        if(crop.value==='stop')go(t)
        else if(ready)present()
      }
    }catch(e){
      if(!closed){
        status.textContent=stopped?'已停止，工程未变':e.message
        if(fix && draft.repair)text($('#reviewFixProblem'),status.textContent)
        if(nearby)neighbors.error(status.textContent)
      }
    }finally{
      stopped=false
      pending=null
      if(!closed)controls()
    }
  }
  const form=$('#reviewPointForm')
  function endMark(){
    const editing=form.contains(document.activeElement)
    marking=annotating=false
    placing=null
    form.hidden=true
    stage.classList.remove('annotating')
    if(editing)stage.focus({preventScroll:true})
    controls()
    if(ready)present()
  }
  function editPin(position){
    marking=false
    annotating=true
    placing={...position,detail:position.detail??(crop.value==='detail')}
    $('#reviewPointName').value=position.name||''
    $('#reviewPointNote').value=position.note||''
    $('#reviewPinDelete').hidden=!points.has(t)
    form.hidden=false
    controls()
    present()
    $('#reviewPointName').focus()
  }
  function flag(on){
    const items=flags.get(t)||new Set()
    if(on)items.add('需调整')
    else items.delete('需调整')
    if(items.size)flags.set(t,items)
    else flags.delete(t)
    flagsList()
    controls()
  }
  $('#reviewPinSave').onclick=()=>{
    if(!annotating || !placing || !live())return
    points.set(t,{...placing,name:$('#reviewPointName').value.trim()||'标记 '+tc(t,false),
      note:$('#reviewPointNote').value.trim()})
    checked.delete(issue())
    flag(true)
    endMark()
    stage.focus({preventScroll:true})
    notes.scrollTop=0
  }
  $('#reviewPinDelete').onclick=()=>{
    points.delete(t)
    flag(false)
    endMark()
  }
  $('#reviewPinCancel').onclick=endMark
  $('#reviewFlag').onclick=()=>{
    if(points.has(t))return editPin(points.get(t))
    flag(!flags.get(t)?.has('需调整'))
  }
  $('#reviewPinTool').onclick=()=>{
    if(marking || annotating)return endMark()
    pause()
    marking=true
    controls()
    present()
    stage.focus({preventScroll:true})
  }
  function magnify(){
    if(ready){
      const q=issue()||(hasPoint()?selected:null)
      if(q)return choose(q,true)
      view='pair'
      crop.value='detail'
      reset()
    }
  }
  function reset(){
    zoom=1
    center=[.5,.5]
    go(t)
  }
  function wide(){
    crop.value='frame'
    view=view==='pair'?'source':view
    reset()
  }
  function split(){
    if(view==='pair')wide()
    else magnify()
  }
  function original(){
    if(view==='source')view=originalView
    else {originalView=view;view='source'}
    go(t)
  }
  function focus(on){
    dlg.classList.toggle('reviewFocus',on)
    $('#reviewExpand').setAttribute('aria-pressed',String(on))
    $('#reviewExpand').title=on?'返回复核 · Esc':'专注预览 · F'
    stage.focus({preventScroll:true})
  }
  function enlarge(k){
    if(!ready || !rendered)return
    pause()
    zoom=clamp(Math.round(k*100)/100,1,4)
    if(zoom===1)center=[.5,.5]
    controls()
    present()
  }
  function reveal(el){
    focus(false)
    el.scrollIntoView({block:'nearest'})
    el.focus({preventScroll:true})
  }
  function setView(v){
    view=v
    if(v!=='source')originalView=v
    if(v==='pair' && crop.value==='frame'){
      if(ready)return magnify()
      crop.value=hasPoint()?'stop':'detail'
      return reset()
    }
    go(t)
  }
  for(const figure of figures){
    const picture=figure.querySelector('.reviewPicture')
    figure.querySelector('.reviewArea button').onclick=magnify
    picture.onpointerdown=e=>{
      if(e.button || !ready || !rendered || e.target.closest('button'))return
      const rect=picture.getBoundingClientRect(),im=rendered.images[0]||rendered.images[1]
      const [x,y,w,h]=windowFor(im,rendered.rect)
      if(marking){
        e.preventDefault()
        return editPin({x:(x+(e.clientX-rect.left)/rect.width*w)/im.width,
          y:(y+(e.clientY-rect.top)/rect.height*h)/im.height})
      }
      if(full()||annotating)return
      e.preventDefault()
      pause()
      controls()
      const origin=center,seq=ticket
      drag(e,m=>{
        if(seq!==ticket || !ready || !live())return
        center=[clamp(origin[0]+(e.clientX-m.clientX)/rect.width/zoom,-1,2),
          clamp(origin[1]+(e.clientY-m.clientY)/rect.height/zoom,-1,2)]
        present()
      })
    }
    picture.ondblclick=e=>{if(!annotating&&!marking&&!e.target.closest('button'))full()?magnify():wide()}
  }
  stage.onwheel=e=>{
    if(e.ctrlKey || !ready || marking || annotating)return
    e.preventDefault()
    enlarge(zoom*(e.deltaY<0?1.12:1/1.12))
  }
  root.onclick=e=>{
    const b=e.target.closest('button')
    if(!b)return
    if(b.dataset.view)return setView(b.dataset.view)
    if(b.dataset.at!=null){
      const index=+b.dataset.stop
      if(b.hasAttribute('data-stop')){
        const q=report[b.dataset.outside==='true'?'outside':'stops'][index]
        choose(q,view==='pair' && !!q.rect)
      }else go(+b.dataset.at)
    }
  }
  scan.onclick=()=>process(false)
  test.onclick=()=>process(true)
  reference.oninput=fade.oninput=controls
  crop.onchange=reset
  $('#reviewMinus').onclick=()=>enlarge(zoom/1.22)
  $('#reviewPlus').onclick=()=>enlarge(zoom*1.22)
  $('#reviewZoom').onclick=()=>enlarge(1)
  $('#reviewPrev').onclick=$('#reviewStepBack').onclick=()=>go(t-1)
  $('#reviewNext').onclick=$('#reviewStepNext').onclick=()=>go(t+1)
  $('#reviewStart').onclick=()=>go(c.start)
  $('#reviewEnd').onclick=()=>go(end(c)-1)
  $('#reviewPlay').onclick=toggle
  $('#reviewOriginal').onclick=original
  $('#reviewExpand').onclick=()=>focus(!dlg.classList.contains('reviewFocus'))
  $('#reviewEarlier').onclick=()=>cycle(-1)
  $('#reviewLater').onclick=()=>cycle(1)
  $('#reviewFrameTool').onclick=$('#reviewWide').onclick=wide
  $('#reviewDetail').onclick=$('#reviewFit').onclick=()=>full()?magnify():wide()
  $('#reviewPointer').onclick=()=>{endMark();stage.focus()}
  $('#reviewLocalTool').onclick=$('#reviewWipeTool').onclick=split
  $('#reviewInkTool').onclick=()=>setView('erase')
  $('#reviewStopsTool').onclick=()=>reveal($('#reviewStops button')||scan)
  $('#reviewSettings').onclick=()=>reveal(trial?(trial.neighbor?$('#nearTest'):test):draft?($('#reviewStops button')||scan):
    neighbors && !$('#reviewNeighbors').hidden?$('#reviewNeighbors summary'):
    $('#reviewRepair').hidden?$('.reviewActions button'):reference)
  function retryWith(op){
    if(!live() || pending)return
    const point=issue() || selected
    if(op)draft.repair=op
    else delete draft.repair
    // A changed repair affects the static layer, not only the marked frame.
    // Invalidate every previous approval and wait for a matching report.
    checked.clear()
    report=null
    selected=point
    $('#reviewStops').replaceChildren()
    $('#reviewOutside').hidden=true
    text($('#reviewFixProblem'),'')
    pins()
    view='pair'
    crop.value=hasPoint()?'stop':'detail'
    notes.scrollTop=0
    stage.focus({preventScroll:true})
    go(t)
    process(false)
  }
  const discard=e=>{
    if(!draft?.repair && !trial)return
    e.preventDefault()
    e.stopImmediatePropagation()
    if(pending){if(!stopped)process(false);return}
    if(trial)return process(false)
    retryWith(null)
  }
  // Native cancel events can be fired while the focused button is being
  // replaced. Esc first leaves a trial, just like the on-screen control.
  dlg.addEventListener('cancel',discard,true)
  if(fix){
    const change=async kind=>{
      if(!live()||pending||!ready||scopeReason(c,t))return
      pause()
      const at=t
      const op=await reviewFixSheet(c,at,kind,draft.repair,report?.stops,live)
      if(live()&&at===t&&op)retryWith(op)
    }
    $('#reviewAdjust').onclick=()=>change('region').catch(fail)
    $('#reviewPlate').onclick=()=>change('plate').catch(fail)
    $('#reviewRestore').onclick=()=>retryWith(null)
    back.onclick=discard
  }
  $('#reviewEdit').onclick=e=>draft?.repair?discard(e):closeModal()
  focusItem.onclick=()=>choose(stopAt()||selected,view==='pair')
  remaining.onclick=()=>choose(unchecked()[0],view==='pair')
  acceptItem.onchange=()=>{
    const q=issue()
    if(!ready||!q||!live()||playing||pending)return gateState()
    if(acceptItem.checked)checked.add(q)
    else checked.delete(q)
    gateState()
    const row=$('#reviewStops [data-at="'+q.t+'"]')
    row?.classList.toggle('accepted',acceptItem.checked)
  }
  const shortcuts=e=>{
    if(e.isComposing||e.defaultPrevented||$('#taskHelp').matches(':popover-open'))return
    if(e.key==='Escape' && (marking || annotating || dlg.classList.contains('reviewFocus'))){
      e.preventDefault()
      if(marking||annotating)endMark()
      else focus(false)
      return
    }
    if(e.key==='Escape' && trial){
      e.preventDefault()
      if(!pending && !e.repeat)discard(e)
      return
    }
    if((e.ctrlKey || e.metaKey) && e.key==='Enter'){
      e.preventDefault()
      if(!e.repeat && !annotating && !marking && !apply.hidden && !apply.disabled && live())apply.click()
      return
    }
    if(e.key==='Enter' && e.target===stage && !gate.hidden && !acceptItem.disabled &&
        !marking && !annotating && !dlg.classList.contains('reviewFocus')){
      e.preventDefault()
      acceptItem.focus({preventScroll:true})
      return
    }
    if((e.target!==acceptItem && e.target.closest('input,select,textarea,[contenteditable]'))||e.altKey||e.ctrlKey||e.metaKey)return
    const key=e.key.toLowerCase()
    if(key===' ' && e.target===acceptItem)return
    if((key==='[' || key===']') && !annotating && !marking){
      e.preventDefault()
      if(!e.repeat)$(key==='['?'#reviewEarlier':'#reviewLater').click()
      return
    }
    if(marking && key==='enter' && e.target===stage){
      const im=rendered?.images[0]||rendered?.images[1]
      if(!im)return
      const [x,y,w,h]=windowFor(im,rendered.rect)
      e.preventDefault()
      return editPin({x:(x+w/2)/im.width,y:(y+h/2)/im.height})
    }
    const target={arrowleft:'#reviewPrev',arrowright:'#reviewNext',home:'#reviewStart',end:'#reviewEnd',
      f:'#reviewExpand',o:'#reviewOriginal',m:'#reviewPinTool',' ':e.target.closest('button')?null:'#reviewPlay'}[key]
    if(target){
      e.preventDefault()
      if(e.target===acceptItem)stage.focus({preventScroll:true})
      $(target).click()
    }
  }
  dlg.addEventListener('keydown',shortcuts)
  flagsList()
  go(t)
  process(false)
  stage.focus({preventScroll:true})
  const choice=await answer
  const canApply=choice==='apply' && live() && !apply.disabled && !apply.hidden
  closed=true
  pause()
  dlg.removeEventListener('keydown',shortcuts)
  dlg.removeEventListener('cancel',discard,true)
  observer.disconnect()
  film.close()
  free()
  if(pending && !stopped)rpc('cancel').catch(fail)
  if(draft)return canApply
  if(!sameDirect(opened) || !choice){
    if(trial)await dismiss()
    return
  }
  if(trial){
    if(!canApply)return dismiss()
    await serial(async()=>{
      if (!sameDirect(opened)) return dismiss()
      const response=await commitTrial(trial)
      accept(response)
      select(id)
      seek(t)
    })
    return
  }
  if(choice==='loop')return continuity(c,t,true)
  if(choice==='range'){
    const field=$('#controls [data-prop=start]')
    if(field){
      const group=field.closest('details')
      if(group)group.open=true
      field.focus()
      field.select()
    }
    return
  }
  seek(t)
  if(choice==='adjust')return action(c.plane?'planeKey':'region')
  if(choice==='plate')return pickPlate(c,t)
  scopeFocus()
}

// This sheet edits source-space coordinates. The project and the parent
// composition remain untouched until the verified preview is accepted.
function canReviewFix(c){
  return c.kind==='patch' && !c.plane && !c.cue && !c.rig && !c.warp && !c.pins?.length &&
    !c.motion?.length && !c.typeTrack?.length && !c.tilt && !c.slot?.dock && !!c.rect
}
async function reviewFixSheet(c,t,kind,previous,risks,live){
  const region=kind==='region',still=kind==='still',parent=clip(c.parent)
  const lo=parent.start,hi=end(parent)-1
  const title=region?'调整修复区':still?'选择无字帧':'换参考帧'
  const sheet=document.createElement('dialog')
  sheet.id='reviewFixSheet'
  sheet.setAttribute('aria-labelledby','reviewFixTitle')
  sheet.innerHTML=`<div class="fixHeading">${icon(region?'pick':'film')}<b id="reviewFixTitle">${title}</b>
      <span>${esc(asset(parent.asset)?.name||p.name)}</span>${space+toolButton('fixExit','close','返回复核 · Esc')}</div>
    <div id="fixSpace">
      <div id="fixPaper" hidden>
        <canvas aria-label="原片参考"></canvas>
        <div id="fixBox" ${region?'tabindex="0" role="group" aria-label="修复区，方向键微调，按住 Shift 移动十像素"':'hidden'}>
          <i data-corner="0"></i><i data-corner="1"></i><i data-corner="2"></i><i data-corner="3"></i>
        </div>
        <time id="fixTime"></time>
      </div>
      <span id="fixWait" role="status">正在读取原片…</span>
    </div>
    <aside>
      <div class="fixIntro">
        <b class="cut" title="${esc(c.original||c.text)}">${esc(c.original||c.text||'原片文字')}</b>
        <span>${icon('clock')}${still?'避开原字':'影响整段'}　${qcRange(c.start,end(c))}</span>
      </div>
      ${region?`<section>
        <div class="between"><b>原片位置</b><button id="fixReset" class="small">复位</button></div>
        <div class="fixDimensions">${['左','上','宽','高'].map((s,i)=>`<label>${s}<input type="number" data-axis="${i}" step="any" min="0.0" max="100" aria-label="${s}，百分比"><small>%</small></label>`).join('')}</div>
        <span>移动选框或拖动四角，让框贴住原字。方向键微调，按住 Shift 加速。</span>
      </section>`:`<section>
        <label class="between"><b>参考帧</b><input type="number" min="${lo}" max="${hi}" id="fixFrame" aria-label="参考帧"></label>
        <div class="row">${toolButton('fixPrev','prev','前一帧')}<input type="range" min="${lo}" max="${hi}" id="fixScrub" aria-label="浏览同一素材">${toolButton('fixNext','next','后一帧')}</div>
        <div class="fixSides"><button id="fixStart" class="alt">图层前一帧</button><button id="fixEnd" class="alt">图层后一帧</button></div>
        <label id="fixApprove"><input type="checkbox">本帧与目标同镜头，且无原字</label>
      </section>`}
      <div id="fixReason" role="status"></div>
    </aside>
    <div class="fixFooter"><button id="fixCancel">取消</button>
      <button id="fixTest" class="primary" disabled>${still?'选用此帧':'预览试修'}</button></div>`
  document.body.append(sheet)
  const paper=$('#fixPaper'),canvas=paper.querySelector('canvas'),box=$('#fixBox')
  const area=$('#fixSpace'),message=$('#fixReason'),test=$('#fixTest'),waiter=$('#fixWait')
  const startRect=previous?.op==='region'?previous.rect:c.rect
  let rect=[...startRect],ready=false,frame=t,stamp=0,timer,result
  const done=new Promise(resolve=>sheet.onclose=resolve)
  const approve=$('#fixApprove input'),scrub=$('#fixScrub'),number=$('#fixFrame')
  const inputs=Array.from(sheet.querySelectorAll('[data-axis]'))
  const here=()=>sheet.open && live()
  const inside=n=>Number.isInteger(n) && n>=lo && n<=hi && active(parent,n)
  function fit(){
    if(paper.hidden)return
    const ratio=Math.min(area.clientWidth/canvas.width,area.clientHeight/canvas.height)
    paper.style.width=canvas.width*ratio+'px'
    paper.style.height=canvas.height*ratio+'px'
  }
  const observer=new ResizeObserver(fit)
  function update(){
    const warn=previous && previous.op!==kind?'会替换上次试修。':''
    let valid=false,note=''
    if(region){
      const [l,u,w,h]=rect
      const changed=rect.some((v,i)=>Math.abs(v-startRect[i])>1e-7)
      valid=changed && inputs.every(el=>el.validity.valid && el.value!=='') &&
        w>=.005 && h>=.005 && l>=0 && u>=0 && l+w<=1+1e-10 && u+h<=1+1e-10
      note=changed && !valid?'修复区需完整留在画面内，宽高至少为 0.5%。':'确认后重新检查整段，当前仅调整范围。'
    }else{
      const out=inside(frame) && !active(c,frame)
      const cut=out && risks?.some(q=>q.kind==='cut' && ((t<=q.t && frame>q.t)||(frame<=q.t && t>q.t)))
      approve.disabled=!ready || !out || (still && cut)
      valid=out && approve.checked && !approve.disabled
      note=!inside(frame)?'请在原片时段内选择参考帧。':!out?'此帧在改字范围内，请另选无字帧。':
        cut?(still?'跨过了切镜提示，请选择同一镜头内的无字帧。':'已跨过切镜提示，请核对场景。若画面已切换，请换一帧。'):
        still?'只在局部纹理吻合时取样。不匹配的部分仍使用邻帧。':'仅使用同一镜头中的无字帧。请检查背景与遮挡是否一致。'
      $('#fixPrev').disabled=!Number.isInteger(frame) || frame<=lo
      $('#fixNext').disabled=!Number.isInteger(frame) || frame>=hi
    }
    test.disabled=!valid || !ready || !here()
    message.textContent=warn+note
  }
  function drawRect(activeInput){
    inputs.forEach((el,i)=>{if(el!==activeInput)el.value=+(rect[i]*100).toFixed(4)})
    Object.assign(box.style,{left:rect[0]*100+'%',top:rect[1]*100+'%',width:rect[2]*100+'%',height:rect[3]*100+'%'})
    update()
  }
  function load(n,delay=0){
    frame=n
    const seq=++stamp
    clearTimeout(timer)
    ready=false
    waiter.hidden=false
    waiter.textContent=inside(n)?'正在读取原片…':'无法预览这帧'
    paper.hidden=true
    if(!region){
      approve.checked=false
      if(inside(n))scrub.value=number.value=n
    }
    update()
    if(!inside(n))return
    timer=setTimeout(async()=>{
      let image
      try{
        image=await frameSource(parent,n)
        if(seq!==stamp || !here())return
        canvas.width=image.width
        canvas.height=image.height
        canvas.getContext('2d').drawImage(image,0,0)
        canvas.dataset.frame=n
        waiter.hidden=true
        paper.hidden=false
        ready=true
        $('#fixTime').textContent=tc(n)+'　·　第 '+n+' 帧'
        fit()
        if(region){
          drawRect()
          box.focus({preventScroll:true})
        }else update()
      }catch(e){
        if(seq===stamp && here())waiter.textContent=e.message
      }finally{image?.close()}
    },delay)
  }
  function moveFrom([l,u,w,h],dx,dy,corner){
    const min=.005
    if(corner==null){
      rect=[clamp(l+dx,0,1-w),clamp(u+dy,0,1-h),w,h]
    }else{
      const left=corner%2===0,top=corner<2
      const x=left?clamp(l+dx,0,l+w-min):l
      const y=top?clamp(u+dy,0,u+h-min):u
      rect=[x,y,left?l+w-x:clamp(w+dx,min,1-l),top?u+h-y:clamp(h+dy,min,1-u)]
    }
    drawRect()
  }
  if(region){
    $('#fixReset').onclick=()=>{rect=[...startRect];drawRect();box.focus()}
    for(const el of inputs)el.oninput=()=>{
      if(!el.value || !el.validity.valid)return update()
      rect[+el.dataset.axis]=el.valueAsNumber/100
      drawRect(el)
    }
    box.onpointerdown=e=>{
      if(!ready || e.button || !here())return
      e.preventDefault()
      box.focus({preventScroll:true})
      const start=[...rect],r=paper.getBoundingClientRect(),corner=e.target.dataset.corner
      drag(e,m=>moveFrom(start,(m.clientX-e.clientX)/r.width,(m.clientY-e.clientY)/r.height,corner),end=>{
        if(end.type==='pointercancel'){rect=start;drawRect()}
      },true)
    }
    box.onkeydown=e=>{
      const step=e.shiftKey?10:1
      const delta={ArrowLeft:[-1,0],ArrowRight:[1,0],ArrowUp:[0,-1],ArrowDown:[0,1]}[e.key]
      if(!delta || e.ctrlKey || e.altKey || e.metaKey || e.isComposing || dragging)return
      e.preventDefault()
      const media=asset(parent.asset)
      moveFrom(rect,delta[0]*step/(media?.w||media?.width||canvas.width),delta[1]*step/(media?.h||media?.height||canvas.height))
    }
  }else{
    const before=c.start-1,after=end(c)
    $('#fixStart').disabled=!inside(before)
    $('#fixEnd').disabled=!inside(after)
    $('#fixStart').onclick=()=>load(before)
    $('#fixEnd').onclick=()=>load(after)
    $('#fixPrev').onclick=()=>load(frame-1)
    $('#fixNext').onclick=()=>load(frame+1)
    scrub.oninput=()=>load(scrub.valueAsNumber,90)
    number.oninput=()=>load(number.valueAsNumber,120)
    approve.onchange=update
    const lastPlate=previous?.op===kind?previous.t:(!still && c.cleanFrame!=null)?tmAt(parent,c.cleanFrame):null
    frame=inside(lastPlate)?lastPlate:inside(before)?before:inside(after)?after:t
  }
  $('#fixCancel').onclick=$('#fixExit').onclick=()=>sheet.close()
  test.onclick=()=>{
    if(test.disabled||!ready||!here()||dragging)return
    result=region?{op:'region',id:c.id,t,rect,tilt:0,pin:false}:{op:kind,id:c.id,t:frame}
    sheet.close()
  }
  sheet.onkeydown=e=>{
    if(e.isComposing)return
    if(e.key==='Enter' && e.ctrlKey && !e.repeat){
      e.preventDefault()
      test.click()
    }
  }
  sheet.showModal()
  surfaceEnter(sheet,'entry')
  observer.observe(area)
  load(frame)
  await done
  clearTimeout(timer)
  observer.disconnect()
  sheet.remove()
  return result
}

// Matching nearby source frames is a separate, reversible repair. A reference
// sets the search direction and limit. It need not be a clean plate.
function reviewNeighbors(c,parent,time,choose,run,pickStill){
  const saved=c.reveal
  const eligible=canReviewFix(c) && c.repair==='detail' && c.original && c.text!==c.original &&
    c.slot?.role==='text' && parent?.kind==='video' && !parent.warp && c.len>1 &&
    c.cleanFrame==null && c.cleanOther==null
  if(!eligible && !saved)return
  const lo=c.start,hi=end(c)-1
  const settings=document.createElement('details')
  settings.id='reviewNeighbors'
  const number=(id,label)=>`<label>${label}<input id="${id}" type="number" min="${lo}" max="${hi}" step="1"></label>`
  settings.innerHTML=`<summary>${icon('film')}邻帧补底${space}<small>${saved?(saved.active?'已应用':'未启用'):'试修'}</small>${icon('forward')}</summary>
    <div class="reviewNeighborBody">
      <div class="between"><b>试修范围</b><button id="nearAt" class="small" title="按当前帧生成起止与取样边界">用当前帧</button></div>
      <div class="nearFields">${number('nearFrom','首帧')+number('nearTo','末帧')+number('nearRef','取样边界')}</div>
      <small id="nearHint"></small>
      <div class="row" id="nearClean" ${eligible && (lo>parent.start || hi<end(parent)-1)?'':'hidden'}>
        <button id="nearStill" title="在同一镜头内选择字层以外的一帧进行辅助取样"></button>
        <button id="nearForget" class="ico" hidden title="仅用邻帧" aria-label="不再使用无字帧">${icon('close')}</button>
      </div>
      <div id="nearTrace" role="status" hidden></div>
      <div id="nearSaved" hidden></div>
      <div id="nearWarning" role="status" hidden></div>
      <div class="row" id="nearActions"><button id="nearTest" class="alt">预览补底</button>
        <button id="nearRemove" ${saved?'':'hidden'}>预览移除</button></div>
    </div>`
  $('#reviewHere').append(settings)
  const from=$('#nearFrom'),to=$('#nearTo'),ref=$('#nearRef'),hint=$('#nearHint'),log=$('#nearTrace')
  const use=$('#nearAt'),preview=$('#nearTest'),drop=$('#nearRemove'),notice=$('#nearWarning')
  const fields=[from,to,ref]
  const still=$('#nearStill'),forget=$('#nearForget')
  let busy,shown,chosen=false,configured=false,failed='',clean,displayed
  const limits=()=>[from.valueAsNumber,to.valueAsNumber+1]
  function assign(l,r,t){
    from.value=l
    to.value=r-1
    ref.value=t
    failed=''
    configured=true
    update()
  }
  function around(){
    const at=clamp(time(),lo,hi)
    const count=Math.max(1,Math.round(hz()/2)),pad=Math.max(1,Math.round(hz()*.58))
    if(at-lo>=hi-at){
      const start=Math.max(lo+1,at-count)
      assign(start,at+1,Math.max(lo,start-pad))
    }else{
      const last=Math.min(hi-1,at+count)
      assign(at,last+1,Math.min(hi,last+pad))
    }
  }
  const previous=$('#nearSaved')
  previous.hidden=!saved
  for(const span of saved?.references||[]){
    const b=document.createElement('button')
    b.className='small'
    b.textContent=qcRange(span[0],span[1])+' · 边界 '+span[2]
    const used=saved.stills?.filter(([l,r])=>l<span[1] && span[0]<r).map(q=>q[2])
    if(used?.length)b.textContent+=' · 无字帧 '+[...new Set(used)].join('、')
    b.title='查看已采纳区间'
    b.onclick=()=>{
      if(busy||shown)return
      chosen=true
      assign(...span)
      choose(span[0])
    }
    previous.append(b)
  }
  function update(){
    const [a,b]=limits(),k=ref.valueAsNumber
    const range=from.validity.valid && to.validity.valid && a>=lo && b<=hi+1 && a<b
    const anchor=ref.validity.valid && active(c,k) && (k<a || k>=b)
    const same=!!saved?.ranges?.some(([l,r])=>l<b&&a<r)
    const valid=eligible && range && anchor && !scopeReason(c,k)
    const details=shown?.observation
    for(const field of fields)field.disabled=!!busy||!!shown||(field===ref&&!eligible)
    for(const b of previous.children)b.disabled=!!busy || !!shown
    use.disabled=!!busy || !!shown || !!scopeReason(c,time())
    still.disabled=use.disabled
    forget.hidden=!clean
    forget.disabled=!!busy || !!shown
    const stillLabel=clean?'无字帧　'+clean.t:'添加无字帧（可选）'
    if(still.textContent!==stillLabel)still.textContent=stillLabel
    preview.textContent=shown?'放弃预览':'预览补底'
    preview.disabled=!!busy||(!shown&&(!valid||!!scopeReason(c,time())))
    preview.hidden=!eligible && !shown
    drop.hidden=!saved||!!shown
    drop.disabled=!!busy||!range||!same
    hint.textContent=shown?'实际影响 '+shown.ranges.map(q=>qcRange(...q)).join('、'):
      !eligible?'本段不支持继续取样，可预览移除已有补底。':
      !range?'请选择字层内的有效首末帧。':
      !valid?'边界须在同一字层内，并在试修段之前或之后。':
      (k<a?'向前':'向后')+'取样，最远约 1 秒。边界处可以有字。'
    log.hidden=!details
    if(displayed!==details){
      displayed=details
      log.replaceChildren()
      log.title=''
      if(details){
        const line=(label,value,warn=false)=>{
          const row=document.createElement('div')
          const key=document.createElement('span'),metric=document.createElement('b')
          key.textContent=label
          metric.textContent=value
          if(warn)row.className='warning'
          row.append(key,metric)
          log.append(row)
        }
        if(details.removed)line('拟移除','已应用的补底')
        else{
          line('匹配',details.tracked+' / '+details.total+' 帧',details.tracked<details.total)
          if(details.sourceFrames?.length)line('取样来源',details.sourceFrames.length+' 帧')
          if(details.still!=null)line('第 '+details.still+' 帧',details.stillPixels>0?
            details.stillPixels.toLocaleString('zh-CN')+' 像素':'未匹配，未使用',!(details.stillPixels>0))
          if(details.lost?.length)line('未匹配',details.lost.map(q=>qcRange(...q)).join('、'),true)
          log.title=(details.observedPixels??'—')+' 个匹配位置 / '+(details.strokePixels??'—')+' 个笔画像素。匹配不保证内容正确。'
        }
      }
    }
    notice.textContent=failed || (busy&&settings.open?'正在核对，未改工程':'')
    notice.hidden=!notice.textContent
  }
  function submit(remove){
    const [a,b]=limits()
    failed=''
    chosen=true
    run({range:[a,b],...(remove?{remove:true}:{reference:ref.valueAsNumber,...(clean?{still:clean.t}:{})})})
  }
  still.onclick=async()=>{
    try{
      const next=await pickStill(clean)
      if(next){clean=next;chosen=true;failed='';update()}
    }catch(e){failed=e.message;update()}
    if(still.isConnected)still.focus()
  }
  forget.onclick=()=>{
    clean=undefined
    failed=''
    update()
    still.focus()
  }
  use.onclick=()=>{chosen=true;around()}
  for(const field of fields)field.oninput=()=>{chosen=true;failed='';update()}
  preview.onclick=()=>submit(false)
  drop.onclick=()=>submit(true)
  settings.ontoggle=()=>{
    if(!settings.open||shown)return
    if(!chosen)around()
    settings.scrollIntoView({block:'nearest'})
  }
  return {
    sync(pending,trial){
      busy=!!pending
      const active=!!trial?.neighbor
      settings.hidden=!!trial&&!active
      if(active && !shown)settings.open=true
      shown=active?trial:null
      if(!configured)around()
      else update()
    },
    error(message){failed=message;update()},
  }
}
