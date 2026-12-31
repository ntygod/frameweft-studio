// Single-version render settings and frame review. Batch and handoff use
// their own explicit actions and never share a destination token.

function outputPanel(pref) {
  const presets=[
    ['16','高质量','CPU · CRF 16'],['18','均衡','CPU · CRF 18'],['23','较小文件','CPU · CRF 23'],
    ...(gradeTen()?[['0','无损','10 位 · 4:4:4']]:[]),
  ]
  const lang=[['','主版本'],...p.variants.map(row=>[row.name,row.name])]
  const step=(id,symbol,label)=>`<button class="ico" id="${id}" aria-label="${label}" title="${label}">${icon(symbol)}</button>`
  return `<div class="outputStage">
      <div class="row outTop">
        <b>输出预览</b>${space}
        ${icon('caption')}<select id="outVersion" aria-label="输出版本">${option(lang,pref.language||'')}</select>
        ${sep+icon('slate')}<select id="outSpan" aria-label="输出范围">${option([['all','完整时间线'],['custom','自选范围']],pref.span)}</select>
      </div>
      <div id="outMonitor" tabindex="0" aria-label="输出画面，空格播放，左右方向键逐帧">
        <canvas aria-label="成片逐帧预览"></canvas>
        <span role="status" hidden></span>
      </div>
      <div class="row outTransport">
        <div class="outTimes"><time id="outClock"></time><small>/</small><time id="outDuration"></time></div>
        <div class="row outButtons">
          ${step('outStart','skipBack','首帧 · Home')+step('outPrev','prev','上一帧 · ←')}
          ${step('outPlay','play','播放静音预览 · Space')}
          ${step('outNext','next','下一帧 · →')+step('outEnd','skipNext','末帧 · End')}
        </div>
        <div class="row outFocus">
          <span title="此处预览静音" aria-label="此处预览静音">${icon('mute')}</span>${sep}
          <select id="outScale" aria-label="画面缩放">${option([['fit','适应'],['1','100%'],['2','200%']],'fit')}</select>
          ${step('outWide','focus','专注预览 · F')}
        </div>
      </div>
      ${frameStripMarkup('outSeek','预览帧')}
      <div class="between" id="outBounds"><small></small><span></span></div>
      <div id="outRange" class="pair" hidden>
        <label>开始帧<input type="number" id="outFirst" min="0" max="${dur()-1}" value="${pref.first}"></label>
        <label>末帧（含）<input type="number" id="outLast" min="0" max="${dur()-1}" value="${pref.last}"></label>
      </div>
    </div>
    <div class="outputOptions scroll">
      <section>
        <div class="between"><h3>导出设置</h3>${step('outReset','refresh','重置本次导出设置')}</div>
        <div class="outputLocation">
          <b>文件名</b><button type="button" id="outName" class="cut" aria-label="更改文件名与保存位置"></button>
          <b>保存位置</b>
          <div class="row">
            <button type="button" id="outLocation" aria-label="选择文件名与保存位置">${icon('folder')}<span id="outPath" class="cut"></span></button>
            <button type="button" class="alt" id="outChoose">选择位置</button>
          </div>
        </div>
        <div id="outIssue" role="alert" hidden></div>
      </section>
      <section>
        <h4>画面质量</h4>
        <div class="exportPresets" id="exportPresets" role="group" aria-label="画面质量">${presets.map(([v,n,d])=>
          `<button class="exportPreset" data-preset="${v}" title="${d}">${n}</button>`).join('')}</div>
        <dl>
          <dt>格式</dt><dd>MP4 · ${gradeTen()?'HEVC':'H.264'}</dd>
          <dt>分辨率</dt><dd>${p.width} × ${p.height}</dd>
          <dt>帧率</dt><dd>${rateLabel()} fps</dd>
          <dt>色深</dt><dd>${gradeTen()?10:8} bit</dd>
        </dl>
        <details class="exportAdv" ${pref.preset==='fast'?'open':''}>
          <summary>高级编码设置</summary>
          <label>编码器与质量<select id="exportCrf">${option([
            ...presets.map(([v,n,d])=>[v,n+' · '+d]),['fast','NVIDIA · CQ 18（不可用时转 CPU）']
          ],pref.preset)}</select></label>
          <small>${esc(gradeProfile.find(([k])=>k===gradeMaster())?.[1] || 'SDR')}${p.clips.some(mxCan)?' · 有声音时混合为 AAC 立体声':''}</small>
        </details>
      </section>
      <section>
        <div class="between"><h4>导出前检查</h4><span id="outCount" role="status"></span></div>
        <div id="outFindings"></div>
      </section>
    </div>`
}
function outputHeading(){
  const head=$('#dialog .heading')
  head.innerHTML=`<span class="brand"><img src="/mark.png" alt="">Frameweft</span>
    ${sep}<button id="outBack" data-end="" title="返回编辑 · Esc">${icon('back')}返回编辑</button>
    <h2><span class="cut">${esc(p.name)}</span>${icon('forward')}导出视频</h2>${space}
    <button class="ico" aria-label="导出帮助" popovertarget="outHelp" title="导出帮助">${icon('help')}</button>
    <div id="outHelp" popover><b>核对导出</b>
      <p>在预览区按空格播放，左右方向键逐帧查看。点击时间条标记可定位检查项。</p>
      <p>点击文件名或保存位置选一个新文件。出现同名时使用其他名称，保留原文件。</p>
      <small>预览静音。估算基于分辨率、帧率、画质和时长，实际体积随画面内容变化。</small>
    </div>
    <button class="ico" data-end="" aria-label="关闭导出" title="关闭 · Esc">${icon('close')}</button>`
  $('footer [data-end=render]').innerHTML=icon('export')+'导出视频'
  $('#dialog footer').insertAdjacentHTML('afterbegin','<small id="exportEst"></small>')
}

