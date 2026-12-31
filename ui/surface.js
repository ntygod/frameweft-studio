// Studio presentation and focus helpers. Editing stays with each tool.
async function projectFrameCanvas(t,quality='quarter',language) {
  const data=await rpc('frame',{t,quality,language,original:false,shared:false},true)
  const [w,h]=new Uint32Array(data,0,2)
  const canvas=document.createElement('canvas')
  canvas.width=w
  canvas.height=h
  canvas.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(data,8,w*h*4),w,h),0,0)
  return canvas
}
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)')
const lowMotion = () => reducedMotion.matches || document.body.classList.contains('lowMotion')
try {
  document.body.classList.toggle('lowMotion',localStorage.getItem('frameweft.motion')==='reduce')
  setPlaybackQuality(localStorage.getItem('frameweft.quality'))
} catch {}
const surfaceMotion = new WeakMap()
const surfaceSteps = {
  receipt: [160, { opacity: 0, translate: '0 5px' }],
  inspector: [140, { opacity: .48 }],
  shelf: [120, { opacity: 0, translate: '0 3px' }],
  entry: [160, { opacity: .25, translate: '0 4px' }],
  hover: [100, { opacity: 0 }],
}
function surfaceEnter(node, kind) {
  surfaceMotion.get(node)?.cancel()
  if (lowMotion() || node.hidden) return
  const [duration, from] = surfaceSteps[kind]
  const effect = node.animate([from, { opacity: 1, translate: '0 0' }], {
    duration, easing: 'cubic-bezier(.2,.72,.26,1)',
  })
  surfaceMotion.set(node, effect)
}

// The notification follows the actual revision. Do not time out an action
// while someone is reading it or tabbing to its button.
const receipt = $('#toast')
let toastUntil = 0, toastRemaining = 0
function pauseReceipt() {
  clearTimeout(toastTimer)
  if (toastUntil) toastRemaining = Math.max(500, toastUntil - performance.now())
  toastUntil = 0
}
function scheduleReceipt(ms = toastRemaining) {
  clearTimeout(toastTimer)
  toastRemaining = ms
  toastUntil = 0
  if (!ms || receipt.hidden || receipt.matches(':hover,:focus-within')) return
  toastUntil = performance.now() + ms
  toastTimer = setTimeout(() => {
    if (receipt.matches(':hover,:focus-within')) return
    const hide = () => { receipt.hidden = true }
    if (lowMotion()) return hide()
    const exit = receipt.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 120 })
    surfaceMotion.set(receipt, exit)
    exit.onfinish = () => { if (surfaceMotion.get(receipt) === exit) hide() }
  }, ms)
}
for (const type of ['pointerenter','focusin']) receipt.addEventListener(type, () => {
  surfaceMotion.get(receipt)?.cancel()
  pauseReceipt()
})
for (const type of ['pointerleave','focusout']) receipt.addEventListener(type, () => {
  queueMicrotask(() => scheduleReceipt())
})

function showDisplacement(x,y,text) {
  const out = $('#moveReadout')
  out.hidden = false
  out.textContent = text
  out.style.left = clamp(x+18,8,innerWidth-out.offsetWidth-8)+'px'
  out.style.top = (y>56 ? y-44 : y+24)+'px'
}

// This is a description of a change of target, not a live playhead counter.
let announcedTarget = ''
function announceTarget(c,reason) {
  const token = [state.epoch,c?.id,reason||'',mode].join('/')
  if (token===announcedTarget || playing) return
  announcedTarget = token
  surfaceEnter($('#controls'),'inspector')
  const region = $('#targetStatus')
  if (!region) return
  region.textContent = c ? name(c)+'，第 '+c.start+' 至 '+(end(c)-1)+' 帧'+
    (reason?'，当前只读':'') : '未选中图层'
}

