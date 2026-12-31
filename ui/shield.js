// Paint in source UV. Rust holds the pending project so removing strokes,
// scrubbing and reviewing a composite never write the active document.
async function shieldDialog(c) {
  stop()
  await chain
  const trial=await rpc('shieldStart',{base:p.revision,id:c.id})
  const media=asset(clip(c.parent).asset)
  const lo=c.start, hi=end(c)-1
  let t=clamp(T,lo,hi), view='matte', tool='protect'
  let info=c.shield, dirty=false, reading=false, activeJob=false, finished=false
  let playTimer=0, running=false, startTime=0, firstFrame=0, focus=null, line=null
  const views={matte:'保护区',source:'原片',before:'保护前',after:'保护后',composite:'合成'}
  const dialog=modal('保护前景',
    '<div id="shDesk" class="markDesk"><section>'+
      '<div class="markTabs">'+Object.entries(views).map(([key,n])=>
        '<button class="small" data-look="'+key+'">'+n+'</button>').join('')+space+
        '<button class="small" id="shZoom" title="滚轮缩放 · 按中键拖动">适应</button></div>'+
      '<div id="shStage"><div id="shPaper"><canvas id="shImage"></canvas>'+
        '<canvas id="shPaint" aria-label="在经过的物体上涂抹，按 Shift 临时切换画笔"></canvas></div></div>'+
      '<div class="shPlay"><button id="shPlay" title="播放或暂停" aria-label="播放或暂停" class="small ico">'+icon('play')+'</button>'+
        '<select id="shSpeed" aria-label="预览速度"><option value="1">1×</option><option value="0.25">¼×</option></select>'+
        markSeek(lo,hi,t)+'</div>'+
      '<div id="shStatus" role="status"></div>'+
      '<div id="shProgress" hidden><progress max="1"></progress><button class="small alt">停止</button></div>'+
      '<div id="shReport" hidden></div>'+
    '</section><aside>'+
      '<div class="markTabs"><button data-brush="protect">保护</button><button data-brush="release">擦除保护</button></div>'+
      '<label class="shSlider">半径<input id="shRadius" type="range" min="1" max="160" value="18"><output>18 px</output></label>'+
      '<label class="shSlider">柔边<input id="shSoft" type="range" min="0" max="100" value="12"><output>12%</output></label>'+
      '<label class="shEdge"><input type="checkbox" id="shEdge" checked>贴合颜色边缘</label>'+
      '<div class="shRule"></div>'+
      '<label>生效范围<select id="shScope"><option value="near">前后各 12 帧</option>'+
      '<option value="frame">仅此帧</option><option value="range">自选时段</option></select></label>'+
      '<div class="pair" id="shBounds" hidden>'+
      '<label>首帧<input id="shL" type="number" min="'+lo+'" max="'+hi+'" value="'+Math.max(lo,t-12)+'"></label>'+
      '<label>末帧<input id="shR" type="number" min="'+lo+'" max="'+hi+'" value="'+Math.min(hi,t+12)+'"></label></div>'+
      '<label class="shEdge"><input type="checkbox" id="shFollow" checked>跟随物体运动</label>'+
      '<small id="shSpan"></small>'+
      '<div class="shRule"></div><div class="markHeader"><strong id="shCount"></strong>'+
      '<button class="small alt" id="shScan">逐帧检查</button></div>'+
      '<div id="shList"></div>'+
    '</aside></div>',
    [['','取消','alt'],['apply','应用保护','primary']],true)
  const root=$('#shDesk'), stage=$('#shStage'), paper=$('#shPaper'), image=$('#shImage'), canvas=$('#shPaint')
  const go=dlg.querySelector('[data-end=apply]'), status=$('#shStatus')
  const ctx=canvas.getContext('2d'), radius=$('#shRadius'), soft=$('#shSoft')
  const scope=$('#shScope'), follow=$('#shFollow'), left=$('#shL'), right=$('#shR'), report=$('#shReport')
  let zoom=1, offset=[0,0], pan=null, pressed=false, speed=1
  const hint=()=>view==='composite'?'完整画面只供核对。回到「保护区」可继续画。':
    '沿前景涂一笔，按 Shift 擦除。滚轮放大，中键平移。单层预览在调色前显示。'
  const message=(s,warning=false)=>{
    status.textContent=s
    status.classList.toggle('shWarning',warning)
  }
  function sync(){
    go.disabled=activeJob||reading||!dirty||!!line
    root.querySelector('aside').inert=activeJob
    canvas.style.cursor=activeJob||reading?'wait':view==='composite'?'default':'crosshair'
    for(const b of root.querySelectorAll('[data-look]'))b.setAttribute('aria-pressed',b.dataset.look===view)
    for(const b of root.querySelectorAll('[data-brush]'))b.setAttribute('aria-pressed',b.dataset.brush===tool)
  }
  const span=()=>scope.value==='near'?[Math.max(lo,t-12),Math.min(hi,t+12)]:
    scope.value==='range'?[left.valueAsNumber,right.valueAsNumber]:[t,t]
  function timing(){
    $('#shBounds').hidden=scope.value!=='range'
    follow.parentElement.hidden=scope.value==='frame'
    const [a,b]=span(), ok=Number.isInteger(a)&&Number.isInteger(b)&&a>=lo&&b<=hi&&b-a<241&&a<=t&&b>=t
    $('#shSpan').textContent=ok?(a===b?'第 '+t+' 帧':a+' – '+b+' 帧 · 遇到切点或锚点停止'):
      '范围须包含当前帧，最多 241 帧。'
    $('#shSpan').classList.toggle('shWarning',!ok)
    return ok
  }
  scope.onchange=left.oninput=right.oninput=timing
  function refreshList(){
    const n=info.strokes.length
    $('#shCount').textContent='笔画 · '+n
    $('#shList').innerHTML=n?info.strokes.slice().reverse().map(m=>
      '<div><button class="small" data-anchor="'+m.t+'" title="跳到手工锚点">'+
      (m.keep?'保护':'擦除')+'　'+m.range[0]+' – '+(m.range[1]-1)+' 帧</button>'+
      '<button class="ico small" data-remove="'+esc(m.id)+'" aria-label="删除第 '+m.t+' 帧的笔画">'+icon('trash')+'</button></div>'
    ).join(''):'<small>尚未添加保护</small>'
    if(info.stale)message('原片时间已变化，有 '+info.stale+' 处保护已暂停。请在当前时段重新画。',true)
  }
  function place(){
    const factor=Math.min(stage.clientWidth/image.width,stage.clientHeight/image.height)*zoom
    const w=image.width*factor, h=image.height*factor
    const width=stage.clientWidth,height=stage.clientHeight
    offset=offset.map((x,i)=>{const v=Math.max(0,(i?h-height:w-width)/2);return clamp(x,-v,v)})
    Object.assign(paper.style,{width:w+'px',height:h+'px',left:((width-w)/2+offset[0])+'px',top:((height-h)/2+offset[1])+'px'})
    $('#shZoom').textContent=zoom===1?'适应':Math.round(zoom*100)+'%'
  }
  const observer=new ResizeObserver(place)
  observer.observe(stage)
  $('#shZoom').onclick=()=>{zoom=zoom===1?2:1;offset=[0,0];place()}
  stage.onwheel=e=>{
    e.preventDefault()
    if(line)return
    const k=clamp(zoom*(e.deltaY>0?0.8:1.25),1,8)
    const r=stage.getBoundingClientRect()
    offset=[e.clientX-r.x-r.width/2,e.clientY-r.y-r.height/2].map((u,i)=>u-(u-offset[i])*k/zoom)
    zoom=k
    place()
  }
  function overlay(pt){
    const {width:w,height:h}=canvas
    ctx.clearRect(0,0,w,h)
    const unit=w/Math.max(1,canvas.getBoundingClientRect().width)
    if(focus && focus.frame===t && view!=='composite'){
      const [x,y,u,v]=focus.rect
      ctx.strokeStyle='#ffbc62'
      ctx.lineWidth=2*unit
      ctx.strokeRect(x*w,y*h,u*w,v*h)
    }
    if(view==='composite'||!pt)return
    const r=radius.valueAsNumber*w/media.w
    const color=(line?.action||tool)==='protect'?'#74f1ce':'#ff9877'
    ctx.save()
    if(line){
      ctx.beginPath()
      for(const [x,y] of line.points)ctx.lineTo(x*w,y*h)
      ctx.lineCap=ctx.lineJoin='round'
      ctx.lineWidth=2*r
      ctx.strokeStyle=color
      ctx.globalAlpha=0.42
      ctx.stroke()
    }
    ctx.globalAlpha=1
    ctx.beginPath()
    ctx.arc(pt[0]*w,pt[1]*h,r,0,Math.PI*2)
    ctx.lineWidth=3*unit;ctx.strokeStyle='#12171a';ctx.stroke()
    ctx.lineWidth=1.5*unit;ctx.strokeStyle=color;ctx.stroke()
    ctx.restore()
  }
  function pause(){
    clearTimeout(playTimer)
    running=false
    $('#shPlay').innerHTML=icon('play')
  }
  function next(){
    if(!running||finished)return
    const elapsed=(performance.now()-startTime)*hz()*speed/1000
    const n=Math.max(t+1,firstFrame+Math.floor(elapsed))
    if(n>hi)return pause()
    seekTo(n)
  }
  const display=markDisplay(root,key=>key.view==='composite'?
    previewBitmap('appearanceFrame',{...trial,t:key.t}):
    previewBitmap('appearanceShieldView',{...trial,...key},1600),(im,key)=>{
    if(finished)return
    if(image.width!==im.width||image.height!==im.height){
      canvas.width=image.width=im.width
      canvas.height=image.height=im.height
      place()
    }
    image.getContext('2d').drawImage(im,0,0)
    image.dataset.frame=key.t
    image.dataset.view=key.view
    reading=false
    overlay()
    sync()
    if(running)playTimer=setTimeout(next,Math.max(0,startTime+(t+1-firstFrame)*1000/(hz()*speed)-performance.now()))
  },e=>{if(!finished){pause();message(e.message,true);reading=false;sync()}})
  function show(f){
    t=f
    reading=true
    timing()
    sync()
    display({view,t})
  }
  const seekTo=bindMarkSeek(root.querySelector('.markSeek'),t,show)
  root.querySelector('.markSeek').addEventListener('pointerdown',pause)
  $('#shPlay').onclick=()=>{
    if(running)return pause()
    if(activeJob||line)return
    running=true
    firstFrame=t===hi?lo:t
    startTime=performance.now()
    $('#shPlay').innerHTML=icon('pause')
    seekTo(firstFrame)
  }
  $('#shSpeed').onchange=e=>{speed=Number(e.target.value);if(running){pause();$('#shPlay').click()}}
  for(const b of root.querySelectorAll('[data-look]'))b.onclick=()=>{
    pause()
    if(view==='composite'||b.dataset.look==='composite'){zoom=1;offset=[0,0];place()}
    view=b.dataset.look
    message(hint())
    show(t)
  }
  for(const b of root.querySelectorAll('[data-brush]'))b.onclick=()=>{
    tool=b.dataset.brush
    if(view==='composite')view='matte'
    pause()
    show(t)
    message(hint())
  }
  radius.oninput=()=>radius.nextElementSibling.textContent=radius.value+' px'
  soft.oninput=()=>soft.nextElementSibling.textContent=soft.value+'%'
  async function run(fn) {
    if(activeJob||job||line)return
    pause()
    activeJob=job=true
    const progress=$('#shProgress')
    progress.hidden=false
    progress.querySelector('progress').value=0
    progress.querySelector('button').onclick=()=>rpc('cancel')
    const timer=setInterval(async()=>{
      const [n,label]=await rpc('status')
      if(!progress.hidden){progress.querySelector('progress').value=n;message(label)}
    },200)
    sync()
    try { await fn() }
    catch(e){message(e.message,true)}
    finally {
      activeJob=job=false
      progress.hidden=true
      clearInterval(timer)
      sync()
    }
  }
  function apply(command){
    return run(async()=>{
      const update=await rpc('appearanceShield',{...trial,command})
      if(finished)return
      dirty=true
      info=update.result
      report.hidden=true
      focus=null
      const span=update.applied,stops=[...new Set((update.stops||[]).filter(Boolean))]
      message(span?'生效 '+span[0]+' – '+(span[1]-1)+' 帧'+(stops.length?' · 已停止跟随，'+stops.join('、'):''):'已移除这笔保护')
      refreshList()
      view='after'
      show(t)
    })
  }
  canvas.onpointerdown=e=>{
    if(activeJob||reading||line||running)return
    if(e.button===1){e.preventDefault();pan=[e.clientX-offset[0],e.clientY-offset[1]]}
    else if(e.button===0&&view!=='composite'&&timing()&&image.dataset.frame===String(t)){
      const pt=normAt(canvas,e)
      const action=e.shiftKey?(tool==='protect'?'release':'protect'):tool
      const [start,b]=span()
      line={action,t,start,end:b+1,radius:radius.valueAsNumber,softness:soft.valueAsNumber/100,
        edges:$('#shEdge').checked,points:[pt],follow:follow.checked?'motion':'fixed'}
      focus=null
      overlay(pt)
      sync()
    } else return
    pressed=true
    canvas.setPointerCapture(e.pointerId)
  }
  canvas.onpointermove=e=>{
    if(pan){offset=[e.clientX-pan[0],e.clientY-pan[1]];place();return}
    if(running||reading||activeJob)return
    const pt=normAt(canvas,e)
    if(line)line.points.push(pt)
    overlay(pt)
  }
  canvas.onpointerup=e=>{
    if(!pressed)return
    pressed=false
    pan=null
    if(!line)return
    const command=line
    command.points.push(normAt(canvas,e))
    line=null
    overlay()
    apply(command)
  }
  canvas.onpointercancel=()=>{pressed=false;line=pan=null;overlay();sync()}
  canvas.onpointerleave=()=>{if(!line)overlay()}
  $('#shList').onclick=e=>{
    const b=e.target.closest('button')
    if(!b)return
    if(b.dataset.remove)return apply({action:'remove',stroke:b.dataset.remove})
    pause()
    seekTo(clamp(+b.dataset.anchor,lo,hi))
  }
  $('#shScan').onclick=()=>run(async()=>{
    const [start,b]=scope.value==='range'?span():[Math.max(lo,t-24),Math.min(hi,t+24)]
    const scan=await rpc('appearanceShieldScan',{...trial,start,end:b+1})
    if(finished)return
    const m=scan.protected
    const peaks=scan.temporalPeaks.slice(0,4)
    report.innerHTML='<strong>'+start+' – '+b+' 帧</strong>'+
      (m.pixels?'<span>保护区内部与原片的平均差 '+m.meanBefore+' → '+m.meanAfter+' · '+m.frames+' 帧</span>':'')+
      (peaks.length?'<div>变化较大 '+peaks.map((v,i)=>'<button class="small alt" data-peak="'+i+'">'+v.frame+' 帧</button>').join('')+'</div>':'<span>未发现相邻帧变化</span>')+
      (scan.unmatched.length?'<small>'+scan.unmatched.length+' 帧无匹配，未比较</small>':'')
    report.hidden=false
    report.onclick=e=>{
      const button=e.target.closest('[data-peak]')
      if(!button)return
      pause()
      focus=peaks[+button.dataset.peak]
      view='after'
      seekTo(focus.frame)
    }
    message('已排除 '+scan.cuts.length+' 个切点。点击帧号定位变化，正常运动也可能入选。')
  })
  message(hint())
  refreshList()
  show(t)
  const choice=await dialog
  finished=true
  observer.disconnect()
  pause()
  if(activeJob)await rpc('cancel')
  if(choice==='apply'&&dirty&&!activeJob){
    try{
      await serial(async()=>{
        const value=await commitTrial(trial)
        T=t
        accept(value)
      })
    }finally{await rpc('appearanceDismiss',trial)}
  }else await rpc('appearanceDismiss',trial)
}