function outputPreview(pref, alive) {
  const monitor=$('#outMonitor'),canvas=monitor.querySelector('canvas'),status=monitor.querySelector('span')
  const seekBar=$('#outSeek'), clock=$('#outClock'), playButton=$('#outPlay')
  let playId=0,playFrom=0, ticket=0, frameJob, timeout, drawing=false, nextFrame
  let zoom='fit',recenter=false
  const strip=frameStrip(seekBar,{
    live:alive, read:t=>projectFrameCanvas(t,'quarter',pref.language),
    select:t=>setTime(t), paused:()=>drawing || !!playId,
  })
  function stopView(){
    playId=0
    clearTimeout(timeout)
    playButton.innerHTML=icon('play')
    playButton.setAttribute('aria-label','播放预览')
    playButton.setAttribute('aria-pressed','false')
    playButton.title='播放静音预览 · Space'
  }
  async function draw(){
    if(!alive() || drawing || !nextFrame)return
    const {t,request,language,quality}=nextFrame
    nextFrame=null
    drawing=true
    try {
      const packet=await rpc('frame',{t,language,quality,original:false,shared:false},true)
      if(!alive() || request!==ticket)return
      const [width,height]=new Uint32Array(packet,0,2)
      canvas.width=width
      canvas.height=height
      canvas.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(packet,8,width*height*4),width,height),0,0)
      canvas.dataset.frame=t
      canvas.hidden=false
      status.hidden=true
      if(recenter){
        monitor.scrollTop=(monitor.scrollHeight-monitor.clientHeight)/2
        monitor.scrollLeft=(monitor.scrollWidth-monitor.clientWidth)/2
        recenter=false
      }
      if(playId){
        const next=Math.max(t+1,Math.floor((performance.now()-playId)*hz()/1000)+playFrom)
        if(t>=+seekBar.max)setTime(t)
        else timeout=setTimeout(()=>{ if(alive() && playId && request===ticket)seekFrame(next) },
          Math.max(0,playId+(next-playFrom)*1000/hz()-performance.now()))
      }
    }catch(e){
      if(!alive() || request!==ticket)return
      stopView()
      canvas.hidden=true
      status.textContent=e.message
      status.hidden=false
    }finally{
      drawing=false
      if(nextFrame&&alive())frameJob=requestAnimationFrame(draw)
    }
  }
  function seekFrame(frame) {
    const t=pref.t=clamp(frame,+seekBar.min,+seekBar.max)
    strip.pointAt(t)
    clock.textContent=tc(t)
    clock.title='时间线 · 第 '+t+' 帧'
    // The last requested frame owns the monitor, even when switching
    // languages mid-scrub or while an earlier decode is still in progress.
    nextFrame={t,request:++ticket,language:pref.language,quality:playId?'quarter':zoom==='fit'?'half':'full'}
    cancelAnimationFrame(frameJob)
    frameJob=requestAnimationFrame(draw)
  }
  function setTime(t){stopView();seekFrame(t)}
  $('#outStart').onclick=()=>setTime(+seekBar.min)
  $('#outEnd').onclick=()=>setTime(+seekBar.max)
  $('#outPrev').onclick=()=>setTime(pref.t-1)
  $('#outNext').onclick=()=>setTime(pref.t+1)
  playButton.onclick=()=>{
    if(playId)return setTime(pref.t)
    playId=performance.now()
    playFrom=pref.t>=+seekBar.max?+seekBar.min:pref.t
    playButton.innerHTML=icon('pause')
    playButton.setAttribute('aria-label','暂停')
    playButton.setAttribute('aria-pressed','true')
    playButton.title='暂停 · Space'
    seekFrame(playFrom)
  }
  const focus=$('#outWide')
  focus.setAttribute('aria-pressed','false')
  focus.onclick=()=>{
    const active=dlg.classList.toggle('outFocused')
    focus.setAttribute('aria-pressed',active)
    focus.title=active?'返回导出设置 · Esc':'专注预览 · F'
    focus.setAttribute('aria-label',focus.title)
    recenter=true
    setTime(pref.t)
  }
  $('#outScale').onchange=e=>{
    zoom=e.target.value
    monitor.classList.toggle('zoomed',zoom!=='fit')
    canvas.style.width=zoom==='fit'?'':p.width*+zoom+'px'
    canvas.style.height=zoom==='fit'?'':p.height*+zoom+'px'
    recenter=true
    setTime(pref.t)
  }
  monitor.onpointerdown=e=>{
    if(zoom==='fit' || e.button!==0 || e.target!==canvas)return
    const left=monitor.scrollLeft, top=monitor.scrollTop
    monitor.setPointerCapture(e.pointerId)
    monitor.onpointermove=m=>{
      monitor.scrollLeft=left+e.clientX-m.clientX
      monitor.scrollTop=top+e.clientY-m.clientY
    }
    monitor.onlostpointercapture=()=>{monitor.onpointermove=null}
  }
  return {setTime,stopView,setMarks:strip.setMarks,close(){
    ++ticket
    stopView()
    cancelAnimationFrame(frameJob)
    strip.close()
  },setBounds(first,last){
    strip.setRange(first,last,pref.language||'')
    $('#outDuration').textContent=tc(last-first+1)
    $('#outDuration').title='导出时长'
    setTime(pref.t)
  }}
}

