// All locating, permission checks and comparisons run in Rust. The editor
// holds only explicit appearances. Filtering never adds another occurrence.
const workflowSchema = 'frameweft.workflow/2'
const workflowFrame = r => r[1] === r[0] + 1 ? String(r[0]) : r[0] + '–' + (r[1] - 1)
const workflowStale = d => d.reviewed !== d.key || d.workflow.base !== p.revision

// Keep the empty assistant useful without credentials. Query the existing
// layers on the playhead, without decoding, searching ahead or preselecting peers.
let workflowFrameTicket = 0
async function workflowHere() {
  const host = $('#wfHere')
  if (!host || !agent.open || playing) return
  const stamp = p.revision + ':' + T
  if (host.dataset.stamp === stamp) return
  host.dataset.stamp = stamp
  const ticket = ++workflowFrameTicket, frame = T
  host.replaceChildren()
  try {
    const result = await rpc('agentLocate', {query:'', frame, all:true, graphics:true})
    if (ticket !== workflowFrameTicket || !host.isConnected || frame !== T || p.revision !== result.base) return
    const items = result.items.filter(h => h.editable)
      .sort((a,b)=>Number('replacement' in a)-Number('replacement' in b)).slice(0, 4)
    if (!items.length) return
    host.innerHTML = '<small>第 ' + frame + ' 帧 · 可编辑图层</small>' + items.map(h =>
      '<button data-ai="wfHere" data-here="' + esc(h.id) + '"><span class="cut">' +
      esc('replacement' in h ? '图形 · '+workflowImage(h.replacement) : h.text || '空白文字') + '</span>' + space + '<small>' + workflowFrame(h.range) + ' 帧</small>' + icon('edit') + '</button>').join('')
  } catch {
    // The always-visible search button can retry an interrupted query.
    delete host.dataset.stamp
  }
}

// An incoming script supplies a proposal, not its own verification rules.
// The native session owns the two opened files, the frozen task and the
// optional destination. The panel only holds a handle and local corrections.
async function workflowHandoff(task, startup=false) {
  stop()
  await chain
  await resync
  if(job || agent.busy || agent.draft)throw Error('请先处理正在进行的任务或草稿')
  const base=p.revision
  let pair
  try {
    pair=await busy('打开清单与提案',()=>rpc('agentHandoffOpen',{task,startup,base}))
  } catch(e) {
    if(base!==p.revision || /已取消|已停止/.test(e.message))throw e
    if(!agent.open)await agentToggle()
    else await workflowRecovery()
    const missing=p.assets.find(a=>state.missing.includes(a.id)&&e.message.includes(a.name))
    const problem=missing?'无法读取「'+missing.name+'」。请把原素材放回原位后重试，或重新定位素材。':e.message
    const action=await modal('无法核对交接提案','<p>'+esc(problem)+'</p>'+
      (missing?'<p>清单已保留。如果重新定位后工程版本发生变化，请按新版重新生成清单和提案。</p>':''),
      [['','关闭'],...(missing?[['locate','重新定位素材…','alt']]:[]),['retry',startup?'重试':'重新选择提案…','primary']])
    if(action==='retry')return workflowHandoff(task,startup)
    if(action==='locate')return relinkAsset(missing.id)
    return
  }
  if(!pair)return
  if(state.missing.length && base===p.revision)accept(await rpc('state'),{keep:true})
  if(base!==p.revision)throw Error('基准工程已变化，请重新选择')
  if(!agent.open)await agentToggle()
  const options={incoming:pair.incoming,output:pair.output,name:pair.name,corrections:{}}
  return workflowRun(pair.task,null,options)
}
function taskFocus(report,h){
  const checks=report.task.requirements.checks||[]
  return checks.find(c=>c.expect==='changed'&&h.visits.some(([a,b])=>a<=c.frame&&c.frame<b))?.frame??
    h.proofs?.find(hit=>hit.pixels===0)?.frame??h.visits[0]?.[0]??h.range[0]
}
function workflowFixes(report,options){
  if(!options?.incoming)return []
  return report.targets.flatMap((h,i)=>{
    const graphic=h.kind==='graphic'
    const observed=graphic?h.observedReplacement:h.observedText
    const expected=report.task.requirements.targets[i].values[graphic?'replacement':'text']
    if(typeof observed!=='string'||expected===observed)return []
    return [{id:h.id,graphic,expected,observed,frame:taskFocus(report,h)}]
  })
}
async function workflowReturn(){
  const d=agent.draft
  const approval=await workflowAccept('write')
  if(!approval || d!==agent.draft)return
  const target=d.output
  let returnFile=false
  if(target){
    const action=await modal(Array.isArray(approval)?'交还人工复核的提案':'交还已核对的提案',
      '<p>本次只新建提案，保留原工程和脚本初稿。</p><div class="wfPath">'+esc(target)+'</div>'+
      (Array.isArray(approval)?'<small>图形含推算像素。脚本重新核对仍会提示复核。</small>':
        '<small>脚本可按同一份要求清单重新核对。画面质量仍需人工确认。</small>'),
      [['','取消'],['other','另选文件'],['return','交还提案','primary']])
    if(!action)return
    if(d!==agent.draft || workflowStale(d))throw Error('草稿已变化，请重新核对')
    returnFile=action==='return'
  }
  const ok=await rpc('agentWrite',{key:d.key,incoming:d.incoming,returnFile,
    reviewedArtwork:Array.isArray(approval)?approval:undefined})
  if(ok){
    if(returnFile){
      d.returned=true
      d.returnedKey=d.key
      d.output=null
      agentRender()
    }
    toast(returnFile?'已交还提案，原工程未更改':'已保存修改提案')
  }
}