function typeRange(c,first,last) {
  const jump = (t,label) => '<button class="timeJump" data-do="motionJump" data-frame="'+t+
    '" title="'+label+' · 第 '+t+' 帧" aria-label="定位到'+label+'，第 '+t+' 帧">'+tc(t,false)+'</button>'
  return '<div class="timeBounds">'+icon('clock')+'<span>生效范围</span>'+space+
    jump(first,'首帧')+icon('timeArrow')+jump(last,'末帧')+'</div>'
}

function studioNumber(prop,label,value,min,max,step,mark,unit='') {
  const attr = prop.startsWith('ty-') ? 'id="'+prop.slice(3)+'"' : 'data-prop="'+prop+'"'
  return '<label class="field dial" title="'+label+' · 拖动标签或输入数值">'+mark+
    '<input aria-label="'+label+'" '+attr+' type="number" value="'+round(value)+'" min="'+min+
    '" max="'+max+'" step="'+step+'">'+(unit?'<span>'+unit+'</span>':'')+'</label>'
}
function swatch(color,attribute='data-prop="color"') {
  return '<label class="swatch" title="选择文字颜色"><input type="color" aria-label="文字颜色" '+attribute+
    ' value="'+esc(color)+'"><span>'+esc(color.replace('#','').toUpperCase())+'</span>'+icon('down')+'</label>'
}
function alignButtons(align) {
  return '<div class="align" role="group" aria-label="对齐方式">'+
    ['left','center','right'].map((n,i)=>btn('align-'+n,n,'',['左对齐','居中','右对齐'][i],align===n?'on':'')).join('')+'</div>'
}
function typeWeights(weight) {
  const choices = [[300,'细体'],[400,'常规'],[500,'中等'],[600,'半粗'],[700,'粗体'],[800,'特粗'],[900,'黑体']]
  if (!choices.some(([n])=>n===weight)) choices.push([weight,weight])
  return option(choices,weight)
}
function appliedHan(c) {
  const visible = letterHitKey===p.revision+':'+T && letterBoxes._fonts?.[c.id]
  const runs = visible || c.typeset?.runs || []
  const han = runs.filter(run=>/\p{Script=Han}/u.test(c.text.slice(run.start,run.end)))
  const names = [...new Set(han.map(run=>visible?run.family:run.style?.font).filter(Boolean))]
  const missing = visible && han.some(run=>run.missing)
  const label = missing?'缺少字形':names.length?names.join('、'):visible?'待确认':'自动匹配'
  const hint = (missing?'存在未绘制的汉字':names.length?(visible?'实际绘制 · ':'局部设置 · ')+names.join('、'):'进入草稿查看已绘制字体')
  return '<span>中文字体</span><b class="cut" title="'+esc(hint)+'">'+esc(label)+'</b>'+icon('forward')
}
function titleStyle(c,fonts) {
  const f=c.finish, weight=Math.max(c.bold?700:1,f?.weight||400)
  const han = /\p{Script=Han}/u.test(c.text)
  return '<section class="titleStyle">'+row('<h3>'+(han?'整层字体':'字体')+'</h3>'+space+
    btn('plainStyle','refresh','','恢复常规字重和默认字距','small',!c.bold && !f?.tracking && weight===400))+
    '<div class="pair typeFamily"><input aria-label="字体" list="fonts" data-prop="font" value="'+
    esc(c.font)+'"><datalist id="fonts">'+option(fonts,c.font)+'</datalist>'+
    '<select aria-label="字重" title="字重" data-prop="fx-weight">'+typeWeights(weight)+'</select></div>'+
    (han?'<button data-do="editHan" id="appliedHan" title="在草稿中查看或修改中文字体">'+appliedHan(c)+'</button>':'')+
    pair(studioNumber('size','字号',c.size,1,4096,1,'Aa','px')+
      studioNumber('fx-tracking','字距',f?.tracking||0,-100,256,.5,icon('spacing'),'px'))+
    pair(swatch(c.color)+alignButtons(c.align))+'</section>'
}
function titleAppearance(c) {
  const summary=[c.outline?'描边':'',c.shadow?'阴影':'',c.backdrop?'衬底':''].filter(Boolean).join('、')
  return foldSection(c,'外观',section(row(toggle('bold','bold','','加粗',c.bold)+
    toggle('shadow','','阴影','阴影',c.shadow)+toggle('backdrop','','衬底','文字衬底',c.backdrop))+
    field('outline','描边',c.outline,0,32))+typographyControls(c),{summary:summary||'无'})
}
function titleTransform(c,times) {
  return '<section class="titleTransform">'+
    row('<h3>变换</h3>'+space+
      (times.length?btn('prevKey','back','','上一关键帧','small',!times.some(k=>k<T)):'')+
      btn('key','key','','关键帧  K',times.includes(T)?'on':'')+
      (times.length?btn('nextKey','forward','','下一关键帧','small',!times.some(k=>k>T)):'')+
      btn('reset','refresh','','还原变换','small'))+
    pair(field('x','X',keyAt(c,'x'))+field('y','Y',keyAt(c,'y')))+
    pair(studioNumber('scale','缩放',keyAt(c,'scale')*100,1,3000,1,icon('scale'),'%')+
      studioNumber('angle','旋转',keyAt(c,'angle'),-3600,3600,1,icon('refresh'),'°'))+
    (times.length?btn('unkey','','清除关键帧','固定为当前值','small pill'):'')+'</section>'
}
function titleBlend(c) {
  const opacity=round(keyAt(c,'opacity')*100)
  return foldSection(c,'混合',section(field('opacity','不透明度 %',opacity,0,100)+
    field('width','排版宽度',c.width,1,32768)),{summary:'正常 · '+opacity+'%'})
}
function layerOptions(c,b) {
  const rect=b.getBoundingClientRect()
  return menu(rect.right-210,rect.bottom+5,[
    ...(isType(c)&&!c.plane?.decal&&!screenArtwork(c)?[['editHere','编辑文字']]:[]),
    ['copy','复制图层','Ctrl+D'],['delete','删除图层','Delete'],
    null,['tab-layers','查看所有图层'],['tab-objects','查看出现范围'],
  ])
}
function trackControls(track,lane) {
  const held=!!p.manualTracks?.includes(track)
  const tool=(action,glyph,title,on=false)=>'<button data-do="'+action+'" data-track="'+track+
    '" title="'+title+'" aria-label="轨道 '+(track+1)+' · '+title+'" aria-pressed="'+on+
    '" class="ico miniTrack'+(on?' on':'')+'">'+icon(glyph)+'</button>'
  const first=p.clips[lane.first],sound=first?.kind==='audio'
  const off=first && lane.ids.every(i=>p.clips[i][p.clips[i].kind==='audio'?'muted':'hidden'])
  return '<div class="trackTools">'+(first?
    tool('trackSight',sound?off?'mute':'volume':off?'hide':'eye',
      sound?off?'恢复此轨声音':'静音此轨':off?'显示此轨所有片段':'隐藏此轨所有片段',!!off):'')+
    tool('protectTrack',held?'locked':'unlock',held?'解除轨道自动修改保护':'保护轨道，仅允许手工编辑',held)+'</div>'
}
function toggleTrackSight(track) {
  const members=p.clips.filter(c=>c.track===track)
  const key=c=>c.kind==='audio'?'muted':'hidden'
  const off=members.some(c=>!c[key(c)])
  const steps=members.filter(c=>!!c[key(c)]!==off).map(c=>({op:'set',id:c.id,t:T,values:{[key(c)]:off}}))
  if(steps.length)return edit(steps,{keep:true})
}

