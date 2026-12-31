const section = (body) => `<section>${body}</section>`,
  row = (html) => `<div class="row">${html}</div>`,
  pair = (html) => `<div class="pair">${html}</div>`
const option = (values, val) =>
  values
    .map((x) => {
      let [v, n] = Array.isArray(x) ? x : [x, x]
      return `<option value="${esc(v)}" ${val == v ? 'selected' : ''}>${esc(n)}</option>`
    })
    .join('')
const field = (prop, title, value, min = -1e5, max = 1e5, step = 1) =>
  `<label class="field">${title}<input aria-label="${title}" data-prop="${prop}" type="number" value="${round(value)}" min="${min}" max="${max}" step="${step}"></label>`
const choice = (prop, values, v) =>
  `<select aria-label="${prop}" data-prop="${prop}">${option(values, v)}</select>`
const shade = (prop, color) =>
  `<input type="color" data-prop="${prop}" title="选择颜色" value="${esc(color)}">`
const toggle = (prop, ico, name, tip, val) =>
  btn('toggle-' + prop, ico, name, tip, val ? 'small on' : 'small alt')
function textSourceHint(c) {
  const hint=$('#sourceTextHint')
  if (!hint || !c) return
  const changed=c.text!==c.original
  hint.querySelector('small').textContent=c.usesOriginal?'保留原片':'已重绘'
  const restore=hint.querySelector('button')
  restore.hidden=!changed
  restore.title=changed?'恢复原文字，保留当前样式 · '+c.original:''
  restore.onclick=()=>{
    if (restore.isConnected && c.id === sel) typeStart(null,{text:c.original,range:[0,c.original.length]})
  }
}


