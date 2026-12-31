// No credentials or draft projects in browser storage. The playhead belongs
// to the editor, the proposal token selects the local preview.
Object.assign(paths, {
  assistant:
    'M4 3.5h16a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H9l-5 3v-3a2 2 0 0 1-2-2v-11a2 2 0 0 1 2-2Z M7 11h2m2 0h2m2 0h2',
  send: 'M12 20V4M5 11l7-7 7 7',
  crop: 'M3 8V3h5 M16 3h5v5 M21 16v5h-5 M8 21H3v-5 M7 7h10v10H7z',
  tune: 'M3 6h6m4 0h8M3 12h12m4 0h2M3 18h3m4 0h11M9 4v4h4V4zM15 10v4h4v-4zM6 16v4h4v-4z',
  halt: 'M6 6h12v12H6z',
})
const agent = {
  open: false,
  conn: null,
  job: 0,
  busy: false,
  crop: null,
  picking: false,
  history: [],
  draft: null,
  after: true,
  scope: 'current',
  picture: 'one',
  carry: true,
  last: null,
  failed: '',
  error: '',
  request: null,
}
const draftKey = () =>
  agent.draft?.key && agent.draft.key + (agent.draft.preview ? '|' + agent.draft.preview : '')
const agentKey = () =>
  agent.open && agent.after && !original && mode === 'select' ? agent.trial || draftKey() : undefined
const aide = $('#assistant')
const agentBtn = (k, i, label = '', tip = label, cls = '') =>
  `<button type="button" class="${cls} ${label ? '' : 'ico'}" data-ai="${k}" aria-label="${esc(tip)}" title="${esc(tip)}">${icon(i)}${esc(label)}</button>`
