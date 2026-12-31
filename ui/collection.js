// A collection is a second, movable project. The original keeps its edit
// history and save target until the user explicitly chooses to switch.
function mediaSize(bytes) {
  if (bytes == null) return '—'
  const i = Math.min(4, Math.floor(Math.log(Math.max(1, bytes)) / Math.log(1024)))
  return (bytes / 1024 ** i).toFixed(i > 1 ? 1 : 0) + ' ' + ['B', 'KiB', 'MiB', 'GiB', 'TiB'][i]
}
async function openFootage(path, append = false) {
  if (/(?:^|[\\/])movie\.mp4$/i.test(path) && await rpc('collectionMovie', {path})) {
    const flat = append ? '仅导入视频' : '仅打开视频'
    const choice = await modal('发现随片工程',
      '<p>同一文件夹内有交接清单。可核对成片、素材和抽样画面，再打开保留图层的工程。</p>' +
      note(path), [['','取消'],['flat',flat],['verify','核对并打开工程','primary']])
    if (!choice) return
    if (choice === 'verify') {
      let report
      try {
        report = await busy('核对随片工程', () => rpc('verifyCollection', {movie:path}))
      } catch (e) {
        if (/取消|停止/.test(e.message)) return
        report = {issues:[e.message]}
      }
      const action = report.ok ? 'open' : await modal(report.project ? '画面需要复核' : '无法确认随片工程',
        note(report.issues.join('\n')), [['','取消'],['flat',flat,'primary'],...(report.project ? [['open','仍打开工程']] : [])])
      if (!action) return
      if (action === 'open') {
        if (await before()) return change('open', {path:report.project}, {reset:true})
        return
      }
    }
  }
  if (append) return importMedia({paths:[path]}, {seek:true})
  if (await before()) await busy('正在打开视频', () => change('openVideo', {path}, {reset:true}))
}