async function prepareOutput(language,explicit=false) {
  const epoch=state.epoch, base=p.revision
  if (!dur()) return toast('请先添加需要导出的画面')
  const previous=desk.delivery
  if (previous?.epoch!==epoch || previous.base!==base) {
    desk.delivery={epoch,base,language,span:'all',first:0,last:dur()-1,t:T,
      preset:qc.preset==='0' && !gradeTen()?'18':qc.preset || '18'}
  }
  const pref=desk.delivery
  if (explicit || language)pref.language=language
  const dialog=modal(p.name+'  /  导出视频',outputPanel(pref),[['render','导出视频','primary']],true)
  dlg.classList.add('outputView')
  outputHeading()
  const root=$('.outputStage'), alive=()=>root.isConnected && dlg.open && state.epoch===epoch && p.revision===base
  const submit=$('footer [data-end=render]'), choose=$('#outChoose')
  const issue=$('#outIssue'), checks=$('#outFindings')
  const player=outputPreview(pref,alive)
  let report, request=0, selected, valid=false, checking=false, failed='',posterTimer,choosing=false
  const span=()=>pref.span==='custom'?[pref.first,pref.last+1]:[0,report?.frames || dur()]
  const canExport=()=>{
    submit.disabled=choosing || checking || !valid || !report || !pref.file || pref.file.exists || !!failed
    submit.title=failed || (!valid?'请修正起止范围':!pref.file?'请先选择文件位置':pref.file.exists?'文件已存在，请更换名称':'只输出所选版本')
  }
  // Preserve the drive and the last directory on narrow docks. The full
  // destination remains available by keyboard, tooltip, and the native picker.
  const folder=$('#outPath')
  let directory=''
  const fitPath=()=>{
    folder.textContent=directory||'选择文件夹'
    if(!directory || folder.scrollWidth<=folder.clientWidth)return
    const parts=directory.split(/[\\/]/),sep=directory.includes('\\')?'\\':'/'
    const root=parts.shift()
    let tail=parts.pop()
    if(!tail)return
    const prefix=root+sep+'…'+sep
    folder.textContent=prefix+tail
    if(folder.scrollWidth>folder.clientWidth){
      // Elide the middle of a single long folder as well.
      const chars=Array.from(tail)
      for(let n=Math.min(12,Math.floor(chars.length/2));n>0;n--){
        folder.textContent=prefix+chars.slice(0,n).join('')+'…'+chars.slice(-n).join('')
        if(folder.scrollWidth<=folder.clientWidth)break
      }
      return
    }
    for(let i=parts.length-1;i>0;i--){
      const next=parts[i]+sep+tail
      folder.textContent=prefix+next
      if(folder.scrollWidth>folder.clientWidth){folder.textContent=prefix+tail;break}
      tail=next
    }
  }
  const pathObserver=new ResizeObserver(fitPath)
  pathObserver.observe(folder)
  const destination=()=>{
    const dest=pref.file, path=dest?.path||''
    const split=Math.max(path.lastIndexOf('/'),path.lastIndexOf('\\'))
    $('#outName').textContent=dest?path.slice(split+1):p.name+'.mp4'
    $('#outName').title=path||'设置文件名和位置'
    directory=dest?path.slice(0,split+(split===2&&path[1]===':'?1:0)):''
    $('#outName').setAttribute('aria-label','更改文件名，'+$('#outName').textContent)
    $('#outLocation').setAttribute('aria-label',directory?'更改保存位置，'+directory:'选择文件名与保存位置')
    folder.title=directory
    fitPath()
    choose.textContent=dest?'更改':'选择位置'
    issue.hidden=!dest?.exists
    issue.textContent=dest?.exists?'已有同名文件，请换一个名称。':''
    canExport()
  }
  choose.onclick=async()=>{
    player.stopView()
    choosing=true
    for(const node of [choose,$('#outName'),$('#outLocation')])node.disabled=true
    canExport()
    try{
      const picked=await rpc('chooseExport',{base})
      if (picked && alive()) {pref.file=picked;destination()}
    }catch(e){
      issue.textContent=e.message
      issue.hidden=false
    }finally{
      choosing=false
      if(alive()){
        for(const node of [choose,$('#outName'),$('#outLocation')])node.disabled=false
        canExport()
      }
    }
  }
  $('#outName').onclick=$('#outLocation').onclick=choose.onclick
  $('#outReset').onclick=()=>{
    Object.assign(pref,{first:0,last:dur()-1,t:T,span:'all',preset:'18',file:null})
    $('#outSpan').value='all'
    $('#outVersion').value=language || ''
    $('#outFirst').value=0
    $('#outLast').value=dur()-1
    destination()
    checkVersion()
  }
  function quality(v){
    pref.preset=qc.preset=v
    $('#exportCrf').value=v
    for(const b of $$('#exportPresets button')){
      const active=b.dataset.preset===(v==='fast'?'18':v)
      b.classList.toggle('on',active)
      b.setAttribute('aria-pressed',active)
    }
    const [first,end]=span()
    const size=valid?estimateExportSize(v,end-first):''
    $('#exportEst').textContent=size.split('（')[0]
    $('#exportEst').title=size+' · 根据分辨率、帧率、画质和时长估算'
  }
  function findings() {
    clearTimeout(posterTimer)
    player.setMarks([])
    if(!report || !valid)return
    const [first,end]=span()
    const rows=qcRows(report).filter(row=>row.l==null || row.l<end && row.r>first)
    const hard=rows.filter(row=>row.level==='error')
    rows.sort((a,b)=>Number(b.level==='error')-Number(a.level==='error'))
    failed=hard.length?'先修复 '+hard.length+' 项阻断问题':''
    $('#outCount').textContent=failed || (rows.length?rows.length+' 条建议':'')
    $('#outCount').className=failed?'blocking':''
    const at=row=>Math.max(first,row.l)
    player.setMarks(rows.filter(r=>r.l!=null).map(r=>({t:at(r),label:r.subject||r.msg,level:r.level})))
    const finding=(x,i)=>`<div class="outRow ${x.level==='error'?'blocking':''}">
      ${x.l!=null && i<3?'<div class="outPoster" data-time="'+at(x)+'"></div>':''}
      <span><b>${esc(x.subject||qcRange(x.l,x.r))}</b>
        ${x.l!=null?'<time>'+tc(at(x))+'</time>':''}</span>
      ${x.l!=null?`<button class="alt" data-locate="${i}" title="定位到第 ${at(x)} 帧">${icon('locate')}定位</button>`:''}
      <small>${esc(x.msg)}</small>
    </div>`
    checks.innerHTML=rows.length?
      rows.slice(0,3).map(finding).join('')+
      (rows.length>3?'<details><summary>另外 '+(rows.length-3)+' 项</summary>'+rows.slice(3,103).map((r,i)=>finding(r,i+3)).join('')+
        (rows.length>103?'<small>回到编辑查看完整列表。</small>':'')+'</details>':'')+
      ((pref.language||null)===(ldPreview()||null)?'<button type="button" data-end="inspect" class="wide alt">回到编辑逐项检查</button>':''):
      '<span class="outClear">'+icon('check')+'未发现检查项</span>'
    posterTimer=setTimeout(async()=>{
      for(const node of checks.querySelectorAll('.outPoster')){
        if(!alive() || !node.isConnected)return
        try {
          const frame=await projectFrameCanvas(+node.dataset.time,'quarter',pref.language)
          if(alive() && node.isConnected)node.append(frame)
        } catch { node.hidden=true }
      }
    },160)
    checks.onclick=e=>{
      const b=e.target.closest('[data-locate]')
      if(!b)return
      selected=rows[+b.dataset.locate]
      player.setTime(Math.max(first,selected.l))
      for(const row of checks.querySelectorAll('[data-locate]')) row.classList.toggle('on',row===b)
    }
  }
  function rangeChanged(){
    const [first,end]=span()
    valid=Number.isInteger(first) && Number.isInteger(end) && first>=0 && end>first && end<=(report?.frames||dur())
    $('#outRange').hidden=pref.span!=='custom'
    $('#outBounds small').textContent=valid?p.width+' × '+p.height+'   ·   '+rateLabel()+' fps   ·   '+((end-first)/hz()).toFixed(2)+' s':'请填写有效的首末帧'
    $('#outBounds small').title=valid?first+'–'+(end-1)+' 帧 · 共 '+(end-first)+' 帧':''
    $('#outBounds span').innerHTML=valid?icon('audio')+(pref.language?'静音预览':p.clips.some(c=>mxCan(c)&&c.start<end&&c.start+c.len>first)?'有音轨 · 静音预览':'无音轨'):''
    $('#outBounds').classList.toggle('blocking',!valid)
    const strip=$('.outputStage .frameStrip')
    strip.classList.toggle('inactive',!valid)
    strip.inert=!valid
    if(valid)player.setBounds(first,end-1)
    else player.stopView()
    quality(pref.preset)
    findings()
    canExport()
  }
  async function checkVersion(){
    const id=++request
    pref.language=$('#outVersion').value || null
    selected=report=null
    checking=true
    checks.textContent='正在检查所选版本…'
    $('#outCount').textContent=''
    $('#outMonitor canvas').hidden=true
    rangeChanged()
    try{
      const current=await rpc('check',{language:pref.language})
      if(id!==request || !alive())return
      report=current
      checking=false
      rangeChanged()
    }catch(e){
      if(id!==request || !alive())return
      checking=false
      checks.textContent=e.message
      const retry=document.createElement('button')
      retry.textContent='重新检查'
      retry.onclick=checkVersion
      checks.append(retry)
    }
  }
  $('#outVersion').onchange=checkVersion
  $('#outSpan').onchange=e=>{pref.span=e.target.value;rangeChanged()}
  for(const [selector,key] of [['#outFirst','first'],['#outLast','last']])
    $(selector).oninput=e=>{pref[key]=e.target.valueAsNumber;rangeChanged()}
  $('#exportCrf').onchange=e=>quality(e.target.value)
  $('#exportPresets').onclick=e=>{
    const b=e.target.closest('[data-preset]')
    if(b)quality(b.dataset.preset)
  }
  const shortcut=e=>{
    if(!alive() || e.isComposing || e.ctrlKey || e.metaKey || e.altKey)return
    if($('#outHelp').matches(':popover-open'))return
    if(e.key==='Escape' && dlg.classList.contains('outFocused')){
      e.preventDefault()
      $('#outWide').click()
      return
    }
    if(e.target.matches('select,input,textarea'))return
    const button={ArrowLeft:'#outPrev',ArrowRight:'#outNext',Home:'#outStart',End:'#outEnd',f:'#outWide',
      ' ':e.target.closest('button')?null:'#outPlay'}[e.key]
    if(button){e.preventDefault();$(button).click()}
  }
  dlg.addEventListener('keydown',shortcut)
  destination()
  checkVersion()
  $('#outMonitor').focus({preventScroll:true})
  const answer=await dialog
  dlg.removeEventListener('keydown',shortcut)
  clearTimeout(posterTimer)
  pathObserver.disconnect()
  player.close()
  if (!answer)return
  if (state.epoch!==epoch || p.revision!==base) return toast('工程已变化，请重新核对导出设置')
  if(answer==='inspect'){
    qcOpen(report)
    if(selected){
      const index=qc.rows.findIndex(row=>row.clip===selected.clip && row.code===selected.code && row.l===selected.l)
      if(index>=0)qcGo(index)
    }
    return
  }
  if (answer!=='render' || submit.disabled)return
  const fast=pref.preset==='fast'
  const requestBody={
    base,token:pref.file.token,language:pref.language,fast,crf:fast?18:+pref.preset,
    ...(pref.span==='custom'?{range:span()}:{}),
  }
  try{
    const done=await busy('导出视频',()=>rpc('export',requestBody))
    if(!done)return
    pref.file=null
    const out=done.output, [first,end]=out.range
    const frames=out.frames==null?'帧数未确认':out.frames+' 帧'
    const receipt=modal('视频已导出',
      `<b class="outFilename">${esc(done.path.split(/[\\/]/).pop())}</b>
       <div class="row"><input aria-label="输出文件" id="outFile" readonly value="${esc(done.path)}">
         <button id="outCopy" class="alt">复制路径</button></div>`+
      note((pref.language||'主版本')+' · 时间线 '+first+'–'+(end-1)+' 帧 · '+frames)+
      note(out.width+' × '+out.height+' · '+out.fps+' fps · '+out.seconds.toFixed(2)+' 秒 · '+(out.audio?'有音轨':'无音轨'))+
      '<small>'+esc(done.encoder)+(done.fallback?' · 硬件编码不可用，已改用软件编码':'')+'</small>'+
      (done.receipt?`<div class="movieTools">
        <button data-movie="play" class="primary">${icon('play')}播放文件</button>
        <button data-movie="reveal" class="alt">${icon('folder')}打开目录</button>
        <span role="alert"></span></div>`:''),[['ok','完成']])
    dlg.classList.add('outputDone')
    for(const button of $$('[data-movie]'))button.onclick=async()=>{
      const panel=button.closest('.movieTools'), message=panel.querySelector('span')
      const buttons=[...panel.querySelectorAll('button')]
      for(const item of buttons)item.disabled=true
      message.textContent=''
      try {
        await rpc('showExport',{receipt:done.receipt,action:button.dataset.movie})
      }catch(err){
        message.textContent=err.message
      }finally{
        for(const item of buttons)item.disabled=false
      }
    }
    $('#outCopy').onclick=async e=>{
      const button=e.currentTarget
      try{
        await navigator.clipboard.writeText(done.path)
        button.textContent='已复制'
      }catch{
        $('#outFile')?.select()
        button.textContent='按 Ctrl+C'
      }
    }
    await receipt
  }catch(e){
    const again=await modal('导出未完成',note(e.message)+note(pref.file?.path||''),
      [['','返回编辑'],['adjust','调整后重试','primary']])
    if(again && state.epoch===epoch && p.revision===base)return prepareOutput(pref.language)
  }
}