const workflowImage = id => id ? asset(id)?.name || '缺失图片' : '原片图形'
function workflowPicture(id) {
  return '<span class="wfPicture" data-wfpicture="' + esc(id) + '">' + (id ? '' : icon('image')) + '</span>'
}
function workflowThumbs(root) {
  for (const el of root.querySelectorAll('[data-wfpicture]')) {
    const a = asset(el.dataset.wfpicture)
    if (a) queueTile(el, a, 0, null, false, true)
  }
  nextTile()
}
function workflowOptions(ids, selected) {
  return ids.map(id => {
    const a = asset(id)
    const name = workflowImage(id) + (a ? ' · ' + a.w + '×' + a.h : '')
    return '<option value="' + esc(id) + '"' + (id === selected ? ' selected' : '') + '>' + esc(name) + '</option>'
  }).join('')
}

// A visit is a reason to look at a frame. Only an explicit edit or
// checkmark can make the corresponding layer part of the task.
function workflowInspector(base){
  const root=$('#wfEvidence'), stage=$('#wfEvidence canvas'), title=$('#wfAt'), reason=$('#wfReason')
  let current=T, ticket=0
  const show=async (frame,text)=>{
    current=clamp(frame,0,dur()-1)
    const id=++ticket
    if(text)reason.textContent=text
    $('#wfBack').disabled=!current
    $('#wfForward').disabled=current>=dur()-1
    title.textContent='第 '+current+' 帧'
    stage.hidden=true
    try{
      const packet=await rpc('frame',{t:current,quality:'half',shared:false},true)
      if(!root.isConnected || id!==ticket || p.revision!==base)return
      const [w,h]=new Uint32Array(packet,0,2)
      stage.width=w
      stage.height=h
      stage.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(packet,8),w,h),0,0)
      stage.dataset.frame=current
      stage.hidden=false
    }catch(e){
      if(id===ticket)reason.textContent=e.message
    }
  }
  $('#wfBack').onclick=()=>show(current-1)
  $('#wfForward').onclick=()=>show(current+1)
  root.onclick=e=>{
    const b=e.target.closest('[data-frame]')
    if(b)show(+b.dataset.frame,b.title)
  }
  const update=ctx=>{
    root.hidden=false
    const missed=ctx.unindexed+ctx.outdated
    const notes=[missed?missed+' 段原片未建索引或已过期':'',ctx.pending?ctx.pending+' 行待识读':'',
      ctx.unplanned?ctx.unplanned+' 处未列入抽样':''].filter(Boolean)
    $('#wfCoverage').textContent=notes.join(' · ') || '仅检查现有图层和本地索引'
    $('#wfSampleFrames').innerHTML=ctx.samples.length?'<small>建议查看</small>'+ctx.samples.map(t=>
      `<button class="small alt" data-frame="${t}" title="第 ${t} 帧 · 本机抽样，仅查看">${t}</button>`).join(''):''
    const index=$('#wfIndex')
    index.hidden=!ctx.observed.length
    index.innerHTML='<summary>原片索引 · '+ctx.matches+' 条'+(ctx.matches>ctx.observed.length?'，显示前 '+ctx.observed.length+' 条':'')+'</summary>'+
      ctx.observed.map(row=>`<button class="small" data-frame="${row.frame}" title="原片索引 · ${esc(row.text)}${row.needsReview?' · 待复核':''}">
        <span class="cut">${esc(row.text)}</span>${row.frame} 帧</button>`).join('')
    show(ctx.samples[0]??T,ctx.samples.length?'抽样仅供定位，勾选后才会加入修改。':'当前画面 · 未安排抽样')
  }
  return {show,update}
}
async function workflowEdit(importing = false, preferred = sel) {
  if (agent.busy || job) return toast('请先完成当前任务')
  stop()
  await chain
  await resync
  const base = p.revision, draft = agent.draft
  if (draft?.workflow) return workflowCheck(draft)
  const action = draft ? '核对草稿' : '试改并核对'
  const launch = plan => {
    if (p.revision !== base || agent.draft !== draft) throw Error('工程或草稿已更新，请重新选择')
    return workflowRun(plan, draft)
  }
  if (importing) {
    const done = modal('打开工作流', '<div class="row"><span>粘贴工作流 JSON，或读取本机文件。</span>' +
      space + '<button class="alt small" id="wfRead">' + icon('file') + '读取文件</button></div>' +
      '<textarea id="wfPlan" spellcheck="false" rows="11" aria-label="工作流 JSON" placeholder="' + workflowSchema + '"></textarea>' +
      '<div id="wfSummary" role="status"></div>', [['', '取消'], ...(!draft?[['pair','配对提案…','alt']]:[]), ['go', action, 'primary']], true)
    dlg.classList.add('wfDialog')
    const box = $('#wfPlan'), go = $('#dialog [data-end=go]'), info = $('#wfSummary')
    let value
    const pair=dlg.querySelector('[data-end=pair]')
    const parse = () => {
      go.disabled = true
      if(pair)pair.disabled=true
      try {
        const q = JSON.parse(box.value)
        const r = q?.requirements
        if (q?.schema !== workflowSchema || !Array.isArray(r?.targets) || !r.targets.length)
          throw Error('请选择包含目标的 ' + workflowSchema + ' 清单')
        if (r.base !== base) throw Error('工程修订不一致，请重新定位目标')
        info.textContent = r.intent + ' · ' + r.targets.length + ' 个目标' +
          (draft ? ' · 仅核对已有草稿' : q.candidate ? ' · 先核对候选操作' : ' · 按目标试改')
        value = q
        if(pair){
          pair.disabled=!!q.candidate
          pair.title=pair.disabled?'需要不含候选操作的 workflow/2 清单':'读取一份 .fwp 提案，按清单逐处核对'
          if(!pair.disabled)info.textContent+=' · 可配对 .fwp 提案'
        }
        go.disabled = false
      } catch (e) {
        info.textContent = !box.value ? '先核对目标和工程修订。通过后可逐组预览。'
          : e instanceof SyntaxError ? '请检查 JSON 格式' : e.message
      }
    }
    $('#wfRead').onclick = async () => {
      try {
        const input = await rpc('agentWorkflowLoad')
        if (!input || !box.isConnected) return
        box.value = JSON.stringify(input, null, 2)
        parse()
      } catch (e) { info.textContent = e.message }
    }
    box.oninput = parse
    parse()
    box.focus()
    const choice=await done
    if(choice==='pair')return workflowHandoff(value)
    if(choice==='go')return launch(value)
    return
  }

  const images = p.assets.filter(a=>a.kind==='image' && a.digest && !state.missing.includes(a.id)).map(a=>a.id)
  const done = modal(draft ? '设置核对目标' : '本机改字与换图',
    '<div class="row"><input type="search" placeholder="查找文字、图形或图片名" aria-label="查找文字、图形或图片名" id="wfFind">' +
    '<span id="wfCount" class="cut"></span><button class="small" id="wfPrev">上一页</button>' +
    '<button class="small" id="wfNext">下一页</button></div>' +
    `<div id="wfFilter">
      <label>第<input id="wfOrder" type="number" min="1" step="1" placeholder="全部" aria-label="第几次出现">次出现</label>
      <label><input id="wfSkip" type="checkbox">跳过帧</label>
      <input id="wfStart" disabled type="number" min="0" max="${dur()-1}" value="0" aria-label="跳过首帧">至
      <input id="wfEnd" disabled type="number" min="0" max="${dur()-1}" value="${T}" aria-label="跳过末帧（含）">
      ${space}<button class="small alt" id="wfReset">清除条件</button>
    </div>
    <div id="wfFinder">
      <div class="wfTable"><div class="wfHead"><span>当前内容</span><span>查看帧</span><span>改为</span></div>
        <div class="scroll" id="wfRows"></div></div>
      <aside id="wfEvidence">
        <div id="wfImage"><canvas aria-label="本机画面预览"></canvas></div>
        <div class="row"><button id="wfBack" aria-label="上一帧" class="small">${icon('prev')}</button><time id="wfAt"></time>
        <button id="wfForward" aria-label="下一帧" class="small">${icon('next')}</button></div>
        <div id="wfReason" role="status"></div><div id="wfSampleFrames"></div>
        <details id="wfIndex" hidden></details><small id="wfCoverage"></small>
      </aside>
    </div><div id="wfChosen" hidden></div>`+
    '<div class="row" id="wfCommon" hidden><input id="wfBatch" placeholder="为勾选的各处填写相同文字" aria-label="统一改为">' +
    '<button class="small alt" id="wfFill">填入所选</button></div>' +
    '<div id="wfSummary" role="status"></div>',
    [['', '取消'], ...(!draft && agent.conn?.ready ? [['attach','附到下次指令','alt']]:[]), ['go', action, 'primary']], true)
  dlg.classList.add('wfDialog')
  const rows = $('#wfRows'), find = $('#wfFind'), go = $('#dialog [data-end=go]')
  const chosen = new Map(), typed = new Map()
  const evidence=workflowInspector(base), excluded=new Set()
  const ordinal=$('#wfOrder'), skip=$('#wfSkip'), firstFrame=$('#wfStart'), lastFrame=$('#wfEnd')
  let page = 0, ticket = 0, timer, data
  let querying=false
  const skipped=()=>skip.checked?[[firstFrame.valueAsNumber,lastFrame.valueAsNumber+1]]:[]
  const reasonFor=h=>{
    if(h.status==='protected'||h.status==='excluded'||!h.editable)return h.reason||'受保护'
    if(!h.events.length)return '没有可核对的观测'
    if(ordinal.value && h.events.length>1)return '整层会改到其他经过，请先拆分'
    if(skipped().some(([l,r])=>l<h.range[1]&&h.range[0]<r))return '整层会改到跳过时段，请先拆分'
    return ''
  }
  const sync = () => {
    const all = [...chosen.values()]
    const changed = all.filter(h => 'replacement' in h
      ? typed.has(h.id) && typed.get(h.id) !== h.replacement
      : typed.get(h.id)?.trim() && typed.get(h.id) !== h.text).length
    go.disabled = querying || !changed || changed !== all.length
    $('#wfFill').disabled=querying
    const attach=dlg.querySelector('[data-end=attach]')
    if(attach)attach.disabled=go.disabled||all.length>32
    $('#wfCommon').hidden = all.filter(h => !('replacement' in h)).length < 2
    const chips=$('#wfChosen')
    chips.hidden=!all.length
    chips.innerHTML=all.map((h,i)=>`<button class="small alt" data-remove="${i}" title="从修改中移除">
      <span class="cut">${esc(h.text||workflowImage(h.replacement))}</span>${workflowFrame(h.range)} ×</button>`).join('')
    chips.onclick=e=>{
      const b=e.target.closest('[data-remove]')
      if(b){chosen.delete(all[+b.dataset.remove].id);sync()}
    }
    $('#wfSummary').textContent = !all.length ? '输入新文字或选择工程里的图片，只修改勾选的图层。'
      : '已选 ' + all.length + ' 处 · ' + (go.disabled ? '还有 ' + (all.length - changed) + ' 处待填写' :
        draft ? '将与当前勾选的修改对照' : '只生成本机草稿，确认后再应用')
    for (const line of rows.querySelectorAll('.wfRow')) {
      const h = data.items[+line.dataset.row]
      line.querySelector('input[type=checkbox]').checked = chosen.has(h.id)
      line.classList.toggle('marked', chosen.has(h.id))
    }
  }
  const draw = () => {
    const hits = data.items
    rows.innerHTML = hits.map((h, i) => {
      const blocked=reasonFor(h), disabled=blocked?' disabled':''
      const graphic = 'replacement' in h
      const text = esc(graphic ? workflowImage(h.replacement) : h.text || '空白文字')
      const value = typed.get(h.id) ?? h.replacement
      const edit = graphic
        ? '<div class="wfImageEdit">' + workflowPicture(value) + '<select aria-label="替换 ' + text + '"' +
          disabled + '>' + workflowOptions([...new Set(['', h.replacement, ...images])], value) + '</select></div>'
        : '<input type="text" aria-label="修改 ' + text + '" placeholder="' +
          (blocked ? '只读' : '输入新文字') + '"' + disabled + '>'
      const stops=h.events.map((v,n)=>v.frame==null?'':`<button class="small alt" data-visit="${n}" title="${esc(v.reason)}">
        ${v.n?'第 '+v.n+' 次 · ':''}${v.frame}</button>`).join('')
      const hint=blocked || (h.status==='review'?h.reason:'')
      return '<div class="wfRow" data-row="' + i + '">' +
        '<label class="row"><input type="checkbox" aria-label="选择 ' + text + '"' + disabled + '>' +
        (graphic ? workflowPicture(h.replacement) : '') +
        '<span class="cut" title="' + text + '">' + text + '</span></label><div class="wfStops">' +
        stops+'</div>' + edit +
        `<div class="wfWhy"><small>${workflowFrame(h.range)} 帧</small><span>${esc(hint)}</span>
          <button data-exclude class="small" title="被排除的图层不计入出现顺序">${excluded.has(h.id)?'恢复':'排除'}</button></div></div>`
    }).join('') || '<p class="wfEmpty">' + (find.value ? '没有匹配的文字或图形' : '还没有可编辑的文字或图形。可先在画面中框选。') + '</p>'
    workflowThumbs(rows)
    evidence.update(data.context)
    for (const line of rows.querySelectorAll('.wfRow')) {
      const h = hits[+line.dataset.row], field = line.querySelector('input[type=text], select')
      for(const b of line.querySelectorAll('[data-visit]'))b.onclick=()=>{
        const v=h.events[+b.dataset.visit]
        const original=h.original && h.original!==h.text?'原文「'+h.original+'」 · ':''
        const why=v.status==='candidate'?'第 '+v.n+' 次出现 · '+workflowFrame(v.range)+' 帧':v.reason
        evidence.show(v.frame,original+why)
      }
      line.querySelector('[data-exclude]').onclick=()=>{
        if(excluded.has(h.id))excluded.delete(h.id)
        else excluded.add(h.id)
        chosen.delete(h.id)
        if(ordinal.value)chosen.clear()
        load()
      }
      const toggle = on => {
        if (on) chosen.set(h.id, h)
        else chosen.delete(h.id)
        sync()
      }
      line.querySelector('input[type=checkbox]').onchange = e => toggle(e.target.checked)
      if ('replacement' in h) {
        field.onchange = () => {
          typed.set(h.id, field.value)
          field.previousElementSibling.outerHTML = workflowPicture(field.value)
          workflowThumbs(field.parentNode)
          toggle(field.value !== h.replacement)
        }
        if (field.options.length===1) {
          field.disabled = line.querySelector('input').disabled = true
          field.options[0].textContent = '请先导入图片'
        }
      } else {
        field.value = typed.get(h.id) ?? ''
        field.oninput = () => { typed.set(h.id, field.value); toggle(true) }
      }
    }
    $('#wfPrev').disabled = page === 0
    $('#wfNext').disabled = data.offset + hits.length >= data.total
    $('#wfCount').textContent = data.total > 64 ? (data.offset+1) + '–' + (data.offset+hits.length) + ' / ' + data.total : data.total + ' 处'
    sync()
  }
  async function load(first = false) {
    const stamp = ++ticket
    querying=rows.inert=true
    sync()
    try {
      if(!ordinal.validity.valid || (skip.checked && (!firstFrame.validity.valid || !lastFrame.validity.valid ||
        !(firstFrame.valueAsNumber<=lastFrame.valueAsNumber))))throw Error('请核对出现序号和跳过的帧范围')
      const result = await rpc('agentLocate', {query: find.value, all:true, graphics:true, offset: page * 64,
        context:true,ordinal:ordinal.valueAsNumber||undefined,skip:skipped(),exclude:[...excluded],budget:6,
        focus: first ? preferred : undefined})
      if (!rows.isConnected || ticket !== stamp) return
      if (result.base !== base) throw Error('工程已更新，请重新打开')
      data = result
      querying=rows.inert=false
      page = Math.floor(data.offset / 64)
      const i = first ? data.items.findIndex(h => h.id === preferred && !reasonFor(h)) : -1
      if (i >= 0 && (!('replacement' in data.items[i]) || data.items[i].replacement || images.length))
        chosen.set(preferred, data.items[i])
      draw()
      rows.scrollTop = 0
      if (i >= 0) rows.querySelector('[data-row="' + i + '"]').querySelector('input[type=text], select').focus()
    } catch (e) {
      if (rows.isConnected && ticket === stamp) {
        rows.inert=false
        rows.textContent=e.message
        $('#wfEvidence').hidden=true
        querying=true
        sync()
      }
    }
  }
  go.disabled = true
  $('#wfFill').onclick = () => {
    const val = $('#wfBatch').value
    if (!val.trim()) return $('#wfBatch').focus()
    for (const [id, h] of chosen) if (!('replacement' in h)) typed.set(id, val)
    draw()
  }
  $('#wfNext').onclick = () => { ++page; load() }
  $('#wfPrev').onclick = () => { --page; load() }
  function filter(reset){
    ++ticket
    if(reset || ordinal.value)chosen.clear()
    querying=rows.inert=true
    sync()
    page = 0
    clearTimeout(timer)
    timer = setTimeout(load, 110)
  }
  find.oninput=()=>filter(false)
  ordinal.oninput=firstFrame.oninput=lastFrame.oninput=()=>filter(true)
  skip.onchange=()=>{
    firstFrame.disabled=lastFrame.disabled=!skip.checked
    filter(true)
  }
  $('#wfReset').onclick=()=>{
    find.value=ordinal.value=''
    skip.checked=false
    firstFrame.disabled=lastFrame.disabled=true
    excluded.clear()
    filter(true)
  }
  find.focus()
  load(true)
  const result = await done
  ++ticket
  clearTimeout(timer)
  if (result !== 'go' && result !== 'attach') return
  const targets = [...chosen.values()].map(h => {
    const key = 'replacement' in h ? 'replacement' : 'text'
    return {id:h.id, before:{[key]:h[key]}, range:h.range, values:{[key]:typed.get(h.id)}}
  })
  const task=taskFor({base, intent:'修改已选的 ' + targets.length + ' 处内容，保留其他图层', targets})
  if(result==='attach'){
    agent.textTask=task
    agentRender()
    $('#aPrompt').focus()
    return
  }
  await launch(task)
}

