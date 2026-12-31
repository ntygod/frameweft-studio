// The project displayed in review is the one that will be committed.
// A retry only changes the source references, never the active document.
async function separateMark(c,t,rect,gesture) {
  stop()
  await chain
  const base=p.revision, fresh=c.kind==='video', source=fresh?c:clip(c.parent)
  let req={id:c.id,t,base,preview:true,...(fresh?{rect}:{})}
  let saved=c.slot?.recovered, issue='', range=fresh?null:[c.start,end(c)]
  try {
    while (base===p.revision) {
      let trial
      if(!saved) {
        try {
          markGesture(gesture,'requested')
          trial=await busy('提取透明图形',()=>rpc('unmix',req))
          range=trial.range
        } catch(e) {
          if(e.message.includes('已取消'))return
          issue=e.message
        }
      }
      if(saved||trial) {
        let answer
        try {
          for(;;) {
            const data=trial||{id:c.id,base,range,recovered:saved}
            answer=await markReview(data,t,!!trial,gesture)
            if(answer!=='trim')break
            const trim=await markEdges(data,t,!!trial)
            if(!trim)continue
            if(trial) {
              trial.recovered=await rpc('appearanceTrim',{...trialHandle(trial),trim})
            } else {
              trial=await rpc('unmix',{...req,trim})
              saved=null
            }
            req.trim=[...(req.trim||[]),...trim]
          }
          if(answer==='apply' && trial) {
            await serial(async()=>{
              const result=await commitTrial(trial)
              if(T<range[0] || T>=range[1])T=range[0]
              accept(result)
              markGesture(gesture,'committed')
            })
            trial=null
            return
          }
        } finally {
          if(trial) await rpc('appearanceDismiss',trialHandle(trial))
        }
        if(answer==='png')return saveMedia('layer',{id:c.id,t})
        if(answer!=='adjust')return
        issue=''
      }
      if(!range && fresh && !issue.includes('出入点')){
        const hint=await busy('定位图形时段',()=>rpc('markRange',req))
        range=hint.range
      }
      const next=await markReferences(source,rect,t,range,req.pairs,fresh,issue)
      if(!next)return
      range=next.range
      if(fresh) [req.start,req.end]=range
      req.pairs=next.pairs
      saved=null
      issue=''
    }
    toast('工程已改变，请重新选择图形')
  } finally { handles() }
}

const markSeek=(lo,hi,t)=>'<div class="markSeek"><button class="small alt" data-step="-1" aria-label="上一帧">−1</button>'+
  '<input type="range" aria-label="查看帧" min="'+lo+'" max="'+hi+'" value="'+t+'">'+
  '<button class="small alt" data-step="1" aria-label="下一帧">+1</button><output>'+t+' 帧</output></div>'

function bindMarkSeek(root,t,draw) {
  const input=root.querySelector('input[type=range]'), output=root.querySelector('output')
  function seekFrame(frame) {
    input.value=frame
    t=input.valueAsNumber
    output.textContent=t+' 帧'
    draw(t)
  }
  input.oninput=()=>seekFrame(input.valueAsNumber)
  for(const b of root.querySelectorAll('[data-step]')) b.onclick=()=>seekFrame(t+Number(b.dataset.step))
  return seekFrame
}

// Coalesce scrubbing. Only the most recent frame should reach the canvas.
function markDisplay(root,read,paint,fail) {
  let pending=null, loading=false
  return async key=>{
    pending=key
    if(loading)return
    loading=true
    while(pending && root.isConnected) {
      const wanted=pending
      pending=null
      try {
        const im=await read(wanted)
        if(!pending && root.isConnected)paint(im,wanted)
        im.close()
      }catch(e){if(!pending && root.isConnected)fail(e)}
    }
    loading=false
  }
}