const choicesAgent = [
  {
    name: 'BetterZAI',
    base: 'https://hub.betterzai.com/v1',
    model: 'kimi-k3.2-flash',
    protocol: 'chat',
    stream: false,
  },
  {
    name: 'OpenAI',
    base: 'https://api.openai.com/v1',
    model: 'gpt-4.1-mini',
    protocol: 'responses',
    stream: true,
  },
  {
    name: '阿里云百炼',
    base: 'https://dashscope.aliyuncs.com/compatible-mode/v1',
    model: 'qwen-plus',
    protocol: 'chat',
    stream: false,
  },
  { name: '自定义服务', base: '', model: '', protocol: 'chat', stream: false },
]
function agentSettings() {
  if (agent.busy) return toast('请先停止当前请求')
  const dia = $('#aiSettings'),
    c = agent.conn.config,
    sel = choicesAgent.findIndex((o) => o.base === c.base)
  dia.innerHTML = `<div class="agentTop row">${icon('assistant')}<b>助手连接</b>${space}${agentBtn('closeSettings', 'close', '', '关闭')}</div>
  <div class="aBody">
    <label>模型服务<select id="aService">${option(
      choicesAgent.map((v, i) => [i, v.name]),
      sel < 0 ? 3 : sel,
    )}</select></label>
    <div class="aAddress" ${sel < 0 ? '' : 'hidden'}><label>API 地址<input id="aBase" autocomplete="off" spellcheck="false" placeholder="https://…/v1" value="${esc(c.base)}"></label></div>
    <label>API Key<input type="password" id="aSecret" spellcheck="false" autocomplete="new-password" placeholder="${agent.conn.ready ? '已配置，留空沿用 · 输入新值替换' : '粘贴密钥'}"></label>
    <div class="aModelField"><label>模型 ID<input id="aModel" list="aModels" autocomplete="off" placeholder="输入模型名或读取列表" value="${esc(c.model)}"></label>
    <datalist id="aModels"></datalist>${agentBtn('models', 'refresh', '读取列表', '仅请求服务的模型列表，不发送工程', 'alt')}</div>
    <div id="aList" hidden></div>
    <label class="aCheck"><input type="checkbox" id="aRemember" ${c.remember ? 'checked' : ''}> 在此电脑记住密钥 <small>Windows 账户加密</small></label>
    <details id="aAdvanced" ${sel < 0 ? 'open' : ''}><summary>接口与模型能力</summary>
      <label>协议<select id="aProtocol">${option(
        [
          ['chat', 'Chat Completions'],
          ['responses', 'Responses'],
        ],
        c.protocol,
      )}</select></label>
      <div class="row"><label class="aCheck"><input type="checkbox" id="aVision" ${c.vision ? 'checked' : ''}>支持图像</label>
      <label class="aCheck"><input type="checkbox" id="aStream" ${c.stream ? 'checked' : ''}>流式响应</label></div>
    </details>
    <p id="aConfigNote"></p>
    <div id="aTest" role="status"></div>
  </div>
  <footer class="row">${agent.conn.ready ? agentBtn('forget', 'trash', '断开并删除', '断开并删除密钥', 'danger') : ''}${space}${agentBtn('closeSettings', '', '取消')}${agentBtn('connect', 'check', '保存连接', '保存连接设置，不发送工程', 'primary')}</footer>`
  const note = () => {
    $('#aConfigNote').textContent =
      ($('#aRemember').checked ? '密钥只在当前 Windows 账户下解密。' : '密钥仅本次使用，关闭应用后失效。') +
      '发送时会将指令和勾选内容交给 ' +
      ($('#aBase').value || '指定服务') +
      '，可能产生 API 费用。'
    $('#aTest').textContent = ''
  }
  const invalidate = () => {
    $('#aList').hidden = true
    $('#aModels').replaceChildren()
    note()
  }
  $('#aService').onchange = () => {
    const preset = choicesAgent[$('#aService').value]
    $('#aBase').value = preset.base
    $('#aModel').value = preset.model
    $('#aProtocol').value = preset.protocol
    $('#aSecret').value = ''
    $('#aSecret').placeholder =
      preset.base === c.base && agent.conn.ready ? '留空沿用已配置密钥' : '粘贴此服务的密钥'
    $('.aAddress').hidden = !!preset.base
    $('#aAdvanced').open = !preset.base
    $('#aStream').checked = preset.stream
    $('#aVision').checked = true
    invalidate()
  }
  $('#aRemember').onchange = note
  $('#aSecret').oninput = invalidate
  $('#aBase').oninput = invalidate
  note()
  const payload = () => ({
    config: {
      base: $('#aBase').value.trim(),
      model: $('#aModel').value.trim(),
      protocol: $('#aProtocol').value,
      vision: $('#aVision').checked,
      stream: $('#aStream').checked,
      remember: $('#aRemember').checked,
    },
    secret: $('#aSecret').value,
  })
  dia.onclose = () => {
    dia.replaceChildren()
  }
  dia.onclick = async (e) => {
    const btn = e.target.closest('[data-ai]')
    if (!btn) return
    const k = btn.dataset.ai
    if (k === 'closeSettings') {
      dia.close()
      return
    }
    const feedback = $('#aTest')
    feedback.textContent = ''
    btn.disabled = true
    try {
      if (k === 'models') {
        feedback.textContent = '正在读取服务模型…'
        const models = await rpc('agentModels', payload())
        if (!feedback.isConnected) return
        feedback.textContent = `已连通 · ${models.length} 个模型，图像和工具能力因模型而异`
        $('#aModels').innerHTML = models.map((s) => `<option value="${esc(s)}"></option>`).join('')
        $('#aList').hidden = false
        $('#aList').innerHTML =
          `<select aria-label="可用模型">${option([['', '从列表选择…'], ...models.map((m) => [m, m])], '')}</select>`
        $('#aList select').onchange = (e) => {
          if (e.target.value) $('#aModel').value = e.target.value
        }
      } else {
        agent.conn = await rpc(
          k === 'forget' ? 'agentForget' : 'agentConnect',
          k === 'forget' ? {} : payload(),
        )
        const unsent = $('#aPrompt').value
        const prefs = { scope: agent.scope, picture: agent.picture, carry: agent.carry, crop: agent.crop }
        agentReset(true)
        Object.assign(agent, prefs)
        $('#aPrompt').value = unsent
        dia.close()
        agentRender()
        refresh()
        if (agent.conn.ready) {
          $('#aPrompt').focus()
          toast('已配置 · 发送请求后验证模型能力')
        } else toast('已断开并删除本机密钥')
      }
    } catch (e) {
      feedback.textContent = e.message
    } finally {
      btn.disabled = false
    }
  }
  dia.showModal()
}
function agentReset(clear = false) {
  ++agent.job
  agent.busy = false
  agent.trial = null
  agent.picking = false
  if (clear) {
    agent.textTask=null
    agent.crop = null
    clearReel()
  }
  agent.error = ''
  agent.failed = ''
  agent.draft = null
  agent.justApplied=null
  agent.last = null
  agent.after = true
  if (clear) {
    agent.layout=null
    agent.history = []
    agent.request = null
    $('#aPrompt').value = ''
    agent.scope = 'current'
    agent.picture = 'one'
    agent.carry = true
  }
  if (agent.open) agentRender()
}
function agentChanged(newProj, reset) {
  if(reset || newProj.revision!==p?.revision){
    pendingTask=null
    canvasTasks=[]
    ++taskTicket
    if(agent.open && !agent.draft)queueMicrotask(()=>workflowRecovery().catch(fail))
  }
  if (reset || newProj.guidance !== p?.guidance) agent.shareGuide = false
  if (reset) {
    agentReset(true)
    return
  }
  if (p && newProj.revision !== p.revision) {
    reel.armed = false
    if (!reelBox.hidden) hideBoard()
    if (agent.busy) {
      agent.trial = null
      return
    }
    if (agent.draft) {
      agent.draft.rebasing = true
      agent.after = false
      queueMicrotask(() => rescope())
    }
  }
}
async function agentToggle() {
  stop()
  agent.conn = await rpc('agentConfig')
  agent.open = !agent.open
  agent.picking = false
  document.body.classList.toggle('withAgent', agent.open)
  aide.hidden = !agent.open
  if (agent.open) {
    document.body.classList.remove('focus')
    mode = 'select'
    original = false
    agentRender()
    await workflowRecovery()
  }
  drawAll()
}
function agentScope() {
  const c = agent.conn?.config
  if (!agent.open || !c) return
  workflowHere()
  const img = c.vision && agent.picture !== 'off'
  const crop = img && !reel.armed && agent.crop
  const label = reel.armed
    ? '镜头 ' + reel.chosen.size + ' +' + reel.budget
    : img
      ? (crop ? '框选' : '画面') + ' ' + T + (agent.picture === 'more' ? ' ±1s' : '')
      : '无图像'
  $('#aPicture').innerHTML = icon(crop ? 'crop' : 'camera') + esc(label)
  $('#aBrowse').disabled = agent.busy
  $('#aPicture').title = reel.armed
    ? '已选 ' + reel.chosen.size + ' 个整帧缩略图，可在选中时段内追加至多 ' + reel.budget + ' 张图'
    : '查看和设置分享范围'
  $('#aPicture').classList.toggle('enabled', !!img)
  const guide=$('#aGuide')
  guide.textContent=agent.shareGuide?'附要求':p?.guidance?'有要求':'要求'
  guide.classList.toggle('enabled', !!agent.shareGuide)
  guide.title=agent.shareGuide?'下一次请求将附上创作要求':'编辑工程创作要求 · 不发送'
  $('#aScope').textContent = { current: '本帧文字', all: '全片文字', off: '无文字' }[agent.scope]
  $('#aMark').classList.toggle('enabled', !!(agent.picking || crop))
  $('#aMark').disabled = !c.vision
  $('#aMark').title = crop ? '清除框选，之后分享整帧' : '在画面上拖动，之后只发送框内图像'
  $('#aFrameHint').hidden = !agent.picking
  $('#aMark').setAttribute('aria-label', $('#aMark').title)
  const chip = $('#aPreviewTag')
  chip.hidden = (!agent.draft && !agent.trial) || !agent.open
  chip.textContent = agentKey() ? (agent.trial ? '试改 · 正在核对' : '助手草稿 · 未应用') : '原工程'
  $('#aArea').hidden = !crop || (!!agent.draft && !agent.picking)
  if (crop)
    Object.assign($('#aArea').style, {
      left: crop[0] * 100 + '%',
      top: crop[1] * 100 + '%',
      width: crop[2] * 100 + '%',
      height: crop[3] * 100 + '%',
    })
  if (!$('#aShare').hidden) {
    const visible = p.clips.filter(
      (x) => !x.hidden && active(x) && ['text', 'caption', 'patch'].includes(x.kind),
    )
    $('#aExcerpts').textContent =
      agent.scope === 'off'
        ? ''
        : agent.scope === 'all'
          ? '可按需检索全部文字、字幕和已有字轨。'
          : (visible.length
              ? '本帧文字 · ' +
                visible
                  .slice(0, 3)
                  .map((c) => c.text.slice(0, 24))
                  .join(' / ') +
                (visible.length > 3 ? '…' : '')
              : '本帧无可编辑文字。') + (p.clips.some((c) => c.catalog && active(c)) ? ' 包含本帧字轨。' : '')
    const ticks = [
      T,
      ...(agent.picture === 'more' ? [T - p.fps, T + p.fps].filter((x) => x >= 0 && x < dur()) : []),
    ]
    $('#aDetail').textContent =
      (reel.armed
        ? '已选 ' + reel.chosen.size + ' 帧缩略图与备注，允许在所选时段内追加 ' + reel.budget + ' 张。'
        : img
          ? `${crop ? '仅框内' : '整帧'} · 帧 ${ticks.join('、')}。包含修改后同帧复核。`
          : '不发送图像。') + '会发送请求、画幅、时间、图层类型与位置，不含路径、工程文件和音频。'
  }
}
function sharePanel() {
  const c = agent.conn.config
  $('#aShare').innerHTML =
    `<div class="row"><b>本轮可分享</b>${space}${agentBtn('scope', 'close', '', '关闭')}</div>
  <label>图像<select id="aImg" ${c.vision ? '' : 'disabled'}>${option(
    [
      ...(reel.armed ? [['sheet', '编号镜头']] : []),
      ['off', '不分享'],
      ['one', '当前帧'],
      ['more', '当前及前后各 1 秒处'],
    ],
    reel.armed ? 'sheet' : c.vision ? agent.picture : 'off',
  )}</select></label>
  <label>内容<select id="aTxt">${option(
    [
      ['off', '不分享文字'],
      ['current', '当前可见文字与字幕'],
      ['all', '全片文字及已建索引'],
    ],
    agent.scope,
  )}</select></label>
  <label class="aCheck"><input type="checkbox" id="aCarry" ${agent.carry ? 'checked' : ''}>带上最近 3 条编辑指令</label>
  <p id="aDetail"></p><p id="aExcerpts"></p>`
  $('#aImg').onchange = (e) => {
    reel.armed = false
    reelStrip()
    agent.picture = e.target.value
    agentScope()
  }
  $('#aTxt').onchange = (e) => {
    agent.scope = e.target.value
    agentScope()
  }
  $('#aCarry').onchange = (e) => {
    agent.carry = e.target.checked
  }
}