function inspector() {
  observeScope()
  syncScopeCommands()
  if(tapActive())return tapInspect()
  const c = current(),
    el = $('#controls'),
    y = el.scrollTop
  const reason = readOnlyReason(c)
  announceTarget(c,reason)
  el.classList.toggle('titleInspector',c?.kind==='text' && !reason && !isWindow(c))
  if (reason && !mxActive(c)) return scopePanel(c,reason)
  $('#info').innerHTML =
    icon(isWindow(c) ? 'batch' : screenArtwork(c) ? 'film' : c ? kindIcon(c.kind) : 'grid') +
    `<strong>${isWindow(c) ? slotKind[c.slot.role] : screenArtwork(c) ? '屏幕贴合' : c?.inside?'复合':c?.kind==='text'?'标题':c ? kinds[c.kind] : '工程'}</strong>` +
    space +
    (mxEligible(c)?btn('mxOpen','audio','',mxActive(c)?'返回片段属性':'混音与声音同步','mxEnter '+(mxActive(c)?'on':'alt')):'')+
    (gradeTargets.includes(c?.kind)&&!(c.kind==='adjustment'&&!target()) ? btn('grOpen','adjustment','',gradeActive(c)?'返回片段属性  C':'精细调色与色彩管理  C','grEnter '+(gradeActive(c)?'on':'alt')):'')+
    (c
      ? btn(
          'hide',
          c.kind === 'audio' ? (c.muted ? 'mute' : 'volume') : c.hidden ? 'hide' : 'eye',
          '',
          '显示 / 隐藏',
        ) + (isType(c)?btn('protectLayer',c.manualOnly?'locked':'unlock','',
          c.manualOnly?'解除自动修改保护 · 仍允许手工编辑':'保护所选图层，阻止自动修改 · 仍允许手工编辑',c.manualOnly?'on':'')+
          btn('layerOptions','more','','更多图层操作'):btn('delete', 'trash', '', '删除图层'))
      : '')
  if(cueActive(c)){cuePanel(c,el);el.scrollTop=y;return}
  if(mxActive(c)){el.innerHTML=mxPanel(c);mxBind(c,el);el.scrollTop=y;return}
  if(gradeActive(c)){
    el.innerHTML=gradePanel(c)
    grBind(c,el)
    el.scrollTop=y
    return
  }
  if (!c && !p.clips.length) {
    el.innerHTML=section('<div class="between"><h3 class="cut">'+esc(p.name)+'</h3>'+btn('rename','edit','','工程名称与画幅')+'</div><small>'+p.width+' × '+p.height+' · '+rateLabel()+' FPS</small>')+
      section('<h3>离线即可编辑</h3><span class="hint">导入视频后，双击画面里的文字即可直接改字，或按 <kbd>I</kbd> 点选图形与主体。</span>'+
        btn('import','plus','导入并开始编辑','导入媒体并添加到时间线  Ctrl+I','primary wide'))
    return
  }
  if (!c) {
    el.innerHTML =
      section(
        `<h3>${esc(p.name)}</h3><small>${p.width} × ${p.height} · ${rateLabel()} FPS · ${tc(dur())}</small><span class="hint">${p.assets.length} 份素材 · ${p.clips.length} 个片段</span>`,
      ) +
      section(
        `<h3>选择画面上的对象</h3><small>单击时间线片段，或在画面上双击文字、按 <kbd>I</kbd> 点选元素开始编辑。</small>` +
          btn('pick', 'pick', '点选画面元素', '点选文字、图形或主体  I', 'alt wide') +
          btn('patch', 'patch', '框选画面文字', '画面改字  R', 'alt wide'),
      ) +
      section(btn('import','plus','导入并开始编辑','导入到时间线  Ctrl+I','on wide')+
        (p.assets.length?btn('reuse','batch','复用编辑步骤','使用保存的编辑','alt wide'):''))
    return
  }
  const a = asset(c.asset),
    txt = isType(c),
    screen = screenArtwork(c),
    sound = mxCan(c),
    patch = c.kind === 'patch'
  let html = ''
  if (isWindow(c)) html += slotCard(c)
  else if (txt) {
    if (patch&&!c.cue?.capture&&!c.plane) html += section(wordTabs(c))
    const fonts = [
      ...new Set([
        c.font,
        'Cinzel',
        'Microsoft YaHei UI',
        'Microsoft YaHei',
        'Noto Serif SC',
        'Noto Sans SC',
        'SimSun',
        'SimHei',
        'KaiTi',
        'FangSong',
        'DengXian',
        'Segoe UI',
        'Arial',
        'Calibri',
        'Georgia',
        'Times New Roman',
        'Bahnschrift',
        'Consolas',
        'Yu Gothic',
        'Malgun Gothic',
        'Nirmala UI',
      ]),
    ]
    if (screen) {
      const item = asset(screen.asset)
      html += section(
        '<div class="between"><h3>屏幕视频</h3><small>仅画面</small></div>' +
        '<div class="cut">' + esc(item.name) + '</div>' +
        '<small>' + esc(screen.link || '本处独立') + ' · ' +
        (screen.fit === 'cover' ? '铺满裁切' : '完整显示') +
        ' · ' + ({loop:'循环播放', hold:'停在末帧', hide:'到尾隐藏'})[screen.end] + '</small>',
      )
    } else if (c.plane?.decal)
      html += section(
        '<h3>平面贴图</h3><small>' +
          esc(asset(c.plane.decal)?.name || '图片') +
          '</small>' +
          btn('planeKey', 'image', '更换内容', '选择素材库中的图片或文字', 'small alt'),
      )
    else if (patch && mode === 'region') html += wordRepairControls(c)
    else
      html +=
        section(
          `<div class="between"><h3>${ldPreview()?'原文 · 译文在左侧修改':'文字内容'}</h3>` +
          (patch && c.usesOriginal!=null && !ldPreview() ?
            '<span id="sourceTextHint" class="row"><small></small><button class="small alt">恢复原文</button></span>' :
            `<small>${patch ? '留空可擦除' : '自动适应宽度'}</small>`) +
          `</div><textarea rows="2" id="content" data-prop="text" spellcheck="false" aria-label="文字内容">${esc(c.text)}</textarea>` +
            (patch && !c.cue?.capture ? btn('resultReview','compare','检查合成','逐帧核对原片、去字底图与合成结果','alt wide') : '')+
            (c.plane && !c.plane.decal
              ? row(
                  btn('planeLook', 'eye', '对比原片与遮挡', '查看合成、擦除与前景遮挡', 'small alt', !active(c)) +
                    btn('planeKey', 'edit', '调整四角', '校正当前帧平面四角', 'small alt', !active(c)),
                )
              : ''),
        ) +
        (c.kind==='text'?titleStyle(c,fonts):section(
          `<h3>字体与样式</h3>` +
            row(
              `<input aria-label="字体" list="fonts" data-prop="font" value="${esc(c.font)}"><datalist id="fonts">${option(fonts, c.font)}</datalist><div style="width:35%;flex-shrink:0">${field('size', '字号', c.size, 1, 4096)}</div>`,
            ) +
            row(
              `<div style="width:38px">${shade('color', c.color)}</div>` +
                toggle('bold', 'bold', '', '加粗', c.bold) +
                space +
                `<div class="align">${['left', 'center', 'right'].map((n, i) => btn('align-' + n, n, '', ['左对齐', '居中', '右对齐'][i], c.align === n ? 'on' : '')).join('')}</div>`,
            ) +
            row(
              toggle('shadow', '', '阴影', '阴影', c.shadow) +
                toggle('backdrop', '', '衬底', '文字衬底', c.backdrop) +
                field('outline', '描边', c.outline, 0, 32),
            ),
        ))
    if (c.plane) {
      const pm = motionIndex(c)
      const planeAlert = pm.warnings.length
        ? `检测到 ${pm.warnings.length} 段平面跟踪缺口或不稳定帧，建议定位校对`
        : ''
      const planeAuto = !!screen || !!c.plane.decal || pm.anchors.length > 1 || !!c.plane.report?.mesh?.enabled
      html += foldSection(c, '运动与跟踪', planeControls(c), { open: planeAuto, alert: planeAlert })
    }
    if (c.kind!=='text' && mode !== 'region' && !c.plane?.decal && !screen) {
      const styleAlert =
        c.finish?.samples && c.finish.similarity < 0.68
          ? `当前字形匹配度较低（${Math.round(c.finish.similarity * 100)}%），建议微调字体、字重或阴影`
          : ''
      html += foldSection(c, '字形与光影', typographyControls(c), { alert: styleAlert })
    }
    if (patch && !c.plane && !c.cue?.capture) {
      const tm = c.typeTrack ? motionIndex(c) : null
      const trackAlert = tm?.warnings.length
        ? `跟踪发现 ${tm.warnings.length} 处未匹配或需复核帧段，建议添加参考帧`
        : ''
      html += foldSection(c, '运动与跟踪', wordTrackControls(c), { alert: trackAlert })
    }
    if (patch && mode !== 'region' && !c.plane) {
      const repairAlert =
        c.repair === 'detail' && clip(c.parent)?.kind === 'video' && c.cleanFrame == null && c.typeTrack
          ? '当前未指定背景参考帧，复杂动态背景可能需要补背景参考'
          : ''
      html += foldSection(c, '背景修复', wordRepairControls(c), { alert: repairAlert })
    }
  } else if(c.inside) html+=reelPanel(c)
  else {
    if(c.kind!=='cutout'||state.missing.includes(a.id))html += section(
      `<div class="cut" title="${esc(a.path)}">${esc(a.name)}</div><small>${a.w ? a.w + ' × ' + a.h + ' · ' : ''}${a.rate && a.kind === 'video' ? round(a.rate) + ' FPS · ' : ''}${a.seconds ? seconds(a.seconds) : '静态图像'}</small>` +
        (state.missing.includes(a.id) ? btn('locate', 'file', '重新定位素材', '素材缺失', 'alt wide') : ''),
    )
    if (c.kind === 'cutout') html+=section(liftControls(c))
    if (c.kind === 'cutout' && c.mask === 'subject' && a.kind === 'video') {
      html +=
        (c.rig?foldSection(c,'主体跟踪与精修',section(motionControls(c))):section(motionControls(c))) +
        foldSection(c,'透明图层导出',section(
          pair(
            btn(
              'layer',
              'camera',
              '透明单帧',
              '保存抠像区域 PNG',
              'small alt',
              !active(c) || (c.rig && !motionIndex(c).hits.has(tmFrame(c,T))),
            ) + btn('sequence', 'export', '透明序列', '导出整层为全画幅透明 PNG 序列', 'small alt'),
          ),
        ))
    } else if (c.kind === 'cutout')
      html += section(
        `<h3>区域蒙版</h3>` +
          choice(
            'mask',
            [
              ...(c.matte ? [['subject', '主体轮廓']] : []),
              ['rect', '矩形'],
              ['ellipse', '椭圆'],
              ['chroma', '色度抠像'],
            ],
            c.mask,
          ) +
          (c.mask === 'chroma'
            ? row(
                `<div style="width:43px">${shade('keyColor', c.keyColor)}</div>` +
                  field('tolerance', '色差范围', c.tolerance, 0, 442),
              )
            : '') +
          (a.kind === 'video'
            ? row(
                btn('track', 'track', '双向跟踪', '固定轮廓沿平移方向传播', 'small alt') +
                  btn('maskPin', 'key', '校正帧', '校正原片上的取样位置', 'small pill') +
                  (c.motion.length ? btn('untrack', 'refresh', '', '清除轨迹与校正点', 'small') : ''),
              ) +
              '<small>固定轮廓 · ' +
              (c.motion.length ? '匹配 ' + c.motion.length + ' 帧' : '未跟踪') +
              ' · 校正 ' +
              c.pins.length +
              ' 处</small>' +
              (c.pins.some(([f]) => f === tmFrame(c,T))
                ? btn('unpin', '', '移除此帧校正', '移除锚点，重新跟踪后更新轨迹', 'small alt')
                : '')
            : '') +
          (c.mask === 'subject'
            ? btn('paintSubject', 'edit', '精修主体轮廓', '用画笔调整本图层的固定蒙版', 'small on wide')
            : '') +
          btn('layer', 'export', '导出透明 PNG', '仅导出当前帧的抠像区域', 'small alt wide') +
          (a.kind === 'video'
            ? btn('sequence', 'export', '透明序列', '导出整层为全画幅透明 PNG 序列', 'small alt wide')
            : ''),
      )
  }
  if (c.shield?.supported && clip(c.parent)?.kind==='video' && mode!=='region') {
    const count=c.shield.strokes.length
    html+=section(btn('shield','edit','保护前景'+(count?' · '+count+' 笔':''),'让经过的物体保持在新图形或文字前','small wide '+(count?'on':'alt'))+
      (c.shield.stale?'<small class="warn">部分前景保护已暂停，请重新核对</small>':''))
  }
  const times = Object.entries(c.keys).filter(([k])=>!k.startsWith('grade.')).map(([,v])=>v)
    .flat()
    .flatMap((x) => tmTimes(c,x[0]))
  if (c.kind !== 'audio' && !(patch && mode === 'region')) {
    const transformBody = section(
      row(
        `<h3>${screen ? '整层' : c.plane ? '图案变换' : isWindow(c) ? '素材变换' : patch ? '文字变换' : txt ? '变换关键帧' : '位置与大小'}</h3>` +
          space +
          btn('prevKey', 'back', '', '上一关键帧', 'small', !times.some((k) => k < T)) +
          btn('key', 'key', '', '关键帧  K', times.includes(T) ? 'on' : '') +
          btn('nextKey', 'forward', '', '下一关键帧', 'small', !times.some((k) => k > T)) +
          btn('reset', 'refresh', '', '还原变换', 'small'),
      ) +
        (screen ? '' : pair(
          field('x', patch ? '偏移 X' : 'X', keyAt(c, 'x')) +
            field('y', patch ? '偏移 Y' : 'Y', keyAt(c, 'y')),
        ) +
        pair(
          field('scale', '缩放 %', keyAt(c, 'scale') * 100, 1, 3000) +
            field('angle', '旋转 °', keyAt(c, 'angle'), -3600, 3600),
        )) +
        row(
          field('opacity', '不透明度 %', keyAt(c, 'opacity') * 100, 0, 100) +
            (txt && !screen && !c.plane?.decal ? field('width', '宽度', c.width, 1, 32768) : ''),
        ) +
        (times.length ? btn('unkey', '', '清除关键帧', '固定为当前值', 'small pill') : ''),
    )
    html += c.kind==='text'&&!isWindow(c) ? titleTransform(c,times)+titleAppearance(c) : txt
      ? foldSection(c, '位置与大小', transformBody, { open: !patch })
      : transformBody
    if (!txt && !isWindow(c))
      html += foldSection(
        c,
        '基础调色',
        section(
          row('<h3>调色</h3>'+space+btn('grOpen','adjustment','精细调色','线性调色、局部蒙版与 3D LUT  C','small on')) +
            pair(
              field('brightness', '亮度', c.brightness * 100, -100, 100) +
                field('contrast', '对比度', c.contrast * 100, 0, 300),
            ) +
            field('saturation', '饱和度', c.saturation * 100, 0, 300),
        ),
        { open: c.brightness !== 0 || c.contrast !== 1 || c.saturation !== 1 },
      )
  }
  if (sound)
    html += section(
      row(
        '<h3>声音</h3>' +btn('mxOpen','audio','混音','音轨、总线与录音对齐','small alt')+
          space +
          btn(
            'mute',
            c.muted ? 'mute' : 'volume',
            c.muted ? '已静音' : '静音',
            '片段静音',
            c.muted ? 'small on' : 'small alt',
          ),
      ) +
        row(
          `<input type="range" data-prop="volume" min="0" max="250" aria-label="音量" value="${keyAt(c, 'volume') * 100}"><div style="width:45%">${field('volume', '音量 %', keyAt(c, 'volume') * 100, 0, 800)}</div>`,
        ),
    )
  const timeBody = section(
    row('<h3>时间</h3>' + space + `<small>${tc(c.len, false)} · 帧</small>`) +
      pair(field('start', '起始', c.start, 0) + field('len', '时长', c.len, 1)) +
      pair(field('fadeIn', '淡入', c.fadeIn, 0, c.len) + field('fadeOut', '淡出', c.fadeOut, 0, c.len)),
  )
  if (c.kind==='text'&&!isWindow(c)) {
    const fades=[c.fadeIn?'淡入':'',c.fadeOut?'淡出':''].filter(Boolean)
    html+=foldSection(c,'动画',timeBody,{summary:fades.join('、')||'无'})+titleBlend(c)
  } else html += foldSection(c, '时间与淡入淡出', timeBody)
  const common=html
  html=''
  if ((txt && !screen) || c.kind === 'audio'||c.inside)
    html += section(
      `<h3>模板参数</h3><input data-prop="param" aria-label="模板参数名" placeholder="填写版本表列名" value="${esc(c.param)}"><small>${c.inside?'填写字段名，在多版本中切换整组内容。':c.plane?.decal ? '填入素材名或编号，按版本更换贴图。' : txt ? '各版本通过此参数替换文字。' : '使用音频素材名切换不同配音。'}</small>`,
    )
  if(!screen&&!c.inside&&!isWindow(c)&&(c.kind!=='cutout'||c.lift))html+=section(btn('configure','batch',c.slot?'编辑模板槽位':'设为模板槽位','设置版本可替换项','alt wide'))
  html=common+(html ? foldSection(c,'高级 · 模板与版本',html) : '')
  el.innerHTML = html
  textSourceHint(c)
  selectionBar(c,el)
  bindGroups(c,el)
  if ($('#content') && c.param) {
    const linked = p.clips.filter(k => k.param === c.param && ['text','caption','patch'].includes(k.kind) && !k.plane?.decal)
    if (linked.length > 1) {
      const button = document.createElement('button')
      button.className = 'small alt wide'
      button.textContent = '同步此文案到同一字段 · ' + linked.length + ' 处'
      button.title = '字段 ' + c.param + ' · 保留各处样式和运动'
      button.onclick = async () => {
        const value = $('#content').value
        await chain
        if (sel !== c.id) return
        const changed = linked.map(a => clip(a.id)).filter(a => a && a.text !== value)
        if (!changed.length) return toast('同一字段的文案已一致')
        const revision=p.revision
        if (!(await ask('同步文案到另外 ' + changed.length + ' 处', changed.slice(0,4).map(a => tc(a.start)+' · '+a.text.slice(0,24)).join(' / ')+(changed.length>4?' …':'')+'。保留各处的时间、样式和运动。', '同步文案'))) return
        if (revision!==p.revision) return toast('工程已变化，请重新选择要同步的文字')
        await edit({op:'field',id:c.id,text:value}, {keep:true})
      }
      $('#content').after(button)
    }
  }
  if($('#replaceAsset'))$('#replaceAsset').onchange=e=>{
    const targets=$('#replaceLinked')?.checked?linkedGraphics(c):[c]
    return edit(targets.map(q=>({op:'bind',id:q.id,replacement:e.target.value})),{keep:true})
  }
  if ($('#refineEdges')) $('#refineEdges').onchange = (e) => set({ rawMotion: !e.target.checked })
  el.scrollTop = y
}
let editGroup = 0
$('#controls').addEventListener('focusin', (e) => {
  if (e.target.dataset.prop) {
    stop()
    e.target._scope = beginDirect()
    editGroup++
  }
})
// Horizontal scrubbing on numeric .field labels for smooth parameter tuning.
$('#controls').addEventListener('pointerdown', (e) => {
  if (e.button !== 0 || e.target.tagName === 'INPUT') return
  const label = e.target.closest('label.field')
  const input = label?.querySelector('input[type="number"][data-prop]')
  if (!input || input.disabled) return
  const baseVal = Number(input.value)
  if (!Number.isFinite(baseVal)) return
  const step = Number(input.step) || 1
  const min = input.min === '' ? -1e9 : Number(input.min)
  const max = input.max === '' ? 1e9 : Number(input.max)
  let moved = false, lastSent = baseVal
  e.preventDefault()
  stop()
  editGroup++
  const start = beginDirect()
  label.classList.add('scrubbing')
  drag(
    e,
    (m) => {
      const dx = m.clientX - e.clientX
      if (!moved && Math.abs(dx) < 3) return
      moved = true
      const factor = m.shiftKey ? 10 : m.altKey ? 0.1 : 1
      const next = round(clamp(baseVal + Math.round(dx / 2) * step * factor, min, max))
      if (next === lastSent) return
      lastSent = next
      input.value = next
      showDisplacement(m.clientX,m.clientY,input.getAttribute('aria-label')+'  '+next)
    },
    (m) => {
      label.classList.remove('scrubbing')
      if (m.type === 'pointercancel' || !input.isConnected || !sameDirect(start)) {
        input.value = baseVal
        return
      }
      if (moved && lastSent !== baseVal) {
        input.dispatchEvent(new Event('change', { bubbles: true }))
      } else {
        input.focus()
        input.select()
      }
    },true,
  )
})
// WebView2 IMEs may emit the final input on either side of compositionend.
function textInput(e){
  const input=e.target
  if(e.isComposing||!input.isConnected||input.dataset.prop!=='text'||input.value===input._sent)return
  const start = input._composition || beginDirect()
  input._composition = null
  if (input._scope?.generation !== start.generation || !sameDirect(start) || readOnlyReason()) return
  if (current().kind !== 'caption') {
    if (input.value === current().text) return
    return typeStart(null,{text:input.value,range:[input.selectionStart,input.selectionEnd]})
  }
  input._sent=input.value
  set({text:input.value},{soft:true,group:sel+'-'+editGroup,start})
}
$('#controls').oncompositionstart = e => { e.target._composition = beginDirect() }
$('#controls').oninput=textInput
$('#controls').oncompositionend=textInput
$('#controls').onchange = (e) => {
  const k = e.target.dataset.prop,
    c = current()
  if (!k || !c || k === 'text') return
  if (!e.target.isConnected || (e.target._scope && !sameDirect(e.target._scope))) return
  let v = e.target.value
  if (['number', 'range'].includes(e.target.type)) {
    if (!v) return inspector()
    v = clamp(+v, +e.target.min, +e.target.max)
    if (['scale', 'opacity', 'volume', 'brightness', 'contrast', 'saturation'].includes(k)) v /= 100
  }
  if (k.startsWith('fx-')) {
    const prop=k.slice(3)
    if(prop==='weight')return set({bold:false,finish:{...c.finish,weight:Math.round(v)}})
    if(prop==='italic')v=e.target.checked
    if(['stretch','shadowOpacity'].includes(prop))v/=100
    return set({finish:{...c.finish,[prop]:v}})
  }
  if (k === 'wordTilt' || k === 'wordZoom') {
    const pose = wordPose(c)
    return edit({
      op: 'region',
      id: c.id,
      t: T,
      rect: pose.rect,
      tilt: k === 'wordTilt' ? v : pose.tilt,
      zoom: k === 'wordZoom' ? v / 100 : pose.zoom,
    })
  }
  if (k === 'param' && ['name', '__proto__', 'constructor', 'prototype'].includes(v)) {
    toast('请更换参数名')
    inspector()
    return
  }
  if (k === 'start') return edit({ op: 'move', id: sel, start: Math.round(v) }, { seek: true })
  if (k === 'len') return edit({ op: 'trim', id: sel, end: c.start + Math.round(v) })
  if (c.kind === 'cutout' && (k === 'scale' || k === 'angle') && active(c))
    return set({ [k]: v, pivot: 'subject' })
  set({ [k]: v })
}
function drawAll() {
  header()
  tools()
  transport()
  library()
  inspector()
  timeline()
  layout()
  refresh()
}
window.addEventListener('resize', () => {
  if (p) {
    layout()
    timeline()
  }
})
const dlg = $('#dialog')
dlg.addEventListener('close', () => nextTile())
function closeModal(value = null) {
  if (dlg.open) {
    dlg._done?.(value)
    dlg._done = null
    dlg.close()
  }
}
function modal(title, body, buttons = [['ok', '确定', 'primary']], large = false, lock = false) {
  closeModal()
  dlg.className = large ? 'large' : ''
  dlg.innerHTML = `<div class="heading"><h2>${esc(title)}</h2>${space}${lock ? '' : '<button class="ico" data-end="" aria-label="关闭">' + icon('close') + '</button>'}</div><div id="form">${body}</div><footer>${buttons.map(([id, n, cls]) => `<button data-end="${id}" class="${cls || 'pill'}">${esc(n)}</button>`).join('')}</footer>`
  dlg.onclick = (e) => {
    const b = e.target.closest('[data-end]')
    if (b) closeModal(b.dataset.end || null)
  }
  dlg.oncancel = (e) => {
    e.preventDefault()
    if (!lock) closeModal()
  }
  dlg.showModal()
  dlg.setAttribute('aria-label',title)
  surfaceEnter(dlg,'entry')
  return new Promise((r) => (dlg._done = r))
}
const note = (s) => `<div class="note">${esc(s)}</div>`
const ask = (t, m, yes = '确认') =>
  modal(t, note(m), [
    ['', '取消'],
    ['ok', yes, 'primary'],
  ])
