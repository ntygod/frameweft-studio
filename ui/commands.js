function paramLabel(key) {
  const c = p.clips.find((c) => c.param === key)||state.nested?.fields.find(c=>c.param===key)
  if(c?.inside)return '复合 · '+name(c)
  if (!c) return key
  if(c.slot?.label)return c.slot.label
  if(isWindow(c))return slotKind[c.slot.role]+' · '+c.start+' 帧'
  if(c.lift)return '替换主体 · '+c.start+' 帧'
  if(c.slot?.role==='media')return asset(c.asset)?.name||key
  const excerpt = c.text.trim().slice(0, 10)
  if (c.kind === 'caption') {
    const i = p.clips
      .filter((c) => c.kind === 'caption')
      .sort((a, b) => a.start - b.start)
      .findIndex((k) => k.id === c.id)
    return `字幕 ${i + 1} · ${excerpt}`
  }
  if (c.kind === 'audio') return `配音 · ${asset(c.asset).name}`
  if (c.plane?.decal) return '贴图 · ' + asset(c.plane.decal)?.name
  if (key === 'title') return `主标题 · ${excerpt}`
  return `${c.kind === 'patch' ? '画面文字' : '文字'} · ${excerpt}`
}
async function speech() {
  const engines = await rpc('engines')
  if (!engines.base && !engines.turbo)
    return modal('语音字幕', note('没有安装旧版转写扩展。可在「字幕与语言」里设置语音转写服务，或导入 SRT、VTT 字幕。'))
  const opts = [
    ...(engines.base
      ? [
          ['base', 'Base · 便携模型'],
          ['en', 'Base · 翻译为英语字幕'],
        ]
      : []),
    ...(engines.turbo ? [['turbo', 'Large v3 Turbo · 本机已安装']] : []),
  ]
  const prompt = modal(
    '从声音生成字幕',
    `<p>使用本机 Whisper 识别整条时间线的可听声音。为减少干扰，可先静音背景音轨。</p><label>原声语言<select id="speechLang">${option(
      [
        ['auto', '自动检测'],
        ['zh', '中文'],
        ['en', '英语'],
        ['ja', '日语'],
        ['ko', '韩语'],
        ['fr', '法语'],
        ['es', '西班牙语'],
        ['de', '德语'],
        ['pt', '葡萄牙语'],
        ['ru', '俄语'],
      ],
      'auto',
    )}</select></label><label>识别方式<select id="speechEngine">${option(opts, engines.base ? 'base' : 'turbo')}</select></label>${p.clips.some((c) => c.kind === 'caption') ? '<label class="row"><input type="checkbox" id="replaceCaptions">替换已有字幕，保留其他文字层</label>' : ''}<small>模型在本机 CPU 上运行。无对白或背景音较重时可能误识别，请逐条复核。</small>`,
    [
      ['', '取消'],
      ['ok', '生成字幕', 'primary'],
    ],
  )
  if (!(await prompt)) return
  const engine = $('#speechEngine').value,
    body = {
      lang: $('#speechLang').value,
      english: engine === 'en',
      turbo: engine === 'turbo',
      replace: !!$('#replaceCaptions')?.checked,
    }
  const res = await busy('语音转写', () => rpc('speech', body))
  tab = 'captions'
  accept(res, { seek: true })
}
async function voice(script) {
  const engine = await rpc('engines')
  if (!engine.voices.length)
    return modal('本机配音', note('未找到 Windows 语音，请安装系统语音包，或导入已有配音。'))
  const c = current()
  const prompt = modal(
    '生成配音',
    `<label>声音<select id="speaker">${option(
      engine.voices.map((v, i) => [i, v]),
      0,
    )}</select></label><label>旁白内容<textarea id="script" style="height:104px">${esc(script??(isType(c) ? c.text : ''))}</textarea></label><small>在本机合成新 WAV，放到播放头位置。保留其他轨道声音，可单独调整或静音。</small>`,
    [
      ['', '取消'],
      ['go', '另存并插入', 'primary'],
    ],
  )
  if (await prompt)
    await change('voice', { voice: +$('#speaker').value, script: $('#script').value, t: T }, { seek: true })
}
async function queue() {
  const a = await modal(
    '批处理多条成片',
    `<p>每项任务可给一份视频或工程改字、导入字幕、替换配音或套用步骤。转写与翻译请先在「字幕与语言」中完成。</p>${note('选择 JSON 清单，再选择输出目录。每项单独生成可编辑工程与 MP4。清单可引用保存的步骤（recipe）。相同任务续用已有输出。来源或步骤变化会提示改名，保留旧文件。')}<small>清单包含 schema（1）和 jobs 数组，每项填写名称 name 与输入路径 input。同一工程的语言版本请用「多版本」。</small>`,
    [
      ['', '取消'],
      ['go', '选择清单', 'primary'],
    ],
  )
  if (!a) return
  const res = await busy('多条成片批处理', () => rpc('queue'))
  if (res)
    await modal(
      '任务结果',
      note(res.path) +
        note(res.results.map((x) => `${x.name} · ${x.error || x.reason || '已导出'}`).join('\n')),
    )
}