async function workflowRun(plan, draft = null, options = {}) {
  if(!draft) {
    ++taskTicket
    pendingTask={task:plan,options}
    agentRender()
  }
  const revision = p.revision, key = draft?.key
  const result = await busy(draft ? '重新核对所选修改' : '核对本机草稿', () =>
    rpc(draft ? 'agentWorkflowCheck' : 'agentWorkflow', {plan, key,
      incoming:options.incoming, corrections:options.corrections,rebuild:options.rebuild,
      budget:options.budget,probe:options.probe,allFrames:options.allFrames}))
  if (revision !== p.revision || (draft && (agent.draft !== draft || draft.key !== key)))
    throw Error('工程或所选修改已更新，请重新核对')
  const report = result.workflow
  if (draft) {
    draft.workflow = report
    draft.frozen=true
    draft.reviewed = draft.key
    agentRender()
    if (!options.allFrames) return workflowReport(report)
    return
  }
  if (!result.key) {
    pendingTask={task:report.task,report,options}
    agentRender()
    const action = await workflowReport(report, !!plan.candidate,options)
    if (action === 'repair') return workflowRun(report.task)
    return
  }
  pendingTask=null
  result.frozen = true
  if(options.incoming)Object.assign(result,{incoming:options.incoming,output:options.output})
  result.reviewed = result.key
  agent.draft = result
  agent.after = true
  agent.picking = false
  agent.last = null
  agent.error = ''
  original = false
  mode = 'select'
  if (!agent.open) await agentToggle()
  if (result.changes.length) seek(result.changes[0].t)
  agentRender()
  drawAll()
  refresh()
}