async function projectCollection() {
  await chain
  let library = false, render = false
  for (;;) {
    const info = await rpc('collectPlan')
    const faces = Object.entries(info.fonts)
    const fontList = faces.map(([name, ok]) => ok ? esc(name) : `<span class="handoffWarn">${esc(name)}（本机缺少）</span>`).join('、')
    const choose = modal('交接工程', `<div class="handoffSummary">
      <strong class="cut" title="${esc(info.name)}">${esc(info.name)}</strong>
      <small>${info.layers} 个片段${info.versions ? ' · ' + info.versions + ' 个版本' : ''}</small>
    </div>
    <section id="handoffFiles">
      <div class="handoffSummary"><strong id="handoffCount"></strong><small id="handoffSize"></small></div>
      <ul aria-label="要复制的原始素材" tabindex="0"></ul>
    </section>
    <div id="handoffOptions">
      ${info.unused ? `<label><input id="handoffAll" type="checkbox"${library?' checked':''}>同时复制 ${info.unused} 项未使用的素材</label>` : ''}
      ${info.duration ? `<label><input id="handoffMovie" type="checkbox"${render?' checked':''}>附带可播放成片 <small>movie.mp4 · 另占空间</small></label>` : ''}
    </div>
    ${fontList ? `<div class="handoffFonts">接收方需自备字体　${fontList}</div>` : ''}
    <div class="handoffHint" role="status" id="handoffHint"></div>`,
      [['verify', '核对已有副本…'], ['', '取消'], ['copy', '选择保存位置…', 'primary']])
    dlg.classList.add('handoffDialog')
    const all = $('#handoffAll'), movie = $('#handoffMovie')
    function update() {
      library = !!all?.checked
      const rows = info.assets.filter(a => library || a.needed)
      const problems = rows.filter(a => a.issue)
      if (problems.length) rows.sort((a,b) => Number(!!b.issue) - Number(!!a.issue))
      const issues = { proxy: '仅有代理', changed: '内容变化', missing: '文件缺失' }
      const size = rows.reduce((n, a) => n + (a.bytes || 0), 0)
      $('#handoffCount').textContent = rows.length + ' 项原始素材'
      $('#handoffSize').textContent = '去重前 ' + mediaSize(size)
      $('#handoffFiles ul').innerHTML = rows.map(a => `<li>
        ${icon(kindIcon(a.kind))}<span class="cut" title="${esc(a.name)}">${esc(a.name)}</span>
        ${a.issue ? `<span class="handoffWarn">${issues[a.issue]}</span>` : `<small>${a.needed ? kinds[a.kind] : '未使用'}</small>`}
        <small>${mediaSize(a.bytes)}</small></li>`).join('') || '<li>没有外部素材</li>'
      const hint = $('#handoffHint')
      hint.classList.toggle('handoffWarn', !!problems.length)
      const empty = !info.layers && !rows.length
      dlg.querySelector('[data-end=copy]').disabled = empty || !!problems.length
      hint.textContent = problems.length ? `请先重新定位 ${problems.length} 项素材。${problems.every(a => !a.needed) ? '也可取消复制未使用的素材。' : '检查素材库中的文件位置。'}`
        : empty ? '打开工程后可以打包。收到别人的工程时，可直接核对已有副本。'
        : `复制完整原文件，包含未剪入的片段${info.hasNotes ? '和工程备注' : ''}。${info.unused && !library ? '不含未使用素材，旧提案需要重新生成。' : ''}${agent.draft ? '未采纳的助手草稿不随工程复制。' : ''}只分享成片请用「导出」。`
    }
    if (all) all.onchange = update
    update()
    const action = await choose
    if (!action) return
    render = !!movie?.checked
    const verifying = action === 'verify'
    let result
    try {
      result = await busy(verifying ? '核对交接副本' : '收集工程和素材', () => verifying
        ? rpc('verifyCollection') : rpc('collectProject', {base:info.base, library, render}))
    } catch (e) {
      if (!/取消/.test(e.message)) await modal('未完成交接', note(e.message))
      continue
    }
    if (!result) continue
    const title = !verifying ? '工程副本已保存' : result.ok ? '交接核对通过'
      : result.status === 'blocked' ? '交接文件有变化' : '有内容需要复核'
    const families=Object.entries(result.fonts||{})
    const body=(result.issues?.length ? note(result.issues.join('\n')) : '')+
      (result.project?`<div id="handoffReceipt">
        <input readonly aria-label="${verifying?'副本工程':'交接目录'}" value="${esc(result.directory||result.project)}">
        <b>${result.files} 个素材文件${result.movie?' · 附成片':''}${verifying?'':' · '+mediaSize(result.bytes)}</b>
        <span>${verifying?'本机已重新合成':'随附'} ${result.frames.length} 个抽样帧${result.frames.length?' · '+result.frames.join('、'):''}</span>
        ${families.length?`<details><summary>工程字体 · ${families.length} 种，需另备</summary>
          ${families.map(([font,ok])=>`<small class="${ok?'':'handoffWarn'}">${esc(font)} · ${ok?'本机可用':'本机未找到'}</small>`).join('')}
          <small>字体名称相同也可能存在字形差异。请在接收设备上复核排版。</small></details>`:''}
        <small>${verifying?'请另存后继续编辑，保留这份交接记录。':'请移交整个目录。用 project.fw 继续编辑，原工程没有改动。'}</small>
      </div>`:'')
    const receipt = modal(title, body, result.project
      ? [['', '关闭'], ['open', verifying && !result.ok?'仍打开副本':'打开副本', 'primary']] : [['verify', '重新选择'], ['', '关闭', 'primary']])
    dlg.classList.add('handoffDialog')
    const location=$('#handoffReceipt input')
    if(location){
      location.title=location.value
      location.scrollLeft=location.scrollWidth
    }
    const next=await receipt
    if (next === 'verify') continue
    if (next === 'open' && await before()) await change('open', {path:result.project}, {reset:true})
    return
  }
}
