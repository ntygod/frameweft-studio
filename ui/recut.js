// A cut comparison lives beside the active project. Only Rust can bind the
// two originals, solve a new appearance or publish the revision being shown.
async function openRecut(startup=false,source=''){
  stop()
  await chain
  if(agent.busy||agent.draft||job)throw Error('请先处理已有草稿或正在运行的任务')
  const opened=await rpc('recutOpen',{base:p.revision,startup,source})
  if(!opened)return
  const session=opened.session
  const call=(op,more={})=>rpc('recut'+op,{session,...more})
  const opt=(key,name,value)=>'<option value="'+esc(String(key))+'" '+(key===value?'selected':'')+'>'+esc(name)+'</option>'
  const span=r=>r?r[0]+'–'+(r[1]-1):'未指定'
  const times=c=>span([c.start,c.end])+' 帧'
  let request, dirty=false, frontTask=null
  try{
    if(!opened.old.length||!opened.current.length)throw Error('两个工程各需一条视频原片')
    let sourceId=opened.old[0].id, targetId=opened.current.find(c=>c.id===sel)?.id||opened.current[0].id
    if(opened.old.length>1||opened.current.length>1){
      const menu=(id,items,key)=>'<select id="'+id+'">'+items.map(c=>opt(c.id,c.name+' · '+times(c)+' · 轨道 '+(c.track+1),key)).join('')+'</select>'
      if(!await modal('选择对应的原片','<label>旧工程'+menu('rcFrom',opened.old,sourceId)+'</label><label>当前工程'+menu('rcTo',opened.current,targetId)+'</label>',
        [['','取消'],['ok','对比镜头','primary']]))return
      sourceId=$('#rcFrom').value
      targetId=$('#rcTo').value
    }
    let info=await busy('正在对比镜头',()=>call('Compare',{request:{sourceId,targetId},startup}))
    request=info.request
    const open=modal('从旧版迁移',
      '<div id="rcDesk"><aside id="rcNav"><div class="row"><strong>原有编辑</strong>'+space+
        '<button class="small" id="rcTemplate" title="把旧编辑另存的 .fwsteps 重新绑定到新时段">＋ 步骤</button></div>'+
        '<button class="small alt" id="rcSuggest" hidden></button><div id="rcItems"></div><div id="rcExtra"></div></aside>'+
      '<section id="rcMovie"><div id="rcTabs" class="row">'+
        '<button data-side="old">旧版</button><button data-side="before">新版原样</button><button data-side="after">试改后</button>'+
        space+'<select id="rcLocale" aria-label="试改语言" hidden></select>'+
        '<button id="rcListen" data-hear="solo" data-label="试听录音" class="small alt" hidden>试听录音</button>'+
        '<button class="small alt" id="rcDraw">框选原字</button></div>'+
        '<div id="rcBoard"><div><canvas></canvas><i hidden></i></div><span role="status"></span></div>'+
        '<div id="rcSeek" class="row"><button title="上一帧" id="rcPrev">−1</button><input type="range" aria-label="预览帧" step="1">'+
          '<button title="下一帧" id="rcNext">+1</button><output></output><button class="small alt" id="rcZoom" title="按原分辨率查看目标附近画面" hidden>局部放大</button>'+
          '<button class="small alt" id="rcFront" title="在拉正的平面上核对主文和附加图层" hidden>正视图</button></div>'+
        '<div id="rcEvidence"></div><div id="rcStats"></div></section>'+
      '<aside id="rcSide"><div id="rcDetails"></div><div id="rcLanguage"></div></aside></div>'+
      '<div id="rcBar" class="row"><span id="rcStatus" role="status"></span>'+space+
        '<button class="small alt" id="rcReviewNext" hidden></button>'+
        '<progress max="1" hidden></progress><button class="small danger" id="rcStop" hidden>停止</button></div>',
      [['','关闭'],['save','导出清单'],['trial','试迁移','primary'],['apply','采纳已核对项','primary']],true)
    dlg.classList.add('rcDialog')
    const root=$('#rcDesk'),list=$('#rcItems'),details=$('#rcDetails'),board=$('#rcBoard'),status=$('#rcStatus')
    const canvas=board.querySelector('canvas'),outline=board.querySelector('i'),seekBar=$('#rcSeek input')
    const button=id=>dlg.querySelector('footer [data-end="'+id+'"]')
    const apply=button('apply'), trial=button('trial'), save=button('save')
    const names={inherit:'已选',keep:'保留',design:'沿用图文',reject:'已排除',skip:'已跳过',matched:'待确认',review:'需核对',
      deleted:'已删除',added:'新增',pending:'未处理',inherited:'已迁移',retry:'需重试',kept:'已保留',skipped:'已跳过',rejected:'已排除',conflict:'冲突',missing:'缺少'}
    const kinds={text:'标题',caption:'字幕',patch:'画面',cutout:'前景',steps:'步骤'}
    const current=()=>info.rows.find(r=>r.id===key)
    const choice=()=>request.decisions[key]||{}
    const report=()=>result?.preview.rows.find(r=>r.id===key)
    const seen=new Set()
    const locale=$('#rcLocale'),listen=$('#rcListen')
    const changedRow=r=>r?.status==='inherited'||r?.language?.some(l=>l.status==='inherited')||
      r?.targetId&&result?.preview.relations.some(link=>link.ids.includes(r.targetId))
    // A split graphic can occupy only the two ends of its timeline clip.
    // Viewing the clean middle proves nothing about either visible visit.
    const visits=r=>r?.proof?.coverage?.visits?.length?
      r.proof.coverage.visits.map(v=>v.range):r?.range?[r.range]:[]
    const contains=(range,t)=>t>=range[0]&&t<range[1]
    const remaining=()=>result?.preview.rows.filter(changedRow).flatMap(row=>
      visits(row).filter(v=>!seen.has(v)).map(range=>({row,range})))||[]
    const reviewNext=$('#rcReviewNext')
    onClick(reviewNext,()=>{
      const next=remaining()[0]
      if(!next)return
      const {row,range}=next
      select(row.id,null,row.at!=null&&contains(range,row.at)?row.at:Math.floor((range[0]+range[1]-1)/2))
    })
    function variant(){
      const entries=report()?.language||[]
      const tags=[...new Set(entries.filter(e=>e.kind!=='term'&&['inherited','kept'].includes(e.status)).map(e=>e.locale))]
      const language=tags.includes(locale.value)?locale.value:''
      locale.innerHTML=opt('','主版本',language)+tags.map(tag=>opt(tag,tag,language)).join('')
      locale.disabled=!tags.length
    }
    locale.onchange=()=>{dbStop();show()}
    onClick(listen,()=>dbPlay(listen,{session,draftId:result.draftId,locale:locale.value,id:report().targetId}))
    let key,extra,side='before',frame=0,version=0,loading=false,changing=false,boxing=false,drag,result,painted=false,front=false
    const active=()=>dlg.open&&root.isConnected
    const note=message=>{status.textContent=message}
    function edit(values){
      if(!key)return
      const next={...choice(),...values}
      if(!next.action)next.action='pending'
      request.decisions[key]=next
      invalidate()
    }
    function invalidate(){
      dirty=true
      if(result){
        dbStop()
        result=null;seen.clear();painted=false;side='before'
        $('#rcEvidence').textContent='选择已变化，重新试迁移后核对画面。'
        const caption=$('#rcDetails p')
        if(caption)caption.textContent='调整中 · 尚未重新检查'
        variant()
        show()
      }
      refresh()
    }
    async function work(label,fn){
      if(changing||!active())return
      changing=job=true
      reviewNext.hidden=true
      root.inert=true
      dlg.querySelector('footer').inert=true
      dlg.querySelector('.heading').inert=true
      const previous=dlg.oncancel
      const halt=$('#rcStop'),meter=$('#rcBar progress')
      const cancel=()=>{note('正在停止…');halt.disabled=true;callCancel()}
      const callCancel=()=>rpc('cancel').catch(fail)
      halt.hidden=meter.hidden=halt.disabled=false
      meter.value=0
      note(label)
      halt.onclick=cancel
      dlg.oncancel=e=>{e.preventDefault();cancel()}
      let fetching=false
      const timer=setInterval(async()=>{
        if(fetching||halt.disabled)return
        fetching=true
        try{
          const [f,title]=await rpc('status')
          if(!changing||!active()||halt.disabled)return
          meter.value=f
          note((title||label)+' · '+Math.round(f*100)+'%')
        }finally{fetching=false}
      },220)
      try{await fn()}
      catch(e){note(e.message)}
      finally{
        clearInterval(timer)
        if(active()){
          dlg.oncancel=previous
          dlg.querySelector('footer').inert=dlg.querySelector('.heading').inert=root.inert=false
          halt.hidden=meter.hidden=true
        }
        changing=job=false
        if(active())actions()
      }
    }
    function onClick(node,fn){
      node.onclick=e=>{e.preventDefault();e.stopPropagation();Promise.resolve().then(fn).catch(err=>note(err.message))}
    }
    const picked=new Map(), suggest=$('#rcSuggest')
    const ready=()=>info.suggested.filter(id=>!request.decisions[id])
    onClick(suggest,()=>{
      if(picked.size) {
        for(const [id,value] of picked)if(request.decisions[id]===value)delete request.decisions[id]
        picked.clear()
        note('已撤掉批选，手动调整的项目保持不变')
      } else {
        for(const id of ready()){
          const choice={action:'inherit'}
          request.decisions[id]=choice
          picked.set(id,choice)
        }
        note('已选 '+picked.size+' 处镜头和时序对应明确的编辑。试迁移后可逐项查看。')
      }
      invalidate()
      bind()
    })
    function actions(){
      const preview=result?.preview
      const count=ready().length
      suggest.hidden=!!preview||(!picked.size&&!count)
      suggest.textContent=picked.size?'撤销批选':'批选明确对应 · '+count
      suggest.title=picked.size?'保留逐项调整的选择':'只选未处理且位置、时序均有对应的图层'
      const selected=Object.values(request.decisions).filter(d=>['inherit','keep','design'].includes(d.action)).length
      trial.disabled=!selected
      trial.classList.toggle('primary',!preview)
      trial.textContent=preview?'重新试迁移':'试迁移'+(selected?' · '+selected:'')
      apply.hidden=!preview?.changed
      const todo=remaining()
      reviewNext.hidden=changing||!todo.length
      if(todo.length)reviewNext.textContent='查看下一处 · 剩 '+todo.length+' 处'
      apply.disabled=loading||!painted||canvas.style.visibility==='hidden'||todo.length>0||!$('#rcAck')?.checked
      apply.title=todo.length?'还需查看 '+todo.length+' 处试改画面':''
    }
    function refresh(){
      const pairs=new Map(result?.preview.rows.map(v=>[v.id,v]))
      list.replaceChildren()
      for(const r of info.rows){
        const res=pairs.get(r.id)
        const d=request.decisions[r.id]?.action
        const state=res?.language?.some(v=>['conflict','retry','missing'].includes(v.status))?'conflict':
          res?.status==='inherited'&&res.proof?.status==='review'?'review':
          res?.status&&res.status!=='pending'?res.status:(d&&d!=='pending'?d:r.status)
        const chip=document.createElement('button')
        chip.dataset.id=r.id
        chip.className=state
        chip.setAttribute('aria-current',key===r.id)
        chip.title=r.label+' · '+(res?.detail||r.detail)
        const windows=visits(res),viewed=windows.filter(v=>seen.has(v)).length
        const count=viewed&&windows.length>1?' '+viewed+'/'+windows.length:''
        chip.innerHTML='<b>'+esc(r.label||kinds[r.kind])+'</b><small>'+(r.graphic?'图形':r.projected?'平面文字':kinds[r.kind])+' · '+span(r.oldRange)+'</small>'+
          '<em>'+esc(names[state]||'核对')+(viewed?'<span>已查看'+count+'</span>':'')+'</em>'
        chip.onclick=()=>select(r.id)
        list.append(chip)
      }
      if(!info.rows.length)list.innerHTML='<p>旧原片上没有可迁移的文字或前景。可添加保存的步骤。</p>'
      const shots=info.shots.filter(s=>s.status==='added'||s.status==='deleted'||!s.oldRange&&s.newRange)
      $('#rcExtra').innerHTML=shots.length?'<strong>镜头变化</strong>'+shots.map((s,i)=>
        '<button data-change="'+i+'">'+names[s.status]+' · '+span(s.newRange||s.oldRange)+' 帧</button>').join(''):''
      for(const b of $('#rcExtra').querySelectorAll('button'))b.onclick=()=>select(null,shots[+b.dataset.change])
      const p=result?.preview,s=p?.summary
      const stats=$('#rcStats'), ack=$('#rcAck')?.checked
      const linked=$('#rcLinked')
      if(linked){
        linked.hidden=!p?.linkedImages.length
        linked.textContent=p?.linkedImages.length?'新增图片引用 · '+p.linkedImages.map(x=>x.name).join('、'):''
      }
      const totals=s&&[['试改',s.applied],['复用定位',p.reusedLayers.length],['新增引用',p.linkedImages.length],['需复核',s.review],['已保留',s.kept],['需重试',s.retry],['语言待处理',s.languagePending],
        ['关联与排除',s.relations],['未选',s.pending]].filter(([,n])=>n).map(([label,n])=>label+' '+n).join(' · ')
      stats.innerHTML=s?'<span>'+(totals||'没有变化')+'</span>'+
          (p.changed?'<label><input type="checkbox" id="rcAck">已核对试改画面和提示，保留其余待办</label>':''):
          '<small>只迁移已选项。新片将重新求解位置与时序，旧蒙版、底图和抽查结论不沿用。</small>'
      if($('#rcAck')){$('#rcAck').checked=!!ack;$('#rcAck').onchange=actions}
      actions()
    }

    function position(next){
      const [a,b]=side==='old'?info.oldRange:info.newRange
      frame=clamp(Math.floor(next),a,b-1)
      seekBar.min=a
      seekBar.max=b-1
      seekBar.value=frame
      $('#rcSeek output').textContent=frame+' 帧'
      $('#rcPrev').disabled=frame===a
      $('#rcNext').disabled=frame===b-1
      show()
    }
    function select(id,shot,visit){
      dbStop()
      key=id;extra=shot
      variant()
      boxing=false
      const row=current(), r=report()
      side=shot?.status==='deleted'||(row&&!row.range&&!row.at&&row.status==='deleted')?'old':result?.preview.changed?'after':'before'
      refresh()
      bind()
      $('#rcSide').scrollTop=0
      list.querySelector('[aria-current=true]')?.scrollIntoView({block:'nearest'})
      position(visit??(side==='old'?row?.oldAt:r?.at??choice().at??row?.at)??(shot?.newRange||shot?.oldRange||info.newRange)[0])
    }
    const zoom=$('#rcZoom')
    let enlarged=false
    zoom.onclick=()=>{enlarged=!enlarged;show()}
    const frontButton=$('#rcFront')
    frontButton.onclick=()=>{front=!front;show()}
    // A carried design can be read on the old plane, the rebuilt plane and the
    // trial in front view. A front view never counts as a reviewed visit.
    function frontPlane(){
      const row=current()
      if(!row?.design||boxing)return null
      if(side==='old')return row.id
      if(side==='after')return report()?.targetId||null
      const id=choice().existing
      return p.clips.some(c=>c.id===id&&c.plane)?id:null
    }
    function focusArea(){
      const row=current()
      if(boxing||row?.kind!=='patch')return
      if(side==='old')return {focus:row.id}
      if(report()?.targetId)return {focus:report().targetId}
      const region=choice().rect??row.rect
      if(side==='before'&&region)return {region}
    }
    function box(rect){
      outline.hidden=!rect
      if(!rect)return
      const [x,y,w,h]=rect
      Object.assign(outline.style,{left:x*100+'%',top:y*100+'%',width:w*100+'%',height:h*100+'%'})
    }
    async function show(){
      if(!active())return
      const row=current(),message=board.querySelector('span')
      for(const b of $('#rcTabs').querySelectorAll('[data-side]')){
        b.disabled=b.dataset.side==='after'&&!result?.preview.changed
        b.setAttribute('aria-pressed',String(side===b.dataset.side))
      }
      const tag=side==='after'&&!locale.disabled?locale.value:''
      locale.hidden=side!=='after'||locale.disabled
      listen.hidden=!tag||!report()?.language?.some(e=>e.kind==='voice'&&e.locale===tag&&['inherited','kept'].includes(e.status))
      $('#rcDraw').hidden=!!row?.recovery||row?.bindOnly||(row?.kind!=='patch'&&!row?.graphic)||side!=='before'
      $('#rcDraw').textContent=row?.graphic?'框选图形':'框选原字'
      $('#rcDraw').setAttribute('aria-pressed',String(boxing))
      board.classList.toggle('boxing',boxing)
      const plane=frontPlane()
      frontButton.hidden=!plane
      frontButton.setAttribute('aria-pressed',String(!!(front&&plane)))
      frontButton.textContent=front&&plane?'镜头画面':'正视图'
      zoom.hidden=!focusArea()||!!(front&&plane)
      zoom.setAttribute('aria-pressed',String(enlarged&&!zoom.hidden))
      zoom.textContent=enlarged?'完整画面':'局部放大'
      box(null)
      drag=null
      ++version
      // "Viewed" records an earlier view. Never present the old image
      // as the current row, cut, language or regenerated candidate.
      if(canvas.dataset.entry!==(key||'')||canvas.dataset.side!==side||
          canvas.dataset.locale!==tag||canvas.dataset.draft!==(result?.draftId||'')||
          canvas.dataset.front!==(front&&plane?'1':'')){
        canvas.style.visibility='hidden'
      }
      if(loading)return
      loading=true
      board.setAttribute('aria-busy','true')
      apply.disabled=true
      let tick
      do{
        tick=version
        message.textContent=''
        try{
          const lang=locale.hidden?'':locale.value
          const flat=front&&frontPlane()
          const area=!flat&&enlarged&&focusArea()
          const view=flat?{front:true,plane:flat}:area
          const im=await previewBitmap('recutFrame',{session,t:frame,side,locale:lang,draftId:result?.draftId,...view},1160)
          if(tick===version&&active()){
            board.classList.toggle('detail',!!area)
            board.classList.toggle('front',!!flat)
            canvas.width=im.width;canvas.height=im.height
            canvas.getContext('2d').drawImage(im,0,0)
            canvas.dataset.frame=frame
            canvas.dataset.side=side
            canvas.dataset.locale=lang
            canvas.dataset.entry=key||''
            canvas.dataset.draft=result?.draftId||''
            canvas.dataset.front=flat?'1':''
            canvas.style.visibility='visible'
            if(side==='after'&&!flat){
              const record=report()
              painted=true
              const visit=changedRow(record)&&visits(record).find(v=>contains(v,frame))
              if(visit&&!seen.has(visit)){
                seen.add(visit)
                refresh()
              }
              actions()
            }
          }
          im.close()
          const r=current()
          const rect=choice().rect??r?.rect
          if(!area&&!flat&&rect&&side==='before'&&frame===(choice().at??r.at)&&tick===version&&!boxing){
            const mapped=await call('Box',{rect,t:frame})
            if(tick===version&&active()&&!boxing)box(mapped)
          }
        }catch(e){
          if(tick===version&&active()){message.textContent=e.message;canvas.style.visibility='hidden'}
        }
      }while(active()&&tick!==version)
      loading=false
      board.setAttribute('aria-busy','false')
      if(active())actions()
    }
    $('#rcDraw').onclick=()=>{boxing=!boxing;show();note(boxing?'在新版上拖框选中'+(current()?.graphic?'完整图形':'整行原字')+'。当前帧将作为新参考帧。':'已退出框选')}
    for(const b of $('#rcTabs').querySelectorAll('[data-side]'))b.onclick=()=>{
      dbStop()
      const sameCut=side!=='old'&&b.dataset.side!=='old'
      side=b.dataset.side
      boxing=false
      if(sameCut)return position(frame)
      const r=current()
      position((side==='old'?r?.oldAt:report()?.at??choice().at??r?.at)??(side==='old'?extra?.oldRange:extra?.newRange)?.[0]??frame)
    }
    seekBar.oninput=()=>position(+seekBar.value)
    $('#rcPrev').onclick=()=>position(frame-1)
    $('#rcNext').onclick=()=>position(frame+1)
    canvas.onpointerdown=e=>{
      if(!boxing||loading||e.button!==0||canvas.dataset.side!=='before')return
      e.preventDefault()
      canvas.setPointerCapture(e.pointerId)
      drag=normAt(canvas,e)
    }
    const region=e=>{
      const [x,y]=normAt(canvas,e)
      return [Math.min(x,drag[0]),Math.min(y,drag[1]),Math.abs(x-drag[0]),Math.abs(y-drag[1])]
    }
    canvas.onpointermove=e=>{if(drag)box(region(e))}
    canvas.onpointercancel=()=>{drag=null;box(null)}
    canvas.onpointerup=async e=>{
      if(!drag)return
      const rect=region(e),tick=version
      drag=null
      try{
        const uv=await call('Box',{rect,t:frame,toSource:true})
        if(!active()||tick!==version)return
        edit({rect:uv,at:frame})
        boxing=false
        bind()
        show()
        note('已更新选框和参考帧，请核对生效时段')
      }catch(e){box(null);note(e.message)}
    }

    async function project(){
      const id=key
      const changed=await call('Inspect',{request})
      if(!active())return
      info=changed
      select(id||info.rows[0]?.id)
    }
    const percent=v=>Math.round(v*100)+'%'
    // Name what crosses over before any trial: source, target, span, words and
    // the caption's style and place. Tracking and checks stay with each cut.
    function designPanel(r,d,range,entry){
      const offer=r.design, graphic=offer.graphic, item=graphic || offer.caption, cap=item?.content
      const target=p.clips.find(c=>c.id===d.existing&&c.plane)
      const check=entry?.design, sheet=check?.report
      const label=cap?.kind==='text'?'「'+esc(cap.text)+'」 '+esc(cap.color)+' · '+esc(cap.font||'默认字体')+(cap.bold?' · 粗体':''):
        cap?.kind==='image'?'静态图片 · '+esc(cap.asset):
        cap?.kind==='stroke'?'手绘笔画 · '+esc(cap.color)+' · '+round(cap.diameter)+' px':''
      const line=label?label+'<small>中心 '+percent(item.x)+', '+percent(item.y)+' · 宽 '+percent(item.width)+
        (item.angle?' · '+Math.round(item.angle)+'°':'')+' · 标识 '+esc(item.key)+'</small>':'—'
      const facts=[
        ['来源','旧版 '+span(r.oldRange)+' 帧'],
        ['主文',offer.kept?'保留新片原字':'「'+esc(offer.text)+'」<small>字体、字号和颜色沿用新片原字的拟合</small>'],
        [graphic?'图案':'副标题',line],
        ['新目标',target?esc(target.text||'平面文字')+' · '+span([target.start,end(target)])+' 帧':'请在上方绑定新片中已重建的平面'],
        ['范围',span(range)+' 帧'],
      ]
      const layout=d.layout||'relative'
      if(graphic)return '<div id="rcDesign"><b>沿用平面图案</b>'+
        '<dl>'+facts.map(([k,v])=>'<dt>'+k+'</dt><dd>'+v+'</dd>').join('')+'</dl>'+
        (check?.placed?'<p class="match">试改 · 图案 '+sheet.graphicPixels+' 像素 · 间距 '+sheet.clearance.toFixed(1)+' 像素</p>':'')+
        (sheet?.image?.linked?'<small>已在试改中引用旧版图片。交接时请连同该素材一起收集。</small>':
          cap.kind==='image'&&!request.linkImages?'<small>若新片中缺图，可在「同时迁移」中明确允许引用旧版图片。</small>':'')+
        '<small>使用新片的跟踪和底图。请重新检查两端、遮挡与画面边缘。</small></div>'
      return '<div id="rcDesign"><b>沿用旧版图文</b>'+
        (offer.supported?'':'<p>'+esc(offer.reason)+'</p>')+
        '<dl>'+facts.map(([k,v])=>'<dt>'+k+'</dt><dd>'+v+'</dd>').join('')+'</dl>'+
        (!offer.supported?'':offer.kept?'<small>旧版主文仍是原片印字。只加副标题，不移动新片原字</small>':
          '<label>排版<select id="rcLayout">'+opt('relative','按旧版相对位置',layout)+
          opt('fit','按新平面自动排版',layout)+'</select></label>')+
        (check?.placed?'<p class="match">试改已写入 · 两行间距 '+sheet.clearance.toFixed(1)+' 像素 · 副标题约 '+
          sheet.inkPx.caption.toFixed(1)+' 像素高</p>':'')+
        (check&&!check.placed&&target?'<button class="small alt" id="rcToFront">在正视编辑中排版</button>':'')+
        '<small>只写入文字、样式和平面内位置。新片的四角跟踪、时段、原字和取样不变，旧版跟踪、遮挡、底图和检查结论不沿用。</small></div>'
    }
    function showRelations(row){
      const rejected=new Set(info.exclusions.filter(pair=>pair.includes(row.id)).flat())
      const related=info.rows.filter(r=>r!==row && (row.objectId && r.objectId===row.objectId || rejected.has(r.id)))
      if(!related.length)return
      const links=document.createElement('details')
      links.id='rcLinks'
      links.innerHTML='<summary>旧版关联与排除 · '+related.length+' 处</summary>'
      for(const other of related){
        const b=document.createElement('button')
        b.className='small'
        b.textContent=(rejected.has(other.id)?'已排除':'同一对象')+' · '+span(other.oldRange)+' 帧'
        b.title=other.label
        b.onclick=()=>select(other.id)
        links.append(b)
      }
      details.append(links)
    }
    function bind(){
      const r=current(),d=choice(),entry=report()
      const evidence=$('#rcEvidence')
      details.replaceChildren()
      evidence.replaceChildren()
      if(!r){
        details.innerHTML=extra?'<strong>'+names[extra.status]+'镜头</strong><p>'+span(extra.oldRange||extra.newRange)+' 帧</p><p>'+
          (extra.oldRange?'旧版编辑仍可从清单查看，不会自动套用到相似镜头。':'新镜头没有旧版对应，请在主画布中选择和编辑。')+'</p>':''
        return
      }
      const range=d.range??r.range, at=d.at??r.at
      const options=r.options||[]
      const needsChoice=options.length>0 && ['review','deleted'].includes(r.status) && d.candidate==null && !d.range
      const shot=needsChoice?null:options[d.candidate??0]
      const existing=p.clips.filter(c=>r.kind==='steps'?c.kind!=='video'&&c.kind!=='audio':
        c.kind===r.kind&&objectFamily(c)===r.objectKind&&(!c.parent||c.parent===request.targetId))
      const isPrint=r.kind==='patch'&&r.objectKind==='text'
      const bindOnly=r.bindOnly
      const template=r.kind==='steps'&&request.templates[Number(r.id.slice(6))]
      const canWrite=r.text!=null&&!bindOnly
      const number=(id,label,value)=>'<label>'+label+'<input type="number" step="1" id="'+id+'" value="'+(value??'')+'" min="'+info.newRange[0]+'" max="'+(info.newRange[1]-1)+'"></label>'
      const action=d.action||'pending'
      const field=entry?.field&&entry.field!==r.field?r.field+' → '+entry.field:r.field
      details.innerHTML='<strong>'+esc(r.label||kinds[r.kind])+
        (field?'<small>模板字段 · '+esc(field)+'</small>':'')+
        '</strong><p>'+esc(entry?.detail||r.detail)+'</p>'+
        (r.recovery?'<p>新版图形出现 '+r.recovery.visits.length+' 次'+(r.recovery.visits.length>1?'，间隔保留原画面':'')+'</p><div class="row wrap">'+
          r.recovery.visits.map(v=>'<button class="small alt" data-visit="'+v[0]+'">'+span(v)+' 帧</button>').join('')+'</div>':'')+
        (options.length>1?'<div id="rcContexts"><small>对照新版 · 查看不会选择</small>'+options.map(({newRange:[start,end]},i)=>
          '<div><b>'+span([start,end])+'</b>'+[[start-1,'前'],[Math.floor((start+end)/2),'看'],[end,'后']].map(([t,label])=>
            '<button class="small alt" data-context-frame="'+t+'" aria-label="候选 '+(i+1)+' '+({前:'切入前',看:'镜头内',后:'切出后'})[label]+'"'+
              (t<info.newRange[0]||t>=info.newRange[1]?' disabled':'')+'>'+label+'</button>').join('')+'</div>'
        ).join('')+'</div>':'')+
        (options.length?'<label>新镜头<select id="rcCandidate">'+(needsChoice?'<option value="" selected disabled>选择对应镜头…</option>':'')+
          options.map((o,i)=>opt(i,span(o.newRange)+' 帧 · '+(o.timeStatus==='aligned'?'时序对应':'需定时'),needsChoice?'':d.candidate??0)).join('')+'</select></label>':'')+
        '<div class="pair">'+number('rcIn','开始帧',range?.[0])+number('rcOut','结束帧（含）',range?range[1]-1:null)+'</div>'+
        '<div class="pair">'+number('rcAt','参考帧',at)+'<button id="rcAnchor" class="small alt">用当前帧</button></div>'+
        (canWrite?'<label>新版文字<textarea rows="1" id="rcText" placeholder="'+(isPrint?'留空擦除':'')+'"></textarea></label>':'')+
        (isPrint&&!bindOnly?'<label>原片印字<textarea rows="1" id="rcOriginal"></textarea></label>':'')+
        (template?'<p>步骤将按新时段重新绑定。原时段 '+span(template.oldRange)+' 帧</p>':'')+
        (existing.length?'<label>绑定新版已有图层<select id="rcExisting">'+opt('','不绑定',d.existing||'')+
          existing.map(c=>opt(c.id,(c.text||kinds[c.kind]||c.kind)+(c.plane?' · 平面':'')+' · '+span([c.start,end(c)]),d.existing)).join('')+'</select></label>':'')+
        '<label>处理方式<select id="rcChoice">'+[['pending','暂未决定'],...(bindOnly?[]:[['inherit','迁移到新版']]),
          ...(r.design?.graphic?[['design','沿用平面图案']]:r.design?.supported?[['design','沿用旧版图文']]:[]),
          ...(existing.length||template?[['keep','保留新版已有值']]:[]),['skip','本次跳过'],['reject','排除此处对应']].map(([a,b])=>opt(a,b,action)).join('')+'</select></label>'+
        (r.design?designPanel(r,d,range,entry):'')+
        '<div class="row"><button class="small alt" id="rcReset">还原建议</button>'+space+
        '<button id="rcUse" class="small alt">'+(bindOnly?'绑定后继续':'确认并继续')+'</button></div>'
      if(r.recovery){
        $('#rcIn').closest('.pair').hidden=true
        $('#rcAt').closest('.pair').hidden=true
        for(const b of details.querySelectorAll('[data-visit]'))b.onclick=()=>{
          side=result?.preview.changed?'after':'before'
          position(+b.dataset.visit)
        }
      }
      if(canWrite)$('#rcText').value=d.text??(r.preserve?d.original??r.text:r.text)
      if($('#rcOriginal'))$('#rcOriginal').value=d.original??r.original??''
      showRelations(r)
      for(const b of details.querySelectorAll('[data-context-frame]'))b.onclick=()=>{
        dbStop()
        side='before'
        front=enlarged=boxing=false
        position(+b.dataset.contextFrame)
      }
      if(shot){
        const score=Number.isFinite(shot.score)?' · 相似度 '+Math.round(shot.score*100)+'%':''
        $('#rcCandidate').title='仅用于建议'+score
      }
      if(entry){
        const proof=entry.proof
        const local=proof?.region, worst=proof?.repair?.worstFrames||[]
        const warn=proof?.repair?.reviewFrames>0
        evidence.innerHTML=(local?'<b class="'+(local.status==='matched'?'match':'')+'">轮廓相似度 '+Math.round(local.score*100)+'% · '+esc(local.reason)+'</b>':
          '<b>'+esc(entry.detail)+'</b>')+
          (proof?.repair?'<small>补底检查 '+proof.repair.total+' 帧'+(warn?' · 待复核 '+proof.repair.reviewFrames+' 帧':'')+
            (proof.repair.framesWithEstimates?' · 含推算 '+proof.repair.framesWithEstimates+' 帧':'')+
            (proof.repair.temporal?.samples===0?' · 闪变未判断':'')+
            worst.slice(0,3).map(s=>'<button title="'+esc(s.reason)+'" class="small" data-sample="'+s.t+'">闪变 '+s.t+' 帧</button>').join('')+'</small>':'')+
          (proof?'<div>'+proof.samples.map(item=>'<button class="small" data-sample="'+item.frame+'">'+item.frame+' 帧</button>').join('')+'</div>'+
            '<small>抽查 '+proof.uniqueFrames+' 帧 · '+esc(proof.risks?.[0]?.label||'请检查字形、边缘与前景')+'</small>':'')+
          (entry.language||[]).map(l=>'<small class="'+(['inherited','kept'].includes(l.status)?'match':'')+'">'+esc(l.locale)+' · '+({voice:'录音',text:'译文',term:'术语',graphic:'图形'}[l.kind]||'')+' · '+esc(l.detail)+'</small>').join('')+
          (result.preview.relationIssue?'<small>'+esc(result.preview.relationIssue)+'</small>':'')
        for(const b of evidence.querySelectorAll('button'))b.onclick=()=>{side='after';boxing=false;position(+b.dataset.sample)}
        evidence.scrollTop=0
      }else if(r.recovery){
        evidence.textContent='新版参考帧 '+r.recovery.pairs.map(([on,off])=>on+' → 露底 '+off).join('、')
      }else if(shot){
        evidence.textContent='旧版 '+span(r.oldRange)+' → 新版 '+span(range)+' 帧 · '+
          (shot.timeStatus==='aligned'?'按新镜头重新定位':'请指定新版时段，旧轨迹不沿用')
      }
      if($('#rcCandidate'))$('#rcCandidate').onchange=()=>{
        edit({candidate:+$('#rcCandidate').value,range:undefined,at:undefined,rect:undefined,existing:undefined,action:'pending'})
        work('更新对应',project)
      }
      // A displayed number that did not become part of the request must
      // never leave the previous binding eligible for adoption.
      const timing=(fields,message='')=>{
        for(const el of fields)el.ariaInvalid=message?'true':null
        const invalid=!!details.querySelector('[aria-invalid=true]')
        $('#rcUse').disabled=invalid
        const action=$('#rcChoice')
        for(const option of action.options){
          if(['inherit','keep','design'].includes(option.value))option.disabled=invalid
        }
        if(message){
          if(['inherit','keep','design'].includes(choice().action)){
            action.value='pending'
            edit({action:'pending'})
          }
          note(message+'，更正后请重新确认此项')
        }
      }
      for(const field of [$('#rcIn'),$('#rcOut'),$('#rcAt')])
        field.oninput=()=>{if(result)invalidate()}
      const updateRange=e=>{
        const a=$('#rcIn').valueAsNumber,b=$('#rcOut').valueAsNumber
        if(!Number.isInteger(a)||!Number.isInteger(b)||a>b||a<info.newRange[0]||b>=info.newRange[1]){
          timing([e?.target||$('#rcIn')],'请填写新版原片内的完整时段')
          return false
        }
        const f=$('#rcAt').valueAsNumber
        const newAt=Number.isInteger(f)&&f>=a&&f<=b?f:Math.floor((a+b)/2)
        $('#rcAt').value=newAt
        timing([$('#rcIn'),$('#rcOut'),$('#rcAt')])
        edit({range:[a,b+1],at:newAt})
        side='before'
        position(newAt)
        return true
      }
      $('#rcIn').onchange=$('#rcOut').onchange=updateRange
      $('#rcAt').onchange=()=>{
        const t=$('#rcAt').valueAsNumber
        if(Number.isInteger(t)&&t>=info.newRange[0]&&t<info.newRange[1]){
          timing([$('#rcAt')])
          edit({at:t,rect:undefined})
          side='before'
          position(t)
        }else timing([$('#rcAt')],'参考帧超出原片')
      }
      $('#rcAnchor').onclick=()=>{
        if(side==='old')return note('先切到新版选择参考帧')
        $('#rcAt').value=frame;$('#rcAt').onchange()
      }
      if(canWrite)$('#rcText').oninput=e=>edit({text:e.target.value})
      if($('#rcOriginal'))$('#rcOriginal').oninput=e=>{
        if(canWrite&&r.preserve&&choice().text==null)$('#rcText').value=e.target.value
        edit({original:e.target.value})
      }
      if($('#rcExisting'))$('#rcExisting').onchange=e=>{
        const c=existing.find(v=>v.id===e.target.value)
        const keepDesign=choice().action==='design'&&c?.plane
        edit({existing:c?.id,action:c&&!template?(keepDesign?'design':'keep'):'pending',range:c?[c.start,end(c)]:undefined,
          at:c?c.start:undefined,layout:keepDesign?choice().layout:undefined,...anchorOn(keepDesign&&c)})
        select(key)
      }
      function checkMatch(){
        if(!needsChoice||choice().range)return true
        note('有不确定的对应。请在「新镜头」中明确选择，或手动指定新版时段。')
        $('#rcCandidate').focus()
        return false
      }
      const rebuilt=()=>p.clips.find(c=>c.id===choice().existing&&c.plane)
      // Check a carried design at the matched old reference frame when it lies
      // on the bound plane, rather than at the plane's first frame.
      const anchorOn=c=>c&&Number.isInteger(r.at)&&r.at>=c.start&&r.at<end(c)?{at:r.at}:{}
      $('#rcChoice').onchange=e=>{
        const value=e.target.value
        // Binding a rebuilt plane also specifies its exact span. Direct the
        // user there first, without accepting a suggested shot on their behalf.
        if(value==='design'&&!rebuilt()){
          e.target.value=choice().action||'pending'
          note('请先在「绑定新版已有图层」中选择新片中已重建的平面')
          $('#rcExisting')?.focus()
          return
        }
        if((value==='inherit'||value==='design')&&!checkMatch()){
          e.target.value=choice().action||'pending'
          return
        }
        const layout=r.design?.graphic?'graphic':choice().layout||'relative'
        const more={action:value,layout:value==='design'?layout:undefined,...anchorOn(value==='design'&&rebuilt())}
        edit(more)
        bind()
        if(more.at!=null&&side!=='old')position(more.at)
      }
      if($('#rcLayout'))$('#rcLayout').onchange=e=>edit({layout:e.target.value})
      // Leave this unapplied row to the front view, with the carried words
      // as an uncommitted draft on the rebuilt plane. Cancel there changes nothing.
      if($('#rcToFront'))onClick($('#rcToFront'),()=>{
        const c=rebuilt(),hits=motionIndex(c).hits
        const tracked=f=>Number.isFinite(f)&&f>=c.start&&f<end(c)&&hits.has(tmFrame(c,f))
        let t=[d.at,r.at,frame].find(tracked)
        for(let f=c.start;t==null&&f<end(c);f++)if(tracked(f))t=f
        if(t==null)return note('新片平面没有可编辑的跟踪帧，请先校准四角')
        const offer=r.design
        frontTask={id:c.id,t,prefill:{values:offer.kept?{}:{text:offer.text},artwork:offer.caption?[offer.caption]:[]}}
        closeModal('front')
      })
      onClick($('#rcReset'),()=>{
        delete request.decisions[key]
        invalidate()
        return work('恢复建议',project)
      })
      onClick($('#rcUse'),()=>{
        const d=choice()
        if(!d.action||d.action==='pending'){
          if(bindOnly&&!d.existing)return note('请指定新片中已重建的图层')
          if(!d.existing&&!checkMatch())return
          if(!d.range&&!r.range&&!updateRange())return
          const candidate=$('#rcCandidate')?.value?+$('#rcCandidate').value:undefined
          edit({action:d.existing&&!template?'keep':'inherit',candidate})
        }
        const next=info.rows.find(o=>o.id!==key&&!['inherit','keep','design','skip','reject'].includes(request.decisions[o.id]?.action))
        if(next)select(next.id)
        else{bind();note('已保存本轮选择，试迁移后可以核对每一项')}
      })
    }

    const opts=$('#rcLanguage')
    const check=(id,label,value)=>'<label><input type="checkbox" id="'+id+'" '+(value?'checked':'')+'>'+esc(label)+'</label>'
    opts.innerHTML='<strong>同时迁移</strong>'+
      (info.locales.length?info.locales.map((tag,i)=>check('rcLang'+i,tag,request.language.locales.includes(tag))).join('')+
      check('rcTerms','原文语言和相关术语',request.language.terms)+check('rcVoice','已导入的同一录音',request.language.voices):'')+
      (info.rows.some(r=>r.graphic==='replace'||r.design?.graphic?.content.kind==='image')?check('rcImages','引用缺少的旧版图片',request.linkImages)+
        '<small>含所选语言的图形。保留原文件位置。</small><small id="rcLinked" hidden></small>':'')+
      check('rcRelations','确认的关联和排除',request.relations)+
      check('rcNeighbors','允许同镜前后各 1 帧补底',request.neighbors)+
      '<small>只影响已绑定的位置，保留手填值。</small>'
    opts.onchange=()=>{
      request.language={locales:info.locales.filter((tag,i)=>$('#rcLang'+i).checked),
        terms:!!$('#rcTerms')?.checked,voices:!!$('#rcVoice')?.checked}
      request.linkImages=!!$('#rcImages')?.checked
      request.relations=$('#rcRelations').checked
      request.neighbors=$('#rcNeighbors').checked
      invalidate()
      bind()
    }
    onClick($('#rcTemplate'),async()=>{
      const recipe=await rpc('reuseLoad')
      if(!recipe)return
      const range=current()?.oldRange||extra?.oldRange||info.oldRange
      const saved={...request,templates:request.templates.concat([{oldRange:range,recipe}])}
      const next=await call('Inspect',{request:saved})
      key='steps/'+request.templates.length
      info=next
      request=next.request
      invalidate()
      select(key)
      note('已读取步骤。先确认原时段对应的镜头，再指定新片生效时段')
    })
    onClick(save,async()=>{
      await call('Save',{request,export:true})
      dirty=false
      note('当前清单可在本机继续使用')
    })
    onClick(trial,()=>work('试迁移',async()=>{
      dbStop()
      const draft=await call('Stage',{request,draftId:result?.draftId}).catch(err=>{
        if(result)throw Error(err.message+' · 保留上次试改，采纳前会重新核对工程和素材')
        throw err
      })
      seen.clear()
      painted=false
      if($('#rcAck'))$('#rcAck').checked=false
      dirty=false
      result=draft
      const rows=draft.preview.rows
      const first=rows.find(r=>r.status==='retry')||rows.find(r=>r.status==='inherited')||rows.find(r=>r.language?.length)
      select(first?.id||key)
      note(draft.preview.changed?'逐项查看试改画面，确认后一次采纳。需要改动时直接调整再试。':'本次没有可采纳的变化，请查看条目说明。')
    }))
    onClick(apply,()=>work('确认当前版本',async()=>{
      const updated=await call('Commit',{draftId:result.draftId,acknowledge:$('#rcAck')?.checked})
      dirty=false
      closeModal('committed')
      const target=changedRow(report())?report():result.preview.rows.find(changedRow)
      if(target?.targetId)accept({...updated,id:target.targetId,seek:target.at})
      else accept(updated,{seek:true})
    }))
    select((info.rows.find(r=>r.status==='review')||info.rows[0])?.id)
    note(info.restored?'已恢复旧决定。画面与时序将在试迁移时重新核对。':
      '旧版 '+opened.name+' · '+info.shots.filter(s=>s.oldRange).length+' 个镜头。仅作对应建议，尚未更改当前工程。')
    await open
    dbStop()
    ++version
  }finally{
    try{if(dirty&&request)await call('Save',{request})}
    finally{await call('Dismiss')}
  }
  if(frontTask){
    const c=clip(frontTask.id)
    if(!c?.plane)return toast('新片平面已变化，请重新选择')
    sel=c.id
    seek(frontTask.t)
    await artDialog(c,frontTask.prefill)
  }
}