async function workflowCheck(draft) {
  await resync
  if (!draft || agent.draft !== draft) return
  if (draft.workflow.base !== p.revision) return toast('基准工程已编辑，请在新修订上重新定位目标')
  return workflowRun(undefined, draft)
}

function workflowSamples(w) {
  // Keep a chronological list in the inspector. The report has all probes.
  const rows = [...w.samples].sort((a,b) => a.frame-b.frame)
  return '<div id="wfProbes"><small>' + (w.scopeCoverage?.complete?'全部帧':'抽查帧') + ' · 点击定位</small>' + rows.map(r => {
    const value = r.pixels == null ? '无法对比' : r.pixels ? r.pixels.toLocaleString('zh-CN') + ' 像素变化' : '画面一致'
    const cls = r.codes.length ? 'bad' : r.pixels ? 'delta' : ''
    return '<button class="' + cls + '" data-ai="sample" data-time="' + r.frame +
      '"><span>第 ' + r.frame + ' 帧</span>' + space + '<small>' + value + '</small>' + icon('forward') + '</button>'
  }).join('') + '</div>'
}

function workflowPanel(d) {
  if (!workflowStale(d)) return taskPanel(d)
  const moved = d.workflow.base !== p.revision
  const label = moved ? '基准工程已编辑' : '所选修改已变化'
  const summary = moved ? '原报告仅适用于试改前的工程。' : '请按最初目标重新核对勾选的修改。'
  return '<div class="wfResult attention"><strong>' + label + '</strong><p>' + summary + '</p><div class="row">' +
    (moved ? '' : agentBtn('wfCheck', 'refresh','重新核对')) +
    agentBtn('wfSave','save','保存目标','另存最初的工作流 JSON，包含全部目标') + '</div></div>'
}