async function markReferences(source,rect,t,range,pairs,fresh,issue) {
  const lo=source.start, hi=end(source)-1
  if(hi-lo<3) return toast('当前片段缺少额外的背景帧')
  let l=range?.[0]??clamp(t-1,lo+1,hi-2), r=range?range[1]-1:clamp(t+1,l+1,hi-1)
  const number=(id,value,title,lock=false)=>
    '<label>'+title+'<input id="mk'+id+'" type="number" step="1" min="'+lo+'" max="'+hi+'" value="'+value+'" '+(lock?'readonly':'')+'></label>'
  const dialog=modal('选择图形参考帧',
    '<div class="markDesk" id="mkRefs"><section><div class="markHeader"><strong>原片选区</strong><small>'+lo+' – '+hi+' 帧</small></div>'+
    '<div class="markStage"><canvas></canvas></div>'+markSeek(lo,hi,t)+
    (fresh?'<div class="row"><button class="small alt" id="mkFirst">设为首帧</button><button class="small alt" id="mkLast">设为末帧</button></div>':'')+
    '</section><aside><strong>本次出现</strong>'+
    '<div class="markPair">'+number('A',l,'首帧',!fresh)+number('B',r,'末帧',!fresh)+'</div>'+
    '<small>'+(fresh?'拖动播放头找出图形出现和消失的位置，首帧和末帧都会保留。':'保留当前图层时段，只更新提取依据。')+'</small>'+
    '<strong>两组对照</strong><div class="markPair">'+
    number('On1',pairs?.[0][0]??l,'有图形')+number('Off1',pairs?.[0][1]??Math.max(lo,l-1),'无图形')+
    number('On2',pairs?.[1][0]??r,'有图形')+number('Off2',pairs?.[1][1]??Math.min(hi,r+1),'无图形')+
    '</div><small>每组内背景应接近，两组之间底色应有明显差别。点帧号可查看画面。</small></aside></div>'+
    '<div id="mkIssue" role="status"></div>',
    [['','取消','alt'],['preview','预览提取','primary']],true)
  const root=$('#mkRefs'), canvas=root.querySelector('canvas'), status=$('#mkIssue')
  const go=dlg.querySelector('[data-end=preview]')
  const val=k=>$('#mk'+k).valueAsNumber
  const read=({t})=>frameSource(source,t)
  const draw=markDisplay(root,read,(im,{t})=>{
    const [x,y,w,h]=rect.map((v,i)=>Math.round(v*(i%2?im.height:im.width)))
    canvas.width=Math.max(1,w);canvas.height=Math.max(1,h)
    canvas.getContext('2d').drawImage(im,x,y,w,h,0,0,w,h)
    canvas.dataset.frame=t
  },e=>{status.textContent=e.message})
  const seekFrame=bindMarkSeek(root,t,f=>{t=f;draw({t:f})})
  function sync(id) {
    l=val('A'); r=val('B')
    if(id==='mkA' && Number.isInteger(l)) {
      $('#mkOn1').value=l; $('#mkOff1').value=Math.max(lo,l-1)
    }else if(id==='mkB' && Number.isInteger(r)) {
      $('#mkOn2').value=r; $('#mkOff2').value=Math.min(hi,r+1)
    }
    pairs=[[val('On1'),val('Off1')],[val('On2'),val('Off2')]]
    const valid=[l,r,...pairs.flat()].every(f=>Number.isInteger(f)&&f>=lo&&f<=hi)
    go.disabled=!valid || l>=r || pairs.some(([_,off])=>off>=l&&off<=r)
    status.textContent=!valid?'帧号超出当前片段':l>=r?'首帧应在末帧之前':go.disabled?'无图形的参考帧应在出现时段外':id?'':issue
  }
  for(const el of root.querySelectorAll('input[type=number]')) {
    el.onfocus=()=>seekFrame(el.valueAsNumber)
    el.oninput=()=>{sync(el.id); if(Number.isInteger(el.valueAsNumber))seekFrame(el.valueAsNumber)}
  }
  if(fresh) {
    $('#mkFirst').onclick=()=>{$('#mkA').value=t;sync('mkA')}
    $('#mkLast').onclick=()=>{$('#mkB').value=t;sync('mkB')}
  }
  sync()
  draw({t})
  if(await dialog==='preview')return {range:[l,r+1],pairs}
}