function menu(x, y, items) {
  const el = $('#menu')
  desk.restore=document.activeElement
  el.setAttribute('role','menu')
  el.innerHTML = items
    .map((v) =>
      v ? `<button role="menuitem" data-do="${v[0]}">${esc(v[1])}${v[2] ? `<kbd>${esc(v[2])}</kbd>` : ''}</button>` : '<hr>',
    )
    .join('')
  el.hidden = false
  syncScopeCommands()
  el.style.left = clamp(x, 6, innerWidth - el.offsetWidth - 6) + 'px'
  el.style.top = clamp(y, 6, innerHeight - el.offsetHeight - 6) + 'px'
  el.querySelector('button:not(:disabled)')?.focus({preventScroll:true})
}
document.addEventListener('pointerdown', (e) => {
  if (!e.target.closest('#menu,[data-do=file],[data-do=toolMenu],[data-do=layoutMenu],[data-do=addMenu],[data-do=textMenu],[data-do=graphicMenu]')) $('#menu').hidden = true
})
async function saveMedia(op, extras = {}) {
  await chain
  const r = await rpc(op, { t: T, original, ...extras })
  if (r) toast('已保存至 ' + r.path, 5000)
}
function estimateExportSize(preset, frames) {
  const secs = frames / Math.max(1, hz())
  if (!secs) return ''
  const mp = (p.width * p.height) / (1920 * 1080)
  const fpsFactor = Math.pow(Math.max(15, hz()) / 30, 0.72)
  const ten = gradeTen() ? 1.18 : 1
  const audioMbps = p.clips.some(mxCan) ? 0.192 : 0
  const rates = {
    '0': [95, 165],
    '16': [14, 24],
    '18': [8, 15],
    fast: [9, 17],
    '23': [3.5, 7],
  }
  const [loR, hiR] = rates[String(preset)] || rates['18']
  const lo = Math.max(0.2, ((loR * mp * fpsFactor * ten + audioMbps) * secs) / 8)
  const hi = Math.max(lo + 0.3, ((hiR * mp * fpsFactor * ten + audioMbps) * secs) / 8)
  const fmt = (mb) => (mb >= 1024 ? (mb / 1024).toFixed(2) + ' GB' : mb >= 100 ? Math.round(mb) + ' MB' : mb.toFixed(1) + ' MB')
  return `预计约 ${fmt(lo)} – ${fmt(hi)}（受画面复杂度影响，仅供参考）`
}
async function deliver(batch = false,options={}) {
  if(p.levels?.length){
    if(!await ask('导出主时间线','输出包含整个工程。请先返回主时间线，核对画面与导出范围。','返回并预览'))return
    while(p.levels?.length)await reelGo()
  }
  if(agent.draft) {
    if(!agent.open)await agentToggle()
    if(batch && agent.draft.versions?.length) {
      if(!await ask('保存文字版本？','应用后将打开多版本表。可以检查并批量导出每一版。','应用并查看'))return
      if(agent.busy)return toast('请先停止当前请求')
      await agentAction('apply')
      return versions()
    }
    const use=await modal('导出哪个版本？','<p>助手草稿还未应用。可以先应用到时间线，也可以只导出原工程。</p>',[['','取消'],['base','只导出原工程'],['apply','应用后导出','primary']])
    if(!use)return
    if(use==='apply'){if(agent.busy)return toast('请先停止当前请求');await agentAction('apply')}
  }
  stop()
  await chain
  if (!batch) {
    const explicit=Object.hasOwn(options,'language')
    return prepareOutput(explicit?options.language:ldPreview(),explicit)
  }
  return prepareBatch(options)
}
async function versions(failed=[],cell=null) {
  stop()
  await chain
  if(p.levels?.length){
    const ok=await ask('在主时间线编辑多版本','版本表作用于整个工程。返回主时间线后可按当前播放位置预览。','返回并打开')
    if(ok!=='ok')return
    while(p.levels?.length)await reelGo()
  }
  const rev=p.revision
  const bindings=p.clips.some(c=>c.inside)?await rpc('nestedFields'):null
  if(rev!==p.revision)return
  state.nested=bindings
  const keys = Object.keys(state.params).sort(
    (a, b) => Number(a.startsWith('sub_')) - Number(b.startsWith('sub_')),
  )
  if (!keys.length&&p.clips.some(c=>isType(c)||c.catalog))return ldOpen()
  if (!keys.length)
    return modal(
      '设置模板参数',
      note(
        '可从成片提取图文和镜头，也可选择时间线对象，在右侧设为模板槽位。',
      ) + (target()?.kind==='video'?btn('blueprint','batch','从成片提取模板','识别可替换的区域','on wide'):'')+ btn('captions', 'import', '导入带时间码的字幕', '导入字幕', 'alt'),
    )
  const engines = await rpc('engines')
  const rows = state.p.variants.length
    ? structuredClone(state.p.variants)
    : [{ name: '原版', ...state.params }]
  const retry=new Set(failed.map(i=>rows[i]).filter(Boolean))
  const m = modal(
    '当前工程的多版本',
    `<div class="row">${btn('vadd', 'plus', '新增', '复制上一列', 'small alt')}${btn('vasset','plus','素材','导入替换素材，不添加到时间线','small alt')}${btn('vcsv', 'import', '导入数据', '导入 CSV 或 JSON 版本表', 'small alt')}${btn('vout', 'export', '导出表格', '保存为 CSV', 'small alt')}${space}${btn('vtranslate','more','','旧版翻译扩展','small alt')}${btn('languages','caption','字幕与语言','翻译与校对','small alt')}${btn('vcheck', 'check', '检查', '检查各版本的改动范围、排版与字幕', 'small on')}</div>
 <div id="vmodel" hidden><div class="row"><select id="localModel">${option([...(engines.local ? [['local', '旧版翻译扩展 · 离线']] : []), ['ollama', '本机 Ollama 服务']], engines.local ? 'local' : 'ollama')}</select><input id="model" placeholder="Ollama 模型名" ${engines.local ? 'hidden' : ''}><input id="language" placeholder="目标语言" value="English"><button class="alt" id="translate">生成一列</button></div><small>${engines.local ? '旧版翻译扩展适合短句初译，请逐句复核。' : '仅供旧版兼容。在线翻译请用「字幕与语言」。'}Ollama 选项仅访问 127.0.0.1:11434，需已安装本地模型。</small></div>
 <div id="matrix"><div class="vRows"><div id="vGrid"></div><div id="qualityReport" hidden class="note" role="status"></div></div><div class="vSide"><div class="row"><strong class="cut" id="vWhich"></strong>${space}<input type="checkbox" id="vOriginal"><label for="vOriginal">看原片</label><button id="vApply" class="small alt" title="把正在预览的版本写入时间线">应用此版</button></div><div class="bpStage"><canvas id="versionCanvas"></canvas></div><div class="row"><input type="range" min="0" id="vTime"><small id="vNow"></small></div><small class="hint">点击左侧字段定位，重复点击查看下一处。每列导出一个版本。</small><div class="row"><button class="small alt" id="vAudit">保存并审阅此语言</button>${space}<label class="row" title="如不支持，使用常规 CRF 18"><input type="checkbox" id="vFast">快速导出 · NVIDIA</label></div></div></div>`,
    [
      ['', '取消'],
      ['save', '保存版本'],
      ...(retry.size?[['retry','只重试失败版本','primary']]:[]),
      ['batch', '保存并选择导出…', retry.size?'alt':'primary'],
    ],
    true,
  )
  const report=$('#qualityReport')
  const redraw=versionGrid(rows,keys,()=>redraw())
  redraw()
  if(cell)redraw.show(cell.index,cell.t,cell.field)
  if(retry.size){
    redraw.show(rows.findIndex(r=>retry.has(r)),T)
    report.textContent='待重试 · '+[...retry].map(r=>r.name).join('、')+'。结果将写入单独的重试子目录。'
    report.hidden=false
  }
  const hook = (k, fn) => {
    $(`[data-do="${k}"]`).onclick = (e) => {
      e.stopPropagation()
      fn()
    }
  }
  hook('vadd', () => {
    rows.push({ ...(rows.at(-1) || state.params), name: '版本 ' + (rows.length + 1) })
    redraw()
    $('#vGrid').scrollLeft=$('#vGrid').scrollWidth
    $('#vGrid thead input:last-of-type')?.blur()
    $('#vGrid thead th:last-child input').focus()
  })
  hook('vasset',async()=>{try{if(await importMedia({append:false},{keep:true})){redraw()}}catch(e){quality(e.message)}})
  hook('vcsv', () => closeModal('csv'))
  hook('vout', () => closeModal('out'))
  hook('languages',()=>closeModal('languages'))
  hook('vtranslate', () => ($('#vmodel').hidden = !$('#vmodel').hidden))
  const quality = (msg) => {
    report.textContent = msg
    report.hidden = false
  }
  $('#localModel').onchange = (e) => ($('#model').hidden = e.target.value === 'local')
  $('#translate').onclick = async (e) => {
    const b = e.target
    b.disabled = true
    quality('正在调用本机模型…')
    const local = $('#localModel').value === 'local'
    const timer = local
      ? setInterval(async () => {
          const [f, n] = await rpc('status')
          if (n) quality(n)
        }, 300)
      : null
    try {
      rows.push(
        await rpc(local ? 'offline' : 'translate', {
          model: $('#model').value,
          language: $('#language').value,
        }),
      )
      redraw()
    } catch (e) {
      quality(e.message)
    } finally {
      clearInterval(timer)
      b.disabled = false
    }
  }
  hook('vcheck', async () => {
    const snapshot=JSON.stringify(rows)
    quality('正在检查各版本…')
    try {
      const reports=await rpc('variantCheck', { rows })
      if(report.isConnected&&JSON.stringify(rows)===snapshot)qcVersions(report,reports,rows,redraw)
    } catch(e){ quality(e.message) }
  })
  const res = await m
  if (!res) return
  if (res === 'csv') {
    if (await change('csv')) versions()
    return
  }
  const fast = !!$('#vFast')?.checked
  const retryRows=rows.flatMap((r,i)=>retry.has(r)?[i]:[])
  const ops = [{ op: 'variants', rows }]
  if (res.startsWith('row')) ops.push({ op: 'apply', row: +res.slice(3) })
  if (ops.length>1 || JSON.stringify(rows)!==JSON.stringify(p.variants)) {
    if (!await edit(ops, { keep: true })) return
  }
  if(res.startsWith('audit'))return versionReview(rows[+res.slice(5)].name)
  if(res==='retry')return retryRows.length?deliver(true,{fast,retryRows,base:p.revision}):toast('已移除所有待重试的版本')
  if(res==='languages')return ldOpen()
  if (res === 'out') await saveMedia('template')
  if (res === 'batch') await deliver(true, {fast})
}
async function create() {
  if (!(await before())) return
  const m = modal(
    '新建工程',
    `<label>工程名称<input id="newName" value="未命名工程"></label><label>画幅<select id="ratio">${option(
      [
        ['1920,1080', '横屏 16:9 · 1080p'],
        ['1080,1920', '竖屏 9:16 · 1080p'],
        ['1280,720', '横屏 16:9 · 720p'],
        ['720,1280', '竖屏 9:16 · 720p'],
        ['1080,1080', '方形 1:1'],
        ['3840,2160', '横屏 16:9 · 4K'],
      ],
      '1920,1080',
    )}</select></label><div class="pair"><label>宽度<input id="width" type="number" value="1920" step="2"></label><label>高度<input id="height" type="number" value="1080" step="2"></label></div><label>帧率<select id="fps">${option([['24000/1001', '23.976'], 24, 25, ['30000/1001', '29.97 DF'], 30, 48, 50, ['60000/1001', '59.94 DF'], 60], 30)}</select></label>`,
    [
      ['', '取消'],
      ['go', '创建', 'primary'],
    ],
  )
  $('#ratio').onchange = (e) => {
    const [w, h] = e.target.value.split(',')
    $('#width').value = w
    $('#height').value = h
  }
  $('#newName').select()
  if (await m)
    await change(
      'new',
      {
        name: $('#newName').value || '未命名工程',
        w: +$('#width').value,
        h: +$('#height').value,
        fps: $('#fps').value,
      },
      { reset: true },
    )
}
function quickHelp() {
  return modal(
    '使用 Frameweft',
    '<b>选中与改字</b><p>时间线和画面共用选择。切到其他片段时，选择会保留。用「回到所选」返回，或按「选择当前画面」明确改选。双击已有字层，画面和右栏会共用一份草稿。Ctrl+Enter 应用，Esc 取消。应用后按 Ctrl+S 保存工程。</p>'+
    `<b>从成片中改字</b><p>选中视频，按 R 拖框改字，或按 Ctrl+F 找文字。先核对原文与时段，生成后在右侧精修。按 O 对照原片。运动文字可在高级设置中选择「从参考帧双向跟踪」。在「原字修复」拖动黄色圆钮旋转，或用「贴合字行」。用「局部对比」核对笔画，选择同一镜头的无字帧补回纹理。</p><b>提取模板与主体</b><p>用「从成片提取模板」分析片段中文字，核对出现区间后创建参数。点「改主体」选择对象，使用透明预览检查边缘，建层后可用画笔精修。</p><b>跟踪运动</b><p>选中视频主体层，点击「跟踪主体运动」。时间线上白点是参考帧，黄段需复核，红段透明。可在新位置「重选主体」，在两个参考帧之间点「重算区间」。</p><b>剪辑与画布</b><p>拖动片段调整位置和轨道，拖两端裁剪。选中对象后拖四角缩放。放大预览后用 Alt 拖动画布。时间线重叠时上轨覆盖下轨。字幕和改字层请在图层面板选择。</p>` +
      note(`Space 播放 / 暂停　 ← → 逐帧　 Home / End 首尾
Ctrl+B 分割　 Ctrl+D 复制　 Delete 删除
K 关键帧　 S 吸附　 T 文字　 I 点选原片　 R 框选改字　 V 选择
Ctrl+Z 撤销　 Ctrl+Y 重做　 Ctrl+S 保存
Ctrl+F 找画面文字　 Ctrl+I 导入　 Ctrl+E 导出　 F 专注预览`) +
      `<small>Frameweft · GPL-3.0-or-later<br>本机编辑 · 可选 API 服务 · FFmpeg · 查看随包许可与说明</small>`,
  )
}
const scopeActions = new Set(['editHere','editHan','delete','tmRipple','key','unkey','copy','split',
  'reset','plainStyle','matchStyle','useFinish','fitLine','artOpen','compareRepair','configure'])
