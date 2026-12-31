// The loop uses real composed frames, independently of the source repair audit.
// A missed render slows playback instead of skipping the frame under review.
const repairNotes = {key:'', clips:new Map()}
function repairStops(start,end,t){
  const points=new Map()
  for(const [at,label] of [[t,'当前'],[start-1,'前一帧'],[start,'开始'],[end-1,'末帧'],[end,'后一帧']])
    if(at>=0 && at<dur() && !points.has(at))points.set(at,{at,start:at,end:at+1,label})
  return [...points.values()]
}
const repairKinds={plate:'实帧参考',detail:'局部补绘',gap:'未匹配',skip:'无有效笔画',surface:'表面重绘',original:'保留原片'}
const repairRisk=s=>s.needsReview || s.reason || !['plate','surface','original'].includes(s.method)
function repairSource(s){
  if(!s)return '图层范围外'
  const parts=[s.method==='plate' && !s.sourceFrames?.length?'无有效参考像素':repairKinds[s.method]||'其他处理']
  if(s.sourceFrames?.length)parts.push('采用原片 '+s.sourceFrames.join(' / ')+' 帧')
  else if(s.method==='detail')parts.push('无可用实帧')
  if(s.estimatedPixels)parts.push('周边推算 '+s.estimatedPixels+' 像素')
  if(s.localFlow)parts.push('局部对齐')
  if(s.protection==='source')parts.push('已保留原片前景')
  if(s.protection==='uncertain')parts.push('前景冲突待查')
  if(s.reason)parts.push(s.reason)
  return parts.join(' · ')
}
function reviewFlags(id) {
  const key=qcKey()
  if(repairNotes.key!==key){
    repairNotes.key=key
    repairNotes.clips.clear()
  }
  if(!repairNotes.clips.has(id))repairNotes.clips.set(id,new Map())
  return repairNotes.clips.get(id)
}
async function continuity(c,at=T,scan=false){
  stop()
  await chain
  if(!c || !clip(c.id) || c.kind!=='patch' || job)return
  const base=p.revision, key=qcKey(), id=c.id, detailAudit=c.repair==='detail'&&!c.plane
  const mesh=c.plane?.report?.mesh
  const surfaceAudit=!!c.plane && !(mesh?.enabled && mesh.inside && mesh.guard)
  const canScan=surfaceAudit || detailAudit
  const scanLabel=surfaceAudit?'检查表面':'检查来源'
  const flags=reviewFlags(id)
  const pad=Math.max(1,Math.round(hz()*.4)), lo=Math.max(c.start-pad,0), hi=Math.min(end(c)+pad,dur())-1
  let a=lo,b=hi,t=clamp(at,lo,hi),report=null,items=[],page=0
  let closed=false, reading=false, audit=null, stopping=false
  let trial=null
  const canAlign=surfaceAudit && !mesh && !c.hidden
  const driftAt=()=>items.find(x=>x.spot==='drift' && x.start<=t && t<x.end)
  let before=false,detail=!c.plane,run=false,timer=0,ticket=0,busy=false
  const response=modal('连续核对　·　'+(c.text||c.original||'擦除文字'),
    `<section id="continuity">
       <div class="loopViewer">
         <div class="loopToolbar">
           <button id="loopDetail" class="small alt">局部</button><button id="loopFull" class="small alt">全画面</button>
           <button id="loopBefore" class="small alt" title="只隐藏当前改字层，保留工程其余图层">隐藏此层</button>
           <button id="loopCorrect" class="small on" hidden></button>
           ${space}<small id="loopRange"></small>
         </div>
         <div class="obStage"><canvas aria-label="逐帧画面"></canvas></div>
         <div class="loopToolbar">
           <button id="loopPrev" title="上一帧  ←" aria-label="上一帧">${icon('prev')}</button>
           <button id="loopPlay" class="small alt" title="循环播放或暂停  空格"></button>
           <button id="loopNext" title="下一帧  →" aria-label="下一帧">${icon('next')}</button>
           <input type="range" id="loopSeek" aria-label="检查帧">
           <time></time><select aria-label="核对速度" id="loopRate"><option value="1">1×</option><option value="0.5" selected>0.5×</option><option value="0.25">0.25×</option></select>
         </div>
         <small id="loopSource" role="status"></small>
         <div id="loopFlags" class="loopToolbar"><span>标记本帧</span>
           ${['残字','闪烁','穿透','漂移'].map(x=>'<button class="small alt" data-mark="'+x+'">'+x+'</button>').join('')}
           ${space}<small>工程变更后重置</small>
         </div>
       </div>
       <aside>
         <div class="loopToolbar"><b>需要查看</b>${space}<button class="small alt" id="loopAll">全段</button>
          ${canScan?'<button class="small alt" id="loopScan">'+scanLabel+'</button>':''}</div>
         <small id="loopInfo"></small><div class="scroll" id="loopList"></div>
         <div class="loopToolbar" id="loopPages" hidden><button class="small" id="loopBack">上一页</button><small></small><button class="small" id="loopMore">下一页</button></div>
         <small>${surfaceAudit?'只检查此层。点可疑帧对照最终合成，重点看遮挡和残字。':'点区间可循环查看前后画面。补绘与遮挡需目视确认。'}</small>
       </aside>
     </section>`,
    [['','关闭'],...(detailAudit?[['plate','补背景参考','alt']]:[]),['guard','保护前景','alt'],['adjust','定位并校正','primary'],['realign','应用校正','primary']],true)
  const root=$('#continuity'), canvas=root.querySelector('canvas'), slider=$('#loopSeek')
  const msg=$('#loopSource'), info=$('#loopInfo'), playBtn=$('#loopPlay'), scanBtn=$('#loopScan')
  const guard=dlg.querySelector('[data-end=guard]'), plate=dlg.querySelector('[data-end=plate]')
  const adjust=dlg.querySelector('[data-end=adjust]')
  const apply=dlg.querySelector('[data-end=realign]'), correct=$('#loopCorrect')
  const cache=new Map()
  let bytes=0
  function controls(){
    $('#loopPrev').disabled=t<=a
    $('#loopNext').disabled=t>=b
    $('#loopDetail').setAttribute('aria-pressed',detail)
    $('#loopFull').setAttribute('aria-pressed',!detail)
    $('#loopBefore').setAttribute('aria-pressed',before)
    $('#loopBefore').textContent=trial?(before?'看校正后':'看校正前'):(before?'显示此层':'隐藏此层')
    const band=canAlign && driftAt()
    correct.hidden=!band&&!trial
    correct.disabled=reading||busy
    if (trial || band) correct.textContent=trial?'取消校正':'试校正 '+(band.end-band.start)+' 帧'
    if(scanBtn)scanBtn.hidden=!!trial
    const title=root.querySelector('aside b')
    const caption=trial?'校正前的检查结果':'需要查看'
    if(title.textContent!==caption)title.textContent=caption
    apply.hidden=!trial
    if(trial) {
      apply.textContent='应用校正 · '+trial.count+' 帧'
      apply.disabled=busy||before||run||canvas.dataset.session!==trial.session||
        !trial.ranges.some(([start,end])=>start<=t&&t<end)
    }
    guard.hidden=adjust.hidden=!!trial
    $('#loopFlags').inert=!!trial
    playBtn.textContent=run?'暂停':'循环'
    playBtn.setAttribute('aria-pressed',run)
    slider.min=a
    slider.max=b
    slider.value=t
    $('#loopRange').textContent=a+'–'+b+' 帧'
    root.querySelector('time').textContent=t+' 帧'
    for(const el of root.querySelectorAll('[data-mark]')){
      el.setAttribute('aria-pressed',!!flags.get(t)?.has(el.dataset.mark))
      el.disabled=busy&&!run
    }
    for(const el of root.querySelectorAll('[data-band]')){
      const s=items[+el.dataset.band]
      el.setAttribute('aria-current',s.start<=t&&t<s.end)
    }
    const editable=!busy&&!reading&&canvas.dataset.frame===String(t)&&wordVisible(c,t)
    guard.disabled=!editable
    if(plate)plate.disabled=!editable
    adjust.disabled=busy||reading
  }
  function list(){
    items=Array.from(flags,([start,labels])=>({start,end:start+1,manual:[...labels].join(' · ')}))
      .sort((x,y)=>x.start-y.start)
    if(report){
      const rank=s=>s.method==='gap'||s.method==='skip'||s.protection==='uncertain'?0:repairRisk(s)?1:2
      for(const point of report.worstFrames||[])if(!flags.has(point.t)){
        const drift=point.kind==='drift'
        const reason=drift ? '漂移 · 重点看第 '+point.t+' 帧'+(point.flashAt!=null?'，第 '+point.flashAt+' 帧也有闪变':'')
          : '闪变 · '+point.reason
        items.push({start:point.start??point.t,end:point.end??point.t+1,reason,at:point.t,spot:drift?'drift':'flash'})
      }
      const marked=new Set(items.map(s=>s.start+'-'+s.end))
      const bands=report.spans.filter(s=>!marked.has(s.start+'-'+s.end))
      items.push(...bands.sort((l,r)=>rank(l)-rank(r)))
      const stats=Object.entries(report.counts).map(([k,v])=>(repairKinds[k]||k)+' '+v+' 帧')
      if(report.scope==='surface'){
        stats.unshift('已观察 '+report.observed+' / '+report.total+' 帧')
        if(report.registration.samples)stats.push('对位 '+report.registration.samples+' 帧，偏移 '+report.registration.flagged+' 帧')
        else stats.push('对位证据不足')
      }
      if(report.reviewFrames)stats.unshift('待复核 '+report.reviewFrames+' 帧')
      if(report.framesWithEstimates)stats.push('含推算 '+report.framesWithEstimates+' 帧')
      const temporal=report.temporal
      if(temporal && !report.counts.original)stats.push(temporal.samples?
        '三帧对照 '+temporal.samples+' 组 · 闪变提示 '+temporal.flagged+' 帧':'缺少连续三帧，暂不能判断闪变')
      if(report.reusedFrames)stats.push('复用 '+report.reusedFrames+' 帧')
      info.textContent=stats.join(' · ')
    }else info.textContent=surfaceAudit?'查找偏移、闪变和跟踪缺口。手动标记排在最前。':
      detailAudit?'检查笔画与背景来源，手动标记排在最前。':'手动标记排在最前。请对照合成画面检查。'
    const pages=Math.ceil(items.length/48)
    page=clamp(page,0,Math.max(pages-1,0))
    $('#loopPages').hidden=pages<=1
    $('#loopBack').disabled=!page
    $('#loopMore').disabled=page+1>=pages
    $('#loopPages small').textContent=(page+1)+' / '+pages
    const list=$('#loopList')
    list.innerHTML=items.slice(page*48,page*48+48).map((s,i)=>
      '<button '+(s.spot?'data-'+s.spot+'="'+s.at+'" ':'')+'data-band="'+(page*48+i)+'" class="'+(s.manual?'marked':repairRisk(s)?'risk':'')+'"><time>'+
      (s.end===s.start+1?s.start:s.start+'–'+(s.end-1))+' 帧</time><span>'+
      esc(s.spot?s.reason:s.manual||repairSource(s))+'</span></button>').join('')||'<small>暂无标记</small>'
    list.scrollTop=0
    controls()
  }
  function source(){
    let band
    if(report){
      let i=0,j=report.spans.length
      while(i<j){
        const mid=(i+j)>>1
        if(report.spans[mid].end<=t)i=mid+1
        else j=mid
      }
      if(report.spans[i]?.start<=t)band=report.spans[i]
    }
    msg.textContent=trial?(before?'校正前':'校正预览')+' · 仅第 '+trial.label+' 帧，应用后重新检查':
      before?'已隐藏改字层 · 其余图层保持显示':
      report?repairSource(band):'合成画面 · 逐帧播放，渲染较慢时会减速'
    msg.title=msg.textContent
  }
  function pause(){
    run=false
    clearTimeout(timer)
    controls()
  }
  async function draw(){
    ++ticket
    clearTimeout(timer)
    if(busy){controls();return}
    busy=true
    controls()
    let request, start
    do{
      request=ticket
      start=performance.now()
      const addr=t+':'+detail+':'+before+':'+(trial?.session||'')
      try{
        let im=cache.get(addr)
        if(!im){
          im=trial
            ? await previewBitmap('appearanceFrame',{...trialHandle(trial),t,detail,before},1160)
            : await previewBitmap('focusFrame',{base,id,t,detail,before},1160)
          if(closed || request!==ticket){im.close();continue}
          cache.set(addr,im)
          bytes+=im.width*im.height*4
          while(bytes>32*1024*1024 && cache.size>1){
            const [k,first]=cache.entries().next().value
            bytes-=first.width*first.height*4
            cache.delete(k)
            first.close()
          }
        }
        if(canvas.width!==im.width || canvas.height!==im.height){
          canvas.width=im.width
          canvas.height=im.height
        }
        canvas.getContext('2d').drawImage(im,0,0)
        canvas.dataset.frame=t
        canvas.dataset.session=trial?.session||''
        canvas.dataset.view=before?'before':'after'
        canvas.dataset.detail=detail
        source()
      }catch(e){
        if(!closed && request===ticket){
          run=false
          canvas.width=1
          delete canvas.dataset.frame
          msg.textContent=e.message
        }
      }
    }while(!closed && request!==ticket)
    if(closed)return
    busy=false
    controls()
    if(run)timer=setTimeout(()=>{t=t<b?t+1:a;draw()},Math.max(0,1000/hz()/+$('#loopRate').value-performance.now()+start))
  }
  function go(f){
    pause()
    t=clamp(f,a,b)
    draw()
  }
  function toggle(){
    if(run)return pause()
    run=true
    draw()
  }
  function cancel(){
    if(!reading || stopping)return
    stopping=true
    scanBtn.textContent='正在停止…'
    rpc('cancel').catch(fail)
  }
  async function inspect(){
    if(reading)return cancel()
    if(job)return
    reading=true
    stopping=false
    scanBtn.textContent='停止检查'
    controls()
    try{
      const result=await backgroundTask(surfaceAudit?'逐帧检查表面对位与闪变':'检查笔画与背景来源',()=>rpc('audit',{base,id}),false,'',root)
      if(!closed&&!stopping&&p.revision===base){
        report=result
        page=0
        list()
        source()
      }
    }catch(e){
      if(!closed)info.textContent=stopping?'已停止检查，标记已保留':e.message
    }finally{
      reading=false
      if(!closed){
        scanBtn.textContent=report?'重新检查':scanLabel
        controls()
      }
    }
  }
  async function previewCorrection(band) {
    pause()
    reading=true
    stopping=false
    scanBtn.textContent='停止校正'
    controls()
    try {
      const range=[band.start,band.end]
      const reply=await backgroundTask('重新对位',()=>rpc('realignPreview',{base,id,t,range}),false,'',root)
      if(closed||stopping||p.revision!==base){
        await rpc('appearanceDismiss',trialHandle(reply))
        return
      }
      trial=reply
      trial.count=trial.ranges.reduce((n,[l,r])=>n+r-l,0)
      trial.label=trial.ranges.map(([l,r])=>l+1===r?l:l+'–'+(r-1)).join('、')
      before=false
      detail=true
      a=Math.max(lo,band.start-pad)
      b=Math.min(hi,band.end-1+pad)
      go(trial.ranges.some(([l,r])=>l<=band.at&&band.at<r)?band.at:trial.ranges[0][0])
    }catch(e){
      if(!closed)info.textContent=stopping?'已停止校正，原工程未改动':e.message
    }finally{
      reading=false
      if(!closed){
        scanBtn.textContent='重新检查'
        controls()
      }
    }
  }
  correct.onclick=()=>{
    if(trial){
      rpc('appearanceDismiss',trialHandle(trial)).catch(fail)
      trial=null
      before=false
      return go(t)
    }
    const band=driftAt()
    if(band&&!reading&&!job)audit=previewCorrection(band)
  }
  if(scanBtn)scanBtn.onclick=()=>{if(reading)cancel();else audit=inspect()}
  $('#loopAll').onclick=()=>{a=lo;b=hi;go(t)}
  $('#loopBack').onclick=()=>{--page;list()}
  $('#loopMore').onclick=()=>{++page;list()}
  $('#loopList').onclick=e=>{
    const el=e.target.closest('[data-band]')
    if(!el)return
    const s=items[+el.dataset.band]
    a=Math.max(lo,s.start-pad)
    b=Math.min(hi,s.end-1+pad)
    go(s.at??s.start)
  }
  $('#loopFlags').onclick=e=>{
    const label=e.target.dataset.mark
    if(!label || !canvas.dataset.frame)return
    go(+canvas.dataset.frame)
    const group=flags.get(t)||new Set()
    if(group.has(label))group.delete(label)
    else group.add(label)
    if(group.size)flags.set(t,group)
    else flags.delete(t)
    page=0
    list()
  }
  $('#loopDetail').onclick=()=>{detail=true;draw()}
  $('#loopFull').onclick=()=>{detail=false;draw()}
  $('#loopBefore').onclick=()=>{before=!before;draw()}
  $('#loopPrev').onclick=()=>go(t-1)
  $('#loopNext').onclick=()=>go(t+1)
  playBtn.onclick=toggle
  slider.oninput=()=>go(slider.valueAsNumber)
  const keys=e=>{
    if(e.target.matches('select') || e.altKey || e.ctrlKey)return
    if(e.code==='Space')toggle()
    else if(e.key==='ArrowRight')go(t+1)
    else if(e.key==='ArrowLeft')go(t-1)
    else return
    e.preventDefault()
    e.stopPropagation()
  }
  dlg.addEventListener('keydown',keys)
  list()
  draw()
  if(scan && canScan)audit=inspect()
  const answer=await response
  dlg.removeEventListener('keydown',keys)
  closed=true
  ++ticket
  clearTimeout(timer)
  for(const im of cache.values())im.close()
  cache.clear()
  if(reading){cancel();await audit}
  if(trial) {
    try {
      if(answer!=='realign'||qcKey()!==key)return
      await serial(async()=>{
        const value=await commitTrial(trial)
        T=t
        accept(value)
      })
    }finally{
      await rpc('appearanceDismiss',trialHandle(trial))
    }
    select(id)
    return continuity(clip(id),t,true)
  }
  if(!answer || qcKey()!==key)return
  T=t
  select(id)
  if(answer==='adjust')return c.plane?action('planeKey'):action('region')
  if(answer==='plate')await pickPlate(c,t)
  if(answer==='guard'){
    if(surfaceAudit&&c.shield?.supported)await shieldDialog(c)
    else await protectPatch(c,t)
  }
  if(clip(id) && !dlg.open && !job){
    select(id)
    return continuity(clip(id),t,!!report)
  }
}