// Scope is explicit. A retry is bound to row indices on this revision,
// not to names that could also describe another column.
async function prepareBatch({fast=false,languages,retryRows,base=p.revision}={}) {
  const epoch=state.epoch, valid=()=>state.epoch===epoch && p.revision===base
  if(!valid())return toast('版本表已经变化，请重新检查')
  const rows=p.variants
  const indexes=retryRows || rows.flatMap((r,i)=>!languages || languages.includes(r.name)?[i]:[])
  if(!indexes.length)return toast('请先设置要导出的版本')
  const last=desk.batch
  const previous=last?.epoch===epoch && last.base===base && last
  const pick=retryRows || languages?indexes:previous?.indexes||[]
  const label=i=>rows[i].name || '第 '+(i+1)+' 列'
  const seen=new Map()
  for(const r of rows)seen.set(r.name,(seen.get(r.name)||0)+1)
  const choose=modal(retryRows?'重新检查失败版本':'选择导出版本',`
    <div class="batchIntro">
      <div><b id="batchCount"></b><small>${p.width} × ${p.height} · ${rateLabel()} fps · ${dur()} 帧</small></div>
      <button class="small alt" id="batchAll"></button>
    </div>
    <div id="batchRows">${indexes.map(i=>`
      <div class="batchItem">
        <label><input type="checkbox" data-version="${i}" ${pick.includes(i)?'checked':''}>
          <span><strong>${esc(label(i))}</strong><small>第 ${i+1} 列${previous?.status?.[i]?' · 上次'+previous.status[i]:''}</small></span>
        </label>
        <div class="batchChecks">正在检查…</div>
      </div>`).join('')}</div>
    <p id="batchInfo" role="status"></p>
    <small>${retryRows?'单独写入「重试」子文件夹。':'同名时核对已有成片，内容不符会尝试另存。'}未完成的版本从头编码。</small>`,
    [['','关闭'],['fix','返回版本表'],['export','选择文件夹…','primary']])
  dlg.classList.add('batchView')
  const list=$('#batchRows'), submit=$('footer [data-end=export]'), all=$('#batchAll')
  const boxes=$$('#batchRows input')
  const selected=()=>boxes.filter(b=>b.checked).map(b=>+b.dataset.version)
  const blocked=new Set()
  let checking=true
  function update(){
    const current=selected()
    const issues=current.filter(i=>blocked.has(i)).length
    all.textContent=current.length===indexes.length?'取消全选':'全选'
    $('#batchCount').textContent='已选 '+current.length+' / '+indexes.length+' 个版本'
    $('#batchInfo').textContent=issues?issues+' 个版本需要修正，可以取消勾选或返回版本表。':
      !current.length?'请勾选要交付的版本。':checking?'正在核对素材和排版…':
      (fast?'快速编码 · NVIDIA 不可用时使用 CPU':'均衡 · CPU 编码')+' · '+estimateExportSize(fast?'fast':'18',dur()*current.length)
    submit.disabled=checking || !!issues || !current.length
  }
  list.onchange=update
  all.onclick=()=>{
    const check=boxes.some(b=>!b.checked)
    for(const b of boxes)b.checked=check
    update()
  }
  update()
  rpc('variantCheck',{rows:indexes.map(i=>rows[i])}).then(reports=>{
    if(!list.isConnected || !valid())return
    for(const [n,report] of reports.entries()){
      const i=indexes[n], findings=qcRows(report)
      const problem=!retryRows && (!rows[i].name?.trim() || seen.get(rows[i].name)>1)
      const errors=findings.some(f=>f.level==='error')
      if(problem || errors)blocked.add(i)
      const result=boxes[n].closest('.batchItem').querySelector('.batchChecks')
      result.classList.toggle('blocking',blocked.has(i))
      result.innerHTML=problem?'需要唯一的版本名称':!findings.length?'没有检查提示':
        `<details><summary>${errors?'需修复':'复核'} · ${findings.length} 项</summary>${findings.map(f=>
          '<small>'+esc([f.l!=null?qcRange(f.l,f.r):'',f.subject,f.msg].filter(Boolean).join(' · '))+'</small>').join('')}</details>`
    }
    checking=false
    update()
  }).catch(e=>{
    if(list.isConnected){$('#batchInfo').textContent=e.message;list.onchange=all.onclick=null}
  })
  const answer=await choose
  if(!answer || !valid())return
  if(answer==='fix')return versions(retryRows, {index:selected()[0]??indexes[0],t:T})
  if(answer!=='export'||submit.disabled)return
  const group=selected()
  desk.batch={base,epoch,indexes:group,status:previous?.status||{}}
  const scope=retryRows?{retryRows:group}:{languages:group.map(i=>rows[i].name)}
  let result
  try{
    result=await busy('导出 '+group.length+' 个版本',()=>rpc('batch',{base,crf:18,fast,...scope}))
  }catch(e){
    const next=await modal('批量导出未完成',note(e.message)+
      note('已完成的文件会保留。重新选择原版本组与原文件夹，可以核对已完成项，未完成项从头编码。'),
      [['','关闭'],['check','重新检查','primary']])
    if(next && valid())return prepareBatch({fast,base,languages,retryRows})
    return
  }
  if(!result || !valid())return
  const failed=[]
  const receipts=result.results.map((item,n)=>{
    const i=group[n]
    if(item.error)failed.push(i)
    const status=desk.batch.status[i]=item.error?'失败':item.reused?'沿用已有文件':'已导出'
    return `<div class="batchItem">
      <span><b>${esc(label(i))}</b><small class="${item.error?'blocking':''}">${status}</small></span>
      <div><b>${esc(item.file.split(/[\\/]/).pop())}</b>${[item.error,...item.warnings].filter(Boolean).map(v=>'<small>'+esc(v)+'</small>').join('')}</div>
    </div>`
  })
  const resume=modal(`已完成 ${group.length-failed.length} / ${group.length} 个版本`,
    '<input id="batchPath" aria-label="输出文件夹" readonly title="'+esc(result.path)+'" value="'+esc(result.path)+'">'+
    '<div id="batchFiles">'+receipts.join('')+'</div>'+
    '<small>'+esc(result.encoder)+(result.fallback?' · 没有硬件编码，已使用软件编码':'')+'</small>',
    failed.length?[['','关闭'],['fix','修正失败版本'],['again','只重试失败项','primary']]:[['','完成','primary']])
  dlg.classList.add('batchView')
  $('#batchPath').scrollLeft=$('#batchPath').scrollWidth
  const next=await resume
  if(!valid())return
  if(next==='again')return prepareBatch({fast,base,retryRows:failed})
  if(next==='fix')return versions(failed)
}