async function workflowReport(w, repair = false, options = null) {
  const buttons = [['','关闭']]
  const fixes=workflowFixes(w,options)
  if(options?.incoming){
    buttons.push(['rebuild','按清单重建',fixes.length?'alt':'primary'])
    if(fixes.length)buttons.push(['fix','核对修正','primary'])
  }
  if (repair) buttons.push(['repair','按要求补回并核对','primary'])
  if (agent.draft?.workflow === w && !w.ok && agent.draft.frozen &&
      agent.draft.groups.some(g=>!g.selected)) buttons.push(['restore', '恢复全部并核对', 'primary'])
  const at = (t, text, id='') => '<button data-wftime="' + t + '" data-target="'+esc(id)+'" title="在画布上查看第 ' + t + ' 帧">' +
    esc(text) + icon('forward') + '</button>'
  const ids = new Map(w.targets.map(h=>[h.id,h]))
  const issue = x => {
    const c = clip(x.id), target = ids.get(x.id)
    const t = x.frame ?? x.range?.[0] ?? (target?taskFocus(w,target):c?.start)
    const message = x.code==='wrong_value'&&x.field==='text'?'提案文字与要求不符':
      x.code==='wrong_value'&&x.field==='slot'&&target?.kind==='graphic'?'提案图片与要求不符':x.label || ({unsampled:'没有抽查到这一处', no_visible_change:'抽查帧未见文字变化',
      type_error:'文字排版失败', small_type:'字号已缩小，请核对可读性', layout:'排版可能溢出',
      reading_speed:'字幕阅读时间较短', offscreen:'图层中心在画外',
      track_gap:'存在跟踪缺口', track_weak:'跟踪较弱，请核对位置',
      plate_gap:'缺少可用底图', plate_weak:'底图对齐不稳定'}[x.code] || '请检查此帧')
    return '<div class="row wfIssue"><span class="cut">' + esc((c?.text ? c.text + ' · ' : '') + message +
      (x.field && !['text','slot'].includes(x.field) ? ' (' + x.field + ')' : '')) + '</span>' + space + (t == null ? '' : at(t, '第 ' + t + ' 帧',x.id)) + '</div>'
  }
  const correction = (f,i) => {
    const value=options.corrections[f.id]??f.observed
    const title=f.graphic?'图形 · '+workflowImage(clip(f.id)?.slot?.replacement):clip(f.id)?.text||'空白文字'
    const want=f.graphic?workflowImage(f.expected):f.expected||'擦除文字'
    const attrs='data-wffix="'+i+'" aria-label="修正第 '+f.frame+' 帧的提案"'
    const field=f.graphic?'<div class="wfImageEdit">'+workflowPicture(value)+'<select '+attrs+'>'+
      workflowOptions([f.observed,f.expected],value)+'</select></div>':
      '<textarea rows="1" '+attrs+'>'+esc(value)+'</textarea>'
    return '<div class="wfFix"><div class="row"><b>'+esc(title)+'</b>'+space+at(f.frame,'第 '+f.frame+' 帧',f.id)+'</div>'+
      '<div class="wfWanted"><span>要求</span><strong>'+esc(want)+'</strong><button class="small alt" data-wfcopy="'+i+'">填入要求值</button></div>'+
      '<label>提案'+field+'</label></div>'
  }
  const status = w.status==='review'?'待复核':w.ok ? (w.scopeCoverage?.complete?'逐帧核对一致':'已核实抽查项') : w.issues.length + ' 项未通过'
  const open = modal('核对报告 · ' + status,
    '<div class="wfIntent">' + esc(w.intent) + '</div><div class="scroll wfDetail">' +
    (options?.incoming?'<div class="wfIncoming">'+icon('file')+'<span class="cut">'+esc(options.name)+'</span>'+space+
      '<small>要求已固定 · 只修正提案</small></div>':'')+
    (fixes.length?'<h3>修正提案</h3>'+fixes.map(correction).join(''):'')+
    (w.scopeCoverage ? '<p class="wfScope">清单范围 ' + workflowFrame(w.scope) + ' 帧 · 已查 ' +
      w.scopeCoverage.checked + ' / ' + w.scopeCoverage.total + ' 帧' +
      (w.scopeCoverage.complete ? '' : '<br>未查帧段　' + w.scopeCoverage.untested.map(workflowFrame).join('、')) + '</p>' : '') +
    (w.issues.length ? '<h3>需要纠正</h3>' + w.issues.map(issue).join('') : '') +
    (w.riskCount ? '<h3>风险帧 · ' + w.riskCount + ' 项</h3>' + w.risks.map(issue).join('') +
      (w.risks.length < w.riskCount ? '<small>仅显示前 ' + w.risks.length + ' 项</small>' : '') : '') +
    '<h3>目标 · ' + w.targets.length + ' 处</h3>' + w.targets.map((h, i) => {
      const c = clip(h.id), v = w.task.requirements.targets[i].values
      const label = 'replacement' in v
        ? '图形 · '+workflowImage(c?.slot?.replacement)+' → '+workflowImage(v.replacement)
        : (c?.text ? c.text + ' → ' : '') + (v.text ?? Object.keys(v).join('、'))
      const state = ({already:'原本一致', matched:'已达到', mismatch:'有偏差', missed:'漏改'})[h.state]
      return '<div class="row wfTarget"><span class="cut" title="' + esc(label) + '">' + esc(label) +
        '</span>' + space + '<small>' + (h.planned===false?'缺少计划':state) + '</small>' + at(h.visits[0]?.[0] ?? h.range[0], workflowFrame(h.range) + ' 帧',h.id) + '</div>' + taskEvidence(h)
    }).join('') +
    '<h3>' + (w.scopeCoverage?.complete?'逐帧核对':'画面抽查') + ' · 点击定位</h3><div id="wfSamples">' + [...w.samples].sort((a,b) => a.frame-b.frame).map(s =>
      '<button data-wftime="' + s.frame + '" class="' + (s.codes.length ? 'bad' : s.pixels ? 'delta' : '') + '">' +
      '<span>第 ' + s.frame + ' 帧</span><small>' + (s.pixels == null ? '无法对比' : s.pixels ? s.pixels.toLocaleString('zh-CN') + ' 像素变化' : '画面一致') +
      '</small></button>').join('') + '</div></div>' +
    '<small>' + (options?.incoming?'按清单重建会放弃初稿中的其它修改。':agent.draft ? '定位后可在助手中对比改前与改后。' : '未生成草稿。定位后显示当前工程。') +
    (w.scopeCoverage?.complete?'已查清单范围内全部帧，画面质量仍需人工确认。':'抽查结果只适用于列出的帧。')+'</small>', buttons, true)
  dlg.classList.add('wfDialog')
  if(fixes.length){
    workflowThumbs(dlg)
    const inputs=[...dlg.querySelectorAll('[data-wffix]')]
    const sync=()=>{
      dlg.querySelector('[data-end=fix]').disabled=!inputs.some((el,i)=>el.value!==fixes[i].observed)
    }
    inputs.forEach((box,i)=>{
      // A jump back to the observed value must also discard an unsent correction.
      box.oninput=()=>{
        const f=fixes[i]
        if (f.graphic) {
          box.previousElementSibling.outerHTML=workflowPicture(box.value)
          workflowThumbs(box.parentNode)
        }
        if (box.value===f.observed) delete options.corrections[f.id]
        else options.corrections[f.id]=box.value
        sync()
      }
      dlg.querySelector('[data-wfcopy="'+i+'"]').onclick=()=>{
        box.value=fixes[i].expected
        box.focus()
        box.oninput()
      }
    })
    sync()
  }
  for (const b of dlg.querySelectorAll('[data-wftime]')) b.onclick = () => {
    closeModal()
    stop()
    mode = 'select'
    original = false
    agent.after = true
    if(b.dataset.target && clip(b.dataset.target))select(b.dataset.target)
    seek(+b.dataset.wftime)
    agentRender()
    refresh()
  }
  const action = await open
  if(action==='fix'||action==='rebuild'){
    if(w.base!==p.revision||pendingTask?.report!==w||agent.draft)throw Error('任务或基准已变化，请重新配对')
    await workflowRun(w.task,null,{...options,rebuild:action==='rebuild'})
    return
  }
  if (action === 'restore' && agent.draft?.workflow === w) {
    const d = agent.draft
    await rescope(d.groups.map(g => g.id))
    return workflowCheck(d)
  }
  return action
}