// Title sessions keep the same panel order and the same point in time as the
// selected title. Other kinds retain their source-specific lettering tools.
function titleDraftPanel(c) {
  const pos=(key,title,unit='',min=-100000,max=100000)=>'<label class="field">'+title+
    '<input type="number" data-pose="'+key+'" min="'+min+'" max="'+max+'" step="any" aria-label="草稿'+
    title+'">'+unit+'</label>'
  const number=(key,title,min,max,unit='')=>'<label class="field">'+title+
    '<input type="number" data-ink="'+key+'" min="'+min+'" max="'+max+'" step="any" aria-label="局部'+title+'">'+unit+'</label>'
  const label=(name,body)=>'<details><summary>'+name+'</summary><div class="tyGrid">'+body+'</div></details>'
  const span=c.visits?.find(([a,b])=>T>=a&&T<b)||[c.start,end(c)]
  return '<header>'+icon('text')+'<b>标题</b>'+space+'<span id="tyCount"></span></header>'+
    '<section class="draftContent"><div class="timeBounds">'+icon('clock')+'生效范围'+space+
    '<time>'+tc(span[0],false)+'</time>'+icon('timeArrow')+'<time>'+tc(span[1]-1,false)+'</time></div>'+
    '<textarea id="tyCopy" aria-label="文字草稿" spellcheck="false" rows="2"></textarea>'+
    '<div id="tyAlert" role="status"></div></section>'+
    '<section class="draftStyle"><div class="row"><h3>字体</h3>'+space+
    '<button type="button" id="tyClear" class="ico" title="恢复选区的图层样式" aria-label="恢复图层样式">'+icon('refresh')+'</button></div>'+
    '<div class="pair typeFamily"><input list="fonts" data-ink="font" aria-label="局部字体">'+
    '<select data-ink="weight" aria-label="局部字重"></select></div>'+
    pair(number('size','字号',1,4096,'px')+number('spacing','字距',-128,512,'px'))+
    pair(swatch(c.color,'data-ink="color"')+'<div class="align" role="group" aria-label="对齐方式">'+
      ['left','center','right'].map((key,i)=>'<button class="ico" data-place="'+key+'" aria-label="'+
        ['左对齐','居中','右对齐'][i]+'">'+icon(key)+'</button>').join('')+'</div>')+
    '</section><section class="draftTransform">'+row('<h3>变换</h3>'+space+
      '<button class="ico" id="tyResetPose" title="还原到草稿开始前的位置和对齐" aria-label="还原变换">'+icon('refresh')+'</button>')+
    pair(pos('x','X')+pos('y','Y'))+pair(pos('scale','缩放','%',1,3000)+pos('angle','旋转','°',-3600,3600))+'</section>'+
    label('外观','<button id="tyBold" aria-label="加粗" title="加粗 · Ctrl+B">'+icon('bold')+'</button>'+
      '<button id="tyItalic" aria-label="斜体" title="斜体 · Ctrl+I"><i>I</i></button>'+
      number('rise','基线',-2048,2048)+number('opacity','不透明度',0,1)+number('outline','描边',0,32)+
      '<label>描边颜色<input type="color" data-ink="stroke"></label>')+
    '<div class="fontResolution"><label id="tyHan" hidden>'+icon('language')+'中文字体<select aria-label="设置草稿中的中文字体" aria-describedby="tyFonts"></select></label>'+
    '<div id="tyFonts"></div></div>'+
    '<details><summary>段落与适配<span id="tyFit"></span></summary><div id="tyMeasure"></div>'+
    '<label>宽度适配<select data-flow="adapt">'+option([['auto','跟随图层'],['one','只缩小，不换行'],['balance','均衡换行'],['locked','固定字号与字距']],'auto')+'</select></label>'+
    '<div class="tyGrid"><label>最多行数<input data-flow="lines" type="number" min="1" max="12"></label>'+
    '<label>行距倍数<input data-flow="leading" type="number" min=".55" step=".05" max="3"></label></div></details>'
}

