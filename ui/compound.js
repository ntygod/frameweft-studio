// Local content navigation. Only the open level is sent to WebView.
function reelMenu(c) {
  return [
    ...(c.inside?[['reelEnter', c.inside.uses>1?'编辑共享内容':'进入复合片段'],['reelFields','仅改此处的内容…'],['reelCopy','复制共享实例']]:[]),
    ...(c.sections?.length>1?[['reelPass','仅编辑这次经过…']]:[]),
    ['reelCollect','复合所选片段','Alt G'],['reelRange','按时段复合…']
  ]
}
function reelNav(c) {
  const levels=p.levels||[], last=levels.at(-1)
  const crumb=last?btn('reelUp','back','<span class="cut">'+esc(last.name)+'</span>'+(levels.some(l=>l.users>1)?'<b>共享</b>':''),
    '返回上一级 · '+[p.name,...levels.map(x=>x.name)].join(' / ')+'  Alt+↑','reelNav')+sep:''
  return crumb+(tmScope.size>1?btn('reelCollect','batch','复合','保留内部图层及时间线 · Alt G','on'):'')
}
function reelPanel(c) {
  const r=c.inside, n=r.uses, patches=Object.keys(c.swaps||{}).length
  const many=n>1||p.levels?.some(x=>x.users>1)
  return section(
    row('<h3 class="cut">'+esc(r.name)+'</h3>'+space+btn('reelRename','edit','','重命名这份内容','small'))+
    '<small>'+r.layers+' 层 · '+r.len+' 帧 · '+n+' 处引用'+(patches?' · '+patches+' 处替换':'')+'</small>'+
    btn('reelEnter','batch',many?'编辑共享内容':'进入内部时间线',many?'编辑会同步到所有关联实例':'进入后可用左下角返回','on wide')+
    pair(btn('reelFields','','仅改此处','按层替换文字、样式、素材或可见性','alt small')+
         btn('reelCopy','copy','共享副本','在后面添加另一个实例','alt small'))+
    (many||patches?btn('reelPrivate','','独立编辑此处','解除此处的关联，保留本处替换并进入内部时间线','small alt wide'):'')+
    row(btn('reelMask','','蒙版','裁切、椭圆与羽化','small')+
        btn('reelReplace','','换内容','引用其它复合片段，保留外层变换和时间','small',!p.clips.some(x=>x.inside&&x.reel!==c.reel))+
        btn('reelExpand','','展开','还原为普通图层','small'))+
    (c.sections?.length>1?btn('reelPass','','分开编辑这次经过','按播放头所在方向分开，并解除本段关联','small wide alt'):'')+
    (patches?'<small>进入共享内容时显示原始值，返回后应用此处的替换。</small>':'')
  )
}
function reelGo(id='',personal=false,point) {
  stop()
  return serial(async()=>{
    const s=await rpc('navigate',{id,t:T,base:p.revision,private:personal,point})
    accept(s)
    if(id && p.levels.some(x=>x.users>1))toast('正在编辑共享内容 · 修改将同步到关联片段')
  })
}
const reelCommit=(c,change)=>edit({op:'compound',id:c.id,t:T,change})
const reelInput=(label,key,value,extra='')=>'<label>'+label+'<input type="number" id="reel'+key+'" value="'+value+'" '+extra+'></label>'
const reelButtons=(label='应用')=>[['','取消'],['ok',label,'primary']]
async function reelFields(c) {
  const {members}=await rpc('compoundInfo',{id:c.id})
  if(c!==current()||!members.length)return
  const list=members.slice().sort((a,b)=>Number(b.field)-Number(a.field)||a.range[0]-b.range[0])
  const swaps=c.swaps||{}, draft=new Map()
  const choice=modal('仅改此处 · '+c.inside.name,
    '<div class="tmStack"><label>内部图层<select id="reelMember">'+
    list.map((m,i)=>'<option value="'+i+'">'+(swaps[m.id]?'● ':'')+esc(kinds[m.kind])+' · '+esc((m.label||m.text||asset(m.asset)?.name||'图层').slice(0,35))+'  ('+m.range.join('–')+')</option>').join('')+
    '</select></label><div id="reelDetail" class="tmStack"></div><small>只覆盖改过的属性。其它属性会继续跟随共享内容。'+(p.levels?.some(x=>x.users>1)?'为保留其它位置，上级共享片段会在此处分开。':'')+'</small></div>',
    reelButtons('应用到此处'))
  const picker=$('#reelMember'), box=$('#reelDetail')
  const show=()=>{
    const m=list[+picker.value], saved=swaps[m.id]||{}
    const val=draft.has(m.id)?draft.get(m.id):{...saved}
    const value=k=>val[k]??m[k]
    const a=asset(m.asset)
    box.innerHTML=(m.field?'<label>文字<textarea id="reelText" rows="3">'+esc(value('text'))+'</textarea></label>'+
      '<div class="tmPair">'+reelInput('字号','Size',value('size'),'min="1" step="0.5"')+
      '<label>颜色<input type="color" id="reelColor" value="'+esc(value('color'))+'"></label></div>':
      a&&['video','image','audio'].includes(m.kind)?'<label>替换素材<select id="reelAsset">'+p.assets.filter(v=>v.kind===a.kind).map(v=>'<option value="'+esc(v.id)+'" '+(v.id===value('asset')?'selected':'')+'>'+esc(v.name)+'</option>').join('')+'</select></label>':'')+
      (m.audio?reelInput('音量 %','Volume',Math.round(value('volume')*100),'min="0" max="800"'):'')+
      (m.kind==='audio'?'':'<label><input type="checkbox" id="reelHidden" '+(value('hidden')?'checked':'')+'> 隐藏这层画面</label>')+
      '<button id="reelRestore" class="small alt">恢复此层的共享值</button>'
    for(const key of ['Text','Color','Size','Asset','Volume','Hidden']){
      const el=$('#reel'+key)
      if(!el)continue
      el.oninput=()=>{
        const v=key==='Hidden'?el.checked:key==='Volume'?+el.value/100:key==='Size'?+el.value:el.value
        const k=key.toLowerCase()
        if(m[k]===v)delete val[k]
        else val[k]=v
        draft.set(m.id,val)
      }
    }
    $('#reelRestore').onclick=()=>{draft.set(m.id,{});show()}
  }
  picker.onchange=show
  show()
  if(await choice!=='ok'||c!==current())return
  const ops=[]
  for(const [member,v] of draft)if(JSON.stringify(swaps[member]||{})!==JSON.stringify(v))
    ops.push({op:'compound',id:c.id,change:{mode:'override',member,replaceValues:true,values:Object.keys(v).length?v:undefined}})
  if(ops.length)return edit(ops)
}
async function reelAction(k) {
  stop()
  await chain
  if(k==='reelUp')return reelGo()
  const c=current(), ids=tmIDs()
  if(!c)return toast('请先在时间线上选择片段')
  const r=c.inside
  if(k==='reelCollect')return edit({op:'compound',ids,change:{mode:'collect'}})
  if(k==='reelRange'){
    const range=ids.map(clip)
    if(await modal('按时段复合','<div class="tmStack"><div class="tmPair">'+
      reelInput('开始帧','Start',Math.min(...range.map(q=>q.start)),'min="0"')+
      reelInput('末帧（含）','End',lastFrame(Math.max(...range.map(end))))+
      '</div><label><input type="checkbox" id="reelAll" checked> 包含所有轨道</label><small>取消勾选只处理所选轨道和关联层。两端在切点外的内容留在原处。</small></div>',reelButtons('复合'))!=='ok')return
    return edit({op:'compound',ids:$('#reelAll').checked?[]:ids,change:{mode:'collect',start:+$('#reelStart').value,end:frameEnd($('#reelEnd'))}})
  }
  if(k==='reelPass'){
    const part=tmSection(c,T)
    if(!part||!active(c))return toast('请先定位到要独立编辑的这一次')
    const span=c.visits?.find(([a,b])=>T>=a&&T<b)||part
    const a=Math.max(span[0],part[0]),b=Math.min(span[1],part[1])
    if(await ask('仅编辑这次经过？','将在第 '+a+'–'+(b-1)+' 帧两端分开。其它经过保留原来的内容和速度。','分开此处')==='ok')
      return reelCommit(c,{mode:'pass'})
    return
  }
  if(!r)return
  if(k==='reelEnter'||k==='reelPrivate')return reelGo(c.id,k==='reelPrivate')
  if(k==='reelExpand')return reelCommit(c,{mode:'expand'})
  if(k==='reelFields')return reelFields(c)
  if(k==='reelCopy')return edit({op:'compound',id:c.id,change:{mode:'copy'}},{seek:true})
  if(k==='reelRename'){
    if(await modal('重命名共享内容','<input id="reelName" maxlength="120" value="'+esc(r.name)+'">',reelButtons())==='ok')
      return reelCommit(c,{mode:'rename',shared:true,name:$('#reelName').value})
    return
  }
  if(k==='reelReplace'){
    if(await modal('替换复合内容','<div class="tmStack"><label>使用另一份共享内容<select id="reelRef">'+p.clips.filter(v=>v.inside&&v.reel!==c.reel).map(v=>'<option value="'+esc(v.id)+'">'+esc(v.inside.name)+' · '+v.inside.len+' 帧</option>').join('')+'</select></label><small>保留外层的时间和变换，清除本实例的内部属性替换。</small></div>',reelButtons('替换'))==='ok')
      return reelCommit(c,{mode:'replace',from:$('#reelRef').value})
    return
  }
  if(k==='reelMask'){
    const fields=['左侧 %','顶部 %','宽度 %','高度 %']
    const res=await modal('复合片段蒙版','<div class="tmStack"><div class="tmPair">'+fields.map((label,i)=>reelInput(label,i,+(c.rect[i]*100).toFixed(4),'step="0.1" min="0" max="100"')).join('')+
      reelInput('羽化 · 像素','Soft',c.halo,'min="0" max="512"')+
      '<label><input id="reelEllipse" type="checkbox" '+(c.mask==='ellipse'?'checked':'')+'> 椭圆蒙版</label></div></div>',[['','取消'],['clear','清除蒙版'],['ok','应用','primary']])
    if(res)return reelCommit(c,res==='clear'?{mode:'mask'}:{mode:'mask',rect:fields.map((_,i)=>+$('#reel'+i).value/100),ellipse:$('#reelEllipse').checked,softness:+$('#reelSoft').value})
  }
}
