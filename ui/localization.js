// A version is reviewed against the saved timeline. Selecting a finding
// navigates to the existing language or dubbing editor for that exact line.
async function versionReview(locale=ld.locale, voice=false, filter='issues', focus=''){
  stop()
  await chain
  if(!langDesk.hidden)ldClean()
  const base=p.revision
  const data=await rpc('versionReview',{base,locale,voice})
  if(base!==p.revision)return
  const row=p.variants[data.version-1]
  const all=data.items, s=data.summary
  for(const r of all)if(r.role==='graphic'){
    r.source=asset(r.sourceAsset)?.name||r.source
    r.text=asset(r.asset)?.name||r.text
  }
  if(!s.issues&&filter==='issues')filter='all'
  const counts=[['all','全部',s.all],['issues','待核对',s.issues],['screen','画面字',s.all-s.captions-s.graphics],['speech','字幕',s.captions]]
  if(s.graphics)counts.push(['graphic','图形',s.graphics])
  if(data.voice)counts.push(['voice','待配音核对',s.voice])
  const prompt=modal('版本审阅 · '+data.locale,
    '<div id="vrPanel"><div id="vrBar"><select id="vrFilter" aria-label="筛选条目">'+
    option(counts.map(([k,label,n])=>[k,label+' · '+n]),filter)+'</select>'+
    '<input type="search" id="vrQuery" aria-label="查找文字、图片或字段" placeholder="查找文字、图片或字段">'+
    '<small id="vrSummary">缺译 '+s.missing+' · 源变更 '+s.stale+' · 手填 '+s.manual+'</small>'+
    (data.voice?'<small>配音待查 '+s.voice+'</small>':'<button class="small alt" id="vrVoice">检查配音</button>')+
    '</div><div id="vrBody"><div id="vrList" class="scroll"></div><div id="vrPreview">'+
    '<div class="obStage"><canvas></canvas></div><div class="row">'+
    '<button id="vrBefore" class="small alt" aria-pressed="false">原版</button>'+
    '<input id="vrAt" type="range" min="0" max="'+Math.max(0,dur()-1)+'" aria-label="核对帧"><time></time><button class="small alt" id="vrProof" title="按工程分辨率单独核对所选内容在当前帧的贡献">核对本帧</button></div>'+
    '<div id="vrDetail" class="scroll"></div></div></div><div class="row" id="vrFoot"><small class="cut"></small>'+space+
    '<button class="small alt" id="vrPrev">上一页</button><time></time><button class="small alt" id="vrNext">下一页</button></div></div>',
    [['','关闭'],['retry','补译缺项','alt'],['dub','配音…','alt'],['edit','校对文字','primary']],true)
  const root=$('#vrPanel'),list=$('#vrList'),detail=$('#vrDetail'),canvas=root.querySelector('canvas')
  const slider=$('#vrAt'),bar=$('#vrFoot')
  const action=k=>dlg.querySelector('[data-end="'+k+'"]')
  const labels={speech:'字幕',title:'标题',on_screen:'画面字',index:'字轨',graphic:'图形'}
  const proof=$('#vrProof'), status=bar.querySelector('small')
  let verifying=false
  const tags={assigned:'已指定',unavailable:'待核对图形',manual:'手填保护',approved:'已校对',review:'待校对',stale:'源变更',new:'缺译',indexed:'未加入'}
  let before=false,at=T,seq=0,running=false,closed=false,page=0,items=[],current=null,ids=[]
  const limit=60
  async function show(t){
    at=clamp(t,0,Math.max(0,dur()-1))
    slider.value=at
    $('#vrPreview time').textContent=at+' 帧'
    status.textContent=status.dataset.summary
    status.classList.remove('vrWarn')
    proof.hidden=!current || !data.version || current.role==='index'
    proof.disabled=verifying || !current || at<current.range[0] || at>=current.range[1]
    $('#vrBefore').setAttribute('aria-pressed',before)
    ++seq
    if(running)return
    running=true
    let turn
    do{
      turn=seq
      try{
        const frame=await previewBitmap('versionFrame',{t:at,row:before?{}:row||{},original:false},900)
        if(!closed&&seq===turn&&root.isConnected){
          canvas.width=frame.width
          canvas.height=frame.height
          canvas.getContext('2d').drawImage(frame,0,0)
          canvas.dataset.frame=at
          canvas.dataset.view=before?'base':'version'
          canvas.hidden=false
        }
        frame.close()
      }catch(e){
        if(turn===seq&&!closed){canvas.hidden=true;bar.querySelector('small').textContent=e.message}
      }
    }while(!closed&&turn!==seq&&root.isConnected)
    running=false
  }
  const selectLine=i=>{
    current=items[i]
    for(const b of list.querySelectorAll('button'))b.setAttribute('aria-current',+b.dataset.vrLine===i)
    action('edit').disabled=!current
    action('dub').hidden=current?.role!=='speech'
    if(!current){
      detail.textContent='可切换筛选条件查看其他条目。'
      show(T)
      return
    }
    const r=current
    action('edit').textContent=r.role==='graphic'?'在版本表换图':r.role==='index'?'加入语言列表':'校对文字'
    detail.innerHTML='<div class="vrMeta"><b>'+esc(labels[r.role])+'</b><span>'+qcRange(...r.range)+'</span>'+
      (r.field?'<small class="cut">'+esc(r.field)+'</small>':'')+space+
      '<small>'+esc(tags[r.state]||'')+(r.manualOnly?' · 仅手动':r.locked&&r.state==='review'?' · 已锁定':'')+'</small></div>'+
      (r.role==='graphic'?'<div class="vrImages">'+workflowPicture(r.sourceAsset)+'<span class="cut">'+esc(r.source)+'</span>'+
         icon('forward')+workflowPicture(r.asset)+'<span class="cut">'+esc(r.text)+'</span></div>':
         '<div class="vrText">'+esc(r.source)+'</div><div class="vrText translated">'+esc(r.text||'尚无译文')+'</div>')+
      (r.issues.map((f,n)=>'<button class="vrIssue" data-vr-issue="'+n+'"><time>'+qcRange(...f.range)+'</time><span>'+
        esc(f.label)+'</span></button>').join('')||'<small>未发现异常'+(r.voice==='ready'?' · 已配音':'')+'</small>')
    if(r.role==='graphic')workflowThumbs(detail)
    show(r.issues[0]?.range[0]??Math.floor((r.range[0]+r.range[1]-1)/2))
  }
  const redraw=(reset=false)=>{
    if(reset)page=0
    const query=$('#vrQuery').value.trim().toLowerCase()
    filter=$('#vrFilter').value
    items=all.filter(r=>(filter==='all'||filter==='issues'&&r.issues.length||
      filter==='voice'&&['waiting','missing','review'].includes(r.voice)||
      filter==='screen'&&!['speech','graphic'].includes(r.role)||filter===r.role)&&
      (!query||[r.source,r.text,r.field].some(t=>t?.toLowerCase().includes(query))))
    ids=items.filter(r=>r.retry).map(r=>r.id)
    action('retry').hidden=!ids.length
    action('retry').textContent='补译列表缺项与变更 · '+ids.length
    const pages=Math.ceil(items.length/limit)
    let idx=focus?items.findIndex(r=>r.id===focus):-1
    focus=''
    if(idx>=0)page=Math.floor(idx/limit)
    page=clamp(page,0,Math.max(0,pages-1))
    const begin=page*limit
    list.innerHTML=items.slice(begin,begin+limit).map((r,i)=>'<button data-vr-line="'+(i+begin)+'"><small>'+
      esc(labels[r.role])+' · '+qcRange(...r.range)+'</small><span class="cut">'+esc(r.source)+'</span>'+
      '<small class="cut '+(r.issues.length?'vrWarn':'')+'">'+esc(r.issues[0]?.label||tags[r.state])+'</small></button>').join('')||
      '<p>当前筛选下没有条目</p>'
    list.scrollTop=0
    $('#vrPrev').hidden=$('#vrNext').hidden=pages<=1
    $('#vrPrev').disabled=!page
    $('#vrNext').disabled=page+1>=pages
    bar.querySelector('time').textContent=pages>1?(page+1)+' / '+pages:''
    status.dataset.summary='当前时间线 · '+items.length+' 条'+
      (data.nested?' · 复合内容请进入后检查':'')+(data.other.length?' · 另有 '+data.other.length+' 项请在版本表检查':'')+
      (data.version?'':' · 尚未建立译版，预览原版')
    selectLine(idx>=0?idx:begin)
    list.querySelector('[aria-current=true]')?.scrollIntoView({block:'nearest'})
  }
  list.onclick=e=>{
    const b=e.target.closest('[data-vr-line]')
    if(b)selectLine(+b.dataset.vrLine)
  }
  detail.onclick=e=>{
    const b=e.target.closest('[data-vr-issue]')
    if(b)show(current.issues[b.dataset.vrIssue].range[0])
  }
  proof.onclick=async()=>{
    const ticket=seq
    verifying=proof.disabled=true
    status.textContent='正在核对所选内容…'
    try{
      const result=await rpc('versionProof',{base,locale:data.locale,t:at,id:current.id})
      if(ticket!==seq||closed)return
      const hit=result.targets[0]
      const text={same:'该项与主版本内容相同',unseen:'未见独立变化，请核对遮挡',
        unknown:'无法独立判断，请查看画面',unavailable:'版本图片缺失，需重新绑定'}
      status.textContent='第 '+at+' 帧 · '+(hit?.state==='visible'
        ?'独立变化 '+hit.pixels.toLocaleString('zh-CN')+' 像素 · 范围 ['+hit.rect.join(', ')+']'
        :hit?.reason==='image_unverified'?'本帧图片缺失、重名或内容有变，请重新绑定'
        :text[hit?.state]||'不在图层有效范围内')
      status.classList.toggle('vrWarn',!['same','visible'].includes(hit?.state))
    }catch(e){
      if(ticket===seq&&!closed)status.textContent=e.message
    }finally{
      verifying=false
      proof.disabled=!current || at<current.range[0] || at>=current.range[1]
    }
  }
  slider.oninput=()=>show(slider.valueAsNumber)
  $('#vrPrev').onclick=()=>{--page;redraw()}
  $('#vrNext').onclick=()=>{++page;redraw()}
  $('#vrBefore').onclick=()=>{before=!before;show(at)}
  if($('#vrVoice'))$('#vrVoice').onclick=()=>closeModal('voice')
  $('#vrFilter').onchange=$('#vrQuery').oninput=()=>redraw(true)
  redraw()
  const result=await prompt
  closed=true
  if(!result)return
  if(p.revision!==base)throw Error('工程已更新，请重新审阅')
  if(result==='voice')return versionReview(data.locale,true,s.captions?'voice':filter)
  if(result==='dub')return dbOpen(current.id,data.locale)
  if(result==='edit'&&current?.role==='graphic')
    return versions([], {index:data.version-1,field:current.field,t:at})
  ld.locale=data.locale
  if(langDesk.hidden)await ldOpen()
  else if(ld.state?.locale!==ld.locale)await ldLoad(true)
  if(result==='retry')return ldTranslate('pending',ids)
  if(current.role==='index')return ldIndex(current)
  ld.search=''
  ld.filter='all'
  $('#ldSearch').value=''
  $('#ldFilter').value='all'
  ld.view=!!data.version
  ldView()
  ldRender()
  await ldFocus(current.id,true)
  if(at>=current.range[0]&&at<current.range[1])seek(at)
}