function currentTitleStyle(side,c,pose,v) {
  const alignment=pose?.align||c.align
  for(const el of side.querySelectorAll('[data-pose]')) {
    const key=el.dataset.pose
    if (document.activeElement!==el) el.value=round((pose?.[key]??keyAt(c,key))*(key==='scale'?100:1))
  }
  for(const b of side.querySelectorAll('[data-place]')){
    b.classList.toggle('on',b.dataset.place===alignment)
    b.setAttribute('aria-pressed',b.dataset.place===alignment)
  }
  const picker=side.querySelector('[data-ink=weight]')
  if(document.activeElement!==picker && +picker.value!==v.weight)picker.innerHTML=typeWeights(v.weight)
  side.querySelector('.swatch span').textContent=v.color.replace('#','').toUpperCase()
  $('#tyResetPose').disabled=!pose
}
function placeDraftFonts(side,signal) {
  // Keep visual and keyboard order together in a short inspector.
  const resolution=side.querySelector('.fontResolution')
  const style=side.querySelector('.draftStyle')
  const fit=resolution.nextElementSibling
  const reorder=()=>{
    if(!side.clientHeight)return
    const next=side.clientHeight<630?style:fit
    if(next===resolution.nextElementSibling)return
    if(side.moveBefore)side.moveBefore(resolution,next)
    else{
      const focused=resolution.contains(document.activeElement)?document.activeElement:null
      side.insertBefore(resolution,next)
      focused?.focus({preventScroll:true})
    }
  }
  reorder()
  const resize=new ResizeObserver(reorder)
  resize.observe(side)
  signal.addEventListener('abort',()=>resize.disconnect(),{once:true})
}
function resolvedHanFont(text,runs) {
  const label=$('#tyHan')
  if(!label)return
  const choice=label.querySelector('select')
  const han=runs.filter(r=>/\p{Script=Han}/u.test(text.slice(r.start,r.end)))
  label.hidden=!/\p{Script=Han}/u.test(text)
  if(label.hidden)return
  const names=[...new Set(han.flatMap(r=>r.family?[r.family]:[]))]
  const fallback=names.length===1 ? names[0] : ''
  const set=['Noto Serif SC','Noto Sans SC','Microsoft YaHei UI','SimSun','SimHei','KaiTi']
  const options=option([...(fallback?[]:[['',names.length?'多种字体':'待确认']]),...new Set([...names,...set])],fallback)
  if(choice.dataset.options!==options){
    choice.innerHTML=options
    choice.dataset.options=options
  }
  if(choice.value!==fallback)choice.value=fallback
  choice.title='仅对草稿中的汉字应用 · '+(names.join('、')||'暂时无法确认已绘制字体')
}
// Fit the outline to the actual ink cells in image coordinates. No selection
// geometry or text metrics are inferred from an HTML font.
function draftOutline(layout) {
  if(!layout.cells.length)return ''
  const points=layout.cells.flatMap(k=>k.q)
  const [a,b]=layout.cells.find(k=>k.q[0][0]!==k.q[1][0] || k.q[0][1]!==k.q[1][1])?.q||points
  const angle=Math.atan2(b[1]-a[1],b[0]-a[0]),u=Math.cos(angle),v=Math.sin(angle)
  const xs=points.map(([x,y])=>x*u+y*v),ys=points.map(([x,y])=>y*u-x*v)
  const scale=Math.max(.01,scaleScreen()),padX=clamp(innerWidth*.009,8,14)/scale,padY=5/scale
  const x=Math.min(...xs)-padX,y=Math.min(...ys)-padY
  return `<rect class="draftFrame" transform="rotate(${angle*180/Math.PI})" x="${x}" y="${y}"
    width="${Math.max(...xs)+padX-x}" height="${Math.max(...ys)+padY-y}"/>`
}