async function markReview(data,t,trial,gesture,approval) {
  const info=data.recovered,[l,end]=data.range,hi=end-1
  t=clamp(t,l,hi)
  const labels={art:'图形',contrast:'黑白换底',alpha:'透明度',clean:'底图',risk:'疑点',source:'原片'}
  const colors=[['grid','透明网格'],['#f1ede5','浅色'],['#151c2d','深色'],['#186961','青色']]
  const session=trialHandle(data)
  const dialog=modal(approval?.title||'核对透明图形',
    '<div class="markDesk" id="mkReview"><section><div class="markTabs">'+
    Object.entries(labels).map(([k,name])=>'<button class="small" data-view="'+k+'">'+name+'</button>').join('')+
    '</div><div class="markStage"><canvas class="markGrid" aria-label="图形预览"></canvas>'+
    '<div id="mkContrast" hidden><figure><canvas aria-label="黑底合成"></canvas><figcaption>黑底</figcaption></figure>'+
    '<figure><canvas aria-label="白底合成"></canvas><figcaption>白底</figcaption></figure></div></div>'+
    '<div class="markPalette"><span>试换背景</span>'+colors.map(([color,name])=>
      '<button class="'+(color==='grid'?'markGrid':'')+'" data-paper="'+color+'" title="'+name+'" aria-label="'+name+'" style="background-color:'+(color==='grid'?'transparent':color)+'"></button>').join('')+
    '<input type="color" value="#a33957" title="自选底色" aria-label="自选底色"></div>'+
    markSeek(l,hi,t)+'</section>'+
    '<aside><div class="markHeader"><strong>本次出现</strong><small>'+l+' – '+hi+' 帧</small></div>'+
    '<div class="markSpec">'+info.size.join(' × ')+' px · '+info.references.length+' 组背景</div>'+
    (approval?'<small>移动时间滑块，对照原片检查底图。图形与透明度显示提取的原图。确认仅对本次提案有效。</small>':
      '<small>可在画布移动、缩放或换图。透明 PNG 保留图形原始尺寸。</small>')+
    '<strong>需要查看的区域</strong>'+
    '<button class="markRisk" data-risk><i></i>无法确定 <b>'+info.unknownPixels+' px</b></button>'+
    (info.inferredPixels?'<button class="markRisk local" data-risk><i></i>邻域估计 <b>'+info.inferredPixels+' px</b></button>':'')+
    '<button class="markRisk dense" data-risk><i></i>接近不透明 <b>'+info.densePixels+' px</b></button>'+
    '<small>橙色区域保留原片，可能有残影。'+(info.inferredPixels?'蓝色区域借助附近的颜色和透明度推算。':'')+'紫色区域的底图由周围像素估计。</small>'+
    '</aside></div><div id="mkHint" role="status"></div>',
    approval?[['','返回试改'],['confirm',approval.action,'primary']]:
    [['trim',info.trimmed?'继续修边…':'修边…','alt'],...(trial?
      [['adjust','调整参考帧','alt'],['apply','应用图层','primary']]:
      [['adjust','重新提取','alt'],['png','导出透明 PNG','primary']])],true)
  const root=$('#mkReview'), canvas=root.querySelector('canvas'), status=$('#mkHint')
  const go=dlg.querySelector('.primary')
  let paper='grid', view='art', seen=false
  const images=new Map()
  const read=async (t,view)=>{
    if(!images.has(view)){
      const bytes=await rpc(trial?'appearanceMark':'markView',{...session,t,view},true)
      const blob=new Blob([bytes],{type:'image/png'})
      if(!['source','clean'].includes(view))images.set(view,blob)
      return blob
    }
    return images.get(view)
  }
  const pair=$('#mkContrast')
  const request=async ({t,view})=>{
    if(view!=='contrast')return createImageBitmap(await read(t,view==='alpha'?'art':view))
    const pngs=await Promise.all(['black','white'].map(side=>read(t,side)))
    const sides=await Promise.all(pngs.map(blob=>createImageBitmap(blob)))
    return {sides,close(){for(const im of sides)im.close()}}
  }
  const paint=markDisplay(root,request,(im,key)=>{
    canvas.hidden=key.view==='contrast'
    pair.hidden=!canvas.hidden
    if(canvas.hidden){
      pair.querySelectorAll('canvas').forEach((c,i)=>{
        const tile=im.sides[i]
        c.width=tile.width
        c.height=tile.height
        c.getContext('2d').drawImage(tile,0,0)
      })
      status.textContent='同一图形换到纯黑、纯白底。检查轮廓外的亮边、暗边和染色。背景估计请另看「底图」。'
      canvas.dataset.view=key.view
      go.disabled=!seen
      return
    }
    canvas.width=im.width;canvas.height=im.height
    const ctx=canvas.getContext('2d')
    ctx.drawImage(im,0,0)
    if(key.view==='alpha') {
      ctx.globalCompositeOperation='source-in'
      ctx.fillStyle='#fff'
      ctx.fillRect(0,0,im.width,im.height)
    }
    canvas.classList.toggle('markGrid',key.view==='art'&&paper==='grid')
    canvas.style.backgroundColor=key.view==='art'?(paper==='grid'?'transparent':paper):key.view==='alpha'?'#000':'#101217'
    canvas.dataset.view=key.view
    canvas.dataset.frame=key.t
    seen ||= key.view===(approval?'clean':'art')
    go.disabled=!seen
    markGesture(gesture,'paint')
    status.textContent=({
      art:'选择深浅不同的底色，检查轮廓、渐变和阴影。试色不会写入工程。',
      alpha:'白色表示不透明，黑色表示透明，灰色表示部分覆盖。',
      clean:'拖动查看移除原图形后的局部底图。请留意残影与闪动。',
      risk:info.inferredPixels?'蓝色为邻域估计，请在不同底色下检查残边和细节。':'橙色为缺少依据的像素，紫色为底图需要估计的位置。',
      source:'当前帧的原片选区，尚未应用编辑。'
    })[key.view]
  },e=>{status.textContent=e.message;go.disabled=true})
  function show(key) {
    view=key
    for(const b of root.querySelectorAll('button[data-view]'))b.setAttribute('aria-pressed',b.dataset.view===key)
    for(const b of root.querySelectorAll('[data-paper]'))b.setAttribute('aria-pressed',b.dataset.paper===paper&&key==='art')
    root.querySelector('.markSeek').hidden=!['clean','source'].includes(key)
    root.querySelector('.markPalette').hidden=key!=='art'
    if(view==='art'&&canvas.dataset.view==='art'&&!go.disabled){
      canvas.classList.toggle('markGrid',paper==='grid')
      canvas.style.backgroundColor=paper==='grid'?'transparent':paper
      return
    }
    go.disabled=true
    paint({view,t})
  }
  for(const b of root.querySelectorAll('button[data-view]'))b.onclick=()=>show(b.dataset.view)
  for(const b of root.querySelectorAll('[data-risk]'))b.onclick=()=>show('risk')
  for(const b of root.querySelectorAll('[data-paper]'))b.onclick=()=>{paper=b.dataset.paper;show('art')}
  root.querySelector('input[type=color]').oninput=e=>{paper=e.target.value;show('art')}
  bindMarkSeek(root,t,f=>{t=f;show(view)})
  show(approval?'clean':'art')
  return dialog
}