aide.innerHTML = `<div class="bar"><b>${icon('assistant')} 助手</b>${space}<button data-ai="read" title="分析并查找原片文字">读字</button><button id="aBrowse" data-ai="board" title="在本机找到镜头或相似区域">镜头</button>${agentBtn('clear', 'plus', '', '新对话')}${agentBtn('settings', 'tune', '', '连接设置')}${agentBtn('close', 'close', '', '收起助手')}</div>
<div id="aBoard" hidden></div><div id="aFeed" class="scroll"></div>
<div id="aWorkflow" class="row"></div>
<div id="aReview" hidden></div>
<div id="aEntry">
 <div id="aShare" hidden></div><div id="aStrip" hidden></div>
 <div id="aInput">
   <div class="row" id="aChips"><button id="aPicture" data-ai="scope" title="查看和设置分享范围"></button><button id="aScope" data-ai="scope"></button><button id="aGuide" data-ai="guide"></button>${space}<button class="ico" id="aMark" data-ai="mark">${icon('crop')}</button></div>
   <textarea id="aPrompt" autocomplete="off" maxlength="3500" rows="2" placeholder="描述你要做的修改…" aria-label="编辑指令"></textarea>
   <div class="row"><button id="aWho" data-ai="settings"></button>${space}<button id="aSend" class="primary ico" data-ai="send"></button></div>
 </div>
</div>`
function agentRender() {
  if (!agent.open || !agent.conn) return
  const c = agent.conn.config,
    ready = agent.conn.ready
  const service = choicesAgent.find((o) => o.base === c.base)?.name || new URL(c.base).hostname
  const item = (row, k, n) =>
    `<button data-ai="${k}" data-index="${n}" class="aItem"><span class="cut">${esc(row.action + ' · ' + (row.original ? row.original + ' → ' : '') + (row.text || row.kind))}</span>${space}${workflowRangeLabel(row, k === 'jump' ? agent.draft : null)}${icon('forward')}</button>`
  const usage = (m) =>
    `<small class="aUsage" title="输入 ${m.input} · 输出 ${m.output} token">${(m.elapsed / 1000).toFixed(1)} 秒 · ${m.requests.length} 次请求${m.input + m.output ? ' · ' + (m.input + m.output) + ' token' : ''}</small>`
  reelStrip()
  const feed = $('#aFeed')
  feed.innerHTML = agent.history
    .map((o) => {
      if (o.user) return `<div class="aUser">${esc(o.user)}</div>`
      if (o.notice) return `<small class="aNotice">${esc(o.notice)}</small>`
      const steps = o.steps.filter((s) => s.ok).map((s) => s.label)
      return `<article class="aAnswer">
    <div class="aSteps">${o.changed ? icon('check') : icon('assistant')} ${o.changed ? (o.metrics.reviews ? '已试改 · 已分享同帧预览' : '已生成草稿') : steps.length ? esc(steps[0]) : '未执行修改'}</div>
    ${agentReceipt(o)}${auditText(o)}
    ${o.issues.length ? `<details><summary>${o.issues.length} 项操作未成功</summary>${esc(o.issues.join(' · '))}</details>` : ''}
    ${usage(o.metrics)}</article>`
    })
    .join('')
  if (!agent.history.length)
    feed.innerHTML = `<div class="aIntro">
    <h3>${ready ? '想改哪里？' : '先在本机试改'}</h3>
    <p>${ready ? '可选中图层，或在画面上框一处。先看草稿，满意再应用。' : '逐处修改标题或字幕，核对画面变化，再选择要应用的修改。无需连接服务。'}</p>
    ${!ready && !agent.draft ? '<div id="wfHere"></div>' : ''}
    ${ready ? ['只改选中标题，位置向上移 20 像素', '把这个镜头的音量降低一半'].map((s, i) => `<button data-ai="example">${esc(s)}${icon('forward')}</button>`).join('') : agentBtn('settings', 'tune', '连接模型服务', '使用自己的 API Key 发送编辑指令')}
    <p class="aHelp">只有发送模型指令时才会分享所选内容。发送前可调整范围。</p>
  </div>`
  if (agent.busy)
    feed.innerHTML += `<div id="aPartial"></div><div class="aWaiting"><i></i><span id="aProgress" role="status">准备编辑…</span><button class="small alt" data-ai="takeOver" title="停止后续请求，只保留已完成的操作供审阅" hidden>接手草稿</button></div>`
  if (agent.error)
    feed.innerHTML += `<div class="aError">${esc(agent.error)}<div class="row">${agentBtn('retry', 'refresh', '重试')}${agentBtn('settings', 'tune', '设置')}</div></div>`
  if(agent.layout&&agent.layout.base!==p.revision)agent.layout=null
  if(agent.layout)feed.innerHTML+='<div class="aSteps">已附组合 · 本机匹配 '+agentBtn('detachSteps','close','移除')+'</div><small class="aNotice">助手可查看候选区域与时间。原字和画面按下方分享设置发送。</small>'
  const choices = agent.last?.choices || []
  if (choices.length && !agent.busy)
    feed.innerHTML += choices.map((row, n) => (row.shot ? shotButton(row, n) : item(row, 'pick', n))).join('')
  if(agent.justApplied&&!agent.busy&&!agent.draft&&state.canUndo)feed.innerHTML+=agentBtn('reuse','copy','复用上次修改','将已采纳的属性保存或套用到另一处')
  const d = agent.draft,
    review = $('#aReview')
  review.hidden = !d
  const bar = $('#aWorkflow')
  bar.hidden = agent.busy || !!d?.workflow || !!d?.rebasing
  bar.innerHTML = agentBtn('wfEdit',d ? 'check' : 'text',d ? '核对目标' : '改字与换图',
    d ? '按指定的文字和图形目标核对当前草稿' : '在本机试改文字和图形，不发送给模型',
    d || ready ? 'alt' : 'primary') + agentBtn('wfOpen','file','打开工作流','读取 JSON 目标或粘贴工作流')
  $('#aInput').hidden = !ready || !!d?.frozen
  $('#aEntry').hidden = !!d?.frozen || (!ready && !reel.armed)
  if(agent.textTask?.requirements.base!==p.revision)agent.textTask=null
  if(agent.textTask && !d){
    const targets=agent.textTask.requirements.targets
    const pics=targets.filter(t=>'replacement' in t.values).length
    const hint=pics?'图形使用临时编号。已分享的画面可包含换图结果。':'遵循文字分享范围。'
    feed.innerHTML+='<div class="aSteps">下次附上 '+(targets.length-pics)+' 处文字'+(pics?'、'+pics+' 处换图':'')+space+agentBtn('detachTask','close','移除')+'</div><small class="aNotice">'+hint+'</small>'
  }
  if (d?.workflow) feed.innerHTML = workflowPanel(d)
  if (!d && !agent.busy) feed.insertAdjacentHTML('afterbegin',taskRecoveryBar()+canvasRecoveryBar())
  if (d) {
    const [action,label] = workflowAction(d)
    const version = d.versions?.find((o) => o.number === d.preview)
    const viewChange = (row) =>
      version && version.cells[row.ref] !== undefined
        ? { ...row, text: version.cells[row.ref], original: row.text }
        : row
    review.innerHTML = `<div class="aCompare row">
    ${
      d.versions?.length
        ? '<select id="aVersion" aria-label="草稿版本">' +
          option(
            d.versions.map((o) => [o.number, o.name]),
            d.preview,
          ) +
          '</select>'
        : '<b>草稿 · ' +
          (d.groups?.filter((g) => g.selected).length ?? d.changes.length) +
          ' / ' +
          (d.groups?.length ?? d.changes.length) +
          '</b>'
    }${space}
    ${agentBtn('before', '', '改前', '看原工程', !agent.after ? 'sel' : '')}${agentBtn('after', '', '改后', '看草稿', agent.after ? 'sel' : '')}
    </div><div class="aEdits scroll">${d.changes.map((row, n) => draftItem(d, row, n, item(viewChange(row), 'jump', n))).join('')}</div>
    <div class="row aActions">${agentBtn('discard', '', '放弃')}${agentBtn('write', '', d.output?'交还提案':'提案', d.output?'按脚本指定的位置新建 .fwp 文件':'另存选中的修改为 .fwp')}${agentBtn(action, 'check', label, label === '应用修改' ? '应用为一个可撤销的操作' : label, 'primary')}</div>`
    if ($('#aVersion'))
      $('#aVersion').onchange = (e) => {
        stop()
        d.preview = Number(e.target.value)
        agent.after = true
        agentRender()
        refresh()
      }
    for (const b of review.querySelectorAll('.aActions button'))
      b.disabled =
        agent.busy || !!d.rebasing || (b.dataset.ai !== 'discard' && !d.groups?.some((g) => g.selected))
    if (d.workflow?.task && (!d.workflow.ok && !d.workflow.confirmArtwork?.length || workflowStale(d))) {
      const save = review.querySelector('[data-ai=write]')
      save.disabled = true
      save.title = '须先解决待核对的问题，才能交还提案'
    }
  }
  $('#aWho').innerHTML =
    `<i class="${ready ? 'connected' : ''}"></i><span class="cut">${ready ? esc(c.model) : '未连接'}</span>${icon('down')}`
  $('#aWho').title = service + ' · ' + c.base
  $('#aSend').innerHTML = icon(agent.busy ? 'halt' : 'send')
  $('#aSend').title = agent.busy ? '停止本轮' : '发送给 ' + service + ' · Enter'
  $('#aSend').setAttribute('aria-label', $('#aSend').title)
  $('#aPrompt').placeholder = d ? '继续调整这份草稿…' : '描述你要做的修改…'
  $('#aPrompt').disabled = agent.busy
  $('#aChips').inert = agent.busy
  $('#aShare').hidden = true
  agentScope()
  feed.scrollTop = d?.workflow || !agent.history.length ? 0 : feed.scrollHeight
}
// Local search and workflow trials never come through this prompt. A
// remembered choice is limited to this open project and this exact scope.
async function confirmAgentShare(message){
  const c=agent.conn.config, epoch=state.epoch, base=p.revision, t=T
  const images=c.vision && agent.picture!=='off'
  const shots=reel.armed?reel.rows.filter(s=>reel.chosen.has(s.n)):null
  const view=shots?'已选 '+shots.length+' 个镜头的缩略图和备注，所选时段内最多追加 '+reel.budget+' 张':
    images?(agent.crop?'框内画面':'整帧')+' · 第 '+T+' 帧'+(agent.picture==='more'?'和前后各 1 秒处':'')+'，包括修改后同帧复核':'不分享图像'
  const scope={off:'不分享画面文字',current:'本帧文字与字幕',all:'全片文字及已建索引'}[agent.scope]
  const extras=[agent.carry?'最近 3 条编辑指令':'',agent.shareGuide?'工程创作要求':'',
    agent.textTask?'附带的修改目标与文字':'',agent.layout?.base===base?'排版目标':''].filter(Boolean)
  const key=JSON.stringify([epoch,c.base,c.model,agent.scope,agent.scope==='current'?t:null,view,extras,agent.crop,shots?.map(s=>s.n)])
  if(agent.shareApproval===key)return true
  const answer=modal('核对发送范围',`<div id="shareProof">
    <b>${esc(c.model)}</b><small>${esc(c.base)}</small>
    <div class="note">${esc(message)}</div>
    <div>${esc(view)}</div><div>${esc(scope)}${extras.length?' · '+esc(extras.join(' · ')):''}</div>
    <small>包含画幅、时间、图层类型与位置。不会附上工程文件与音频。</small>
    <label class="aCheck"><input type="checkbox" id="shareOnce">本次打开工程期间，相同服务和范围不再提示</label>
  </div>`,[['','取消'],['scope','调整范围'],['send','确认发送','primary']])
  const remember=$('#shareOnce')
  const result=await answer
  if(result==='scope'){
    sharePanel()
    $('#aShare').hidden=false
    agentScope()
    $('#aTxt').focus()
  }
  if(result!=='send')return false
  if(epoch!==state.epoch || p.revision!==base || T!==t){
    toast('画面已变化，请重新核对发送范围')
    return false
  }
  agent.shareApproval=remember.checked?key:null
  return true
}
async function agentSend() {
  if (agent.busy) {
    ++agent.job
    agent.busy = false
    agent.trial = null
    $('#aPrompt').value = agent.request
    agent.history.push({ notice: '已停止 · 本轮未应用' })
    agentRender()
    refresh()
    await rpc('agentStop')
    return
  }
  if (!agent.conn.ready) return agentSettings()
  if (agent.picking) return toast('请拖动框选，或再点一次取消框选')
  const box = $('#aPrompt'),
    message = box.value.trim()
  if (!message) {
    box.focus()
    return
  }
  stop()
  await chain
  await resync
  if (reel.armed && (!reel.chosen.size || reel.base !== (draftKey() || p.revision))) {
    reel.armed = false
    agentRender()
    showBoard()
    return toast('画面已变化，请重新选择要分享的镜头')
  }
  if (!reel.armed && agent.conn.config.vision && agent.picture !== 'off' &&
      (original || (agent.draft && agentKey() !== draftKey()))) {
    original = false
    mode = 'select'
    agent.after = true
    agentRender()
    refresh()
    return toast('已切到将分享的画面，请核对后发送')
  }
  if(!await confirmAgentShare(message))return
  const ticket = ++agent.job
  agent.busy = true
  agent.error = ''
  agent.request = message
  agent.history.push({ user: message })
  agent.history = agent.history.slice(-22)
  box.value = ''
  mode = 'select'
  original = false
  agent.after = true
  const args = {
    revision: p.revision,
    version: agent.draft?.preview,
    view: draftKey() || p.revision,
    message,
    t: T,
    id: sel,
    crop: agent.crop,
    picture: agent.picture !== 'off',
    neighbors: agent.picture === 'more',
    share: agent.scope,
    carry: agent.carry,
    guidance: !!agent.shareGuide,
  }
  if(agent.layout?.base===p.revision)args.layout=agent.layout
  if(agent.textTask)args.textTask=agent.textTask
  boardPayload(args)
  agent.shareGuide = false
  const began = performance.now()
  agentRender()
  refresh()
  const polling = setInterval(async () => {
    const s = await rpc('agentStatus').catch(() => null)
    if (ticket !== agent.job || !agent.busy || !s || !$('#aProgress')) return
    if (s.provisional) $('#aFeed [data-ai=takeOver]').hidden = false
    if (s.provisional && s.provisional !== agent.trial && agent.busy) {
      if (agent.open && p.revision === args.revision) {
        agent.trial = s.provisional
        if (T === args.t && s.t != null && T !== s.t) seek(s.t)
        refresh()
      }
    }
    if (s.choices?.length && $('#aPartial') && !$('#aPartial').childElementCount) {
      $('#aPartial').innerHTML = s.choices
        .filter((x) => x.shot)
        .map((x, i) => shotButton(x, i))
        .join('')
      $('#aFeed').scrollTop = $('#aFeed').scrollHeight
    }
    $('#aProgress').textContent = `${s.label} · ${Math.round((performance.now() - began) / 1000)} 秒`
  }, 300)
  try {
    const r = await rpc('agentSend', args)
    if (ticket !== agent.job) return
    if(r.changed)agent.layout=null
    if(args.textTask)agent.textTask=null
    agent.last = r
    if ((args.shots || r.changed) && T === args.t && agent.open && p.revision === args.revision) {
      const hit = r.samples?.find((x) => x.delta)?.delta?.frame ?? r.choices?.[0]?.t
      if (hit != null) seek(hit)
    }
    reel.armed = false
    agent.history.push(r)
    if (r.rebased) agent.history.push({ notice: '已按最新工程合并，冲突项保留手动版本。' })
    if (r.key) {
      r.preview = r.versions?.find((o) => o.number === args.version)?.number || r.versions?.[0]?.number
      agent.draft = r
      agent.after = true
      if(args.textTask){
        r.frozen=true
        r.workflow={task:args.textTask,base:args.revision,targets:[],samples:[],riskCount:0}
        await workflowRun(undefined,r)
      }
    } else if (agent.draft) {
      agent.draft = null
      agent.after = false
    }
    if (!agent.open) toast(r.key ? '助手草稿已准备好' : '助手已回复')
  } catch (e) {
    if (ticket !== agent.job) return
    agent.error = e.message
    agent.failed = message
    box.value = message
  } finally {
    clearInterval(polling)
    if (ticket === agent.job) {
      agent.busy = false
      agent.trial = null
      agentRender()
      header()
      timeline()
      refresh()
      if (agent.open) box.focus()
    }
  }
}
async function agentAction(k, b) {
  switch (k) {
    case 'detachTask':agent.textTask=null;return agentRender()
    case 'wfCanvas':return canvasRecord(canvasTasks[+b.dataset.item])
    case 'wfResume': return pendingTask.paired ? workflowHandoff(pendingTask.task)
      : workflowRun(pendingTask.task,null,pendingTask.options)
    case 'wfPending': return workflowReport(pendingTask.report,false,pendingTask.options)
    case 'wfIssue': {
      const issue=taskFindings(agent.draft.workflow)[+b.dataset.issue]
      if(issue.id && clip(issue.id))select(issue.id)
      if(issue.at!=null)seek(issue.at)
      return
    }
    case 'wfScan':return workflowRun(undefined,agent.draft,{allFrames:true})
    case 'wfMore':
    case 'wfProbe':return workflowRun(undefined,agent.draft,k==='wfMore'?{budget:Math.min(512,agent.draft.workflow.budget+24)}:{probe:T})
    case 'wfAll':
      await rescope(agent.draft.groups.map(g=>g.id))
      return workflowCheck(agent.draft)
    case 'wfHere': return workflowEdit(false,b.dataset.here)
    case 'wfEdit': return workflowEdit(false,'')
    case 'wfOpen': return workflowEdit(true)
    case 'wfCheck': return workflowCheck(agent.draft)
    case 'wfReport': return workflowReport(agent.draft.workflow)
    case 'wfSave':
      if (await rpc('agentWorkflowSave', { plan:agent.draft?.workflow?.task || pendingTask.task })) toast('已保存全部核对目标')
      return
    case 'guide': {
      const revision=p.revision
      const prompt=modal('工程创作要求',
        '<label>给自己和协作者的说明<textarea id="guideText" maxlength="2000" rows="5" placeholder="例如，片中地名保留原文，字幕最多两行。"></textarea></label>' +
        note('随工程本地保存，可撤销。勾选后只随下一条助手请求发送。') +
        '<label class="row"><input id="useGuide" type="checkbox" '+(agent.shareGuide?'checked':'')+'> 下次请求附上这段要求</label>',
        [['','取消'],['save','确定','primary']],
        false)
      $('#guideText').value=p.guidance||''
      const action=await prompt
      if (!action) return
      if (revision!==p.revision) return toast('工程已变化，请重新打开创作要求')
      const text=$('#guideText').value.trim(), share=$('#useGuide').checked
      if (text!==(p.guidance||'')) await edit({op:'guidance',text},{keep:true})
      agent.shareGuide=share && !!text
      agentScope()
      return
    }
    case 'detachSteps':
      agent.layout=null
      return agentRender()
    case 'takeOver':
      b.disabled = true
      b.textContent = '正在接手…'
      await rpc('agentTakeOver')
      return
    case 'board':
      if (!reelBox.hidden) {
        hideBoard()
        return agentRender()
      }
      return showBoard()
    case 'hideboard':
      hideBoard()
      return agentRender()
    case 'unboard':
      reel.armed = false
      return agentRender()
    case 'sample':
      return seek(+b.dataset.time)
    case 'write':return workflowReturn()
    case 'read':
      if(agent.busy)return toast('请先停止当前请求')
      return discoverText()
    case 'settings':
      return agentSettings()
    case 'example':
      $('#aPrompt').value = b.innerText
      $('#aPrompt').focus()
      break
    case 'send':
    case 'retry':
      return agentSend()
    case 'close':
      return agentToggle()
    case 'clear':
    case 'discard':
      if (agent.busy) return toast('请先停止当前请求')
      agent.trial = null
      if (
        k === 'clear' &&
        agent.draft &&
        !(await ask('开始新对话？', '当前未应用的草稿将被丢弃。', '新对话'))
      )
        return
      stop()
      await rpc('agentDiscard')
      if (k === 'discard') agent.history.push({ notice: '已放弃草稿' })
      agentReset(k === 'clear')
      drawAll()
      break
    case 'scope':
      if ($('#aShare').hidden) sharePanel()
      $('#aShare').hidden = !$('#aShare').hidden
      agentScope()
      break
    case 'mark':
      reel.armed = false
      reelStrip()
      stop()
      agent.picking = !agent.crop && !agent.picking
      agent.crop = null
      agent.picture = 'one'
      agent.scope = 'off'
      $('#aShare').hidden = true
      agentScope()
      break
    case 'jump':
    case 'pick': {
      if (agent.busy && k === 'pick') {
        seek(+b.dataset.time)
        return
      }
      const row = (k === 'pick' ? agent.last.choices : agent.draft.changes)[Number(b.dataset.index)]
      if (row.dubLang) return dbOpen(row.id,row.dubLang)
      if (row.speechClip) {
        if (!clip(row.id)) throw Error('片段已移除，请重新选择声音来源')
        if (agent.open && innerWidth < 1170) await agentToggle()
        select(row.id)
        seek(row.t)
        return ldSpeech(row.id)
      }
      if(row.readClip){
        if(agent.busy)return
        select(row.id)
        seek(row.t)
        return discoverText(false,p.clips.find(c=>c.id===row.id))
      }
      if (row.shot) {
        seek(row.t)
        if (row.region) {
          agent.crop = row.region
          agent.picture = 'one'
          agent.scope = 'off'
          agentScope()
        }
        $('#aPrompt').focus()
        return
      }
      if (clip(row.id)) select(row.id)
      seek(row.t)
      if (k === 'pick') {
        $('#aPrompt').value = '选中 ' + row.ref + '，按刚才的要求修改。'
        $('#aPrompt').focus()
      }
      break
    }
    case 'before':
    case 'after':
      stop()
      original = false
      mode = 'select'
      agent.after = k === 'after'
      agentRender()
      refresh()
      break
    case 'reuse': return reuseEdits(true)
    case 'apply': {
      const approval=await workflowAccept(k)
      if (!approval) return
      const draft=agent.draft, key=draft.key
      stop()
      return serial(async () => {
        if (draft!==agent.draft || key!==draft.key) throw Error('草稿已变化，请重新核对')
        const s = await rpc('agentApply', { key, partial:draft.workflow?.canAcceptSelection===true,
          reviewedArtwork:Array.isArray(approval)?approval:undefined, reviewedTracking:approval.tracking })
        agent.history.push({
          notice: s.taskWarning || (s.taskReceipt?.reviewedTracking
            ? '已人工采纳 · ' + (s.taskReceipt.reviewedTracking.gaps.length ? '缺口保留原片 · ' : '') + 'Ctrl+Z 撤销'
            : s.taskReceipt?.complete===false?'已应用所选 · 剩余要求可继续 · Ctrl+Z 撤销':agent.draft.versions?.length
            ? '已存入多版本 · Ctrl+Z 撤销'
            : '已应用到时间线 · Ctrl+Z 撤销'),
        })
        agent.justApplied=p.revision
        agent.draft = null
        agent.last = null
        agentRender()
        accept(s)
      })
    }
  }
}
aide.onclick = (e) => {
  const b = e.target.closest('[data-ai]')
  if (b) agentAction(b.dataset.ai, b).catch(fail)
}
$('#aPrompt').onkeydown = (e) => {
  if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
    e.preventDefault()
    agentSend().catch(fail)
  }
}
$('#handles').addEventListener(
  'pointerdown',
  (e) => {
    if (!agent.open || !agent.picking) return
    e.stopImmediatePropagation()
    e.preventDefault()
    const el = $('#handles')
    const xy = (e) => {
      const [x, y] = point(e)
      return [clamp(x / p.width, 0, 1), clamp(y / p.height, 0, 1)]
    }
    const [x, y] = xy(e)
    el.setPointerCapture(e.pointerId)
    function drag(e) {
      const [a, b] = xy(e)
      agent.crop = [Math.min(x, a), Math.min(y, b), Math.abs(a - x), Math.abs(b - y)]
      agentScope()
    }
    function done(e) {
      drag(e)
      if (agent.crop[2] * p.width < 12 || agent.crop[3] * p.height < 12) agent.crop = null
      agent.picking = false
      agentScope()
      el.removeEventListener('pointermove', drag)
      $('#aPrompt').focus()
    }
    el.addEventListener('pointermove', drag)
    el.addEventListener('pointerup', done, { once: true })
  },
  true,
)
function assistantTrack(track, g, from, to) {
  if (!agent.draft || !agent.open) return ''
  return agent.draft.changes
    .filter((r) => agent.draft.groups?.some((g) => g.selected && g.objects.includes(r.id)))
    .filter((r) => r.track === track)
    .flatMap((r) => r.spans?.length ? r.spans.map(([start,end])=>({...r,start,end})) : [r])
    .filter((r) => r.end > from && r.start < to)
    .map((r) => {
      const w = Math.max(3, (r.end - r.start) * ppf - 2)
      const text = (r.original ? r.original + ' → ' : '') + (r.text || r.kind)
      return `<div class="aRegion ${clip(r.id) ? 'overClip' : ''}" style="left:${g + r.start * ppf}px;width:${w}px">${w > 88 ? icon('assistant') + '草稿 · ' + esc(text) : ''}</div>`
    })
    .join('')
}
let aReadingBottom = true
$('#aFeed').onscroll = (e) => {
  const v = e.target
  aReadingBottom = v.scrollTop + v.clientHeight >= v.scrollHeight - 6
}
new ResizeObserver(() => {
  if (agent.open && aReadingBottom && agent.history.length && !agent.draft?.workflow) $('#aFeed').scrollTop = $('#aFeed').scrollHeight
}).observe($('#aFeed'))
function agentReceipt(o) {
  if (!o.changed) {
    if (o.issues?.length || !o.steps.length)
      return `<div class="aReceipt">当前工程未改动。${o.steps.length ? '可检查下方操作后重试。' : '如果想执行编辑，请确认模型支持工具调用。'}</div><details class="aModelReply"><summary>模型回复</summary>${esc(o.message)}</details>`
    return `<div>${esc(o.message)}</div>`
  }
  const rows = o.changes.filter((r) => r.start != null && r.end > r.start)
    .map(r => r.affected ? { ...r, start:r.affected[0], end:r.affected[1] } : r)
  const ranges = new Set(rows.flatMap(r=>r.spans?.length?r.spans:[[r.start,r.end]]).map(([l,r])=>l===r-1?String(l):`${l}–${r-1}`))
  const value = rows
    .slice(0, 3)
    .map((r) =>
      r.original ? `${r.original} → ${r.text}` : `${r.action}${r.text ? '「' + r.text + '」' : r.kind}`,
    )
    .join('、')
  const lines = o.versions?.length
    ? `已建立 ${o.versions.length} 个文字版本。应用后可在「多版本」里继续编辑和批量导出。`
    : value +
      (rows.length > 3 ? ` 等 ${rows.length} 项` : '') +
      (ranges.size === 1 ? ` · 第 ${[...ranges][0]} 帧` : '')
  return `<div class="aReceipt">${esc(lines)}</div>
  ${o.warnings?.length ? `<div class="aWarn">${esc(o.warnings.slice(0, 2).join(' · '))}</div>` : ''}
  <details class="aModelReply"><summary>模型回复</summary>${esc(o.message)}</details>`
}