async function studioSettings() {
  const reduced=document.body.classList.contains('lowMotion')
  const answer=modal('工作区设置',`<div class="studioSettings">
    <label>播放分辨率<select id="startQuality">${option(qualityOptions,playbackQuality)}</select></label>
    <small>只影响播放预览，暂停和导出保留原画质。</small>
    <label>界面动效<select id="startMotion">${option([['auto','跟随系统'],['reduce','减少动效']],reduced?'reduce':'auto')}</select></label>
    <small>在这台设备上保留设置。</small></div>`,[['','取消'],['ok','保存设置','primary']])
  const quality=$('#startQuality'), motion=$('#startMotion')
  if(!await answer)return
  document.body.classList.toggle('lowMotion',motion.value==='reduce')
  setPlaybackQuality(quality.value)
  try {
    localStorage.setItem('frameweft.quality',quality.value)
    localStorage.setItem('frameweft.motion',motion.value)
  } catch { toast('无法写入本机设置，当前会话内已生效') }
}
function showStudioShortcuts(){
  const bindings=[
    ['打开视频或工程','Ctrl+O'],['新建工程','Ctrl+N'],['搜索工程或画面文字','Ctrl+F'],
    ['播放或暂停','Space'],['逐帧前进或后退','← / →'],['原片对照（按住）','O'],
    ['选择工具','V'],['点选原片文字','I'],['框选改字','R'],
    ['应用文字草稿','Ctrl+Enter'],['取消草稿或操作','Esc'],['撤销 / 重做','Ctrl+Z / Y'],
    ['保存工程','Ctrl+S'],['导出视频','Ctrl+E'],['使用指南','F1'],
  ]
  return modal('键盘快捷键','<div class="studioShortcuts">'+bindings.map(([title,keys])=>
    '<span>'+esc(title)+'</span><kbd>'+esc(keys)+'</kbd>').join('')+'</div>')
}