// Work in the untransformed layer. During a stroke the overlay is local
// feedback. On release the Rust compositor supplies the actual pixels.
async function markEdges(data,t,trial) {
  const [w,h]=data.recovered.size
  t=clamp(t,data.range[0],data.range[1]-1)
  const dialog=modal('修整图层边缘',
    '<div class="markDesk" id="mkEdges"><section><div class="markTabs">'+
    '<button class="small" data-channel="art">图形</button><button class="small" data-channel="alpha">透明度</button>'+
    '<button class="small" data-channel="clean">底图</button>'+space+
    '<button class="small" id="meLess" aria-label="缩小">−</button><output id="meZoom"></output>'+
    '<button class="small" id="meMore" aria-label="放大">+</button><button class="small" id="meFit">适应</button></div>'+
    '<div class="markStage" id="meStage"><canvas class="markGrid"></canvas><i hidden></i></div>'+
    '<div class="markPalette"><span>试换背景</span><button class="markGrid" data-paper="grid" aria-label="透明网格"></button>'+
    '<button style="background:#f1ede5" data-paper="#f1ede5" aria-label="浅色"></button>'+
    '<button style="background:#151c2d" data-paper="#151c2d" aria-label="深色"></button>'+space+
    '<small>滚轮缩放 · 按住中键平移</small></div></section>'+
    '<aside><div class="markHeader"><strong>修边画笔</strong><small>'+w+' × '+h+' px</small></div>'+
    '<div class="markTabs"><button class="small" data-tool="erase">擦除</button><button class="small" data-tool="restore">恢复</button></div>'+
    '<label>半径 <output></output><input id="meRadius" type="range" min="1" max="'+Math.min(320,Math.max(8,Math.round(Math.min(w,h)/2)))+'" value="'+clamp(Math.round(Math.min(w,h)/22),2,20)+'"></label>'+
    '<label>柔边 <output></output><input id="meSoft" type="range" min="0" max="100" value="15"></label>'+
    '<div class="row"><button class="small alt" id="meUndo">撤销</button><button class="small alt" id="meRedo">重做</button>'+
    space+'<button class="small alt" id="meReset">重置</button></div>'+
    '<small>擦除误带的背景。恢复可以找回原始提取结果。此处修边作用于本层的所有帧。</small></aside></div>'+
    '<div id="meHint" role="status"></div>',
    [['','取消'],['done','核对修边','primary']],true)
  const root=$('#mkEdges'), stage=$('#meStage'), canvas=stage.querySelector('canvas'), ring=stage.querySelector('i')
  const ctx=canvas.getContext('2d'), hint=$('#meHint'), go=dlg.querySelector('[data-end=done]')
  const radius=$('#meRadius'),soft=$('#meSoft'),undo=$('#meUndo'),redo=$('#meRedo')
  let channel='art',mode='erase',paper='grid',zoom=1,x=0,y=0,ready=false,drag=null
  const strokes=[],future=[]
  canvas.width=w;canvas.height=h
  function place() {
    const a=stage.clientWidth,b=stage.clientHeight,k=Math.min(a/w,b/h)*zoom
    const limit=(offset,size,box)=>clamp(offset,Math.min(0,box-size)/2,Math.max(0,size-box)/2)
    x=limit(x,w*k,a);y=limit(y,h*k,b)
    Object.assign(canvas.style,{width:w*k+'px',height:h*k+'px',
      left:((a-w*k)/2+x)+'px',top:((b-h*k)/2+y)+'px'})
    $('#meZoom').textContent=Math.round(k*100)+'%'
    $('#meLess').disabled=zoom<=1;$('#meMore').disabled=zoom>=12
    ring.hidden=true
  }
  function magnify(factor,event) {
    if(drag)return
    const z=clamp(zoom*factor,1,12),r=stage.getBoundingClientRect()
    const u=event?event.clientX-r.left-r.width/2:0,v=event?event.clientY-r.top-r.height/2:0
    x=u-(u-x)*z/zoom;y=v-(v-y)*z/zoom;zoom=z;place()
  }
  const observer=new ResizeObserver(place);observer.observe(stage)
  stage.onwheel=e=>{e.preventDefault();magnify(e.deltaY<0?1.3:1/1.3,e)}
  $('#meLess').onclick=()=>magnify(1/1.6)
  $('#meMore').onclick=()=>magnify(1.6)
  $('#meFit').onclick=()=>{zoom=1;x=y=0;place()}
  const labels=()=>{
    radius.previousElementSibling.textContent=radius.value+' px'
    soft.previousElementSibling.textContent=soft.value+'%'
  }
  soft.oninput=radius.oninput=labels
  function sync() {
    labels()
    root.querySelectorAll('[data-channel]').forEach(b=>b.setAttribute('aria-pressed',b.dataset.channel===channel))
    root.querySelectorAll('[data-tool]').forEach(b=>b.setAttribute('aria-pressed',b.dataset.tool===mode))
    canvas.classList.toggle('markGrid',channel==='art'&&paper==='grid')
    canvas.style.backgroundColor=channel==='art'?(paper==='grid'?'transparent':paper):channel==='alpha'?'#000':'#101217'
    ring.className=mode
    undo.disabled=!strokes.length
    redo.disabled=!future.length
    $('#meReset').disabled=!strokes.length&&!data.recovered.trimmed
    go.disabled=!strokes.length||!ready||!!drag
    if(ready)hint.textContent='第 '+t+' 帧 · '+strokes.length+' 笔 · '+
      (mode==='erase'?'擦除带入的背景，原片保留。':'恢复这一笔覆盖的原始图形。')
  }
  const paint=markDisplay(root,async key=>{
    const options={...trialHandle(data),t,view:key.channel==='alpha'?'art':key.channel}
    if(key.cut.length)options.trim=key.cut
    const png=await rpc(trial?'appearanceMark':'markView',options,true)
    return createImageBitmap(new Blob([png],{type:'image/png'}))
  },(im,key)=>{
    ctx.clearRect(0,0,w,h);ctx.drawImage(im,0,0)
    if(key.channel==='alpha') {
      ctx.globalCompositeOperation='source-in';ctx.fillStyle='#fff'
      ctx.fillRect(0,0,w,h);ctx.globalCompositeOperation='source-over'
    }
    canvas.dataset.channel=key.channel
    canvas.dataset.strokes=key.cut.length
    ready=true;sync()
  },e=>{ready=false;go.disabled=true;hint.textContent=e.message})
  const show=()=>{ready=false;sync();paint({channel,cut:strokes.slice()})}
  const add=cut=>{strokes.push(cut);future.length=0;show()}
  undo.onclick=()=>{if(strokes.length&&!drag){future.push(strokes.pop());show()}}
  redo.onclick=()=>{if(future.length&&!drag){strokes.push(future.pop());show()}}
  $('#meReset').onclick=()=>add({mode:'reset'})
  root.onclick=e=>{
    const b=e.target.closest('button')?.dataset
    if(!b||drag)return
    if(b.channel){channel=b.channel;show()}
    if(b.paper){paper=b.paper;channel='art';show()}
    if(b.tool){mode=b.tool;sync()}
  }
  const keys=e=>{
    if(!e.ctrlKey || !['z','y'].includes(e.key.toLowerCase()))return
    e.preventDefault();e.stopPropagation()
    const control=e.key.toLowerCase()==='y'||e.shiftKey?redo:undo
    control.click()
  }
  dlg.addEventListener('keydown',keys)
  function point(e) {
    const r=canvas.getBoundingClientRect(), a=stage.getBoundingClientRect()
    const u=(e.clientX-r.left)/r.width,v=(e.clientY-r.top)/r.height
    const size=2*radius.valueAsNumber*r.width/w
    ring.hidden=!!drag?.pan||u<0||u>1||v<0||v>1
    Object.assign(ring.style,{width:size+'px',height:size+'px',left:(e.clientX-a.left)+'px',top:(e.clientY-a.top)+'px'})
    return [clamp(u,0,1),clamp(v,0,1)]
  }
  function dab(pos) {
    const last=drag.points.at(-1)||pos
    if(drag.points.length>=4096 || (last!==pos && Math.hypot((pos[0]-last[0])*w,(pos[1]-last[1])*h)<0.25))return
    drag.points.push(pos)
    ctx.save()
    if(mode==='erase'&&channel!=='clean')ctx.globalCompositeOperation='destination-out'
    ctx.strokeStyle=mode==='erase'?'#ffbc62aa':'#55dfc577'
    ctx.lineCap='round';ctx.lineWidth=2*drag.radius
    ctx.beginPath();ctx.moveTo(last[0]*w,last[1]*h)
    ctx.lineTo(pos[0]*w,pos[1]*h);ctx.stroke();ctx.restore()
  }
  stage.onpointerdown=e=>{
    if(drag||e.button>1||!ready)return
    e.preventDefault()
    const p=point(e)
    if(!e.button&&ring.hidden)return
    stage.setPointerCapture(e.pointerId)
    drag=e.button?{pan:true,x:e.clientX-x,y:e.clientY-y}:
      {mode,radius:radius.valueAsNumber,softness:soft.valueAsNumber/100,points:[]}
    if(!drag.pan)dab(p)
    sync()
  }
  stage.onpointermove=e=>{
    if(drag?.pan){x=e.clientX-drag.x;y=e.clientY-drag.y;place();return}
    const p=point(e)
    if(drag)dab(p)
  }
  stage.onpointerleave=()=>{ring.hidden=true}
  stage.onpointerup=e=>{
    if(!drag)return
    const cut=drag
    if(!cut.pan)dab(point(e))
    drag=null
    if(!cut.pan)add(cut)
    else sync()
  }
  stage.onlostpointercapture=()=>{if(drag){drag=null;show()}}
  place();show()
  try { if(await dialog==='done')return strokes }
  finally { observer.disconnect();dlg.removeEventListener('keydown',keys) }
}
