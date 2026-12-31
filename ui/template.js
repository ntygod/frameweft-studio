// A plan is transient until the whole selection is committed to history.
function isWindow(c) {
  return ['inset', 'mark', 'shot'].includes(c?.slot?.role)
}
const slotKind = {
  text: '文字',
  mark: '图形',
  inset: '画中画',
  shot: '镜头',
  subject: '主体',
  media: '画面',
  audio: '音频',
}
function slotTitle(c){
  const s=c.slot
  const title=s.label||c.param
  if(title&&!/^(mark|inset|shot|screen|field|text|media|slot|logo|pip)_?\d+$/i.test(title))return title
  if(s.role==='shot'||!c.rect)return tc(c.start,false)
  return slotPosition(c.rect)
}
function slotPosition([x,y,w,h]){
  const l=x+w/2,t=y+h/2
  const side=l<0.38?'左':l>0.62?'右':''
  if(t>0.62||t<0.38)return side+(t>0.62?'下方':'上方')
  return side?side+'侧':'中间'
}
function slotLabel(c) {
  return (
    (slotKind[c.slot.role] || '素材') +
    ' · ' +
    (asset(c.slot.replacement)?.name || slotTitle(c))
  )
}
function slotAssets(c) {
  const filter = c.kind === 'audio' ? ['audio'] : c.lift || c.plane?.decal ? ['image'] : ['video', 'image']
  return p.assets.filter((a) => filter.includes(a.kind)).map((a) => [a.id, a.name])
}
function linkedGraphics(c) {
  if(!c.param || !['inset','mark'].includes(c.slot?.role))return []
  return p.clips.filter(q=>q.param===c.param&&['inset','mark'].includes(q.slot?.role))
}
function slotCard(c) {
  const s = c.slot
  const count=linkedGraphics(c).length
  return section(
    '<h3>' +
      esc(slotKind[s.role]) +
      '替换</h3><select id="replaceAsset" aria-label="替换素材">' +
      option([['', '保留原片'], ...slotAssets(c)], s.replacement) +
      '</select>' +
      (count>1?'<label class="row replaceLinked"><input id="replaceLinked" type="checkbox">同时替换同字段的 '+count+' 处</label>':'')+
      btn('objectOpen','batch','核对对象范围','分别查看本次出现、同一对象和模板字段','small alt wide')+
      row(
        btn('configure', 'edit', '槽位设置', '设置命名、填充和时长', 'small alt') +
          btn('versions', 'batch', '多版本', '更换不同版本', 'small on'),
      ) +
      '<small>' +
      esc(slotTitle(c)) +
      (s.suppressed ? ' · 版本已隐藏' : '') +
      (c.motion.length > 1 ? ' · 已跟踪' : '') +
      (s.recovered ? ' · '+s.recovered.size.join(' × ')+' px' : s.transmission ? ' · 估计原图不透明度 ' + Math.round(s.transmission * 100) + '%' : '') +
      '</small>' +
      (s.role === 'mark' && !s.detached && !c.cue?.capture && c.motion.length <= 1
        ? btn('unmix','cutout',s.recovered?'查看透明图形':'提取透明图形','从不同背景中的同一图形恢复颜色和透明度','small alt wide')
        : '') +
      (s.role === 'mark' && s.solid
        ? btn('detachInset','cutout',s.detached?'查看借帧底图':'借帧补底','用同一镜头中实际露出的背景恢复原图形下方的纹理','small on wide')
        : s.role === 'inset'
        ? btn(
            'detachInset',
            'cutout',
            s.detached ? '底图设置 · 已分离' : '分离并补底',
            '移动前先还原被画中画挡住的区域',
            'small on wide',
          ) +
          '<small>' +
          (s.detached
            ? '可拖动画中画，原位置自动补底。'
            : '原位可直接换图，移动前请先分离。') +
          '</small>'
        : ''),
  )
}
async function configure(c) {
  if (!c) return
  const s = c.slot || {},
    visual = isWindow(c) || ['image', 'video'].includes(c.kind),
    words = isType(c) && !c.plane?.decal
  const m = modal(
    '槽位设置',
    '<label>字段名<input id="slotName" placeholder="相同字段会一起换" value="' +
      esc(c.param) +
      '"></label>' +
      '<label>显示名<input id="slotTitle" placeholder="' +
      esc(name(c).slice(0, 20)) +
      '" value="' +
      esc(s.label || '') +
      '"></label>' +
      (visual
        ? '<label>适配方式<select id="slotFit">' +
          option(
            [
              ['contain', '完整显示 · 柔化补边'],
              ['cover', '裁切填满'],
              ['inside', '保留透明区域'],
            ],
            s.fit || 'contain',
          ) +
          '</select></label>' +
          pair(
            ['水平', '垂直']
              .map(
                (a, i) =>
                  '<label>' +
                  a +
                  '重心 %<input type="number" id="focus' +
                  i +
                  '" min="0" max="100" value="' +
                  Math.round((s.focus?.[i] ?? 0.5) * 100) +
                  '"></label>',
              )
              .join(''),
          ) +
          '<label>短片结尾<select id="slotLength">' +
          option(
            [
              ['hold', '定格末帧'],
              ['loop', '循环播放'],
            ],
            s.repeat ? 'loop' : 'hold',
          ) +
          '</select></label><small>画面替换保留原声。整段镜头会覆盖已压入原片的内容。</small>'
        : '') +
      (typeof s.solid==='boolean' && !s.detached
        ? '<label class="row"><input type="checkbox" id="slotSolid" '+(s.solid?'checked':'')+'>修复整个矩形</label>'+
          '<small>不透明底板可连外框一起修复。透明图形取消此项，按原色修复。</small>'
        : '') +
      (s.border
        ? '<label>移动后的边框<select id="keepFrame">' +
          option(
            [
              ['1', '保留原有边框'],
              ['0', '不带边框'],
            ],
            s.border.keep ? '1' : '0',
          ) +
          '</select></label>'
        : '') +
      (c.parent && ['text', 'mark'].includes(s.role)
        ? '<label>重排分组<input id="layoutGroup" value="' +
          esc(s.group) +
          '" placeholder="留空退出组"></label>'
        : '') +
      (words
        ? '<label>字色字段<input id="slotColor" placeholder="可选 · 例如 主色" value="' +
          esc(s.tint || '') +
          '"></label><label>长文案<select id="slotWrap">' +
          option(
            [
              ['fit', '按原行宽缩小'],
              ['wrap', '过长时尝试拆为两行'],
            ],
            s.wrap ? 'wrap' : 'fit',
          ) +
          '</select></label>'
        : '') +
      (c.kind !== 'audio'
        ? '<label>显示开关字段<input id="slotVisibility" placeholder="可选 · 例如 显示片名" value="' +
          esc(s.visible || '') +
          '"></label>'
        : '') +
      '<small>字段可在多版本中填写。清空字段即可解除绑定。</small>',
    [
      ['', '取消'],
      ['save', '保存', 'primary'],
    ],
  )
  if (await m) {
    const cmd = {
      op: 'bind',
      id: c.id,
      param: $('#slotName').value.trim(),
      label: $('#slotTitle').value.trim(),
      visible: $('#slotVisibility')?.value.trim() || '',
    }
    if (visual)
      Object.assign(cmd, {
        fit: $('#slotFit').value,
        focus: [0, 1].map((i) => clamp(+$('#focus' + i).value / 100, 0, 1)),
        repeat: $('#slotLength').value === 'loop',
      })
    if (words)
      Object.assign(cmd, { tint: $('#slotColor').value.trim(), wrap: $('#slotWrap').value === 'wrap' })
    if ($('#slotSolid')) cmd.solid = $('#slotSolid').checked
    if ($('#keepFrame')) cmd.keepBorder = $('#keepFrame').value === '1'
    if ($('#layoutGroup')) cmd.group = $('#layoutGroup').value.trim()
    await edit(cmd)
  }
}
async function blueprint() {
  stop()
  await chain
  const c = target()
  if (c?.kind !== 'video') return toast('先选中成片，或将播放头移到视频上')
  const m = modal(
    '从成片提取模板',
    '<div class="cut">' +
      esc(name(c)) +
      ' · ' +
      rateLabel() +
      ' fps</div>' +
      pair(
        '<label>开始帧<input type="number" id="bpStart" value="' +
          c.start +
          '"></label><label>末帧（含）<input type="number" id="bpEnd" value="' +
          lastFrame(end(c)) +
          '"></label>',
      ) +
      '<label>画面文字<select id="bpType"><option value="visual">复用文字索引，缺少时预览并识读</option><option value="none">只提取图形和镜头</option><option value="legacy">旧版离线扩展 / Windows OCR</option></select></label>'+
      '<small>在本机分析镜头、图形和画中画。未保存索引时，可预览裁图再决定是否发送。长片会自动分段分析。</small>',
    [
      ['', '取消'],
      ['scan', '分析成片', 'primary'],
    ],
  )
  if (!(await m)) return
  const req = { id: c.id, t: T, start: +$('#bpStart').value, end: frameEnd($('#bpEnd')) }
  const how=$('#bpType').value
  if(how==='visual'){
    let cached
    if(c.catalog)try{cached=await rpc('textQuery',{id:c.id})}catch{}
    req.index=cached&&cached.start===req.start&&cached.end===req.end?cached:await readTracks(c,req,true)
    if(!req.index)return
  }else if(how==='none')req.index={base:p.revision,clip:c.id,start:req.start,end:req.end,ops:[],cuts:[],engine:'仅图形'}
  const d = await backgroundTask('提取模板', () => rpc('blueprint', req))
  if(d?.base&&p.revision!==d.base)return toast('片段已变更，请重新分析当前版本。已保存的源片识读可继续复用。')
  if (d?.traceSuggested) toast(d.traceSuggested+' 处长动画超出局部分析容量，可在下方勾选「提取动效」单独追踪。',7600)
  if (d) await reviewBlueprint(c, d)
}
// A new reference only suggests additional appearances. An old decision
// belongs to the exact source/time/box that was on screen when it was made.
// Never transfer approval to a nearby candidate or a matching field name.
const matchIdentity=a=>JSON.stringify([a.role,a.start,a.end,a.t,a.rect])
function retainChoices(rows,next) {
  const chosen=rows.filter(a=>a.enabled||a.decided||a.rejected||a.manual||a.corrected)
  const used=new Set(chosen.map(a=>a.choiceKey))
  const added=next.layers.filter(a=>!used.has(matchIdentity(a))).map(a=>({...a,enabled:false}))
  next.layers=[...chosen,...added].sort((a,b)=>a.start-b.start||a.t-b.t)
  return next
}
async function reviewBlueprint(c, d, focus = '') {
  const arr = d.layers
  const matches=d.reference!=null
  if(matches)for(const a of arr)a.choiceKey??=matchIdentity(a)
  let importing=false, preparing=false, trial=null, before=false, closed=false
  let correction=null, correcting=false
  function setReplacement(field,id) {
    for(const item of arr)if(item.param===field)item.replacement=id
  }
  async function chooseReplacement(a,id) {
    if(id!=='+') {
      setReplacement(a.param,id)
      return update()
    }
    importing=true
    const epoch=state.epoch
    update()
    try {
      const id=await importMedia({append:false,base:d.base},{keep:true},list)
      if(id&&!closed&&state.epoch===epoch){
        d.base=p.revision
        const asset=p.assets.find(x=>x.id===id)
        if(asset&&['image','video'].includes(asset.kind)&&asset.id!==c.asset)setReplacement(a.param,id)
        else toast('请选择另一份图片或视频')
      }
    }catch(e){fail(e)}
    finally{
      importing=false
      if(list.isConnected)details()
    }
  }
  let current = (focus && arr.find(a=>a.param===focus&&a.reference)) || (focus&&arr.find(a=>a.param===focus)) ||
    (matches&&arr.find(a=>a.reference)) || arr.find(x=>x.role==='text') || arr[0],
    f = current.t,
    last = 0,
    bitmap,
    sketch,
    drag
  const shots = matches ? d.cuts.slice(1).map((end,i)=>({start:d.cuts[i],end,scene:i+1})) : arr.filter(x=>x.role==='shot')
  const m = modal(
    matches?'确认同一对象的出现位置':'提取模板',
    '<div id="blueprint"><div class="bpSide"><div class="row"><b id="bpCount"></b>' +
      space +
      '<button id="bpAll" class="small alt">清空选择</button></div><div id="bpList"></div></div><div class="bpRight"><div class="bpStage"><canvas id="bpCanvas"></canvas></div><div class="row"><button class="small alt" id="bpPrev">' +
      icon('back') +
      '</button><input type="range" min="' +
      d.start +
      '" max="' +
      (d.end - 1) +
      '" id="bpTime"><button class="small alt" id="bpNext">' +
      icon('forward') +
      '</button><small id="bpNum"></small></div><div class="row"><button class="small alt" id="bpAdd">框选画中画</button><button class="small alt" id="bpMatch">框选找同款</button><button class="small alt" id="bpBox">修正范围</button><small class="cut" id="bpTip"></small></div><div id="bpEdit"></div></div></div>',
    [
      ['', '取消'],
      ['apply', '创建可编辑模板', 'primary'],
    ],
    true,
  )
  if(matches){
    $('#bpList').insertAdjacentHTML('beforebegin',
      '<div class="row bpKeep"><button id="bpReject" class="small alt"></button>'+
      '<button id="bpSave" title="按当前原片和工程修订在本机保存，下次查找时可继续" class="small alt">保存选择</button></div>')
    $('#bpReject').onclick=()=>{
      leavePreview()
      current.rejected=!current.rejected
      current.decided=true
      current.enabled=false
      renderList()
      details()
      draw()
    }
    $('#bpSave').onclick=async()=>{
      const el=$('#bpSave')
      if(importing||preparing||correcting||!el)return
      el.disabled=true
      try{
        await rpc('matchChoices',{id:c.id,base:d.base,board:d})
        if(!closed)tip.textContent='选择和校正已保存在本机。下次查找这个片段时可继续。'
      }catch(e){if(!closed)tip.textContent=e.message}
      finally{el.disabled=false}
    }
    const help='逐处确认。排除的位置不会随参考一起选中。'
    $('#bpList').insertAdjacentHTML('beforebegin','<small class="bpMatchNote">'+help+'</small>')
    $('#bpBox').insertAdjacentHTML('beforebegin','<label class="row bpUse"><input type="checkbox" id="bpUse">加入此处</label>')
    $('#bpAdd').hidden=$('#bpMatch').hidden=true
    $('#bpBox').insertAdjacentHTML('beforebegin',
      '<select id="bpMode" aria-label="校正方式">'+
        option([['pin','单帧修正'],['correct','整段修正'],['omit','跳过遮挡'],['missing','补漏跟'],
          ...(d.seed && (d.seed.references?.length||0)<3 ? [['view','补充外观']] : [])],'pin')+'</select>'+
      '<label id="bpGap" class="row" hidden>至 <input aria-label="遮挡末帧（含）" type="number" id="bpUntil"> 帧</label>')
    $('#bpBox').insertAdjacentHTML('afterend','<button class="small" id="bpRevert" hidden>撤销校正</button>')
    $('#bpMode').onchange=()=>{sketch=null;drag=null;details();draw()}
    $('#bpRevert').onclick=()=>{
      if(!correction||correcting)return
      const {at,old,count}=correction
      arr.splice(at,count,...(old?[old]:[]))
      correction=null
      pick(old||arr[Math.max(0,at-1)])
    }
    $('#bpNum').insertAdjacentHTML('afterend',
      '<button class="small alt" id="bpBefore" aria-pressed="false" hidden>替换前</button>'+
      '<button class="small alt" id="bpTry" title="在完整画面中检查所有已选替换">预览替换</button>')
    $('#bpTry').onclick=preview
    $('#bpBefore').onclick=()=>{
      before=!before
      $('#bpBefore').setAttribute('aria-pressed',String(before))
      show(f)
    }
    $('#bpUse').onchange=e=>{
      current.enabled=e.target.checked
      current.decided=true
      renderList()
      draw()
    }
  }
  const canvas = $('#bpCanvas'),
    g = canvas.getContext('2d'),
    list = $('#bpList'),
    tip = $('#bpTip')
  function leavePreview() {
    if(!trial)return
    rpc('appearanceDismiss',trial).catch(fail)
    trial=null
    before=false
    $('#blueprint').classList.remove('comparing')
    $('#bpBefore').hidden=true
    $('#bpBefore').setAttribute('aria-pressed','false')
    $('#bpTry').textContent='预览替换'
    details()
    show(f)
  }
  async function preview() {
    if(preparing)return rpc('cancel')
    if(trial)return leavePreview()
    if(job)return toast('已有任务正在处理，请稍后继续')
    const button=$('#bpTry'), panel=$('#blueprint')
    preparing=job=true
    sketch=null
    panel.classList.add('preparing')
    for (const el of panel.querySelectorAll('.bpSide,#bpEdit,.bpUse,#bpBox,#bpMode,#bpGap,#bpRevert')) el.inert=true
    button.textContent='停止预览'
    update()
    try{
      const result=await rpc('reconstruct',{...d,base:d.base??p.revision,layers:arr.filter(a=>a.enabled),preview:true})
      if(closed)return rpc('appearanceDismiss',result)
      trial=result
      panel.classList.add('comparing')
      $('#bpBefore').hidden=false
      show(f)
    }catch(e){
      if(!closed)tip.textContent=e.message
    }finally{
      preparing=job=false
      if(!closed){
        panel.classList.remove('preparing')
        for (const el of panel.querySelectorAll('[inert]')) el.inert=false
        button.textContent=trial?'返回编辑':'预览替换'
        update()
      }
    }
  }
  function bounds(a) {
    if (a.motion?.length)
      return keyAt({ keys: {}, motion: a.motion, offset: 0, start: 0, rect: a.rect }, 'motion', f)
    const key = a.anim?.find((row) => row[0] === f)?.[1]
    if (key) {
      const [x, y, w, h] = a.rect,
        [dx, dy, k] = key
      return [x + dx + (w * (1 - k)) / 2, y + dy + (h * (1 - k)) / 2, w * k, h * k]
    }
    return a.rect
  }
  function draw() {
    if (!bitmap) return
    const w = canvas.width,
      h = canvas.height
    g.drawImage(bitmap, 0, 0)
    if(trial || canvas.dataset.view==='result' || canvas.dataset.view==='before')return
    function box(r, color, weight) {
      g.strokeStyle = color
      g.lineWidth = weight
      g.strokeRect(r[0] * w, r[1] * h, r[2] * w, r[3] * h)
    }
    const scale=w/Math.max(1,canvas.clientWidth)
    function outline(a,i) {
      const r=bounds(a), color=a===current?'#85ffce':'#f1f5fa'
      const line=a===current?2:1
      box(r, '#0c141add', (line+1.5)*scale)
      box(r, color, line*scale)
      if(!matches)return
      const size=17*scale
      g.font='bold '+11*scale+'px "Segoe UI", sans-serif'
      const label=String(i+1), width=Math.max(size,g.measureText(label).width+7*scale)
      const l=Math.min(r[0]*w,w-width), y=r[1]*h
      const t=y<size?Math.min(h-size,(r[1]+r[3])*h):y-size
      g.fillStyle=color
      g.fillRect(l,t,width,size)
      g.fillStyle='#10171b'
      g.textAlign='center'
      g.textBaseline='middle'
      g.fillText(label,l+width/2,t+size/2)
    }
    for (const [i,a] of arr.entries())
      if (a.role !== 'shot' && a !== current && (a.enabled||matches) && a.start <= f && a.end > f)
        outline(a,i)
    if (drag) box(drag, '#ffdb85', 2*scale)
    else if (current.start <= f && current.end > f) outline(current,arr.indexOf(current))
  }
  async function show(t) {
    f = clamp(t, d.start, d.end - 1)
    const id = ++last,
      at = f
    $('#bpTime').value = f
    $('#bpNum').textContent = f + ' 帧'
    syncFrame()
    let im
    const view=trial?(before?'before':'result'):'source'
    if(trial){
      const visible=arr.filter(a=>a.enabled&&a.replacement&&a.start<=f&&f<a.end).length
      tip.textContent=before?'替换前 · 当前工程':visible?'合成预览 · 当前帧已替换 '+visible+' 处':'合成预览 · 当前帧未替换'
    }
    try {
      im=trial ? await previewBitmap('appearanceFrame',{...trial,t:f,before},1160) : await frameSource(c,f)
    }catch(e){
      if(id===last&&!closed)tip.textContent=e.message
      return
    }
    if (id !== last || !canvas.isConnected) {
      im.close()
      return
    }
    bitmap?.close()
    bitmap = im
    canvas.width = im.width
    canvas.height = im.height
    canvas.dataset.view=view
    draw()
    canvas.dataset.frame = at
  }
  const title = a => (a.rejected?'已排除 · ':a.corrected?'已校正 · ':a.reference?'参考位置 · ':a.ambiguous?'同屏候选 · ':'')+
    (a.view>1?'外观 '+a.view+' · ':'')+(a.original||a.label||slotKind[a.role])
  const location=a=>{
    if(a.role==='shot')return '替换整段'
    if(!a.rect)return slotKind[a.role]
    return slotPosition(a.rect)
  }
  function syncFrame() {
    const inside=f>=current.start&&f<current.end
    const button=$('#bpBox')
    const mode=$('#bpMode')?.value
    button.disabled=correcting||current.role==='shot'||!inside&&!['missing','view'].includes(mode)||!!current.rejected
    if(matches){
      button.textContent=mode==='omit'?'跳过':sketch?'取消框选':'拖框'
      $('#bpGap').hidden=mode!=='omit'
      $('#bpUntil').min=f
      $('#bpUntil').max=current.end-1
      $('#bpUntil').value=f
      $('#bpRevert').hidden=!correction
      if(mode==='view')$('#bpTip').textContent=sketch?'框选同一对象的另一种外观':'停在清晰帧，拖框补充搜索参考'
    }
    if($('#bpMotion')){
      $('#bpMotion').disabled=!inside&&!current.motionFit
      $('#bpMotionAt').textContent=String(current.motionFit?current.t:clamp(f,current.start,current.end-1))
    }
  }
  function update() {
    const selected = arr.filter((a) => a.enabled)
    $('#bpAll').textContent=selected.length?'清空选择':matches?'仅选参考':'选图文'
    if(matches){
      $('#bpUse').checked=current.enabled
      $('#bpUse').disabled=!!current.rejected
      $('#bpReject').textContent=current.rejected?'恢复候选':'排除此处'
      $('#bpReject').disabled=!!trial||correcting||preparing
      $('#bpSave').disabled=correcting||preparing||importing
      const swaps=selected.filter(a=>a.replacement).length
      dlg.querySelector('[data-end=apply]').textContent=swaps===0?'创建图层 · '+selected.length+' 处':
        swaps===selected.length?'替换并创建图层 · '+swaps+' 处':'创建 '+selected.length+' 层 · 替换 '+swaps+' 处'
      if($('#bpMedia'))$('#bpMedia').disabled=importing
      const field=$('#bpLink')?.selectedOptions[0]
      if(field?.value&&field.value===current.param)
        field.textContent='共用 '+current.param+' · 已选 '+selected.filter(a=>a.param===current.param).length+' 处'
    }
    $('#bpCount').textContent =
      new Set(selected.map((a) => a.param)).size + ' 个字段 · ' + selected.length + ' 处'
    dlg.querySelector('[data-end=apply]').disabled =
      importing || preparing || correcting || !selected.length ||
      selected.some((a) => !a.param.trim() || !Number.isInteger(a.start) || !Number.isInteger(a.end) || a.start >= a.end || a.start < d.start || a.end > d.end)
    if(matches){
      $('#bpTry').hidden=!preparing&&!trial&&!selected.some(a=>a.replacement)
      $('#bpTry').disabled=!preparing&&dlg.querySelector('[data-end=apply]').disabled
    }
  }
  function renderList() {
    const counts=new Map()
    for(const a of arr) counts.set(a.param,(counts.get(a.param)||0)+1)
    const scroll = list.scrollTop
    const perScene=new Map()
    for(const [i,a] of arr.entries()){
      if(!perScene.has(a.scene))perScene.set(a.scene,[])
      perScene.get(a.scene).push([i,a])
    }
    list.innerHTML = shots.filter(s=>perScene.has(s.scene))
      .map(
        s =>
          '<div class="bpChapter">镜头 ' +
          s.scene +
          '<span>' +
          s.start +
          ' – ' +
          (s.end - 1) +
          '</span></div>' +
          perScene.get(s.scene)
            .map(([i,a]) =>
              '<div class="bpItem ' +
                  (a === current ? 'picked' : '') +
                  '"><input type="checkbox" aria-label="加入模板" data-toggle="' +
                  i +
                  '" ' +
                  (a.rejected?'disabled':a.enabled ? 'checked' : '') +
                  '><button data-pick="' +
                  i +
                  '"><strong class="cut">' +
                  (matches?'<span class="bpNumber">'+(i+1)+'</span>':'')+esc(title(a)) +
                  '</strong><small class="cut">' +
                  (matches&&a.confidence!=null?'相似 '+Math.round(100*a.confidence)+'% · ':a.needsReview?'复核 · ':'') +
                  (!matches&&counts.get(a.param)>1 ? '联动 · ' : '') +
                  location(a) +
                  ' · ' +
                  a.start +
                  '–' +
                  (a.end - 1) +
                  '</small></button></div>',
            )
            .join(''),
      )
      .join('')
    list.scrollTop = scroll
    update()
  }
  function details() {
    const a = current,
      edit = $('#bpEdit'),
      linked = arr.some((q) => q !== a && q.param === a.param)
    tip.textContent = sketch
      ? '在原画上拖出新区域'
      : a.role === 'shot'
        ? '整段替换会覆盖压在原片里的图文'
        : a.matchedRange&&(a.start<a.matchedRange[0]||a.end>a.matchedRange[1])
        ? '匹配 '+a.matchedRange[0]+'–'+(a.matchedRange[1]-1)+' 帧，已按透明度延伸，请复核两端'
        : (a.anim ? '已估计入场与退场 · ' : a.motion?.length > 1 ? '已提取运动 · ' : '') +
          (a.ambiguous?'同帧有相似对象，请核对位置':a.needsReview ? '请检查位置和时段' : '点击画面或列表定位')
    if(matches && !sketch){
      if(Array.isArray(a.previousRange) && a.previousRange.length===2)
        tip.textContent='上段 '+a.previousRange[0]+'–'+(a.previousRange[1]-1)+' 帧，间断处未补画 · '+tip.textContent
      if(a.view>1 && a.referenceFrame!=null)
        tip.textContent='参考帧 '+a.referenceFrame+' · '+tip.textContent
    }
    const opts = [
      ...new Map(
        arr
          .filter((q) => q !== a && (matches||q.role === a.role))
          .map((q) => [q.param, [q.param, matches?'共用 '+q.param:title(q) + ' · ' + location(q) + ' · ' + q.start + ' 帧']]),
      ).values(),
    ]
    edit.innerHTML =
      '<div class="bpLine"><label>字段名<input id="bpKey" value="' +
      esc(a.param) +
      '"></label><label>开始<input type="number" id="bpA" value="' +
      a.start +
      '"></label><label>末帧（含）<input type="number" id="bpB" value="' +
      lastFrame(a.end) +
      '"></label></div>' +
      '<div class="bpLine lower'+(matches?' matchFields':'')+'"><label>重复位置<select id="bpLink">' +
      option([['', '独立字段'], ...opts], linked ? a.param : '') +
      '</select></label>' +
      (matches?'<label>替换素材<select id="bpMedia">'+
        option([['','保留原片'],...slotAssets(c).filter(([id])=>id!==c.asset),['+','导入素材…']],a.replacement||'')+
        '</select></label>':'')+
      (a.role === 'text'
        ? '<div class="bpTwo"><label>改为<input id="bpText" value="' +
          esc(a.text) +
          '"></label><label>对齐<select id="bpAlign">' +
          option(
            [
              ['left', '靠左'],
              ['center', '居中'],
              ['right', '靠右'],
            ],
            a.align || 'center',
          ) +
          '</select></label></div>'
        : '<label>适配方式<select id="bpFit">' +
          option(
            [
              ['cover', '裁切填满'],
              ['contain', '完整显示'],
              ['inside', '透明叠放'],
            ],
            a.fit,
          ) +
          '</select></label>') +
      '</div>'
    if(matches)$('#bpMedia').onchange=e=>chooseReplacement(a,e.target.value)
    if(a.role==='mark'&&a.solid!=null&&!a.motionFit){
      edit.insertAdjacentHTML('beforeend','<label class="row" title="不透明的图形可连同外框一起移除。透明图形请取消，按原色修复。"><input type="checkbox" id="bpSolid" '+(a.solid?'checked':'')+'>修复整个矩形</label>')
      $('#bpSolid').onchange=e=>{a.solid=e.target.checked}
    }
    if(['text','mark'].includes(a.role)&&a.end-a.start>=3){
      edit.insertAdjacentHTML('beforeend','<label class="row" title="选元素完整可见的帧，单独拟合进出场、透明度和路径"><input type="checkbox" id="bpMotion" '+(a.motionFit?'checked':'')+'>从 <span id="bpMotionAt"></span> 帧提取动效</label>')
      $('#bpMotion').onchange=(e)=>{a.motionFit=e.target.checked;if(a.motionFit)a.t=clamp(f,a.start,a.end-1);details()}
    }else a.motionFit=false
    syncFrame()
    update()
    $('#bpLink').onchange = (e) => {
      a.param = e.target.value || a.role + '_' + (arr.indexOf(a) + 1) + '_new'
      if(matches&&e.target.value)a.replacement=arr.find(q=>q!==a&&q.param===a.param)?.replacement||''
      renderList()
      details()
    }
    $('#bpKey').oninput = (e) => {
      a.param = e.target.value.trim()
      renderList()
    }
    $('#bpKey').onchange = () => {
      if(matches){
        const existing=arr.find(q=>q!==a&&q.param===a.param)
        if(existing)a.replacement=existing.replacement||''
        return details()
      }
      $('#bpLink').value=a.param
      if($('#bpLink').selectedIndex<0)$('#bpLink').value=''
      update()
    }
    // Leave the clicked control mounted until the click has fired.
    $('#bpA').oninput = (e) => {
      a.start = e.target.valueAsNumber
      if(matches)a.decided=true
      renderList()
      syncFrame()
      draw()
    }
    $('#bpB').oninput = (e) => {
      a.end = e.target.valueAsNumber+1
      if(matches)a.decided=true
      renderList()
      syncFrame()
      draw()
    }
    if ($('#bpAlign'))
      $('#bpAlign').onchange = (e) => {
        a.align = e.target.value
      }
    if ($('#bpText'))
      $('#bpText').oninput = (e) => {
        for (const q of arr)
          if (q.param === a.param && q.role === 'text') {
            q.text = e.target.value
            q.enabled = true
          }
        renderList()
      }
    else $('#bpFit').onchange = (e) => (a.fit = e.target.value)
  }
  function pick(a) {
    sketch = null
    current = a
    renderList()
    details()
    show(a.t)
    list.querySelector('.picked')?.scrollIntoView({ block: 'nearest' })
  }
  list.onclick = (e) => {
    const btn = e.target.closest('[data-pick]')
    if (btn) pick(arr[+btn.dataset.pick])
  }
  list.onchange = (e) => {
    const row=arr[+e.target.dataset.toggle]
    row.enabled = e.target.checked
    row.decided=true
    leavePreview()
    update()
    draw()
  }
  $('#bpAll').onclick = () => {
    const val = !arr.some((a) => a.enabled)
    for (const a of arr) a.enabled = val && !a.rejected && a.role !== 'shot' &&
      (matches || a.confidence!=null ? !!a.reference && !(a.view>1) : !a.ambiguous)
    leavePreview()
    renderList()
    draw()
  }
  $('#bpTime').oninput = (e) => show(+e.target.value)
  $('#bpPrev').onclick = () => show(f - 1)
  $('#bpNext').onclick = () => show(f + 1)
  $('#bpAdd').onclick = () => {
    sketch = 'add'
    details()
  }
  $('#bpMatch').onclick = () => {
    sketch = 'match'
    details()
    tip.textContent = '拖框选中一个标记，自动查找其它位置'
  }
  async function correct(mode,rect) {
    if(correcting||trial||preparing)return
    const layer=current, at=f, index=arr.indexOf(layer)
    const stop=$('#bpUntil').valueAsNumber+1
    if(mode==='omit'&&!Number.isInteger(stop))return tip.textContent='请输入遮挡末帧'
    correcting=true
    const panel=$('#blueprint')
    panel.inert=true
    update()
    try {
      const parts=await rpc('correctAppearance',{base:d.base,id:c.id,t:at,mode,rect,layer,end:stop})
      if(mode==='missing'){
        const item=parts[0]
        item.choiceKey=matchIdentity(item)
        item.rejected=false
      }
      if(closed||d.base!==p.revision||current!==layer||f!==at)return
      if(mode==='missing'){
        const item=parts[0]
        item.scene=shots.find(s=>s.start<=at&&at<s.end)?.scene||1
        correction={at:arr.length,old:null,count:1}
        arr.push(item)
      }else{
        correction={at:index,old:layer,count:parts.length}
        arr.splice(index,1,...parts)
      }
      pick(parts.at(-1))
      if(mode==='pin')show(at)
      tip.textContent=mode==='pin'?'仅校正第 '+at+' 帧 · 相邻帧保留':
        mode==='missing'?'已补当前帧，延长前请核对首尾':'已跳过遮挡帧，请核对切口两侧'
    }catch(e){if(!closed)tip.textContent=e.message}
    finally{
      correcting=false
      panel.inert=false
      if(!closed){update();syncFrame()}
    }
  }
  $('#bpBox').onclick = () => {
    const mode=$('#bpMode')?.value||'correct'
    if(mode==='omit')return correct(mode)
    sketch=sketch?null:mode
    details()
  }
  canvas.onpointerdown = (e) => {
    if(trial||preparing||canvas.dataset.view!=='source')return
    const [x, y] = normAt(canvas, e)
    if (!sketch) {
      const obj = arr.find((a) => {
        const [l, u, w, h] = bounds(a)
        return a.role !== 'shot' && a.start <= f && a.end > f && x >= l && y >= u && x <= l + w && y <= u + h
      })
      if (obj) pick(obj)
      return
    }
    canvas.setPointerCapture(e.pointerId)
    canvas.onpointermove = (v) => {
      const [u, h] = normAt(canvas, v)
      drag = [Math.min(x, u), Math.min(y, h), Math.abs(x - u), Math.abs(y - h)]
      draw()
    }
    canvas.onpointercancel=()=>{
      canvas.onpointermove=canvas.onpointerup=null
      drag=null
      draw()
    }
    canvas.onpointerup = () => {
      canvas.onpointermove = canvas.onpointerup = null
      if((sketch==='pin'||sketch==='missing')&&drag&&drag[2]>.008&&drag[3]>.008){
        const r=drag
        drag=null
        return correct(sketch,r)
      }
      if (drag && drag[2] > 0.008 && drag[3] > 0.008) {
        if (sketch === 'match' || sketch === 'view') {
          closeModal(sketch)
          return
        }
        if (sketch === 'add') {
          const s = shots.find((q) => q.start <= f && q.end > f) || shots[0]
          current = {
            role: 'inset',
            rect: drag,
            start: s.start,
            end: s.end,
            t: f,
            scene: s.scene,
            group: 'G' + (arr.length + 1),
            param: 'media_' + (arr.length + 1),
            enabled: true,
            fit: 'contain',
          }
          arr.push(current)
        } else {
          const old = bounds(current)
          if(matches){correction={at:arr.indexOf(current),old:{...current},count:1};current.corrected=true}
          if (current.motion?.length)
            current.motion = current.motion.map(([t, r]) => {
              // Correct relative to the size at this frame, preserving zoom.
              const w=clamp(r[2]*drag[2]/old[2],.001,1), h=clamp(r[3]*drag[3]/old[3],.001,1)
              const x=r[0]+(drag[0]-old[0])*r[2]/old[2], y=r[1]+(drag[1]-old[1])*r[3]/old[3]
              return [t,[clamp(x,0,1-w),clamp(y,0,1-h),w,h]]
            })
          else if (current.role === 'text') {
            current.manual = true
            current.moving = false
            current.projected = false
            current.path = []
            delete current.anim
          }
          current.rect = drag
          current.t = f
          if(!matches)current.enabled = true
        }
      }
      drag = null
      pick(current)
    }
  }
  pick(current)
  const answer = await m
  closed=true
  last++
  bitmap?.close()
  if(preparing)rpc('cancel')
  if (!answer) {
    if(trial)await rpc('appearanceDismiss',trial)
    return
  }
  if (answer === 'view') {
    const refs=[...(d.seed.references||[]),{t:f,rect:drag}]
    const ok=await ask('用第 '+f+' 帧补充外观？',
      '将用 '+(refs.length+1)+' 个参考重新查找。保留现有选择、排除和校正。新增候选需逐处确认。','重新查找')
    if (d.base!==p.revision) throw Error('工程已编辑，请重新选择原片')
    if (!ok) return reviewBlueprint(c,d)
    const seed={...d.seed,references:refs}
    let found
    try {
      found=await busy('查找不同外观',()=>rpc('motif',seed))
      if(!found?.layers.length) throw Error('没有找到匹配，已保留上次结果')
    } catch(e) {
      toast(e.message)
      if(d.base===p.revision)return reviewBlueprint(c,d)
      return
    }
    if(found.base!==p.revision)throw Error('工程已编辑，请重新选择原片')
    return reviewBlueprint(c,{...retainChoices(arr,found),seed})
  }
  if (answer === 'match') {
    try {
      const result = await busy('从画面找同一图形', () =>
        rpc('motif', { id: c.id, t: f, start: d.start, end: d.end, rect: drag, review:true }),
      )
      if (!result?.layers.length) throw Error('未找到连贯的匹配。可改在清晰帧框选，或直接框选画中画。')
      const key = 'repeat_' + (arr.length + 1)
      for (const a of result.layers) {
        a.enabled=!!a.reference
        const scene = shots.find((s) => s.start <= a.t && a.t < s.end)
        a.scene = scene?.scene || 1
        const [x, y, w, h] = a.rect
        const existing = arr.findIndex(
          (b) =>
            b.role === a.role &&
            b.start <= a.t &&
            b.end > a.t &&
            Math.abs(x + w / 2 - b.rect[0] - b.rect[2] / 2) < w * 0.32 &&
            Math.abs(y + h / 2 - b.rect[1] - b.rect[3] / 2) < h * 0.32,
        )
        a.param = key
        if(existing>=0) {
          if(a.reference)arr[existing]=a
          else if(!arr[existing].enabled)arr[existing]=a
        }else arr.push(a)
      }
      return reviewBlueprint(c, d, key)
    } catch (e) {
      toast(e.message)
      return reviewBlueprint(c, d)
    }
  }
  try {
    const layers=arr.filter(a=>a.enabled)
    const swap=layers.find(a=>a.replacement&&a.start<=f&&a.end>f)||layers.find(a=>a.replacement)
    const first=p.clips.length
    const result = trial
      ? await rpc('appearanceCommit',trial)
      : await busy('创建模板', () => rpc('reconstruct', {...d,layers}))
    if (!result) return
    original = false
    mode = 'select'
    accept(result)
    if(swap){
      const at=f>=swap.start&&f<swap.end?f:clamp(swap.t,swap.start,swap.end-1)
      const layer=p.clips.slice(first).find(q=>q.parent===c.id&&q.param===swap.param&&q.start===swap.start&&q.slot?.replacement===swap.replacement)
      if(layer)select(layer.id)
      seek(at)
      return
    }
    seek(f)
    if(matches)return objectOpen()
    await versions()
  } catch (e) {
    if (await ask('未创建模板', e.message, '继续编辑')) return reviewBlueprint(c, d)
  }
}
// Fields run down the page. The time strip and selected version stay
// visible when scrolling through a long set of dialogue or graphics.
function versionGrid(rows, keys, redraw) {
  const box = $('#vGrid'),
    stage = $('#versionCanvas'),
    slider = $('#vTime')
  let active = 0,
    at = T,
    request = 0,
    timer
  const entries=p.clips.concat(state.nested?.fields||[])
  const kind = (k) => {
    const c = entries.find((a) => a.param === k)
    if(c?.kind==='compound')return 'compound'
    if(c?.input)return c.input==='text'?'text':'media'
    if (!c) return entries.some((a) => a.slot?.tint === k) ? 'tint' : 'visible'
    return c.plane?.decal || c.lift || ['video', 'image', 'audio'].includes(c.kind) || isWindow(c)
      ? 'media'
      : 'text'
  }
  const clips = (k) => entries.filter((a) => a.param === k || a.slot?.tint === k || a.slot?.visible === k)
  const field = (k, r, i) => {
    const ty = kind(k),
      value = r[k] ?? state.params[k],
      id = 'data-k="' + esc(k) + '" data-row="' + i + '" aria-label="' + esc(paramLabel(k)) + '"'
    if(ty==='compound')return '<select '+id+'>'+option([['','沿用原复合内容'],...(state.nested?.designs||[])],value)+'</select>'
    if (ty === 'tint') return '<input type="color" ' + id + ' value="' + esc(value) + '">'
    if (ty === 'visible')
      return (
        '<select ' +
        id +
        '>' +
        option(
          [
            ['true', '显示'],
            ['false', '隐藏'],
          ],
          value,
        ) +
        '</select>'
      )
    if (ty === 'media') {
      const a = clips(k)[0],
        opts = [['', '沿用原画 / 原声'], ...slotAssets(a.input==='image'?{lift:true}:a)]
      if (!opts.some((x) => x[0] === value)) opts.unshift([value, value])
      return '<select ' + id + '>' + option(opts, value) + '</select>'
    }
    return '<textarea rows="1" ' + id + '>' + esc(value) + '</textarea>'
  }
  async function draw() {
    if (!rows.length) return
    const cur = ++request
    at = clamp(at, 0, Math.max(0, dur() - 1))
    slider.value = at
    $('#vNow').textContent = at + ' 帧'
    $('#vWhich').textContent = rows[active]?.name || '未命名'
    connect()
    try {
      const im = await previewBitmap('versionFrame', { t: at, row: rows[active], original: $('#vOriginal').checked }, 900)
      if (cur === request && stage.isConnected) {
        stage.width = im.width
        stage.height = im.height
        stage.getContext('2d').drawImage(im, 0, 0)
        stage.dataset.frame = at
        stage.dataset.variant = active
      }
      im.close()
    } catch (e) {
      if (stage.isConnected) $('#vWhich').textContent = e.message
    }
  }
  function schedule() {
    request++
    clearTimeout(timer)
    timer = setTimeout(() => {
      if (stage.isConnected) draw()
    }, 75)
  }
  function select(i) {
    active = i
    for (const h of box.querySelectorAll('[data-version]'))
      h.classList.toggle('picked', +h.dataset.version === i)
  }
  function rebuild() {
    $('#qualityReport').hidden=true
    active = clamp(active, 0, Math.max(0, rows.length - 1))
    box.innerHTML =
      '<table><thead><tr><th>模板字段</th>' +
      rows
        .map(
          (r, i) =>
            '<th data-version="' +
            i +
            '"><input data-row="' +
            i +
            '" data-k="name" aria-label="版本名" value="' +
            esc(r.name) +
            '"><button title="移除版本" data-remove="' +
            i +
            '" class="small" ' +
            (rows.length === 1 ? 'disabled' : '') +
            '>' +
            icon('trash') +
            '</button></th>',
        )
        .join('') +
      '</tr></thead><tbody>' +
      keys
        .map((k, j) => {
          const list = clips(k),
            c = list[0],
            label = {
              compound:'复合内容',
              tint: '字色',
              visible: '显示开关',
              media: slotKind[c?.slot?.role] || '素材',
              text: '文字',
            }[kind(k)]
          return (
            '<tr><td><button title="定位 · ' +
            esc(k) +
            '" data-jump="' +
            j +
            '"><b class="cut">' +
            esc(paramLabel(k)) +
            '</b><small>' +
            label +
            ' · ' +
            list.length +
            ' 处</small></button></td>' +
            rows.map((r, i) => '<td data-version="' + i + '">' + field(k, r, i) + '</td>').join('') +
            '</tr>'
          )
        })
        .join('') +
      '<tr><td>写入时间线</td>' +
      rows
        .map((r, i) => '<td><button class="alt small wide" data-apply="' + i + '">应用此版本</button></td>')
        .join('') +
      '</tr></tbody></table>'
    select(active)
    schedule()
  }
  let last = -1,
    occ = 0
  box.onclick = (e) => {
    const b = e.target.closest('button')
    if (!b) return
    if ('jump' in b.dataset) {
      const j = +b.dataset.jump,
        list = clips(keys[j])
      occ = last === j ? (occ + 1) % list.length : 0
      last = j
      const c = list[occ]
      if(!c)return
      at = c.start + Math.floor(c.len / 2)
      schedule()
    } else if ('apply' in b.dataset) closeModal('row' + b.dataset.apply)
    else if ('remove' in b.dataset) {
      rows.splice(+b.dataset.remove, 1)
      redraw()
    }
  }
  box.addEventListener('focusin', (e) => {
    if (!('row' in e.target.dataset)) return
    select(+e.target.dataset.row)
    const c = clips(e.target.dataset.k)[0]
    if (c && !(at >= c.start && at < end(c))) at = c.start + Math.floor(c.len / 2)
    schedule()
  })
  box.oninput = (e) => {
    const { row, k } = e.target.dataset
    if (!k) return
    select(+row)
    rows[row][k] = e.target.value
    $('#qualityReport').hidden = true
    schedule()
  }
  slider.max = Math.max(0, dur() - 1)
  slider.oninput = () => {
    at = +slider.value
    schedule()
  }
  const reviewButton=$('#vAudit')
  const connect=()=>{
    const lang=rows[active]?.name||''
    const canonical=lang.split('-').map((x,i)=>!i?x.toLowerCase():x.length===4?x[0].toUpperCase()+x.slice(1).toLowerCase():x.toUpperCase()).join('-')
    reviewButton.disabled=canonical!==lang||!/^[a-z]{2,3}(-[A-Za-z0-9]{2,8}){0,4}$/.test(lang)||rows.filter(r=>r.name===lang).length!==1
    reviewButton.title=reviewButton.disabled?'请用唯一的标准语言地区名，如 en-US':'保存版本表并审阅 '+lang
  }
  reviewButton.onclick=()=>closeModal('audit'+active)
  $('#vApply').onclick = () => closeModal('row' + active)
  $('#vOriginal').onchange = schedule
  connect()
  rebuild.show=(i,t,field)=>{
    select(i)
    if(field)box.querySelector('[data-row="'+i+'"][data-k="'+CSS.escape(field)+'"]')?.focus()
    at=t
    $('#vOriginal').checked=false
    box.querySelector('th[data-version="'+i+'"]')?.scrollIntoView({block:'nearest',inline:'nearest'})
    schedule()
  }
  return rebuild
}
async function detachInset(c, generated = false) {
  const parent = clip(c.parent), ready = c.slot.detached
  const mark = c.slot.role === 'mark'
  const data = ready ? await rpc('plateInfo', { id: c.id }) : null
  const count = (data?.painted || 0) + (data?.seen || 0)
  const views = ready ? [['source','原片'], ['clean','底图'], ['evidence','来源'], ['composite','合成']] : [['source','原片']]
  const m = modal(
    mark ? '图形借帧补底' : '画中画底图',
    `<div id="plateBoard"><div class="plateView">
       <div class="row">${views.map(([id,name]) => `<button class="small alt" data-plate="${id}">${name}</button>`).join('')}${space}<small id="plateClock"></small></div>
       <div class="bpStage"><canvas id="plateStill"></canvas></div>
       <div class="row"><button class="small alt" id="plateBack" aria-label="上一帧">${icon('back')}</button>
         <input type="range" id="plateSeek" aria-label="查看帧"><button class="small alt" id="plateNext" aria-label="下一帧">${icon('forward')}</button></div>
       <small id="plateNote" role="status"></small>
     </div><div class="plateSetup">
       <strong>${ready?'底图来源':'从同一镜头借帧'}</strong>
       <small>${count ? `采样区约 ${Math.round(100*data.seen/count)}% 来自原片，${Math.round(100*data.painted/count)}% 由补绘生成。` :
        '自动寻找目标移开后露出的背景，没有露出的区域会用周围纹理补绘。'}</small>
       <label>干净参考帧（可选）<div class="row">
         <input type="number" min="${parent.start}" max="${end(parent)-1}" id="refInset" placeholder="自动" value="${data?.reference??''}">
         <button id="plateUse" class="small alt">取此帧</button></div></label>
       <small>在原片里寻找同一镜头内没有${mark?'该图形':'画中画'}的一帧。留空可自动分析。</small>
       <label>向外去边（像素）<input type="number" min="0" max="40" step="0.5" id="insetPad" value="${data?.expand??(mark?3:7)}"></label>
       <label class="row"><input type="checkbox" id="plateAlign" ${data?.localAlign===false?'':'checked'}>局部对齐底图</label>
     </div></div>`,
    ready ? [['clear','移除底图'],['bake','重新计算','alt'],['','完成','primary']] : [['','取消'],['bake','计算底图','primary']],
    true,
  )
  const canvas=$('#plateStill'), seekBar=$('#plateSeek'), note=$('#plateNote')
  let view=ready?(generated?'evidence':'clean'):'source', t=clamp(T,c.start,end(c)-1)
  let ticket=0, loading=false, closed=false
  async function display() {
    if (loading || closed) return
    loading=true
    const stamp=ticket
    try {
      const image = view==='source' ? await frameSource(parent,t) :
        await previewBitmap('liftView',{id:c.id,t,view})
      if (stamp===ticket && !closed) {
        canvas.width=image.width
        canvas.height=image.height
        canvas.getContext('2d').drawImage(image,0,0)
        canvas.dataset.frame=t
        canvas.dataset.view=view
      }
      image.close()
    } catch(e) {
      if(!closed && stamp===ticket)note.textContent=e.message
    } finally {
      loading=false
      if(stamp!==ticket)display()
    }
  }
  function changeFrame(frame) {
    const scope=view==='source'?parent:c
    t=clamp(frame,scope.start,end(scope)-1)
    seekBar.min=scope.start
    seekBar.max=end(scope)-1
    seekBar.value=t
    $('#plateClock').textContent=t+' 帧'
    $('#plateUse').disabled=view!=='source'
    $('#plateBack').disabled=t===scope.start
    $('#plateNext').disabled=t===end(scope)-1
    for(const b of $$('#plateBoard [data-plate]')){
      b.classList.toggle('on',view===b.dataset.plate)
      b.setAttribute('aria-pressed',String(view===b.dataset.plate))
    }
    note.textContent = view==='source' ? '原片范围 '+scope.start+'–'+lastFrame(end(scope))+' 帧' :
      view!=='composite'&&data.lost.some(([a,b])=>t>=a&&t<b) ? '这一帧没有可用的底图，正在显示原片' :
      view==='evidence' ? '青色来自原片，橙色由补绘生成' : view==='clean' ? '已移除原位置的图形' : '工程合成画面'
    ticket++
    display()
  }
  for(const b of $$('#plateBoard [data-plate]'))b.onclick=()=>{view=b.dataset.plate;changeFrame(t)}
  $('#plateBack').onclick=()=>changeFrame(t-1)
  $('#plateNext').onclick=()=>changeFrame(t+1)
  seekBar.oninput=e=>changeFrame(+e.target.value)
  $('#plateUse').onclick=()=>{$('#refInset').value=t;validate()}
  const ref=$('#refInset'), pad=$('#insetPad')
  function validate(){
    dlg.querySelector('[data-end=bake]').disabled=!ref.validity.valid || !pad.validity.valid || pad.value===''
  }
  ref.oninput=pad.oninput=validate
  changeFrame(t)
  const answer=await m
  closed=true
  if(!answer)return
  const request={
    id:c.id,base:p.revision,clear:answer==='clear',expand:+pad.value,
    localAlign:$('#plateAlign').checked,
    ...(ref.value ? {reference:+ref.value} : {}),
  }
  const result=await busy('重建底图',()=>rpc('detachInset',request))
  if(!result)return
  accept(result)
  if(!request.clear && clip(c.id)?.slot?.detached)return detachInset(clip(c.id),true)
}