async function confirmArtwork(d,kind) {
  const key=d.key, report=d.workflow, ids=report.confirmArtwork
  for(const [i,id] of ids.entries()) {
    const target=report.targets.find(t=>t.id===id), recovered=clip(id)?.slot?.recovered
    if(!target || !recovered)throw Error('图形已更新，请重新核对')
    const [lo,hi]=target.range
    const t=lo<=T && T<hi ? T : Math.floor((lo+hi)/2)
    const action=i+1<ids.length ? '下一处' : kind==='apply'?'确认底图并应用修改':'确认底图并继续'
    const title='检查换图后的底图'+(ids.length>1?' · '+(i+1)+' / '+ids.length:'')
    const result=await markReview({id,base:report.base,range:target.range,recovered},t,false,null,{title,action})
    if(result!=='confirm' || d!==agent.draft || report!==d.workflow || key!==d.key || workflowStale(d))return false
  }
  return ids
}

async function workflowAccept(kind) {
  const d = agent.draft
  await resync
  if (!d || d !== agent.draft || !d.groups.some(x => x.selected)) return false
  if (!d.workflow || (!workflowStale(d) && d.workflow.ok)) return true
  if(workflowStale(d)){await workflowCheck(d);return false}
  if(d.workflow.confirmArtwork?.length)return confirmArtwork(d,kind)
  if(kind==='apply' && d.workflow.screening)return screenTracking(d)
  if(kind==='write'||!d.workflow.canAcceptSelection){await workflowReport(d.workflow);return false}
  const remaining=d.workflow.targets.filter(h=>h.state==='missed').length
  const action=await modal('仅采纳已核实的修改？',note('还有 '+remaining+' 处未完成。会保留剩余要求，采纳后可继续或撤销。'),
    [['','取消'],['accept','仅采纳所选','primary']])
  return action==='accept' && d===agent.draft && !workflowStale(d)
}

