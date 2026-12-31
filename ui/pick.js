// The source rectangle stays editable until the chosen editor commits.
// All coordinates of cached candidates belong to exactly one frame.
const tap={ticket:0,key:'',point:null,data:null,index:0,busy:false,error:''}
const tapKey=()=>JSON.stringify([state.epoch,p.revision,T])
const tapActive=()=>mode==='pick'&&!agentKey()&&!ldPreview()&&!original
const tapData=()=>tap.key===tapKey()?tap.data:null
const tapChoice=()=>tapData()?.candidates[tap.index]

function tapBegin(){
  if(agentKey()||ldPreview())return toast('返回工作版本后点选原片')
  if(!dur())return toast('请先添加视频或图片')
  stop()
  if(agent.open)return agentToggle().then(tapBegin)
  document.body.classList.remove('hideProps','focus')
  original=false
  mode='pick'
  ++tap.ticket
  Object.assign(tap,{point:null,data:null,busy:false,error:'',pendingText:null,key:tapKey()})
  tools()
  inspector()
  refresh()
}
async function tapQuery(point,id=null,direct=false) {
  if(!tapActive())return
  const k=tapKey(), ticket=++tap.ticket
  Object.assign(tap,{point,index:0,key:k,data:null,busy:true,error:'',gesture:beginGesture('pick')})
  inspector()
  handles()
  const valid=()=>ticket===tap.ticket&&tapActive()&&tapKey()===k
  try{
    const result=await rpc('pick',{t:T,point,...(id?{id}:{})})
    if(valid()&&result.base===p.revision){tap.data=result;tap.pendingText=null;markGesture(tap.gesture,'picked')}
  }catch(e){if(valid())tap.error=e.message}
  if(ticket!==tap.ticket)return
  tap.busy=false
  if(valid()){
    inspector()
    handles()
    if(direct && tapData() && !dlg.open && !job)await tapDirect()
  }
}

// A hit is only a suggestion. Keep the inspector when multiple foreground
// layers, sources or lines could own the point. An index outranks raw strokes.
function tapDirect(){
  const {layers,candidates}=tapData()
  const top=layers.filter(it=>!['video','image'].includes(it.kind))
  if(top.length){
    if(top.length===1 && isType(clip(top[0].id)))return tapEditLayer(top[0].id)
    return
  }
  if(layers.length!==1 || candidates[0]?.role!=='text')return
  const lines=candidates.filter(x=>x.role==='text')
  const known=lines.filter(x=>['index','unread'].includes(x.evidence))
  if((known.length || lines.length)!==1)return
  tap.index=candidates.indexOf(known[0] || lines[0])
  return tapAction('tapText')
}
function tapEditLayer(id){
  const c=clip(id)
  if (!c || !tapActive() || !tapData() || readOnlyReason(c)) return scopeStopped()
  select(id)
  if(isType(c) && !c.plane?.decal && active(c))return typeStart()
  $('#controls textarea')?.select()
}
function tapOverlay(el){
  if(tap.key!==tapKey()||!tap.point)return
  const pos=([x,y])=>'left:'+100*x/p.width+'%;top:'+100*y/p.height+'%'
  let html='<i class="tapPin'+(tap.busy?' loading':'')+'" style="'+pos(tap.point)+'"></i>'
  const choice=tapChoice()
  if(choice){
    const q=choice.canvas
    html='<svg class="tapLine" viewBox="0 0 '+p.width+' '+p.height+'"><polygon vector-effect="non-scaling-stroke" points="'+
      q.map(point=>point.join(',')).join(' ')+'"/></svg>'+html+
      q.map((xy,i)=>'<i class="tapCorner" data-tap-corner="'+i+'" style="'+pos(xy)+'"></i>').join('')
  }
  el.innerHTML=html
}
function tapDown(e,a){
  const data=tapData(),item=tapChoice(),n=e.target.dataset.tapCorner
  const map=data?.source&&chartMap(data.source.canvas)
  const origin=n==null?map?.uv(a):item.quad[(+n+2)%4]
  let moved=false
  const move=m=>{
    if(!map||!item||!tapActive()||data!==tapData())return
    if(!moved&&Math.hypot(m.clientX-e.clientX,m.clientY-e.clientY)<4)return
    if(origin.some(v=>v<0||v>1))return
    moved=true
    const [x,y]=origin,[u,v]=map.uv(point(m)).map(v=>clamp(v,0,1))
    const rect=[Math.min(x,u),Math.min(y,v),Math.abs(u-x),Math.abs(v-y)]
    const q=rectCorners(rect)
    const canvas=q.map(pt=>map.at(...pt))
    if(Math.hypot(...canvas[0].map((x,i)=>x-canvas[1][i]))<5||
       Math.hypot(...canvas[1].map((x,i)=>x-canvas[2][i]))<5)return
    const choice={...item,evidence:'manual',rect,quad:q,canvas}
    if(n==null)Object.assign(choice,{role:'region',text:'',start:null,end:null,linked:null,readId:null,param:null})
    choice.point=map.at(rect[0]+rect[2]/2,rect[1]+rect[3]/2)
    data.candidates[tap.index]=choice
    tap.point=choice.point
    handles()
  }
  drag(e,move,m=>{
    if(m.type==='pointercancel'||!tapActive())return
    if(moved)inspector()
    else if(n==null)tapQuery(a)
  })
}