async function layoutGroup(c) {
  const base=p.revision, group=c.slot.group
  const members=p.clips.filter(q=>q.parent===c.parent && q.slot?.group===group)
  const rule=c.slot.flow||{}
  const bars=members.filter(q=>q.slot?.role==='mark')
  const canFollow=bars.length===1 && members.some(q=>q.slot?.role==='text') &&
    members.every(q=>q===bars[0] || q.track>bars[0].track)
  const movable=members.filter(q=>q.cue?.count)
  const opt=[['start','起点'],['center','居中'],['end','末端']]
  let data={direction:rule.direction||'',dx:0,dy:0,scale:100,gap:rule.gap??14,
    align:rule.align||'',anchor:rule.anchor||'start',width:rule.width||0,reverse:!!rule.reverse,
    follow:rule.barPadding!=null,padding:rule.barPadding??14,
    remember:true,motion:'keep',from:movable.find(q=>q.id===c.id)?.id||movable[0]?.id||c.id}
  const names=members.map(q=>q.text||slotTitle(q)||slotKind[q.slot.role])
  const times=members.flatMap(q=>q.visits||[[q.start,end(q)]])
  const start=Math.min(...times.map(([a])=>a)),last=Math.max(...times.map(([,b])=>b))-1
  const stops=new Map([[start,'入场'],[Math.floor((start+last)/2),'中段'],[last,'退场']])
  if(T>=start&&T<=last&&!stops.has(T))stops.set(T,'当前帧')
  const points=[...stops].sort((a,b)=>a[0]-b[0]).map(([at,label])=>({label,at,start:at,end:at+1}))
  let error=''
  while(p.revision===base){
    const input=(id,label,value,min,max)=>'<label>'+label+'<input type="number" id="group'+id+'" value="'+value+'" min="'+min+'" max="'+max+'" required></label>'
    const select=(id,label,values,value)=>'<label>'+label+'<select id="group'+id+'">'+option(values,value)+'</select></label>'
    const check=(id,label,on)=>'<label class="gpCheck"><input type="checkbox" id="group'+id+'" '+(on?'checked':'')+'>'+label+'</label>'
    const m=modal('整组重排 · '+group,
      '<section id="groupSettings"><div class="gpList">'+members.map((q,i)=>'<div><span class="cut">'+esc(names[i])+
        '</span><small>'+qcRange(q.start,end(q))+'</small><small>'+esc(q.cue?.count?q.cue.count+' 个动效点':'')+'</small></div>').join('')+'</div>'+
      '<div class="gpTriple">'+input('X','水平位移 · px',data.dx,-8192,8192)+input('Y','垂直位移 · px',data.dy,-8192,8192)+input('Scale','缩放 · %',data.scale,5,500)+'</div>'+
      pair(select('Direction','组内排列',[['','保持相对位置'],['row','横向排列'],['column','纵向排列']],data.direction)+
        select('Motion','动效关系',[['keep','保留各自动效'],...(movable.length?[['link','联动 · 共享路径'],['copy','复制 · 独立调整'],['unlink','解除联动']]:[])],data.motion))+
      '<div id="gpFlow" hidden>'+pair(select('Anchor','固定位置',opt,data.anchor)+select('Align','对齐方式',[['','保持原位'],...opt],data.align))+
      pair(input('Gap','间距 · px',data.gap,0,8192)+input('Width','增宽文字框至 · px（0 保持）',data.width,0,8192))+
      (canFollow?pair(check('Follow','下方图形作为底条',data.follow)+input('Padding','左右留白 · px',data.padding,0,8192)):'')+
      '<div class="row">'+check('Reverse','反转顺序',data.reverse)+check('Remember','版本内容变化时自动重排',data.remember)+'</div></div>'+
      '<div id="gpSource" hidden>'+select('From','动效来源（覆盖其他成员的动效）',movable.map(q=>[q.id,names[members.indexOf(q)]]),data.from)+'</div>'+
      '<small id="gpInfo"></small>'+(error?'<small role="alert">'+esc(error)+'</small>':'')+'</section>',
      [['','取消'],['layout','预览重排','primary']])
    const change=()=>{
      const flow=$('#groupDirection').value, mode=$('#groupMotion').value
      $('#gpFlow').hidden=!flow
      $('#gpSource').hidden=!['copy','link'].includes(mode)
      const follow=!!$('#groupFollow')?.checked
      if(canFollow)$('#groupPadding').disabled=!follow
      $('#gpInfo').textContent=flow&&follow?'底条按文字总宽等比缩放、居中，保留原动效。请在预览中检查底条高度。':
        mode==='link'?'同组共用运动中心。以后修改一处路径，已联动的成员会跟随。':
        mode==='copy'?'按各自时长复制动效。之后可分开调整。':
        !flow&&rule.direction?'这次应用会关闭本组的版本自动重排。':
        flow?'按原片位置排序，保留修复区域。检查入场、退场和长文字是否越界。':
        '只调整本镜头的标题和图形。分组不会改动原片的修复区域。'
    }
    $('#groupDirection').onchange=$('#groupMotion').onchange=change
    if(canFollow)$('#groupFollow').onchange=change
    const go=dlg.querySelector('[data-end=layout]')
    go.onclick=e=>{
      for(const field of $$('#groupSettings input[type=number]'))
        if(field.offsetWidth&&!field.reportValidity()){e.stopPropagation();return}
    }
    change()
    if(!await m)return
    const val=name=>$('#group'+name).value
    data={dx:+val('X'),dy:+val('Y'),scale:+val('Scale'),direction:val('Direction'),motion:val('Motion'),
      anchor:val('Anchor'),align:val('Align'),gap:+val('Gap'),width:+val('Width'),from:val('From'),
      follow:!!$('#groupFollow')?.checked,padding:canFollow?+val('Padding'):0,
      reverse:$('#groupReverse').checked,remember:$('#groupRemember').checked}
    const {direction,dx,dy,scale,anchor,align,gap,width,reverse,remember,motion,from}=data
    const op={op:'layout',id:['copy','link'].includes(motion)?from:c.id,dx,dy,scale:scale/100,motion,
      ...((direction||rule.direction)?{remember:!!direction&&remember}:{}),
      ...(direction?{flow:{direction,anchor,align:align||undefined,gap,width,reverse,
        ...(data.follow?{barPadding:data.padding}:{})}}:{})}
    try{
      const result=await trialReview(group+' · '+members.length+' 个成员',base,[op],points,true)
      if(result!=='back')return
      error=''
    }catch(e){error=e.message}
  }
  toast('工程已更新，请重新选择分组')
}