// Native range input for pointer capture, keyboard and accessibility. The
// surrounding ticks and samples are derived from the same inclusive range.
function frameStripMarkup(id,label) {
  return `<div class="frameStrip"><div class="frameTicks" aria-hidden="true"></div>
    <div class="frameBand" aria-hidden="true"></div><div class="frameNeedle"></div>
    <input type="range" aria-label="${esc(label)}" id="${id}" step="1">
    <div class="frameMarks"></div></div>`
}
function frameStrip(input,{read,select,live,paused=()=>false}) {
  const root=input.closest('.frameStrip'), band=root.querySelector('.frameBand')
  const ticks=root.querySelector('.frameTicks'), marks=root.querySelector('.frameMarks')
  const cache=new Map()
  let first=0, last=-1, version='', generation=0, timer, tips=[], pending=[], loading=false, layoutKey=''
  const fraction=f=>(f-first)/Math.max(1,last-first)
  const current=()=>root.isConnected && live()
  function pointAt(frame){
    const at=clamp(frame,first,last)
    root.style.setProperty('--position',100*fraction(at)+'%')
    input.value=at
    input.setAttribute('aria-valuetext',tc(at)+'，第 '+at+' 帧')
  }
  function setMarks(rows){
    tips=rows
    marks.replaceChildren()
    const width=band.clientWidth
    if(!width)return
    // A cluster has one keyboard stop. Repeated activation visits the exact
    // frames in order, including adjacent frames at compact widths.
    const groups=[]
    for(const q of [...rows].sort((a,b)=>a.t-b.t)){
      if(q.t<first || q.t>last)continue
      const x=clamp(fraction(q.t)*width,12,Math.max(12,width-12))
      let group=groups.at(-1)
      if(!group || x-group.x>=27){
        group={x,frames:[],error:false}
        groups.push(group)
      }
      group.error ||= q.level==='error'
      if(q.t!==group.frames.at(-1)?.t)group.frames.push(q)
    }
    for(const {x,frames,error} of groups){
      const b=document.createElement('button')
      b.type='button'
      b.classList.toggle('hardMark',error)
      b.style.left=x+'px'
      const many=frames.length>1
      if(many)b.dataset.count=frames.length>99?'99+':frames.length
      b.title=frames.slice(0,6).map(q=>q.label+' · '+tc(q.t)).join('\n')+
        (many?'\n共 '+frames.length+' 帧，点击依次定位':'')
      b.setAttribute('aria-label','定位到'+b.title)
      b.onclick=()=>{
        const at=frames.findIndex(q=>q.t===input.valueAsNumber)
        select(frames[(at+1)%frames.length].t)
      }
      marks.append(b)
    }
  }
  // One decode at a time. Replace the work list on a range/version change.
  // Never allow a superseded response to reach the next filmstrip.
  async function pump(){
    clearTimeout(timer)
    if(loading || !current() || !pending.length)return
    if(paused()){timer=setTimeout(pump,160);return}
    loading=true
    const {t,node,stamp}=pending.shift()
    try {
      let tile=cache.get(t)
      if(!tile){
        const src=await read(t)
        try {
          if(!src || stamp!==generation || !current())return
          tile=document.createElement('canvas')
          const scale=Math.min(1,260/Math.max(src.width,src.height))
          tile.width=Math.max(1,Math.round(src.width*scale))
          tile.height=Math.max(1,Math.round(src.height*scale))
          tile.getContext('2d').drawImage(src,0,0,tile.width,tile.height)
        }finally{ src?.close?.() }
        cache.set(t,tile)
        if(cache.size>48)cache.delete(cache.keys().next().value)
      }
      if(node.isConnected&&stamp===generation)node.replaceChildren(tile)
    } catch { node.classList.add('noTile') }
    finally {
      loading=false
      if(current()) {
        if(pending.length)timer=setTimeout(pump,24)
        else if(stamp===generation)root.dataset.ready='true'
      }
    }
  }
  function layout(){
    if(last<first || !current() || !band.clientWidth)return
    const width=band.clientWidth, length=last-first+1
    // Changing comparison mode alters track height. Keep the same sample
    // frames and in-flight decodes until the range or available width changes.
    const key=JSON.stringify([first,last,width,version])
    if(layoutKey===key)return
    layoutKey=key
    const stamp=++generation
    const count=Math.min(length,clamp(Math.round(width/(width<980?68:92)),3,16))
    ticks.replaceChildren()
    const minStep=length/(width/76)
    const steps=[1,2,5,10,...[.5,1,2,3,5,10,15,30,60,120,300,600,900,1800,3600].map(n=>Math.round(hz()*n))]
    const step=Math.max(1,steps.find(n=>n>=minStep) || Math.ceil(minStep))
    for(let t=first;t<=last;t+=step){
      if(t!==first && fraction(t)*width>width-66)break
      const label=document.createElement('time')
      label.textContent=step>=hz() && first%p.fps===0?tc(t,false).slice(0,-3):tc(t,false)
      label.style.left=100*fraction(t)+'%'
      ticks.append(label)
    }
    ticks.style.setProperty('--tick',Math.max(5,step/Math.max(1,length-1)*width/8)+'px')
    const next=[]
    delete root.dataset.ready
    band.replaceChildren()
    for(let i=0;i<count;i++){
      const t=first+Math.floor(length*(i+.5)/count)
      const node=document.createElement('div')
      node.dataset.frame=t
      if(cache.has(t))node.append(cache.get(t))
      else next.push({t,node,stamp})
      band.append(node)
    }
    pending=next
    if(!pending.length)root.dataset.ready='true'
    else timer=setTimeout(pump,100)
    setMarks(tips)
  }
  const observer=new ResizeObserver(layout)
  observer.observe(band)
  input.oninput=()=>select(input.valueAsNumber)
  return {
    pointAt,setMarks,
    setRange(a,b,key=''){
      if(key===version && a===first && b===last)return
      if(key!==version)cache.clear()
      version=key
      first=a;last=b
      input.min=a;input.max=b
      input.disabled=a===b
      layout()
    },
    close(){
      ++generation
      observer.disconnect()
      clearTimeout(timer)
      pending=[]
      cache.clear()
    },
  }
}