function tapInspect(){
  const body=$('#controls'),data=tapData(),x=tapChoice(),src=data?.source&&clip(data.source.id)
  $('#info').innerHTML=icon('pick')+'<strong>点选画面</strong>'+space+btn('select','close','','退出点选  Esc')
  const placeholder=msg=>'<div class="tapEmpty">'+icon('pick')+'<b>'+esc(msg)+'</b><small>点击文字、标识或主体。也可以双击原片，直接从画面开始编辑。</small></div>'
  if(!data){
    body.innerHTML=placeholder(tap.key!==tapKey()?'在当前帧点选':tap.busy?'正在分析局部…':tap.error||'点一下要编辑的地方')
    return
  }
  const stack=data.layers.filter(it=>clip(it.id)),top=stack.filter(it=>!['video','image'].includes(it.kind))
  const row=it=>'<button class="tapLayer" data-do="tapLayer" data-layer="'+esc(it.id)+'">'+icon(kindIcon(it.kind))+
    '<span class="cut">'+esc(name(clip(it.id)))+'</span><small>'+(it.kind==='compound'?'进入':'编辑')+' ›</small></button>'
  const kind={text:'文字',mark:'图形',inset:'画中画',region:'区域'}
  const reason={index:'文字索引',unread:'待识读',strokes:'字行轮廓',layout:'版式',color:'相邻颜色',point:'点击位置',manual:'手动范围'}
  function candidateLabel(q, i) {
    if (q.grouping === 'line') return '整行'
    if (q.grouping === 'word') return '词组'
    const number = data.candidates.filter(v => v.role === q.role).length > 1
      ? ' ' + (1 + data.candidates.slice(0,i).filter(v => v.role === q.role).length) : ''
    return esc(kind[q.role]) + number
  }
  const tabs=data.candidates.map((q,i)=>'<button class="tapOption" data-do="tapOption" data-index="'+i+'" aria-pressed="'+
    (tap.index===i)+'" title="'+esc(reason[q.evidence])+'">'+candidateLabel(q,i)+'</button>').join('')
  const video=src?.kind==='video'
  const editText=btn('tapText','patch','改文字','在此处替换或擦除文字',x?.role==='text'?'on':'alt')
  const editShape=btn('tapPlane','track','表面贴合','在这个平面上改字或贴图',x?.role==='mark'?'on':'alt')
  const editSubject=btn('tapSubject','cutout','抠主体','从点击位置提取、移动或移除主体',x?.role==='region'?'on':'alt')
  const editRegion=btn('tapBox','grid','分离图形','预览图形分离或移除效果',['inset','mark'].includes(x?.role)?'on':'alt')
  const choices=stack.filter(it=>['image','video'].includes(it.kind))
  let html=top.length?section('<b>已有图层</b><div id="tapLayers"></div>'):''
  if(src&&x){
    const from=choices.length>1?'<select id="tapSource" aria-label="分析原片">'+option(choices.map(it=>[it.id,'轨道 '+(it.track+1)+' · '+name(clip(it.id))]),src.id)+'</select>':
      '<small class="cut">'+esc(name(src))+'</small>'
    html+=section('<div class="tapSource"><b>原片</b>'+from+'</div>'+
      '<div class="tapTabs">'+tabs+'</div><div class="tapHint">'+esc(reason[x.evidence])+
      (x.text?' · '+esc(x.text):'')+'</div><small>拖动角点调整，或在画面上重新框选。</small>'+
      (data.source.catalogCurrent?'':'<small>原文字索引已失效，可重新识读。</small>'))+
      section(btn('tapKeep','text','只建文字层','先保留原片，稍后再改字','alt wide')+
        '<div class="tapEdits">'+editText+editShape+editSubject+editRegion+'</div>'+
        (video?btn('tapMatch','scan','查找其他镜头','查找相似外观，逐段确认后关联','alt wide'):''))
    if(!top.length)html+=section(row(stack.find(it=>it.id===src.id)))
  }
  body.innerHTML=html||placeholder('这里没有可见的画面层')
  for(const it of top){
    const c=clip(it.id)
    if(top.length>1 && isType(c))$('#tapLayers').append(scopeChoice(c,tapEditLayer))
    else $('#tapLayers').insertAdjacentHTML('beforeend',row(it))
  }
  if($('#tapSource'))$('#tapSource').onchange=e=>tapQuery(data.point,e.target.value)
}
async function tapAction(k,b){
  const data=tapData(),x=tapChoice()
  if(!data)return
  if(k==='tapOption'){
    tap.pendingText=null
    tap.index=+b.dataset.index
    tap.point=tapChoice().point||data.point
    inspector()
    return handles()
  }
  if(k==='tapLayer'){
    const id=b.dataset.layer
    if(isType(clip(id)))return tapEditLayer(id)
    select(id)
    if(clip(id)?.inside)return reelGo(id,false,data.point)
    return
  }
  if(!x)return
  const c=clip(data.source.id),t=T
  if(!c)return
  if(k==='tapMatch'){
    const saved=await rpc('matchChoices',{id:c.id,base:p.revision})
    if(data!==tapData()||!tapActive())return
    if(saved?.layers?.length){
      const answer=await modal('上次查找 · 第 '+saved.reference+' 帧',
        note('保留了 '+saved.layers.filter(a=>a.enabled).length+' 个已选位置和 '+saved.layers.filter(a=>a.rejected).length+' 个排除位置。可继续核对上次保存的选择，或从当前选框重新查找。'),
        [['','取消'],['new','重新查找','alt'],['resume','继续上次选择','primary']])
      if(!answer||data!==tapData())return
      if(answer==='resume')return reviewBlueprint(c,saved)
    }
    const seed={id:c.id,t,start:c.start,end:end(c),rect:x.rect,review:true}
    const result=await busy('查找相似画面',()=>rpc('motif',seed))
    if(data===tapData()&&tapActive()&&result?.layers.length)return reviewBlueprint(c,{...result,seed})
    return
  }
  if((k==='tapText'||k==='tapKeep')&&x.linked&&clip(x.linked)){
    return tapEditLayer(x.linked)
  }
  const manual=x.evidence==='manual'
  select(c.id)
  switch(k){
    case 'tapKeep':
    case 'tapText':
      return replaceDialog({...x,...tap.pendingText,direct:true,fromPick:tap.ticket,
        reserve:k==='tapKeep'||!!tap.pendingText?.reserve,
        gesture:tap.gesture?.cancelled?beginGesture('reselect'):tap.gesture,projected:!!x.projected})
    case 'tapSubject':{
      const [u,v,w,h]=x.rect
      const seed=manual?[[u,v,2],[u+w,v+h,3]]:[[...data.source.uv,1]]
      return subjectDialog(false,false,seed)
    }
    case 'tapBox':return cutBox(c,t,x.rect,x.evidence,tap.gesture)
    case 'tapPlane':return planeDialog('plane',x.quad)
  }
}