// Keep the original foreground on a separate, muted source cutout. This is a
// user-chosen region, not a claim that a foreground was detected or tracked.
async function protectPatch(c,t){
  const base=p.revision,parent=clip(c.parent)
  const im=await frameSource(parent,t)
  const [width,height]=p.assets.find(a=>a.id===parent.asset).working??[im.width,im.height]
  const dimensions=[width,height,width,height]
  let rect=null,down=null
  try{
    while(p.revision===base){
      const prompt=modal('保护前景　·　第 '+t+' 帧',
        `<section id="guardEditor">
          <p>在原片上框选要保留的部分。选区会盖住下层的新字与修复效果。</p>
          <div class="guardStage"><canvas aria-label="框选原片中的前景"></canvas></div>
          <div class="loopToolbar"><select id="guardShape" aria-label="保护形状"><option value="rect">矩形</option><option value="ellipse">椭圆</option></select>
            <label>开始帧 <input type="number" id="guardIn" min="${c.start}" max="${t}" value="${t}"></label>
            <label>末帧（含） <input type="number" id="guardOut" min="${t}" max="${end(c)-1}" value="${t}"></label>
            ${space}<small id="guardInfo"></small>
          </div>
          <details id="guardExact"><summary>精确选区 · 原片工作尺寸 ${width} × ${height}</summary>
            <div class="loopToolbar">${['左','上','宽','高'].map((label,i)=>'<label>'+label+' <input type="number" id="guardPx'+i+'" min="'+(i<2?0:3)+'" max="'+dimensions[i]+'"></label>').join('')}</div>
          </details>
          <small>默认只保留当前帧。选区位置固定，可在新建的抠像图层上继续跟踪、改蒙版，或撤销。</small>
        </section>`,[['','取消'],['preview','预览保护','primary']],true)
      const canvas=$('#guardEditor canvas'),g=canvas.getContext('2d')
      const shape=$('#guardShape'),l=$('#guardIn'),r=$('#guardOut'),go=dlg.querySelector('[data-end=preview]')
      canvas.width=im.width
      canvas.height=im.height
      const fields=[...$('#guardExact').querySelectorAll('input')]
      const fillBox=()=>fields.forEach((field,i)=>field.value=Math.round(rect.box[i]*dimensions[i]))
      if(rect){
        fillBox()
        shape.value=rect.mask
        l.value=rect.start
        r.value=rect.end-1
      }
      function paint(){
        g.drawImage(im,0,0)
        go.disabled=!rect || !l.value || !r.value || !l.validity.valid || !r.validity.valid
        if(!rect){
          $('#guardInfo').textContent='请框选原片前景'
          return
        }
        const [x,y,w,h]=rect.box.map((v,i)=>v*(i%2?im.height:im.width))
        g.beginPath()
        if(shape.value==='ellipse')g.ellipse(x+w/2,y+h/2,w/2,h/2,0,0,Math.PI*2)
        else g.rect(x,y,w,h)
        g.lineWidth=Math.max(1,im.width/600)
        g.fillStyle='#78e5c245'
        g.strokeStyle='#78e5c2'
        g.fill()
        g.stroke()
        go.disabled ||= fields.some(f=>!f.value||!f.validity.valid) ||
          rect.box[0]+rect.box[2]>1.0000001 || rect.box[1]+rect.box[3]>1.0000001
        $('#guardInfo').textContent=go.disabled?'请检查选区和时段':(+r.value-l.value+1)+' 帧 · 位置固定'
      }
      l.oninput=r.oninput=shape.onchange=paint
      for(const field of fields)field.oninput=()=>{
        rect=fields.every(f=>f.value && f.validity.valid)?
          {box:fields.map((f,i)=>f.valueAsNumber/dimensions[i])}:null
        paint()
      }
      canvas.onpointerdown=e=>{
        down=normAt(canvas,e)
        canvas.setPointerCapture(e.pointerId)
      }
      canvas.onpointermove=e=>{
        if(!down)return
        const [x,y]=normAt(canvas,e),[a,b]=down
        const left=Math.round(Math.min(x,a)*width),top=Math.round(Math.min(y,b)*height)
        rect={box:[left,top,Math.round(Math.max(x,a)*width)-left,Math.round(Math.max(y,b)*height)-top]
          .map((v,i)=>v/dimensions[i])}
        fillBox()
        paint()
      }
      canvas.onpointerup=e=>{canvas.onpointermove(e);down=null}
      canvas.onpointercancel=()=>{down=null}
      paint()
      if(await prompt!=='preview' || go.disabled)return
      const start=+l.value,stop=+r.value+1,mask=shape.value
      Object.assign(rect,{start,end:stop,mask})
      const selection={sourceId:parent.id,frame:t,rect:rect.box,evidence:'manual',goal:{kind:'foreground',range:[start,stop],mask}}
      const ops=[{op:'cutout',id:parent.id,rect:rect.box,t,start,end:stop,mask}]
      const trial=await rpc('trialEdit',{base,selection,ops})
      const result=await trialReview('核对前景保护 · '+workflowFrame([start,stop])+' 帧',base,
        ops,repairStops(start,stop,t),true,trial)
      if(result!=='back')return result
    }
  }finally{im.close()}
}