// A task belongs to one project revision. Recovery never restores a "pass".
let pendingTask=null, taskTicket=0, canvasTasks=[]
function taskFor(plan, source='selection'){
  return {schema:workflowSchema,requirements:{
    version:1, base:plan.base, intent:plan.intent, source, scope:plan.scope || [0,dur()],
    targets:plan.targets, checks:plan.checks||[], preserve:[], exclude:[], uncertain:[]
  }}
}
async function workflowRecovery(){
  if(!agent.open || agent.busy || agent.draft || !p?.revision)return
  const ticket=++taskTicket
  const result=await rpc('agentTaskResume')
  if(ticket!==taskTicket || result.base!==p.revision || agent.draft || agent.busy)return
  if(!pendingTask?.options?.incoming || pendingTask.task.requirements.base!==p.revision)
    pendingTask=result.saved?.task ? result.saved : null
  canvasTasks=result.canvas||[]
  agentRender()
}
function canvasRecoveryBar(){
  if(canvasTasks[0]?.revision!==p.revision)return ''
  return '<div class="wfResume"><strong>画布修改 · 已采纳 '+canvasTasks.length+' 处</strong>'+
    canvasTasks.slice(0,4).map((r,i)=>'<button class="wfProblem" data-ai="wfCanvas" data-item="'+i+'">'+
      '<span>'+esc(r.requirements.intent)+'</span>'+space+'<small>'+workflowFrame(r.range)+' 帧</small>'+icon('forward')+'</button>').join('')+
    '<small>点击查看采纳时的记录。修改后需重新核对画面。</small></div>'
}
async function canvasRecord(r){
  if(!r || canvasTasks[0].revision!==p.revision)return
  const current=clip(r.appearanceId)
  if (r.reviewedTracking) return trackingRecord(r,current)
  const text=r.requirements.selection.goal.text
  const actions=[['','关闭']]
  if(current && text!=null && isType(current))actions.push(['edit','继续改字','primary'])
  const done=modal(r.requirements.intent+' · '+workflowFrame(r.range)+' 帧',
    '<p>本机人工采纳 · '+(text==null?'':esc(text)+' · ')+(r.level==='appearance'?'选中段的画面变化':'整组操作的画面变化')+'</p>'+
    '<div id="wfSamples">'+r.samples.map(s=>'<button data-end="frame-'+s.frame+'">'+
      '第 '+s.frame+' 帧 · '+(s.pixels==null?'待复核':s.pixels+' 像素')+'</button>').join('')+'</div>'+
    '<small>抽查 '+r.uniqueFrames+' 帧。'+(r.risks.length?esc(r.risks[0].label)+'。':'')+'这里只回顾采纳时的结果。</small>',actions)
  const action=await done
  if(!action)return
  if(current)select(current.id)
  seek(action==='edit'?r.frame:+action.slice(6))
  if(action==='edit')return workflowEdit(false,current.id)
}
function taskRecoveryBar(){
  if(pendingTask?.task.requirements.base!==p.revision)return ''
  const saved=pendingTask, next=saved.task.requirements
  const label=saved.report?.issues[0]?.label || (saved.receipt?'已部分采纳':'上次任务')
  return '<div class="wfResume"><strong>'+esc(label)+'</strong><p>'+esc(next.intent)+'</p><div class="row">'+
    agentBtn('wfResume','refresh',saved.paired?'重新配对提案…':'继续核对 '+next.targets.length+' 处')+
    (saved.report ? agentBtn('wfPending','','查看问题') : '')+
    agentBtn('wfSave','save','保存目标')+'</div></div>'
}
function workflowRangeLabel(row, draft) {
  const w = draft?.workflow
  const target = w && !workflowStale(draft) && w.targets.find(t => t.id === row.id || t.resultId === row.id)
  const spans = target?.affected
  if (spans?.length > 1) {
    const frames = spans.reduce((n, [a, b]) => n + b - a, 0)
    const tip = spans.map(workflowFrame).join('、') + ' 帧'
    return '<small title="' + tip + '">' + spans.length + ' 段 · ' + frames + ' 帧</small>'
  }
  const range = spans?.[0] || row.affected || [row.start, row.end]
  return '<small>' + workflowFrame(range) + ' 帧</small>'
}