// Transient editing tools share one workspace shell. Only commands that are
// valid for the open draft are mounted in its rail, header and tab order.
function toolButton(id,symbol,label,text='',extra=''){
  return `<button type="button" id="${id}" class="${text?'':'ico '}${extra}" title="${esc(label)}" aria-label="${esc(label)}">${icon(symbol)}${esc(text)}</button>`
}
function toolWorkspace(kind,{title,back='返回编辑',left='',right='',rail='',help='',badge='草稿'}) {
  const head=$('#dialog .heading')
  dlg.classList.add('toolWorkspace',kind)
  head.innerHTML=`<button class="brand" id="taskBack" title="${esc(back)} · Esc" aria-label="${esc(back)}">
    <img src="/mark.png" alt="">Frameweft${icon('down')}</button>${sep+left}
    <div class="taskName">${icon('folder')}<span class="cut">${esc(p.name)}</span>
      <small id="taskBadge">${esc(badge)}</small></div>${space+right}
    <button class="ico" aria-label="操作帮助" title="操作帮助" popovertarget="taskHelp">${icon('help')}</button>
    <div id="taskHelp" popover><h3>${esc(title)}</h3>${help}</div>
    ${toolButton('taskExit','close',back+' · Esc')}`
  head.insertAdjacentHTML('afterend',`<nav class="taskRail" aria-label="${esc(title)}工具">${rail}</nav>`)
  const leave=()=>{
    const event=new Event('cancel',{cancelable:true})
    if(dlg.dispatchEvent(event))closeModal()
  }
  $('#taskExit').onclick=$('#taskBack').onclick=leave
  dlg.setAttribute('aria-label',title)
}
function toolMedia(c) {
  const media=asset(c?.asset)
  return `<div class="taskMedia">${icon('slate')}<b class="cut" title="${esc(media?.name||c?.name||p.name)}">${esc(media?.name||c?.name||p.name)}</b>
    ${sep}<small>${media?.width||p.width} × ${media?.height||p.height}　·　${rateLabel()} fps</small></div>`
}
async function sourceThumbnail(c,t){
  const a=asset(c.asset)
  if(a && (a.kind==='image'||a.kind==='video')){
    try{
      const b=await rpc('thumb',{id:a.id,t:a.kind==='image'?0:Math.max(0,tmFrame(c,t)),sourceFrame:true,
        digest:a.digest,epoch:state.epoch},true)
      if(b.byteLength)return createImageBitmap(new Blob([b],{type:'image/jpeg'}))
    }catch{ /* The source viewer also handles media without a thumbnail. */ }
  }
  return frameSource(c,t)
}
function toolPlay(button,{first,last,time,seek,alive,ready}) {
  let timer=0,running=false,origin,from
  const value=bound=>typeof bound==='function'?bound():bound
  function stop(){
    clearTimeout(timer)
    running=false
    button.innerHTML=icon('play')
    button.setAttribute('aria-pressed','false')
    button.setAttribute('aria-label','播放静音预览')
    button.title='播放静音预览 · Space'
  }
  const update=()=>{
    if(!running || !alive())return stop()
    if(ready()){
      if(time()>=value(last))return stop()
      const next=from+Math.floor((performance.now()-origin)*hz()/1000)
      if(next>time())seek(Math.min(next,value(last)))
    }
    timer=setTimeout(update,Math.max(8,400/hz()))
  }
  button.onclick=()=>{
    if(running)return stop()
    running=true
    origin=performance.now()
    from=time()>=value(last)?value(first):time()
    button.innerHTML=icon('pause')
    button.title='暂停 · Space'
    button.setAttribute('aria-pressed','true')
    button.setAttribute('aria-label','暂停')
    if(time()!==from)seek(from)
    update()
  }
  stop()
  return {stop,playing:()=>running}
}