async function saveProject(command) {
  const epoch=state.epoch
  try {
    return await change(command)
  } catch(e) {
    if(state.epoch===epoch){
      toast('保存失败，当前编辑已保留\n'+e.message,0,p.revision)
      const button=document.createElement('button')
      button.dataset.do='saveAs'
      button.textContent='另存副本'
      button.title='另存为 · Ctrl+Shift+S'
      $('#toast').append(button)
    }
    return false
  }
}
async function before() {
  if (!await resolveTextDraft('离开工程')) return false
  stop()
  await chain
  if (!state.dirty) return true
  const res = await modal('保存当前工程？', note(`${p.name} 有尚未保存的改动。`), [
    ['', '取消'],
    ['drop', '放弃更改', 'danger'],
    ['save', '保存', 'primary'],
  ])
  if (res === 'save') return saveProject('save')
  return res === 'drop'
}
window.requestClose = async () => {
  if ($('#review').open) return $('#review').requestClose()
  if (job) {
    toast('请先取消或等待当前任务完成')
    return
  }
  if (await before()) {
    await rpc('discard')
    window.ipc.postMessage('exit')
  }
}
window.importPaths = async (paths) => {
  document.body.classList.remove('external')
  if (dlg.open || $('#review').open) return
  if (!await resolveTextDraft('导入文件')) return
  if (paths.length === 1 && /\.fwp$/i.test(paths[0])) return openReview('proposal', paths[0])
  if (paths.length === 1 && /(?:^|[\\/])movie\.mp4$/i.test(paths[0])) return openFootage(paths[0], true)
  if (paths.length === 1 && /\.fw$/i.test(paths[0])) {
    if (await before()) await change('open', { path: paths[0] }, { reset: true })
  } else await importMedia({ paths }, { seek: true })
}
// Background RPCs share the native job slot. Keep the viewer and the
// timeline usable. Never let a second operation cancel a different job.
async function importMedia(body,opt,owner) {
  stop()
  const result=await backgroundTask('导入素材',()=>rpc('import',{...body,ticketOnly:true}),false,'',owner)
  if (!result) return
  return serial(async()=>{
    const live=await rpc('state')
    // A later human edit wins. Retain the selection only on this exact import.
    if (live.epoch!==result.epoch) return
    if (live.p.revision!==result.revision) {
      accept(live,{keep:true})
      if (owner) throw Error('工程已变化，请重新选择替换位置')
      return true
    }
    accept({...live,id:result.id,notice:result.notice},opt)
    return owner ? result.id : true
  })
}
async function relinkAsset(id){
  const r=await backgroundTask('核对素材',()=>rpc('relinkInspect',{id}))
  if(!r)return
  let policy=''
  if(r.status!=='identical'){
    const legacy=r.status==='unknown'
    policy=await modal(legacy?'确认原始素材':'替换为不同素材',
      note(r.name+(r.width?' · '+r.width+' × '+r.height:'')+(r.seconds?' · '+r.seconds.toFixed(2)+' 秒':''))+
      (legacy?'<p>旧工程未保存内容指纹。尺寸和时长一致，请确认这是同一份原片。</p>':'<p>内容与原片不同。替换后会重置旧片跟踪、构图及声音同步。</p>')+
      note('关联 '+r.affected+' 层。按新素材替换将移除 '+r.retire+' 个依赖旧片的图层。可撤销。'),
      [['','取消'],['replace','按新素材替换'],...(legacy?[['confirm','是同一原片','primary']]:[])])
    if(!policy)return
  }
  return change('relink',{id,policy},{keep:true})
}
async function backgroundTask(title, fn, pause = false, readingId = '', owner = null) {
  const epoch=state?.epoch, revision=p?.revision, selected=sel, at=T, tool=mode
  let later=false
  if (job) throw Error('已有任务正在处理，请稍后继续')
  job = true
  const panel = document.createElement('div')
  panel.id = 'bgProgress'
  panel.className = 'row'
  panel.hidden = true
  const reveal = setTimeout(()=>{panel.hidden=false;surfaceEnter(panel,'inspector')},300)
  panel.innerHTML = '<span role="status"></span><progress max="1"></progress>' +
    (pause ? '<button class="small alt" title="完成当前部分并保留结果，可稍后继续">暂停并校对</button>' : '') +
    '<button class="small alt">停止</button>'
  // Processing status belongs next to the project, never over source pixels.
  $('header').insertBefore(panel,$('#project'))
  if(readingId){
    const park=document.createElement('button')
    park.className='small alt'
    park.textContent='后台'
    park.title='完成后提醒，继续编辑当前画面'
    park.onclick=()=>{later=true;park.remove()}
    panel.append(park)
  }
  const label = panel.querySelector('span')
  label.textContent = title
  let stopping = false, reading = false
  const cancel=panel.querySelectorAll('button')[pause?1:0]
  cancel.onclick = () => {
    stopping = true
    rpc('cancel').catch(fail)
    label.textContent = '正在停止…'
  }
  if (pause) panel.querySelector('button').onclick = () => {
    stopping = true
    rpc('pauseAnalysis').catch(fail)
    label.textContent = pause==='pages'?'完成当前页后暂停…':'完成当前片段后暂停…'
  }
  const timer = setInterval(async () => {
    if (reading || stopping) return
    reading = true
    try {
      const [r, name] = await rpc('status')
      if (stopping) return
      const bar=panel.querySelector('progress')
      if(r>0)bar.value=r
      else bar.removeAttribute('value')
      label.title = label.textContent = (r>0?Math.round(100*r)+'% · ':'')+(name || title)
    } finally { reading = false }
  }, 320)
  let result
  try { result=await fn() }
  finally { clearTimeout(reveal); clearInterval(timer); panel.remove(); job = false }
  if(readingId && state?.epoch===epoch && (later || sel!==selected || T!==at || mode!==tool ||
     p.revision!==revision || typeSession || playing || dragging || dlg.open ||
     document.activeElement?.matches('input,textarea,[contenteditable=true]'))){
    await offerReading(readingId,result.catalog?.ops?.length??result.count,epoch)
  }
  // A finished analysis must not dismiss another inspector's pending form.
  while (dlg.open && !owner?.isConnected && state?.epoch===epoch)
    await new Promise(resolve=>dlg.addEventListener('close',resolve,{once:true}))
  if (state?.epoch!==epoch) throw Error('已切换工程，未打开上次任务的结果')
  if(readingId && result?.catalog && result.catalog.base!==p.revision){
    const rebound=await rpc('readFill',{id:readingId,plan:{handle:result.handle},rows:[]})
    result.catalog=rebound.catalog
  }
  if (result?.p && p.revision!==revision && p.revision!==result.p.revision) {
    const live=await serial(()=>rpc('state'))
    if (live.epoch!==epoch) throw Error('已切换工程，未打开上次任务的结果')
    if (live.p.revision!==result.p.revision) {
      accept(live,{keep:true})
      throw Error('工程又有修改，已保留当前内容。请在时间线上查看任务结果')
    }
  }
  return result
}
async function busy(title, fn, cancel = true) {
  if (job) throw Error('已有任务正在处理，请稍后继续')
  job = true
  let timer
  const modalPromise = modal(
    title,
    '<div class="between"><span id="phase" role="status">准备中…</span><small id="percent"></small></div><progress id="bar" max="1"></progress>',
    cancel ? [['stop', '取消任务']] : [],
    false,
    true,
  )
  const currentBar=$('#bar')
  dlg.classList.add('taskPending')
  const reveal=setTimeout(()=>{
    if(currentBar.isConnected && dlg.open){
      dlg.classList.remove('taskPending')
      surfaceEnter(dlg,'entry')
    }
  },300)
  if (cancel) {
    modalPromise.then((a) => {
      if (a === 'stop') rpc('cancel')
    })
    timer = setInterval(async () => {
      const [r, name] = await rpc('status')
      if (!currentBar.isConnected || !dlg.open || !job) return
      if (r>0) $('#bar').value = r
      else $('#bar').removeAttribute('value')
      $('#phase').textContent = name || '准备中…'
      $('#percent').textContent = r>0 ? Math.round(r * 100) + '%' : ''
    }, 180)
  }
  try {
    return await fn()
  } finally {
    clearTimeout(reveal)
    clearInterval(timer)
    job = false
    if(currentBar.isConnected)closeModal()
  }
}
async function scan() {
  const c = target()
  if (!c) return toast('请定位到视频或图片片段')
  original = false
  mode = 'select'
  select(c.id)
  try {
    let index
    if(c.catalog)try{index=await rpc('textQuery',{id:c.id,frame:T})}catch{}
    if(!index?.ops.length)index=await readTracks(c,{id:c.id,start:T,end:T+1})
    if(!index)return
    candidates=index.ops.map(a=>({...a,text:a.original,quad:rowQuad(a,T),rect:quadBox(rowQuad(a,T))}))
    mode = candidates.length ? 'scan' : 'patch'
    if (!candidates.length) toast('没有识别到文字，请手工框选')
  } catch (e) {
    mode = 'patch'
    toast(e.message + ' · 可手工框选')
  }
  tools()
  refresh()
}