function workflowAction(d) {
  const w = d.workflow
  if (w?.task) {
    if (workflowStale(d)) return ['apply', '重新核对']
    if (w.confirmArtwork?.length) return ['apply', '核对并应用']
    if (w.screening) return ['apply', '逐段审片']
    if (w.canAcceptSelection) return ['apply', '采纳所选']
    if (!w.ok) {
      if (w.status === 'review' && !w.scopeCoverage.complete && w.scopeCoverage.total <= 512 &&
          w.risks.every(r => ['track_weak', 'track_gap', 'observation_gap', 'unsampled', 'unchecked_boundary'].includes(r.code)))
        return ['wfScan', '逐帧核对']
      return ['wfReport', '查看问题']
    }
  }
  return ['apply', '应用修改']
}

function taskFindings(w) {
  const rows = new Map()
  for (const issue of [...w.issues, ...w.risks]) {
    const target = w.targets.find(t => t.id === issue.id)
    const code = issue.code === 'observation_gap' ? 'track_gap' : issue.code
    const key = issue.id ? code + '|' + issue.id : code + '|' + issue.frame
    if (!rows.has(key)) {
      const at = issue.frame ?? issue.range?.[0] ?? target?.proofs?.[0]?.frame ?? target?.range?.[0]
      const subject = target?.kind === 'graphic' ? '图形' : clip(issue.id)?.text
      const label = ({track_gap:'跟踪缺口', track_weak:'跟踪较弱'})[code] || issue.label ||
        ({mark_estimated:'底图含推算像素，请核对残影', small_type:'文字缩小，请检查可读性', layout:'文字可能溢出',
          plate_gap:'检查补底来源', type_error:'文字排版失败'})[code] || '需要人工复核'
      rows.set(key, {label:(subject && w.targets.length>1 ? subject+' · ' : '') + label, at, id:issue.id, spans:new Set()})
    }
    if (issue.range) rows.get(key).spans.add(workflowFrame(issue.range))
  }
  return [...rows.values()]
}

function taskPanel(d) {
  const w = d.workflow, problems = taskFindings(w), sc = w.scopeCoverage
  const title = d.returnedKey === d.key ? '已交还提案 · 工程未改动' :
    w.ok ? w.targets.length + ' 处' + (sc.complete ? '逐帧核对一致' : '抽查一致') + '，待采纳' :
    w.confirmArtwork?.length ? '应用前请检查底图' : w.screening ? w.screening.windows.length + ' 处过渡待审片' :
    w.status === 'review' ? '有画面待复核' : '需要纠正'
  const rows = problems.slice(0, 4).map((x, i) => {
    const tip = x.spans.size ? [...x.spans].join('、') + ' 帧' : x.label
    return '<button data-ai="wfIssue" data-issue="' + i + '" class="wfProblem" title="' + esc(tip) + '">' +
      '<span>' + esc(x.label) + (x.spans.size > 1 ? ' · ' + x.spans.size + ' 段' : '') + '</span>' + space +
      (x.at == null ? '' : '<small>' + (x.spans.size > 1 ? '首段 ' : '') + x.at + ' 帧</small>') + icon('forward') + '</button>'
  }).join('')
  const [primary] = workflowAction(d)
  const actions = (w.canAcceptSelection ? agentBtn('wfAll','refresh','恢复全部并核对') : '') +
    (!sc.complete && sc.total <= 512 && primary !== 'wfScan' ? agentBtn('wfScan','','逐帧核对') : '') +
    (w.risks.some(x=>x.code==='unsampled'||x.code==='unchecked_boundary') && w.budget<512 ? agentBtn('wfMore','','继续抽查') : '') +
    (!sc.complete && !w.ok ? agentBtn('wfProbe','','补查当前帧') : '') +
    (primary !== 'wfReport' ? agentBtn('wfReport','','检查报告') : '') + agentBtn('wfSave','save','保存目标')
  const summary = sc.complete ? '已逐帧核对 ' + sc.total + ' 帧' : '已查 ' + sc.checked + ' / ' + sc.total + ' 帧'
  const hint = w.screening ? (w.screening.gaps.length ? '缺口保留原片' : '请确认跟踪位置') : w.ok ? '请确认内容和边缘' : problems.length + ' 类问题'
  return '<div class="wfResult'+(w.ok?'':' attention')+'"><strong role="status">'+title+'</strong>'+
    '<p>' + (w.scope[0] || w.scope[1] !== dur() ? '检查范围 ' + workflowFrame(w.scope) + ' 帧<br>' : '') +
    summary + ' · ' + hint + '</p>' + rows + '<div class="row wfTools">'+actions+'</div></div>'+
    '<details class="wfMeasures"><summary>画面证据 · '+w.ruleCount+' 项检查</summary>'+workflowSamples(w)+'</details>'
}
function taskEvidence(h){
  if(!h.coverage)return ''
  const kept=h.preserved?.map(workflowFrame).join('、')
  return (kept?'<div class="wfEvidence"><small>要求保留原字 · '+kept+' 帧</small></div>':'')+h.coverage.map(v=>{
    const labels={changed:'有独立变化',unseen:'未见独立变化',unknown:'无法单独判断',unsampled:'未检查',preserve:'保留前景'}
    const count=v.untested.reduce((n,[l,r])=>n+r-l,0)
    const pos=v.checked[0]??v.range[0]
    const range=v.untested.map(workflowFrame).join('、')
    return '<div class="wfEvidence"><button data-wftime="'+pos+'" data-target="'+esc(h.id)+'">'+
      '<span>'+workflowFrame(v.range)+' 帧 · '+labels[v.state]+'</span>'+space+'<small>已查 '+v.checked.length+' 帧</small>'+icon('forward')+'</button>'+
      (count?'<small>未逐帧检查 · '+range+'</small>':'')+'</div>'
  }).join('') + (h.proofs.length?'<details class="wfMeasures"><summary>独立贡献与画布范围</summary>'+
    h.proofs.map(s=>'<button data-wftime="'+s.frame+'" data-target="'+esc(h.id)+'">第 '+s.frame+' 帧 · '+
      (s.pixels==null?'无法归因':s.pixels.toLocaleString('zh-CN')+' 像素')+
      (s.rect?' · ['+s.rect.join(', ')+']':'')+'</button>').join('')+'</details>':'')
}