function needsVisible(k) {
  return scopeActions.has(k) || k.startsWith('toggle-') || k.startsWith('align-')
}
function syncScopeCommands() {
  const c = current(), blocked = !c || !!readOnlyReason(c)
  for (const b of $$('#edits [data-do],#tools [data-do],#menu [data-do]')) {
    if (needsVisible(b.dataset.do)) b.disabled = blocked
  }
}
async function action(k, b, event) {
  const c = current(),
    id = sel,
    t = T
  if (needsVisible(k) && (!c || readOnlyReason(c))) return scopeStopped()
  if(k.startsWith('mx'))return mxAction(k,event)
  if(k.startsWith('gr')){mxDesk.open=false;return gradeAction(k,b)}
  if(k.startsWith('reel'))return reelAction(k,b)
  if(k.startsWith('tm'))return tmAction(k,b)
  if(k==='objectOpen')return objectOpen()
  if(k==='pick')return mode==='pick'?action('select'):tapBegin()
  if(k.startsWith('tap'))return tapAction(k,b)
  if(k.startsWith('qc'))return qcAction(k,b)
  if (k.startsWith('tab-')) {
    const was=tab, body=document.body
    if(b?.closest('#rail') && was===k.slice(4) && !body.matches('.hideBin,.withLanguage'))
      return setLayout('deskBin')
    if (body.classList.contains('withLanguage')) ldClose()
    if (body.classList.contains('hideBin')) setLayout('deskBin')
    tab = k.slice(4)
    if(tab!=='inspection'&&document.body.classList.contains('qcLanguage'))ldClose()
    library()
    if(was==='inspection'||tab==='inspection')timeline()
    return
  }
  if (k.startsWith('toggle-')) {
    let key = k.slice(7)
    return set({ [key]: !c[key] })
  }
  if (k.startsWith('align-')) return set({ align: k.slice(6) })
  if(k==='toolMenu')return moreTools(b)
  if(k==='layoutMenu')return showLayout(b)
  if(k.startsWith('desk'))return setLayout(k)
  if (!['play', 'prev', 'next', 'sound', 'focus', 'compare', 'fit', 'zi', 'zo'].includes(k)) stop()
  switch (k) {
    case 'toFirst':return seek(0)
    case 'toLast':return seek(dur()-1)
    case 'trackSight':return toggleTrackSight(+b.dataset.track)
    case 'layerOptions':if(c)return layerOptions(c,b)
      return
    case 'plainStyle':
      return set({bold:false,...(c.finish?{finish:{...c.finish,tracking:0,weight:400}}:{})})
    case 'editHan':return typeStart(null,{text:c.text,han:true})
    case 'editHere':
      if(agentKey())return toast('请先切到改前画面，或采纳助手草稿')
      if(mode!=='select'){mode='select';drawAll()}
      return typeStart()
    case 'assistant': return agentToggle()
    case 'connectAssistant':
      agent.conn=await rpc('agentConfig')
      return agentSettings()
    case 'copies':return openCopies()
    case 'relinkFolder':
      return backgroundTask('重连素材',()=>change('relinkFolder',{}, {keep:true}))
    case 'proxy': {
      const videos = p.assets.filter((a) => a.kind === 'video' && !state.missing.includes(a.id))
      if (!videos.length) return toast('请先导入视频')
      const ready = await rpc('proxies')
      const first = videos.find((a) => a.id === libraryId || a.id === c?.asset) || videos[0]
      const answer = await modal(
        '本地预览代理',
        `<p>用较小的视频副本加快拖动和播放。暂停、改字、抠像和正式导出始终读取原片。</p>
        <label>视频<select id="proxySource">${option([...videos.map((a) => [a.id, (ready.includes(a.id) ? '已就绪 · ' : '') + a.name]), ...(videos.length > 1 ? [['*', '全部视频']] : [])], first.id)}</select></label>
        <small>最长边 960 px · 本机缓存 · 保留源帧时间戳</small>`,
        [
          ['no', '取消'],
          ['ok', '准备并启用', 'primary'],
        ],
      )
      if (answer !== 'ok') return
      const which = $('#proxySource').value
      const failed=[]
      let usable=0
      for (const a of videos.filter((a) => which === '*' || a.id === which)) {
        try {
          if (!ready.includes(a.id)) await backgroundTask('生成代理 · ' + a.name, () => rpc('proxy', { id: a.id }))
          usable++
        } catch(e) {
          failed.push(a.name+' · '+e.message)
          if(/取消|停止/.test(e.message)) break
        }
      }
      if(usable) setPlaybackQuality('proxy')
      if(failed.length) await modal('部分素材继续使用原片',note(failed.join('\n')))
      else toast('代理已启用 · 暂停时显示原片')
      return
    }
    case 'review': {
      const r = b.getBoundingClientRect()
      menu(r.x - 24, r.bottom + 6, [
        ...(agent.draft?[['showDraft','查看助手的待采纳修改']]:[]),
        ['reviewOpen', '打开修改提案…', '.fwp'],
        ['reviewCompare', '比较工程版本…', '.fw'],
        ...(desk.examples?.coastReview || desk.examples?.reviewDemo ? [null] : []),
        ...(desk.examples?.coastReview ? [['coastReview','审阅示例 · 海岸手记']] : []),
        ...(desk.examples?.reviewDemo ? [['reviewDemo','审阅示例 · 寻潮']] : []),
      ])
      return
    }
    case 'showDraft':
      if(!agent.open)await agentToggle()
      if(agent.draft)await agentAction('after')
      return
    case 'coastReview':
      return openReview('coast')
    case 'reviewDemo':
    case 'reviewOpen':
    case 'reviewCompare':
      return openReview(k === 'reviewDemo' ? 'demo' : k === 'reviewCompare' ? 'compare' : 'proposal')
    case 'file': {
      let r = b.getBoundingClientRect()
      const examples = [
        ['coastSource','原片 · 海岸手记'],
        ['coastDemo','重建示例 · 海岸手记'],
        ['pierDemo','原片建层 · 晚风码头'],
        ['prismDemo','透明图形 · 流光'],
        ['coastRecut','重剪迁移 · 海岸手记'],
        ['demo','示例 · 向海而行'],
        ['typeDemo','改字示例 · 潮汐图志'],
        ['motionDemo','运动示例 · 逐浪'],
      ].filter(([key])=>desk.examples?.[key])
      menu(r.x, r.bottom + 5, [
        ['new', '新建工程', 'Ctrl+N'],
        ['open', '打开工程或视频', 'Ctrl+O'],
        ['copies', '恢复未保存的工程…',desk.copies?.length||''],
        ['save', '保存', 'Ctrl+S'],
        ['saveAs', '另存为', 'Ctrl+Shift+S'],
        ['projectCollection', '交接工程…'],
        ['rename', '工程与画幅'],
        null,
        ['import', '导入媒体', 'Ctrl+I'],
        ['captions', '导入字幕'],
        ['speech', '从声音生成字幕'],
        ['language','字幕与语言…'],
        ['voice', '时间轴配音'],
        ['srt', '导出 SRT'],
        ['vtt', '导出 VTT'],
        ['snapshot', '保存当前帧 PNG'],
        null,
        ['reuse', '复用编辑…'],
        ['queue', '批处理多条成片'],
        ...(examples.length ? [null, ...examples] : []),
        ['help', '使用说明', 'F1'],
      ])
      return
    }
    case 'new':
      return create()
    case 'projectCollection':
      return projectCollection()
    case 'coastRecut':
      if (await before() && await change(k, {}, { reset: true })) await openRecut(false, 'coast')
      return
    case 'openProject':
    case 'openVideo':
    case 'open': {
      const path = await rpc('pickDocument',k==='open'?{}:{kind:k==='openVideo'?'video':'project'})
      if (!path) return
      if (!/\.fw$/i.test(path)) return openFootage(path)
      if (await before()) await change('open', {path}, {reset:true})
      return
    }
    case 'pierDemo':
    case 'prismDemo':
    case 'coastDemo':
      if (await before() && await change(k, {}, { reset: true })) {
        const welcome = b?.classList.contains('sampleShot')
        if (k !== 'coastDemo' || welcome) {
          T = k === 'coastDemo' ? 14 : 48
          const target = p.clips.find(c => k === 'prismDemo' ? c.slot?.recovered
            : c.param === (k === 'pierDemo' ? 'second' : 'title_1'))
          select(target?.id)
        }
        if (welcome) toast(sampleProjects[k].hint, 5500, p.revision)
      }
      return
    case 'coastSource':
    case 'typeDemo':
    case 'motionDemo':
    case 'demo':
      if (await before()) await change(k, {}, { reset: true })
      return
    case 'rename': {
      const dialog = modal(
        '工程与画幅',
        `
        <label>工程名称<input id="entry" value="${esc(p.name)}"></label>
        <label>画幅<select id="preset">${option(
          [
            ['original', '当前尺寸'],
            ['1920,1080', '横屏 16:9 · 1080p'],
            ['1280,720', '横屏 16:9 · 720p'],
            ['1080,1920', '竖屏 9:16 · 1080p'],
            ['720,1280', '竖屏 9:16 · 720p'],
            ['1080,1080', '方形 1:1'],
            ['3840,2160', '横屏 16:9 · 4K'],
          ],
          'original',
        )}</select></label>
        <div class="pair"><label>宽度<input type="number" id="cw" value="${p.width}"></label><label>高度<input type="number" id="ch" value="${p.height}"></label></div>
        <label>画面适配<select id="cover"><option value="fit">完整显示，保留原缩放</option><option value="smart"${p.clips.some(q=>q.camera)?' selected':''}>智能取景 · 主体与图文重排</option><option value="adaptive"${p.clips.some(q=>q.slot?.adapt)?' selected':''}>模板重排 · 利用留边</option><option value="cover">铺满画布，裁去边缘</option></select></label>
        <small>模板重排会保留完整画面，将成组标题和已分离的画中画移入留边。帧率保持 ${rateLabel()} fps。请检查画面边缘与字幕。</small>`,
        [
          ['', '取消'],
          ['apply', '应用', 'primary'],
        ],
      )
      $('#preset').onchange = (e) => {
        const [w, h] = e.target.value === 'original' ? [p.width, p.height] : e.target.value.split(',')
        $('#cw').value = w
        $('#ch').value = h
      }
      if (!(await dialog)) return
      const ops = [],
        w = +$('#cw').value,
        h = +$('#ch').value,
        cover = $('#cover').value === 'cover',
        adapt = $('#cover').value === 'adaptive'
      if($('#cover').value==='smart'&&(!p.overscan||w!==p.width||h!==p.height)){
        const host=frameMain()
        if(!host)return toast('请先添加视频或图片')
        const state=await busy('智能取景',()=>rpc('autoframe',{base:p.revision,id:host.id,t:clamp(T,host.start,end(host)-1),name:$('#entry').value.trim(),change:{mode:'auto',w,h,all:true}}))
        if(state)accept(state,{keep:true})
        return
      }
      if ($('#entry').value.trim()) ops.push({ op: 'name', name: $('#entry').value.trim() })
      if (w !== p.width || h !== p.height || cover || (p.overscan&&$('#cover').value!=='smart') || adapt !== p.clips.some(q=>q.slot?.adapt))
        ops.push({ op: 'reframe', w, h, cover, adapt })
      if (ops.length) await edit(ops, { keep: true })
      return
    }
    case 'goto': {
      const m = modal(
        '定位到帧',
        `<label>帧号或时间码<input id="entry" value="${T}"></label>
          <small>${tc(T)} · ${rateLabel()} fps${dropCount() ? ' · 丢帧时间码' : ''} · 帧号从 0 到 ${Math.max(0, dur() - 1)}</small>`,
      )
      $('#entry').select()
      if (await m) {
        const n = readTimecode($('#entry').value)
        if (!Number.isInteger(n) || n < 0 || n >= dur()) return toast('帧号超出范围或时间码无效')
        seek(n)
      }
      return
    }
    case 'save':
    case 'saveAs':
      if (await saveProject(k)) {
        const leaf=state.path?.split(/[\\/]/).pop() || p.name
        const letters=Array.from(leaf)
        const filename=letters.length>30?letters.slice(0,18).join('')+'…'+letters.slice(-10).join(''):leaf
        toast('已保存 · '+filename,2200,p.revision)
        const notice=$('#toast')
        notice.dataset.feedback='saved'
        notice.title=state.path||p.name
        notice.innerHTML=icon('check')+'<span class="cut">'+esc(notice.textContent)+'</span>'
      }
      return
    case 'editHistory': return showEditHistory()
    case 'undo':
    case 'redo': {
      if (mode !== 'region') mode = 'select'
      return change(k, {}, { restore: true })
    }
    case 'import':
    case 'bin':
      return importMedia({ append:k==='import' },{seek:k==='import'})
    case 'locate':
    case 'relink':
      return relinkAsset(k === 'locate' ? c.asset : libraryId)
    case 'relinkMissing':
      return relinkAsset(b.dataset.asset)
    case 'openRecent':
      if (b.dataset.path && (await before())) {
        try {
          await change('open', { path: b.dataset.path }, { reset: true })
        } catch (err) {
          const next=await modal('工程暂时无法打开',note(b.dataset.path)+note(err.message),[['','返回'],['locate','重新定位工程','primary']])
          if(next)return action('open')
        }
      }
      return
    case 'studioSettings':
      return studioSettings()
    case 'shortcuts':
      return showStudioShortcuts()
    case 'recentMenu': {
      const path=b.dataset.path, r=b.getBoundingClientRect()
      if(!recentAt(path))return
      menu(r.right-180,r.bottom+4,[['openRecent','打开工程'],['copyRecentPath','复制工程路径'],null,['forgetRecent','从列表移除']])
      for(const item of $$('#menu button'))item.dataset.path=path
      return
    }
    case 'copyRecentPath': {
      const item=recentAt(b.dataset.path)
      if(!item)return
      try {
        await navigator.clipboard.writeText(item.path)
        toast('已复制工程路径')
        desk.restore?.focus()
      } catch {
        const prompt=modal('工程路径','<input readonly id="recentPath" aria-label="工程路径" value="'+esc(item.path)+'">')
        $('#recentPath').select()
        return prompt
      }
      return
    }
    case 'favorite': {
      const saved=recentProjects()
      const item=saved.find(q=>q.path===b.dataset.path)
      if(!item)return
      item.favorite=!item.favorite
      localStorage.setItem('frameweft.recent',JSON.stringify(saved))
      filterRecent()
      const star=$$('.starRecent').find(el=>el.dataset.path===item.path)
      if(star)surfaceEnter(star,'shelf')
      return
    }
    case 'forgetRecent':
      if (b.dataset.path) {
        removeRecent(b.dataset.path)
        filterRecent()
        ;($('.recentOpen') || $('#recentFilter')).focus({preventScroll:true})
        toast('已从列表移除，原文件已保留')
      }
      return
    case 'addMenu': {
      const r = b.getBoundingClientRect()
      menu(r.left, r.bottom + 4, [
        ['text', '添加文字', 'T'],
        ['caption', '添加字幕'],
        ['captions', '导入 SRT / VTT 字幕'],
        null,
        ['import', '导入媒体到时间线', 'Ctrl+I'],
        ['bin', '仅添加到素材库'],
      ])
      return
    }
    case 'textMenu': {
      const r = b.getBoundingClientRect()
      const caption = isType(c) && !c.plane?.decal && !screenArtwork(c)
      menu(r.left, r.bottom + 4, [
        ...(caption && !ldPreview() && !agentKey() ? [['editHere', '原位选字编辑']] : []),
        ['patch', '框选原片改字', 'R'],
        ['discover', '全文查找画面文字', 'Ctrl+F'],
        ['scan', '识别当前帧文字'],
        null,
        ['text', '新建文字层', 'T'],
      ])
      return
    }
    case 'graphicMenu': {
      const r = b.getBoundingClientRect()
      const src = target()
      menu(r.left, r.bottom + 4, [
        ['plane', '表面贴合 · 透视与曲面'],
        ...(isWindow(c) ? [['configure', '调整替换素材与时长']] : []),
        ['pick', '点选画面图形 / 标识', 'I'],
        ...(src?.kind === 'video' ? [['cutout', '框选图形'], ['blueprint', '从成片提取模板']] : []),
      ])
      return
    }
    case 'forget':
      return edit({ op: 'forget', id: libraryId })
    case 'place':
      return place(asset(b.closest('.tile')?.dataset.asset || libraryId))
    case 'speech': return ldSpeech()
    case 'language':return ldOpen()
    case 'voice':
      return dbOpen()
    case 'protectLayer':
    case 'protectTrack': {
      const track=k==='protectTrack' ? +b.dataset.track : null
      const ids=track===null?tmIDs():[]
      const on=track===null ? ids.some(id=>!clip(id)?.manualOnly) : !p.manualTracks?.includes(track)
      if(await change('manualHold',{base:p.revision,ids,track,on},{keep:true}))
        toast(on?'已保护，助手、提案和复用步骤不可改动。仍可手工编辑。':'已解除保护')
      return
    }
    case 'rsCopy': return copyEdits()
    case 'rsLayout': return copyEdits(false,true)
    case 'reuse': return reuseEdits()
    case 'queue':
      return queue()
    case 'captions':
      tab = 'captions'
      return change(k, {}, { seek: true })
    case 'srt':
    case 'vtt':
      return saveMedia('subtitles', { vtt: k === 'vtt' })
    case 'snapshot':
      return saveMedia(k)
    case 'fitLine':
    case 'typeKey':
    case 'dropTypeKey':
      return edit({ op: k, t, id })
    case 'resultReview':return localReview(c,t)
    case 'audit':case 'checkMotion':
      return continuity(c,t,k==='audit')
    case 'platePick':
      return pickPlate(c, t)
    case 'plateClear':
      return edit({ op: 'plate', id, clear: true })
    case 'artOpen': return artDialog(c)
    case 'plane':
    case 'planeKey':
    case 'planeLook':
    case 'planeClean':
      return planeDialog(k)
    case 'touchOpen': return touchDialog(c)
    case 'meshEdit': return meshDialog(c)
    case 'meshSwitch': return edit({op:'bend',id,t,action:c.plane.report.mesh?.enabled?'disable':'enable'})
    case 'meshTrack': return solveChart(c,{operation:{op:'planeOptions',id,t,flex:true}})
    case 'planeSpan':
    case 'planeSolve':
      return solveChart(c, { between: k === 'planeSpan' })
    case 'dropPlaneKey':
      return edit({ op: k, id, t })
    case 'clearClean':
      return solveChart(c, { solve: false, operation: { op: 'planeClean', id, t, clear: true } })
    case 'compareRepair':
      return compareRepair(c, t)
    case 'lettering':
    case 'letterBetween': {
      await chain
      const s = await busy('跟踪画面文字', () => rpc('lettering', { t, id, between: k === 'letterBetween' }))
      return accept(s)
    }
    case 'motionJump':
      return seek(Number(b.dataset.frame))
    case 'reselect':
      return subjectDialog(false, true)
    case 'dropAnchor':
      await edit({ op: k, id, t })
      return toast('参考帧已移除。重新跟踪后更新附近轮廓。')
    case 'sequence': {
      await chain
      const r = await busy('导出透明 PNG 序列', () => rpc('sequence', { id }))
      if (r) toast('已保存至 ' + r.path, 7000)
      return
    }
    case 'liftOpen':
      return liftDialog(c)
    case 'liftCopy':
    case 'liftKeep':
    case 'liftRemove':
      return edit({op:'liftOptions',id,mode:{liftCopy:'copy',liftKeep:'lift',liftRemove:'remove'}[k]})
    case 'edges':
      return inspectAlpha(c)
    case 'adaptive':
    case 'memory':
    case 'follow':
    case 'between': {
      await chain
      const adaptive = k === 'adaptive' || (k === 'between' && c.rig?.adaptive)
      const s = await busy(k === 'between' ? '重算参考帧之间的运动' : '双向跟踪主体', () =>
        adaptive ? rpc('roto',{t,id,base:p.revision,scope:k==='between'?'between':'all'}) : rpc('follow', {
          t,
          id,
          between: k === 'between',
          video: k === 'memory' || (k === 'between' && c.rig.videoMatte),
        }),
      )
      mode = 'select'
      original = false
      accept(s)
      return
    }
    case 'paintSubject':
      return paintSubject()
    case 'layer':
      return saveMedia(k, { id })
    case 'subject':
      return subjectDialog()
    case 'maskPin':
      return subjectDialog(true)
    case 'matchStyle':
      return edit({op:'matchStyle',id,t:c.plane?tmAt(c,c.plane.base):T},{start:beginDirect()})
    case 'useFinish':
      return set({finish:{}})
    case 'blueprint':return blueprint()
    case 'layoutGroup':return layoutGroup(c)
    case 'detachInset':return detachInset(c)
    case 'shield':return shieldDialog(c)
    case 'unmix':return separateMark(c,clamp(t,c.start,end(c)-1),c.motion[0]?.[1]||c.rect)
    case 'configure':return configure(c)
    case 'discover':
      return discoverText()
    case 'versions':
      return versions()
    case 'export':
      return deliver()
    case 'play':
      return play()
    case 'next':
    case 'prev':
      return seek(T + (k === 'next' ? 1 : -1))
    case 'focus':
      document.body.classList.toggle('focus')
      layout()
      timeline()
      return
    case 'sound': {
      const resume = playing
      stop()
      previewMute = !previewMute
      transport()
      if (resume) play()
      return
    }
    case 'select':
    case 'patch':
    case 'scan':
    case 'cutout':
    case 'region':
      if (k === 'scan') return scan()
      if (['patch', 'cutout'].includes(k) && !target()) return toast('请先选择当前帧的视频或图片')
      if (k === 'region' || mode === 'region') $('#controls').scrollTop = 0
      mode = k === mode ? 'select' : k
      original = false
      tools()
      inspector()
      refresh()
      return
    case 'compare':
      original = mode === 'region' ? false : !original
      if(tab==='inspection'&&qc.key===qcKey())qcRender()
      mode = 'select'
      inspector()
      tools()
      refresh()
      return
    case 'text':
    case 'caption':
      mode = 'select'
      original = false
      await edit({
        op: k,
        t,
        text: k === 'text' ? '新文字' : '新字幕',
        len: Math.max(1, Math.min(Math.round(hz() * 3), dur() - t || Math.round(hz() * 3))),
      })
      $('#content')?.select()
      return
    case 'key':
      if (c) return edit({ op: 'key', id, t })
      return
    case 'prevKey':
    case 'nextKey': {
      const times = Object.values(c.keys)
        .flat()
        .flatMap((a) => tmTimes(c,a[0]))
      seek(
        k === 'prevKey' ? Math.max(...times.filter((x) => x < T)) : Math.min(...times.filter((x) => x > T)),
      )
      return
    }
    case 'unkey':
    case 'untrack':
      if (
        k === 'untrack' &&
        c.typeTrack &&
        !(await ask(
          '清除文字跟踪？',
          '移除全部文字参考与轨迹。原字修复框将固定在当前位置，作用于整层。此操作可以撤销。',
          '清除跟踪',
        ))
      )
        return
      if (
        k === 'untrack' &&
        c.rig &&
        !(await modal(
          '清除主体跟踪？',
          '<small>移除运动轨迹和参考帧，恢复创建图层时的固定轮廓。你可以撤销此操作。</small>',
          [
            ['', '取消'],
            ['yes', '清除跟踪', 'primary'],
          ],
        ))
      )
        return
      return edit({ op: k, id, t })
    case 'unpin':
      return edit({ op: 'unpin', id, t })
    case 'pin':
      mode = 'region'
      return edit({ op: 'region', id, t, pin: true, rect: keyAt(c, 'motion') })
    case 'track': {
      const s = await busy('双向跟踪', () => rpc('track', { t, id }))
      mode = c.kind === 'cutout' ? 'select' : 'region'
      accept(s)
      return
    }
    case 'reset':
      return set({
        x: c.parent ? 0 : p.width / 2,
        y: c.parent ? 0 : p.height / 2,
        scale: 1,
        angle: 0,
        opacity: 1,
      })
    case 'mute':
      return set({ muted: !c.muted })
    case 'hide':
      if (!c) return
      return set(c.kind === 'audio' ? { muted: !c.muted } : { hidden: !c.hidden })
    case 'front':
    case 'back':
      return edit({ op: 'move', id, track: c.track + (k === 'front' ? 1 : -1) })
    case 'split':
    case 'copy':
    case 'delete': {
      if (!c) return
      const start = beginDirect()
      if((k==='delete'||k==='split')&&tmIDs(c).length>1) {
        if (tmIDs(c).some(id=>readOnlyReason(clip(id)))) return toast('选区中有当前帧不可编辑的图层，请先调整选择')
        return edit(tmSeq(k,{start:t}),{keep:true})
      }
      if (
        k === 'delete' &&
        p.clips.some((a) => a.parent === c.id) &&
        !(await ask('删除关联片段？', '改字层会一起移除，可以撤销。', '删除'))
      )
        return
      return edit({ op: k, id, t }, { start, seek: k === 'copy' })
    }
    case 'trackMenu': {
      const r=b.getBoundingClientRect()
      return menu(r.left,r.bottom+4,[
        ['trackVisibility',desk.allTracks?'收起首尾空轨':'显示所有轨道'],
        ['trackAdd','添加上层轨道'],['laneHeight','切换轨道高度'],
        ['mxOpen','混音与响度'],['tmMenu','联动、滑移与转场'],
        null,['fit','适应时间线窗口','Shift+Z'],['snap',snap?'关闭吸附':'开启吸附','S'],
      ])
    }
    case 'trackVisibility':
      desk.allTracks=!desk.allTracks
      timeline()
      return
    case 'trackAdd':
      desk.allTracks=true
      return edit({ op: 'track' })
    case 'laneHeight':
      return cycleLaneHeight()
    case 'fit':
      autoFit = true
      $('#timeline').scrollLeft = 0
      timeline()
      return
    case 'zo':
    case 'zi':
      return zoomTime(ppf * (k === 'zo' ? 0.75 : 1.35))
    case 'snap':
      snap = !snap
      timeline()
      return
    case 'help':
      return quickHelp()
  }
}
document.onclick = (e) => {
  const b = e.target.closest('[data-do]'),
    list = e.target.closest('[data-select]')
  if (!$('#menu').hidden) {
    $('#menu').hidden = true
    if (['file','toolMenu','layoutMenu','addMenu','textMenu','graphicMenu'].includes(b?.dataset.do)) return
  }
  if (list) {
    const c = clip(list.dataset.select)
    if (b?.dataset.do === 'layerHide')
      edit(
        {
          op: 'set',
          id: c.id,
          t: T,
          values: c.kind === 'audio' ? { muted: !c.muted } : { hidden: !c.hidden },
        },
        { keep: true },
      )
    else select(c.id, true)
    return
  }
  if (b) {
    if (dlg.open) closeModal()
    action(b.dataset.do, b, e).catch(fail)
  }
}
window.onkeydown = (e) => {
  if (!p || dlg.open || $('#aiSettings').open || $('#review').open || e.isComposing) return
  const key = e.key.toLowerCase(),
    input = e.target.matches('input,select,textarea,[contenteditable=true]')
  if (document.body.matches('.blank') && key==='f' && e.ctrlKey) {
    e.preventDefault()
    $('#menu').hidden=true
    $('#recentSearch')?.select()
    return
  }
  if(document.body.matches('.blank') && key==='?' && !input){
    e.preventDefault()
    showStudioShortcuts()
    return
  }
  if(!$('#menu').hidden){
    const buttons=$$('#menu button:not(:disabled)'),i=buttons.indexOf(e.target)
    if(key==='escape'||key==='tab'){
      $('#menu').hidden=true
      desk.restore?.focus({preventScroll:true})
      if(key==='escape')e.preventDefault()
      return
    }
    if(['arrowup','arrowdown','home','end'].includes(key)){
      e.preventDefault()
      buttons[key==='home'?0:key==='end'?buttons.length-1:(i+buttons.length+(key==='arrowup'?-1:1))%buttons.length]?.focus()
      return
    }
    if(key===' '||key==='enter')return
    $('#menu').hidden=true
  }
  if(e.target.matches('button,summary') && (key==='enter'||key===' '&&e.target.matches(':focus-visible')))return
  if (key==='tab' && !e.shiftKey && e.target===$('#timeline') && $('#scopePanel')) {
    const first = $('#scopePanel button:not(:disabled)')
    if (first) {
      e.preventDefault()
      first.focus()
      return
    }
  }
  if (key==='escape' && $('#scopeBack')) {
    e.preventDefault()
    return $('#scopeBack').click()
  }
  if (input && key === 'escape') {
    e.target.blur()
    return
  }
  if (input && key === 'enter' && !e.target.matches('textarea')) {
    e.target.blur()
    return
  }
  if (input && !(e.ctrlKey && ['s', 'e'].includes(key))) return
  if(e.altKey&&!e.ctrlKey&&((key==='g'&&current())||(key==='arrowup'&&p.levels?.length))){
    e.preventDefault()
    return reelAction(key==='g'?'reelCollect':'reelUp').catch(fail)
  }
  if(e.altKey&&['arrowleft','arrowright'].includes(key)&&current()){
    e.preventDefault()
    return edit(tmSeq('move',{delta:(key==='arrowleft'?-1:1)*(e.shiftKey?10:1)}),{keep:true}).catch(fail)
  }
  if (key === 'escape') {
    if (document.body.classList.contains('focus')) return action('focus')
    if(ld.src)return ldEnd()
    if(agent.open&&!langDesk.hidden&&!langDesk.offsetWidth)return agentToggle().catch(fail)
    if(!langDesk.hidden)return ldClose()
    $('#menu').hidden = true
    if(cueActive())return cueOpen(null)
    if(mxActive(current()))return action('mxOpen')
    if(gradeActive(current())&&current().kind!=='adjustment')return action('grOpen')
    mode = 'select'
    original = false
    drawAll()
    return
  }
  if (key === 'home' || key === 'end') {
    e.preventDefault()
    seek(key === 'home' ? 0 : dur() - 1)
    return
  }
  const k = (
    e.ctrlKey
      ? {
          f: 'discover',
          n: 'new',
          o: 'open',
          s: e.shiftKey ? 'saveAs' : 'save',
          i: 'import',
          b: 'split',r:'tmSpeed',g:e.shiftKey?'tmUngroup':'tmGroup',
          d: 'copy',
          z: e.shiftKey ? 'redo' : 'undo',
          y: 'redo',
          e: 'export',
        }
      : {
          ' ': 'play',
          arrowright: 'next',
          arrowleft: 'prev',
          delete: e.shiftKey?'tmRipple':'delete',
          v: 'select',
          i: 'pick',
          r: 'patch',
          o: 'compare', c:'grOpen',
          k: 'key',
          s: 'snap',
          t: 'text',
          f: 'focus',
          f1: 'help',
          z: e.shiftKey ? 'fit' : null,
        }
  )[key]
  if (k) {
    e.preventDefault()
    if (!e.repeat || k === 'next' || k === 'prev') action(k).catch(fail)
  }
}
async function init() {
  const [s, startup] = await Promise.all([rpc('state'), fetch('/startup').then(r => r.json())])
  desk.examples = startup.examples
  accept(s, { reset: true })
  if (startup.message) toast(startup.message, 7000)
  await refreshCopies()
  if (startup.movie && !dlg.open) return openFootage(startup.movie)
  if(startup.fromScript && p.clips.length && !dlg.open)await workflowHandoff(null,true)
  else if(startup.fromCut && p.clips.length && !dlg.open) await openRecut(true)
}
init().catch(fail)
