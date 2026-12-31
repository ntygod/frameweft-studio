// Real WebView2. Scenarios that save use private projects only.
const { chromium } = require(process.env.PLAYWRIGHT_CORE || 'playwright-core')
const path = require('node:path')
const assert = require('node:assert/strict')
const [port, sample, scenario, tag, dataDir, fw] = process.argv.slice(2)
const dir = path.resolve(process.env.FRAMEWEFT_STUDIO_WORK || '.ai-work/studio-tests')

async function scopeTest({page, shots, shot, wait, click, hit}) {
  const fs = require('node:fs')
  const hash = value => require('node:crypto').createHash('sha256').update(value).digest('hex')
  const file = path.join(dataDir, 'pier', 'pier.fw')
  const source = JSON.parse(fs.readFileSync(file))
  const [first, second, third] = ['first','second','third'].map(key => source.clips.find(c => c.param === key))
  const phrase = '星河渡口'
  const fileSet = ['pier.fw','pier.mp4','sails.png']
  const media = name => path.join(path.dirname(file),name)
  const disk = () => fileSet.map(name => hash(fs.readFileSync(media(name))))
  const initialFiles = disk()
  const edits = []
  page.on('request',request=>{
    if(request.method()!=='POST' || !request.url().endsWith('/api'))return
    const body=request.postDataJSON()
    if(body.op==='edit')edits.push({base:body.base,direct:body.direct,ops:body.ops.map(x=>[x.op,x.id,x.t])})
  })
  const saveCopy = name => {
    const dest = path.join(shots,'copies',name)
    fs.mkdirSync(dest,{recursive:true})
    for(const n of fileSet)fs.copyFileSync(media(n),path.join(dest,n==='pier.fw'?name+'.fw':n),fs.constants.COPYFILE_EXCL)
    const copy=JSON.parse(fs.readFileSync(path.join(dest,name+'.fw')))
    for(const a of copy.assets)assert.ok(!path.isAbsolute(a.path) && fs.existsSync(path.join(dest,a.path)),a.path)
    for(const c of [first,second,third])assert.equal(copy.clips.find(x=>x.id===c.id).text,c.param===name?phrase:c.text)
    console.log('Independent copy',dest)
  }
  const clipNode = c => page.locator('#sheet .clip[data-id="'+c.id+'"]')
  const ruler = async t => {
    const a = await clipNode(first).boundingBox(), b = await clipNode(second).boundingBox()
    const r = await page.locator('#ruler').boundingBox()
    await page.mouse.click(a.x + (b.x-a.x)*(t-first.start)/(second.start-first.start), r.y+r.height/2, {delay:35})
    await page.waitForFunction(f => T===f && +$('#canvas').dataset.frame===f && letterHitKey===p.revision+':'+f, t)
  }
  const states = {}
  const record = async (key, screenshot = true) => {
    await page.evaluate(() => chain)
    const info = await page.evaluate(() => {
      const input=$('#content')
      return {
        viewport:[innerWidth,innerHeight], dpr:devicePixelRatio, scale:visualViewport.scale, zoom,
        frame:T, displayed:+$('#canvas').dataset.frame, sel, chosen:$$('#sheet .clip.chosen').map(n=>n.dataset.id),
        epoch:state.epoch, turn:state.editTurn, revision:p.revision, dirty:state.dirty, undo:state.canUndo, redo:state.canRedo,
        reason:$('#scopePanel')?.dataset.reason, chosenIds:[...timePicked], mode, original,
        selectedActive:!!current() && active(current()), composing:!!typeSession, focus:document.activeElement.id,
        box:input?{text:input.value,disabled:input.disabled,readOnly:input.readOnly,visible:!!input.getClientRects().length}:null,
        clips:p.clips.filter(c=>c.text).map(c=>({id:c.id,key:c.param,start:c.start,len:c.len,text:c.text,active:active(c)})),
        letterBoxes:letterHitKey===p.revision+':'+T?Object.keys(letterBoxes).filter(id=>clip(id)):null,
        toast:$('#toast').hidden?null:$('#toast').innerText, panel:$('#controls').innerText,
        project:JSON.stringify(p)
      }
    })
    info.project=hash(info.project)
    info.disk=disk()
    info.edits=edits.slice()
    states[key]=info
    fs.writeFileSync(path.join(shots,tag+'-'+scenario+'.json'),JSON.stringify(states,null,2))
    if(screenshot)await shot(key)
    return info
  }
  const protectedState = (before,after) => {
    for(const key of ['project','disk','revision','dirty','undo','redo','epoch','turn','sel','chosen','edits'])
      assert.deepEqual(after[key],before[key],key+' changed')
    assert.deepEqual(after.clips.map(c=>[c.id,c.text]),before.clips.map(c=>[c.id,c.text]))
  }
  const word = async (id,text) => {
    await page.locator('#content').click()
    await page.keyboard.press('Control+a')
    await page.keyboard.insertText(text)
    if(await page.locator('#tyCopy').isVisible())await page.keyboard.press('Control+Enter')
    await page.waitForFunction(([id,text])=>clip(id)?.text===text && state.dirty,[id,text])
    await page.evaluate(()=>chain)
    await wait(()=>letterHitKey===p.revision+':'+T)
  }
  const focus = async id => {
    const info = await page.evaluate(() => {
      const el=document.activeElement, r=el.getBoundingClientRect(), s=getComputedStyle(el)
      const center=document.elementFromPoint(r.x+r.width/2,r.y+r.height/2)
      return [el.id,el.matches(':focus-visible'),parseFloat(s.outlineWidth),el.contains(center)]
    })
    assert.deepEqual(info,[id,true,2,true])
  }
  const shortcuts = async () => {
    await page.locator('#timeline').focus()
    for(const key of ['Delete','Shift+Delete','Control+d','Control+b','k','Backspace','Control+v'])await page.keyboard.press(key)
    assert.equal(await page.locator('dialog[open]').count(),0)
    for(const key of ['key','split','copy','delete'])assert.ok(await page.locator('#edits [data-do='+key+']').isDisabled())
  }
  const negative = async (key,before) => {
    await shortcuts()
    const b=await clipNode(second).boundingBox()
    await page.mouse.click(b.x+b.width*.4,b.y+b.height/2,{button:'right'})
    assert.ok(await page.locator('#menu [data-do=delete]').isDisabled())
    assert.ok(await page.locator('#menu [data-do=hide]').isEnabled())
    assert.ok(await page.locator('#menu [data-do=front]').isEnabled())
    await page.keyboard.press('Escape')
    // Exercise dispatch and serialization underneath disabled controls, too.
    await page.evaluate(async () => {
      for(const name of ['editHere','toggle-bold','align-right','reset','key','delete'])await action(name)
      await set({text:'星河渡口'})
      await set({size:81})
      await set({text:current().original})
      await set({dx:12,dy:-3})
      await chain
    })
    const after=await record(key)
    protectedState(before,after)
    assert.equal(after.frame,before.frame)
    assert.equal(after.composing,false)
    assert.equal(after.box,null)
  }
  if(scenario.startsWith('scopeReopen')){
    const changed=scenario.slice('scopeReopen'.length).toLowerCase()
    for(const [clip,t] of [[first,16],[second,48],[third,80]]){
      await ruler(t)
      const opened=await record('reopen-'+t)
      assert.equal(opened.clips.find(c=>c.id===clip.id).text,clip.param===changed?phrase:clip.param==='third'?'晚风港口':'晚风码头')
      assert.ok(!opened.undo && !opened.redo && !opened.dirty)
      assert.ok(opened.letterBoxes.includes(clip.id))
      assert.deepEqual(opened.disk,initialFiles)
    }
    return
  }
  if(scenario==='scopePlain'){
    await atFrame(48)
    await hit(390,230,false)
    assert.equal(await page.evaluate(()=>current().kind),'video')
    assert.equal(await page.locator('#content').count(),0)
    await record('video')
    await page.keyboard.press('t')
    await wait(()=>current()?.kind==='text' && $('#content') && letterHitKey===p.revision+':'+T)
    const plain=await record('plain')
    await atFrame(16)
    const away=await record('outside')
    assert.equal(away.reason,'outside')
    await shortcuts()
    protectedState(plain,await record('blocked'))
    await click('#scopeReturn')
    await wait(()=>T===48 && +$('#canvas').dataset.frame===48 && !!$('#content'))
    await word(plain.sel,phrase)
    assert.equal((await record('plain-typed')).clips[0].text,phrase)
    return
  }
  async function atFrame(t){
    await page.evaluate(t=>seek(t),t)
    await page.waitForFunction(t=>T===t && +$('#canvas').dataset.frame===t,t)
  }
  assert.equal(first.text, second.text)
  assert.notEqual(first.id, second.id)
  const canvas = scenario==='scopeCanvas'
  if(canvas){
    await ruler(48)
    await hit(733,339,false)
  } else {
    const b=await clipNode(second).boundingBox()
    await page.mouse.click(b.x+b.width*.36,b.y+b.height*.38,{delay:40})
  }
  await page.waitForFunction(id=>sel===id,second.id)
  await record('entry',false)
  await ruler(48)
  const inside=await record('inside')
  assert.equal(inside.box?.text,second.text)
  if(scenario==='scopeEdges'){
    for(const t of [31,32,48,63,64]){
      await ruler(t)
      const s=await record('edge-'+t)
      protectedState(inside,s)
      const on=t>=32&&t<=63
      assert.equal(!!s.box,on)
      assert.equal(s.selectedActive,on)
      assert.equal(s.letterBoxes.includes(second.id),on)
      if(!on)await negative('negative-'+t,s)
      else assert.equal(s.box.text,second.text)
    }
    await click('#scopeReturn')
    await wait(()=>T===63 && +$('#canvas').dataset.frame===63)
    await page.keyboard.press('o')
    await wait(()=>original && !$('#content'))
    await shortcuts()
    protectedState(inside,await record('original'))
    await page.keyboard.press('o')
    await wait(()=>!original && !!$('#content'))
    await ruler(32)
    await word(second.id,phrase)
    await ruler(31)
    assert.equal(await page.locator('#sourceTextHint button').count(),0)
    const changed=await record('changed-outside')
    await negative('restore-blocked',changed)
    await click('#scopeReturn')
    await wait(()=>T===32 && !!$('#sourceTextHint button:not([hidden])'))
    await click('#sourceTextHint button')
    if(await page.locator('#tyCopy').isVisible())await page.keyboard.press('Control+Enter')
    await wait(()=>current().param==='second' && current().text===current().original)
    await record('restored')
    return
  }
  if(scenario==='scopeRace'){
    for(const back of [false,true]){
      await ruler(32)
      const [x,y]=await page.evaluate(()=>{
        const r=$('#screen').getBoundingClientRect(), g=geom(current())
        return [r.x+g.x*scaleScreen(),r.y+g.y*scaleScreen()]
      })
      await page.mouse.move(x,y)
      await page.mouse.down()
      await page.mouse.move(x+14,y+8,{steps:6})
      await wait(()=>dragging && sel===current().id)
      await page.keyboard.press('ArrowLeft')
      await wait(()=>T===31 && !!$('#scopePanel'))
      if(back)await page.keyboard.press('ArrowRight')
      await page.mouse.up()
      await wait(()=>!dragging && +$('#canvas').dataset.frame===T)
      const result=await record(back?'back-before-up':'away-before-up')
      assert.equal(result.frame,back?32:31)
      protectedState(inside,result)
    }
    await ruler(48)
    // Hold dispatch only, then invalidate a queued direct edit by seeking.
    await page.evaluate(text=>{
      serial(()=>new Promise(resolve=>{window.releaseEdit=resolve}))
      set({text})
    },phrase)
    await ruler(16)
    await ruler(48)
    await page.evaluate(()=>window.releaseEdit())
    protectedState(inside,await record('late-input'))
    await page.locator('#content').focus()
    await page.keyboard.press('Control+a')
    for(const c of phrase)await page.keyboard.insertText(c)
    if(await page.locator('#tyCopy').isVisible())await page.keyboard.press('Control+Enter')
    await wait(()=>state.canUndo && !typeSession)
    await page.evaluate(()=>chain)
    const typed=await record('continuous')
    assert.equal(typed.clips.find(c=>c.id===second.id).text,phrase)
    await click('#history [data-do=undo]')
    await wait(()=>!state.canUndo && !state.dirty && state.canRedo)
    assert.equal((await record('undo')).revision,inside.revision)
    return
  }
  if(scenario==='scopeArtGap'){
    const drawn=()=>wait(()=>!!$('.artDesk') && $('#artPaper').dataset.frame==='48' &&
      !$('#artPaper').hidden && /^\d+$/.test($('.artDesk').dataset.ready||''))
    const untouched=async()=>protectedState(inside,await record('gap-cancelled'))
    const open=async()=>{
      await click('#controls [data-do=artOpen]:visible')
      await drawn()
      await page.locator('#artText').fill(phrase)
      await drawn()
      await click('#artBack')
      await wait(()=>$('.artDesk').dataset.ready==='error' && !$('#artUnavailable').hidden)
    }
    await open()
    assert.match(await page.innerText('#artUnavailable'),/跟踪缺口/)
    assert.ok(await page.evaluate(()=>$('#artFields').inert && $('#artLayers').inert))
    assert.ok(await page.isDisabled('#dialog [data-end=ok]'))
    assert.ok(await page.isDisabled('#artUndo'))
    assert.ok(await page.isDisabled('#artPen'))
    await page.locator('#artStage').focus()
    for(const key of ['Control+z','Delete','b','ArrowRight','Control+Enter'])await page.keyboard.press(key)
    assert.equal(await page.inputValue('#artText'),phrase)
    assert.equal(await page.inputValue('#artTime'),'47')
    await shot('front-gap')
    await page.keyboard.press('Escape')
    await wait(()=>!dlg.open && !!$('#content'))
    await untouched()
    await open()
    await click('#artResume')
    await drawn()
    assert.equal(await page.inputValue('#artText'),phrase)
    assert.ok(await page.isEnabled('#dialog [data-end=ok]'))
    assert.ok(await page.evaluate(()=>!$('#artFields').inert))
    await shot('front-return')
    await click('#dialog [data-end=ok]')
    await wait(()=>!dlg.open && state.dirty && T===48 && current()?.text==='星河渡口')
    const applied=await record('front-applied')
    assert.equal(applied.clips.find(c=>c.id===first.id).text,first.text)
    await page.keyboard.press('Control+z')
    await wait(()=>!job && state.canRedo && T===48 && current()?.text==='晚风码头')
    assert.equal((await record('front-undo')).revision,inside.revision)
    return
  }
  if(scenario==='scopeGap'){
    await ruler(47)
    const gap=await record('gap')
    assert.equal(gap.reason,'gap')
    assert.ok(gap.panel.includes('跟踪') && !gap.panel.includes('遮挡'))
    assert.ok(await page.locator('#scopePanel [data-do=planeKey]').isEnabled())
    await negative('gap-refused',gap)
    await click('#scopeReturn')
    await wait(()=>T===48 && !!$('#content'))
    protectedState(inside,await record('returned'))
    return
  }
  if(scenario==='scopeHidden'){
    await click('#info [data-do=hide]')
    await wait(()=>current().hidden && $('#scopePanel')?.dataset.reason==='hidden')
    const hidden=await record('hidden')
    await negative('hidden-refused',hidden)
    await click('#scopePanel [data-do=hide]')
    await wait(()=>!current().hidden && !!$('#content'))
    await page.locator('#controls [data-prop=opacity][type=number]').evaluate(el=>{
      el.value='0'; el.dispatchEvent(new Event('change',{bubbles:true}))
    })
    await wait(()=>$('#scopePanel')?.dataset.reason==='transparent')
    const clear=await record('transparent')
    await negative('transparent-refused',clear)
    await page.locator('#scopePanel [data-prop=opacity]').fill('100')
    await page.keyboard.press('Enter')
    await wait(()=>!!$('#content'))
    await clipNode(first).click({modifiers:['Control']})
    await wait(()=>timePicked.size===2)
    const multi=await record('explicit-multi')
    await page.keyboard.press('Delete')
    protectedState(multi,await record('multi-refused'))
    await click('#scopeCurrent')
    await wait(()=>!!$('#content') && timePicked.size===1 && current().param==='second')
    await record('single-again')
    return
  }
  if(scenario==='scopeChoices'){
    await ruler(16)
    const outside=await record('before')
    await click('#scopeCurrent')
    await wait(()=>$$('.scopeChoice').length===2)
    await page.keyboard.press('ArrowDown')
    assert.ok(await page.evaluate(()=>document.activeElement===$$('.scopeChoice')[1]))
    await page.keyboard.press('Home')
    assert.ok(await page.evaluate(()=>document.activeElement===$$('.scopeChoice')[0]))
    protectedState(outside,await record('candidates'))
    await page.keyboard.press('Escape')
    await wait(()=>!!$('#scopeCurrent'))
    protectedState(outside,await record('cancel'))
    await click('#scopeCurrent')
    await click('.scopeChoice[data-id="'+first.id+'"]')
    await wait(()=>T===16 && current().param==='first' && !!$('#content'))
    await word(first.id,phrase)
    const picked=await record('picked')
    assert.deepEqual(picked.clips.filter(c=>c.text===phrase).map(c=>c.id),[first.id])
    return
  }
  await ruler(16)
  const before=await record('before')
  if(scenario==='scopeHover'){
    const cursor=await page.evaluate(id=>{
      const g=geom(clip(id)),r=$('#screen').getBoundingClientRect(),k=scaleScreen()
      const center=g.q.reduce(([x,y],[a,b])=>[x+a/4,y+b/4],[0,0])
      return [r.x+k*center[0],r.y+k*center[1]]
    },first.id)
    await page.mouse.move(...cursor)
    await wait(()=>!$('#scopePick').hidden && !$('#wordHover').hidden)
    protectedState(before,await record('hover'))
    await click('#scopePick')
    await wait(()=>current()?.param==='first' && $('#scopePick').hidden)
    const result=await record('picked')
    assert.equal(result.project,before.project)
    assert.equal(result.frame,16)
    assert.deepEqual(result.disk,initialFiles)
    return
  }
  assert.equal(before.sel,second.id)
  assert.equal(before.selectedActive,false)
  assert.deepEqual(before.chosen,[second.id])
  assert.ok(before.letterBoxes.includes(first.id) && !before.letterBoxes.includes(second.id))
  const input=page.locator('#content')
  if(await input.isVisible() && await input.isEditable()){
    await input.click()
    await page.keyboard.press('Control+a')
  }
  await page.keyboard.insertText(phrase)
  const after=await record('after')
  if(after.revision!==before.revision){
    await ruler(48)
    await record('wrong-target')
    await click('#history [data-do=undo]')
    await wait(()=>!job && !state.canUndo)
    const restored=await record('undone',false)
    assert.equal(restored.revision,before.revision)
  }
  assert.equal(after.project,before.project,'Typing outside the selected span mutated the project')
  protectedState(inside,after)
  assert.equal(after.box,null)
  assert.equal(after.reason,'outside')
  assert.equal(after.dirty,false)
  assert.deepEqual(after.disk,initialFiles)
  await wait(()=>!!$('#scopePanel .scopeThumb canvas'))
  assert.ok(before.panel.includes('32–63') && before.panel.includes(second.text))
  const visible = await page.evaluate(()=>['#scopeReturn','#scopeCurrent'].map(s=>{
    const el=$(s),r=el.getBoundingClientRect(),control=$('#controls').getBoundingClientRect()
    return r.top>=control.top && r.bottom<=control.bottom && el.contains(document.elementFromPoint(r.x+r.width/2,r.y+r.height/2))
  }))
  assert.deepEqual(visible,[true,true])
  await negative('refused',before)
  if(!canvas)saveCopy('unchanged')
  await page.locator('#timeline').focus()
  await page.keyboard.press('Tab')
  await focus('scopeReturn')
  if(canvas){
    await page.keyboard.press('Tab')
    await focus('scopeCurrent')
  }
  await shot('focus')
  await page.keyboard.press('Enter')
  const target=canvas?first:second, frame=canvas?16:48
  await page.waitForFunction(([id,f])=>sel===id && T===f && +$('#canvas').dataset.frame===f && !!$('#content'),[target.id,frame])
  const located=await record('located')
  assert.equal(located.project,inside.project)
  assert.equal(located.box.text,target.text)
  assert.deepEqual(located.chosen,[target.id])
  assert.equal(located.dirty,false)
  await word(target.id,phrase)
  const changed=await record('edited')
  assert.equal(changed.undo,true)
  assert.equal(changed.redo,false)
  assert.deepEqual(changed.disk,initialFiles)
  assert.equal(changed.edits.length,1)
  assert.deepEqual(changed.edits[0].direct,{id:target.id,t:frame,epoch:inside.epoch,turn:inside.turn??0})
  assert.equal(changed.edits[0].base,inside.revision)
  for(const c of [first,second,third])assert.equal(changed.clips.find(q=>q.id===c.id).text,c===target?phrase:c.text)
  await page.keyboard.press('Escape')
  await page.keyboard.press('Control+z')
  await wait(()=>state.canRedo && !state.canUndo && !state.dirty)
  const reverted=await record('undo',false)
  assert.equal(reverted.revision,inside.revision)
  assert.deepEqual(reverted.disk,initialFiles)
  await page.keyboard.press('Control+y')
  await wait(()=>!state.canRedo && state.canUndo && state.dirty)
  assert.equal(await page.evaluate(()=>p.revision),changed.revision)
  await page.keyboard.press('Control+s')
  if(scenario==='scopeReadOnly'){
    await wait(()=>!!$('#toast [data-do=saveAs]') && !job)
    const failed=await record('readonly')
    assert.equal(failed.revision,changed.revision)
    assert.deepEqual(failed.disk,initialFiles)
    assert.ok(failed.dirty && failed.undo && !failed.redo)
    await click('#toast [data-do=saveAs]')
    await wait(()=>!job && !state.dirty && state.path?.endsWith('another.fw'))
    const alt=JSON.parse(fs.readFileSync(media('another.fw')))
    assert.equal(alt.clips.find(c=>c.id===second.id).text,phrase)
    assert.equal(alt.clips.find(c=>c.id===first.id).text,first.text)
    assert.deepEqual(disk(),initialFiles)
    await record('another')
    return
  }
  await wait(()=>!job && !state.dirty && state.canUndo)
  const saved=await record('saved')
  assert.notEqual(saved.disk[0],initialFiles[0])
  assert.deepEqual(saved.disk.slice(1),initialFiles.slice(1))
  assert.equal(saved.sel,target.id)
  saveCopy(target.param)
}
async function glyphTest({page,wait,at,hit,shot,click,shots}) {
  const fs=require('node:fs'), price=scenario==='glyphPrice', year=scenario==='glyphYear'
  const file=price||year?path.join(dataDir,'footage','edit.fw'):path.join(dataDir,'pier','pier.fw')
  const doc=JSON.parse(fs.readFileSync(file))
  const id=doc.clips.find(c=>year?c.kind==='patch':c.param===(price?'price':'second')).id
  const seen=[], commits=[]
  const record=async key=>{
    const info=await page.evaluate(()=>({
      frame:T,id:sel,text:current().text,revision:p.revision,dirty:state.dirty,
      candidate:$('#tyCopy')?.value, restore:$('[data-flow=restore]')?.value,
      cells:$$('#tyImpact button').map(b=>[b.textContent,b.className]), drawn:$$('.tyOutline').length,
      alert:$('#tyAlert')?.innerText,actualFonts:$('#tyFonts')?.innerText,numerals:$('#tySamples')?.innerText,
    }))
    seen.push({key,...info})
    fs.writeFileSync(path.join(shots,'glyphs.json'),JSON.stringify({seen,commits},null,2))
    await shot(key)
    return info
  }
  page.on('request',r=>{
    if(r.method()==='POST' && r.url().endsWith('/api')){
      const body=r.postDataJSON()
      if(body.op==='edit')commits.push(body)
    }
  })
  const ready=()=>wait(()=>$('#tyStatus')?.innerText.includes('未应用') && !rendering && !pending)
  const enter=async()=>{
    await click('#sheet .clip[data-id="'+id+'"]')
    await at(price?6:year?71:48)
    await wait(()=>letterHitKey===p.revision+':'+T && !rendering)
    await hit(...(price?[320,128]:year?[965,895]:[733,339]))
    await wait(()=>!!typeSession && !!$('#tyMeasure').textContent && !!$('#tyImpact button'))
    assert.equal(await page.evaluate(()=>sel),id)
  }
  const save=async name=>{
    await page.keyboard.press('Control+s')
    await wait(()=>!state.dirty && !job)
    const folder=path.join(shots,name)
    fs.mkdirSync(folder)
    fs.copyFileSync(file,path.join(folder,name+'.fw'))
    for(const a of doc.assets)fs.copyFileSync(path.join(path.dirname(file),a.path),path.join(folder,path.basename(a.path)))
    const accepted=JSON.parse(fs.readFileSync(file))
    for(const c of doc.clips.filter(c=>c.id!==id))assert.equal(accepted.clips.find(v=>v.id===c.id).text,c.text)
    await record('saved-'+name)
  }
  const replace=async(index,char,word,name,count,mode='glyph')=>{
    const before=await page.evaluate(()=>p.revision), n=commits.length
    await enter()
    if(await page.inputValue('[data-flow=restore]')!==mode){
      await page.selectOption('[data-flow=restore]',mode)
      await ready()
    }
    await click('#tyImpact button[data-start="'+index+'"]')
    await page.keyboard.insertText(char)
    await ready()
    const proposed=await record(name)
    assert.equal(proposed.revision,before)
    assert.equal(commits.length,n)
    assert.equal(proposed.candidate,word)
    assert.equal(proposed.restore,mode)
    assert.equal(proposed.drawn,count)
    if(name==='1997')assert.match(proposed.numerals,/采用原文/)
    if(name==='1987')assert.match(proposed.numerals,/字体拟合/)
    if(name==='adjacent'){
      assert.equal(proposed.cells[0][1],'prior')
      for(const view of ['source','prior','draft']){
        await click('#tyCompare [data-view='+view+']')
        await wait(()=>!rendering && !pending)
        assert.equal(await page.isDisabled('#tySave'),view!=='draft')
        await shot('comparison-'+view)
      }
    }
    await click('#tySave')
    await wait(()=>!typeSession && state.dirty && !rendering)
    assert.equal(commits.length,n+1)
    assert.equal(await page.evaluate(()=>current().text),word)
    assert.equal(commits.at(-1).expected.typeset.restore,mode)
    await save(name)
  }
  if(year){
    await replace(14,'9','Los Angeles 1997','1997',1)
    await replace(14,'8','Los Angeles 1987','1987',1)
    return
  }else if(price){
    await replace(2,'9','¥299/件','299',1)
    await replace(2,'7','¥279/件','279',1)
  }else{
    await replace(0,'星','星风码头','first',1)
    await replace(1,'河','星河码头','adjacent',2)
    await page.keyboard.press('Control+z')
    await wait(()=>current()?.text==='星风码头' && state.canRedo)
    await replace(2,'渡','星风渡头','apart',2)
    await page.keyboard.press('Control+z')
    await wait(()=>current()?.text==='星风码头' && state.canRedo)
    await replace(1,'河','星河码头','reflow',4,'line')
  }
  await enter()
  const n=commits.length
  if(await page.inputValue('[data-flow=restore]')!=='glyph'){
    await page.selectOption('[data-flow=restore]','glyph')
    await ready()
  }
  const changed=await page.inputValue('#tyCopy')+'多'
  await page.locator('#tyCopy').fill(changed)
  await wait(()=>$('#tyStatus').textContent==='预览失败')
  await click('#tySave')
  await wait(()=>!typeSession.busy && $('#tyStatus').textContent==='预览失败')
  assert.equal((await record('refused')).candidate,changed)
  await page.selectOption('[data-flow=restore]','line')
  await ready()
  assert.equal((await record('unlocked')).candidate,changed)
  await page.keyboard.press('Escape')
  assert.equal(commits.length,n)
}
// A manual-input experiment. Only the raw movie goes to the editor.
// The runner uses one known anchor to place four independent pointer clicks.
async function boatTest({page,wait,at,shot,click,shots,checkCanvas}){
  const fs=require('node:fs'), dir=path.join(dataDir,'footage')
  const trial=scenario==='boatTrial',raw=scenario==='boatRaw'||trial
  const evidence={initial:await page.evaluate(()=>({clips:p.clips.map(c=>c.kind),
    path:state.path,revision:p.revision,undo:state.canUndo,dirty:state.dirty})),events:[],steps:[]}
  page.on('request',r=>{
    if(r.method()!=='POST'||!r.url().endsWith('/api'))return
    const {op,items,selection,t,ops,quad,operation,solve,session}=r.postDataJSON()
    if(['pick','typeset','textSpan','readLine','appearanceCheck','appearanceArt','appearanceCommit','edit','save','planar'].includes(op))
      evidence.events.push({op,items,selection,t,ops,quad,operation,solve,session})
  })
  const capture=async label=>{
    evidence.steps.push({label,...await page.evaluate(()=>({
      id:sel,frame:T,revision:p.revision,undo:state.canUndo,dirty:state.dirty,
      current:current()?.text,ref:$('#repOrigin')?.textContent,
      range:$('#scope')?.value,proof:$('#repProof')?.textContent,
      detail:$('#artPaper')?.dataset.frame,context:$('#artShot canvas')?.dataset.frame,
      view:$('#artShot canvas')?.dataset.context,font:$('#artFace')?.textContent,
      tracking:current()?.plane?.frames.length,
      paintArea:$('#artPaintArea')?.getAttribute('style'),method:$('#chartMethod')?.value,
    }))})
    fs.writeFileSync(path.join(shots,'boat.json'),JSON.stringify(evidence,null,2))
    await shot(label)
  }
  const save=async(item,name)=>{
    await page.keyboard.press('Control+s')
    await page.waitForFunction(()=>!job && !state.dirty && !!state.path,null,{timeout:45000})
    const file=path.join(dir,item+'.fw'), doc=JSON.parse(fs.readFileSync(file))
    const folder=path.join(shots,name)
    fs.mkdirSync(folder)
    fs.copyFileSync(file,path.join(folder,name+'.fw'))
    for(const a of doc.assets)fs.copyFileSync(path.resolve(dir,a.path),path.join(folder,path.basename(a.path)))
    return doc.clips.find(c=>c.plane)
  }
  if(raw){
    const example=JSON.parse(fs.readFileSync(process.env.FRAMEWEFT_UI_FOOTAGE))
    const row=example.clips.find(c=>c.plane)
    const seed=row.plane.frames.find(f=>f.key), t=seed.f+row.start
    assert.deepEqual(evidence.initial.clips,['video'])
    assert.equal(evidence.initial.path,null)
    await at(t)
    await page.keyboard.press('i')
    await wait(()=>mode==='pick')
    const point=seed.q.reduce((s,v)=>[s[0]+v[0]/4,s[1]+v[1]/4],[0,0])
    const canvasPoint=xy=>page.evaluate(([u,v])=>{
      const c=p.clips.find(c=>c.kind==='video'), g=geom(c), r=$('#screen').getBoundingClientRect()
      return [r.left+(g.x+(u-.5)*g.w)*scaleScreen(),r.top+(g.y+(v-.5)*g.h)*scaleScreen()]
    },xy)
    await page.mouse.click(...await canvasPoint(point))
    await wait(()=>tap.point && !tap.busy)
    evidence.pick=await page.evaluate(()=>({error:tap.error,hits:tap.data?.candidates.map(x=>[x.role,x.text,x.evidence])}))
    await capture('point')
    await page.keyboard.press('Escape')
    await page.keyboard.press('r')
    await wait(()=>mode==='patch')
    const [x,y,w,h]=row.rect
    await page.mouse.move(...await canvasPoint([x,y]))
    await page.mouse.down()
    await page.mouse.move(...await canvasPoint([x+w,y+h]),{steps:10})
    await page.mouse.up()
    await wait(()=>!!$('#repMark')&&!$('#repCanvas').hasAttribute('aria-busy'))
    await page.locator('#repKeep').setChecked(!trial)
    await page.locator('#srcText').fill(row.original)
    if(trial)await page.locator('#newText').fill('欢迎上船')
    else assert.ok(await page.isHidden('#newText'))
    await click('#repMark')
    await wait(()=>!$('#repCorners').hidden)
    await click('#repRedraw')
    assert.ok(await page.isDisabled('#repUse'))
    const rect=await page.locator('#repCorners').boundingBox()
    for(const [u,v] of seed.q)await page.mouse.click(rect.x+rect.width*u,rect.y+rect.height*v)
    if(trial)await click('#repMarkUndo')
    else await page.keyboard.press('Control+z')
    assert.ok(await page.isDisabled('#repUse'))
    const outline=()=>page.getAttribute('#repCorners polygon','points')
    const oldPoints=await outline(),pin=await page.locator('#repCorners button').first().boundingBox()
    await page.mouse.move(pin.x+pin.width/2,pin.y+pin.height/2)
    await page.mouse.down()
    await page.mouse.move(pin.x+pin.width/2+18,pin.y+pin.height/2+12,{steps:4})
    assert.notEqual(await outline(),oldPoints)
    await page.keyboard.press('Escape')
    await page.mouse.up()
    assert.equal(await outline(),oldPoints)
    assert.ok(await page.isEnabled('#repMarkRedo'))
    if(trial)await click('#repMarkRedo')
    else await page.keyboard.press('Control+y')
    assert.ok(await page.isEnabled('#repUse'))
    if(trial)await page.locator('#repCorners button').last().focus()
    else assert.ok(await page.evaluate(()=>document.activeElement.matches('[data-corner]')))
    await page.keyboard.press('ArrowLeft')
    await page.keyboard.press('ArrowRight')
    await capture('corners')
    await click('#repUse')
    assert.equal(await page.inputValue('#srcText'),row.original)
    assert.ok(await page.isChecked('#fitWord'))
    await page.selectOption('#scope','clip')
    await wait(()=>$('#repTape .frameStrip').dataset.ready)
    if(trial)await page.locator('#newText').focus()
    assert.ok(await page.evaluate(()=>{
      const stage=$('.repStage').getBoundingClientRect()
      return !$('#repContour').hidden && Array.from(document.querySelectorAll('#repContour i')).every(el=>{
        const r=el.getBoundingClientRect()
        return r.top>=stage.top-7 && r.bottom<=stage.bottom+7 &&
          r.left>=stage.left-7 && r.right<=stage.right+7
      })
    }))
    await capture('range')
    assert.equal(await page.evaluate(()=>p.revision),evidence.initial.revision)
    if(trial){
      await click('#repArt')
      await page.waitForFunction(()=>!!$('.artDesk')?.dataset.ready && !$('#artPaper').hidden,null,{timeout:90000})
      assert.equal(await page.inputValue('#artText'),'欢迎上船')
      await page.locator('#artText').fill('欢迎登船')
      await wait(()=>$('.artDesk')?.dataset.ready && !$('[data-end=ok]').disabled)
      await capture('front')
      await click('[data-end=ok]')
      await page.waitForFunction(()=>!job && $('#repAfter')?.disabled===false,null,{timeout:90000})
      assert.equal(await page.inputValue('#newText'),'欢迎登船')
      await checkCanvas()
      await click('#repBefore')
      await checkCanvas()
      await capture('word')
      await wait(()=>!$('[data-end=go]').disabled)
      assert.deepEqual(await page.evaluate(()=>[p.revision,p.clips.length,state.canUndo,state.dirty]),
        [evidence.initial.revision,1,evidence.initial.undo,evidence.initial.dirty])
      await click('#repCompare')
      await wait(()=>!$('#repWipe').hidden)
      const line=page.locator('#repWipe [role=slider]'),before=await line.getAttribute('aria-valuenow')
      const slider=await line.boundingBox()
      await page.mouse.move(slider.x+1,slider.y+slider.height/2)
      await page.mouse.down()
      await page.mouse.move(slider.x+84,slider.y+slider.height/2,{steps:4})
      assert.notEqual(await line.getAttribute('aria-valuenow'),before)
      await page.keyboard.press('Escape')
      await page.mouse.up()
      assert.equal(await line.getAttribute('aria-valuenow'),before)
      assert.ok(await page.isVisible('#repWipe'))
      await capture('split')
      await click('#repAfter')
      await wait(()=>!$('[data-end=go]').disabled)
      await capture('checked')
      await click('[data-end=go]')
      await wait(()=>!dlg.open && state.dirty && p.clips.length===2)
      assert.equal(evidence.events.filter(e=>e.op==='appearanceArt').length,1)
      const commit=evidence.events.filter(e=>e.op==='appearanceCommit')
      assert.equal(commit.length,1)
      assert.ok(evidence.events.find(e=>e.op==='appearanceCheck' && e.session===commit[0].session))
      assert.notEqual(evidence.events.find(e=>e.op==='appearanceArt').session,commit[0].session)
      await capture('layer')
      const layer=await save('kept','modified')
      assert.equal(layer.text,'欢迎登船')
      assert.equal(layer.original,row.original)
      assert.ok(layer.plane.frames.some(f=>f.f===seed.f && f.key))
      assert.deepEqual([layer.start,layer.len],[row.start,row.len])
      await page.keyboard.press('Control+z')
      await wait(()=>!job && !state.canUndo && state.canRedo && p.clips.length===1)
      assert.equal(await page.evaluate(()=>p.revision),evidence.initial.revision)
      await page.keyboard.press('Control+y')
      await wait(()=>!job && p.clips.some(c=>c.text==='欢迎登船'))
      return capture('restored')
    }
    await click('#repTry')
    await page.waitForFunction(()=>!job && !$('#repAfter').disabled,null,{timeout:65000})
    if(!await page.isHidden('#repProof'))await checkCanvas()
    await wait(()=>!$('[data-end=go]').disabled)
    await capture('specimen')
    await click('[data-end=go]')
    await wait(()=>!dlg.open && state.dirty && p.clips.length===2)
    await capture('layer')
    const layer=await save('kept','original')
    assert.equal(layer.text,row.original)
    assert.equal(layer.original,row.original)
    assert.ok(layer.plane.frames.some(f=>f.f===seed.f && f.key))
    assert.deepEqual([layer.start,layer.len],[row.start,row.len])
    await capture('saved')
    return
  }
  const id=await page.evaluate(()=>p.clips.find(c=>c.plane).id)
  await click('#sheet .clip[data-id="'+id+'"]')
  await at(24)
  const ready=()=>wait(()=>!!$('.artDesk')?.dataset.ready && !$('#artPaper').hidden)
  const enter=async()=>{
    await click('[data-do=artOpen]:visible')
    await ready()
    assert.equal(await page.evaluate(()=>$('#artShot canvas').dataset.frame), '24')
  }
  if(scenario==='planeLatency'){
    await enter()
    await page.locator('#artText').fill('欢迎登船')
    await wait(()=>!!$('.artDesk')?.dataset.ready && !$('footer [data-end=ok]').disabled)
    await click('footer [data-end=ok]')
    await wait(()=>!dlg.open && current().text==='欢迎登船' && !rendering && !pending)
    return layerLatency({page,wait,shot,shots},true)
  }
  if(scenario==='boatLayout'){
    const file=path.join(dir,'edit.fw'),initial=fs.readFileSync(file)
    const before=JSON.parse(initial).clips.find(c=>c.id===id)
    assert.equal(before.plane.artwork.length,2)
    const fill=async(selector,value)=>{
      await page.locator(selector).fill(value)
      await ready()
    }
    const stage=()=>page.locator('#artStage').focus()
    await enter()
    await wait(()=>$('#artTape .frameStrip').dataset.ready)
    assert.equal(await page.getAttribute('#artPaper','data-surface'),'layers')
    await click('[data-hold="-1"]')
    assert.ok(await page.evaluate(()=>$('#artFields').inert))
    assert.ok(await page.isDisabled('#artFit'))
    await stage()
    await page.keyboard.press('ArrowRight')
    assert.ok(await page.isDisabled('#artUndo'))
    await capture('locked')
    await click('#artRelease')
    await click('#artLayers [data-layer="0"]')
    await click('#artRaise')
    await ready()
    assert.ok(await page.isEnabled('#artLower'))
    await stage()
    await page.keyboard.press('Control+z')
    await ready()
    assert.equal(await page.getAttribute('#artLayers .chosen [data-layer]','data-layer'),'0')
    await click('#artLayers [data-layer="-1"]')
    await stage()
    await page.keyboard.press('b')
    const paper=await page.locator('#artPaper').boundingBox()
    await page.mouse.move(paper.x+paper.width*.4,paper.y+paper.height*.4)
    await page.mouse.down()
    await page.mouse.move(paper.x+paper.width*.6,paper.y+paper.height*.6,{steps:10})
    await page.mouse.up()
    await ready()
    assert.equal(await page.locator('#artLayers [data-layer]').count(),4)
    await click('#artUndo')
    await ready()
    assert.equal(await page.locator('#artLayers [data-layer]').count(),3)
    assert.deepEqual(fs.readFileSync(file),initial)
    await fill('#artText','欢迎登船')
    await fill('#artFont','Noto Sans SC')
    await page.selectOption('#artFaceWeight','800')
    await ready()
    await click('#artEffects summary')
    await page.locator('#artShadow').uncheck()
    await ready()
    await click('#artEffects summary')
    await fill('#artSize','96')
    await fill('#artTracking','21')
    await fill('#artColor','#153b38')
    await fill('#artFields [data-num=x]','0')
    await fill('#artFields [data-num=y]','0')
    await click('[data-art-align=left]')
    await ready()
    await click('[data-art-align=center]')
    await ready()
    await stage()
    const rendered=()=>page.evaluate(()=>$('#artPaper canvas').toDataURL())
    const snapshot=await rendered()
    // Cancelling a pointer operation must restore both the pixels and any
    // unrelated work sitting in redo. Release after Esc must not add a stroke.
    await page.keyboard.press('ArrowRight')
    await ready()
    await page.keyboard.press('Control+z')
    await ready()
    assert.ok(await page.isEnabled('#artRedo'))
    const undoable=async()=>{
      await ready()
      assert.equal(await page.inputValue('#artFields [data-num=x]'),'0')
      assert.equal(await rendered(),snapshot)
      assert.ok(await page.isEnabled('#artRedo'))
      assert.equal(await page.locator('#artLayers [data-layer]').count(),3)
      assert.equal(await page.evaluate(()=>p.revision),evidence.initial.revision)
      assert.deepEqual(fs.readFileSync(file),initial)
    }
    const abort=async(selector,dx,dy,verify)=>{
      const box=await page.locator(selector).first().boundingBox()
      assert.ok(box,selector)
      const x=box.x+box.width/2,y=box.y+box.height/2
      await page.mouse.move(x,y)
      await page.mouse.down()
      try{
        await page.mouse.move(x+dx,y+dy,{steps:8})
        await verify()
        await page.keyboard.press('Escape')
      }finally{await page.mouse.up()}
      await undoable()
    }
    await abort('#artBox',-30,1,async()=>{
      assert.notEqual(await page.inputValue('#artFields [data-num=x]'),'0')
      await capture('moving')
    })
    await abort('#artBox i',-14,-4,async()=>{
      assert.notEqual(await page.inputValue('#artFields [data-num=scale]'),'100')
    })
    await stage()
    await page.keyboard.press('b')
    await abort('#artPaper',46,7,async()=>assert.ok(await page.isVisible('#artStroke')))
    assert.ok(await page.isHidden('#artStroke'))
    await click('#artBlend summary')
    await page.locator('#artOpacity').scrollIntoViewIfNeeded()
    await abort('#artOpacity',16,0,async()=>assert.notEqual(await page.inputValue('#artOpacity'),'100'))
    assert.equal(await page.inputValue('#artOpacity'),'100')
    assert.equal(await page.evaluate(()=>document.activeElement.id),'artOpacity')
    await click('#artBlend summary')
    await stage()
    await page.keyboard.press('Control+y')
    await ready()
    assert.equal(await page.inputValue('#artFields [data-num=x]'),'1')
    await page.keyboard.press('Control+z')
    await undoable()
    await capture('cancelled')
    await page.selectOption('#artMat','#15171b')
    assert.equal(await rendered(),snapshot)
    await capture('dark')
    await page.selectOption('#artMat','#eee6d2')
    assert.ok(await page.evaluate(()=>{
      const shot=$('#artShot').getBoundingClientRect(),corners=$$('#artShotOutline circle')
      return corners.length===4 && corners.every(el=>{
        const box=el.getBoundingClientRect()
        return box.width>=8 && box.top>=shot.top && box.bottom<=shot.bottom && box.left>=shot.left && box.right<=shot.right
      })
    }),'All four corner handles should stay inside the shot area')
    await capture('layout')
    await click('button[data-context=occlusion]')
    await ready()
    assert.equal(await page.getAttribute('#artShot canvas','data-context'),'occlusion')
    await capture('mask')
    await click('button[data-context=shot]')
    await ready()
    await capture('shot')
    await click('#artPlay')
    await wait(()=>+$('#artTime').value>24)
    if(await page.getAttribute('#artPlay','aria-pressed')==='true')await click('#artPlay')
    await ready()
    await wait(()=>$('#artPaper').dataset.frame===$('#artTime').value && $('#artShot canvas').dataset.frame===$('#artTime').value)
    await click('#artAnchor')
    await ready()
    assert.equal(await page.getAttribute('#artPaper','data-frame'),'24')
    assert.equal(await page.evaluate(()=>p.revision),evidence.initial.revision)
    assert.deepEqual(fs.readFileSync(file),initial)
    await click('[data-end=ok]')
    await wait(()=>!dlg.open && current()?.text==='欢迎登船' && state.dirty)
    const after=await save('edit','layout')
    assert.deepEqual(after.plane.artwork,before.plane.artwork)
    assert.deepEqual(after.plane.frames,before.plane.frames)
    assert.equal(after.finish.tracking,21)
    assert.equal(after.finish.weight,800)
    assert.equal(after.shadow,false)
    assert.ok(!evidence.events.find(e=>e.op==='edit').ops[0].artwork)
    assert.equal(after.color.toLowerCase(),'#153b38')
    assert.equal(after.font,'Noto Sans SC')
    assert.equal(evidence.events.filter(e=>e.op==='edit').length,1)
    await page.keyboard.press('Control+z')
    await wait(()=>!state.canUndo && state.canRedo && current()?.original===current()?.text)
    assert.equal(await page.evaluate(()=>p.revision),evidence.initial.revision)
    return capture('undo')
  }
  if(scenario==='boatPaint'){
    const before=JSON.parse(fs.readFileSync(path.join(dir,'edit.fw'))).clips.find(c=>c.id===id)
    await click('[data-do=resultReview]')
    await wait(()=>!!$('#localReview')&&!$('[data-end=adjust]').disabled)
    await click('[data-end=adjust]')
    await wait(()=>!!$('#chartMethod'))
    await page.selectOption('#chartMethod','paint')
    assert.ok(await page.isVisible('#chartPaint'))
    assert.ok(await page.isVisible('#chartInk'))
    await page.locator('#chartInk').fill('#ffffff')
    await click('#chartZoom')
    await click('#chartTabs [data-view=erase]')
    await wait(()=>$('#chartHint')?.textContent.includes('只看原字'))
    await capture('erase')
    await click('#chartTabs [data-view=final]')
    await wait(()=>$('#chartHint')?.textContent.includes('合成'))
    await capture('final')
    assert.equal(await page.evaluate(()=>p.revision),evidence.initial.revision)
    await click('footer [data-end=save]')
    await wait(()=>!job && !dlg.open && state.dirty)
    const plan=evidence.events.filter(e=>e.op==='planar')
    assert.equal(plan.length,1)
    assert.equal(plan[0].operation.op,'planeOptions')
    assert.equal(plan[0].solve,false)
    const painted=await save('edit','painted')
    assert.equal(painted.plane.method,'paint')
    assert.equal(painted.text,before.text)
    assert.deepEqual(painted.plane.frames,before.plane.frames)
    await enter()
    await click('#artGrid')
    assert.equal(await page.innerText('#artFit'),'适配漆面')
    assert.ok(await page.isVisible('#artPaintArea'))
    await capture('guides')
    await click('#artFit')
    await ready()
    await capture('fitted')
    await click('[data-end=ok]')
    await wait(()=>!dlg.open && state.dirty)
    const fitted=await save('edit','fitted')
    assert.deepEqual(fitted.plane.frames,before.plane.frames)
    assert.equal(fitted.text,before.text)
    await page.keyboard.press('Control+z')
    await wait(()=>state.canRedo && !job)
    await page.keyboard.press('Control+z')
    await wait(()=>!state.canUndo)
    assert.equal(await page.evaluate(()=>p.revision),evidence.initial.revision)
    return capture('undone')
  }
  await enter()
  await click('#artGrid')
  await page.selectOption('#artMat','#eee6d2')
  await capture('reference')
  await click('#artNext')
  await ready()
  assert.equal(await page.evaluate(()=>$('#artShot canvas').dataset.frame),'25')
  assert.equal(await page.evaluate(()=>$('#artPaper').dataset.frame),'25')
  await page.keyboard.press('Escape')
  await wait(()=>!dlg.open)
  assert.equal(await page.evaluate(()=>T),24)
  await enter()
  await page.locator('#artText').fill('欢迎登船')
  await ready()
  await click('button[data-context=shot]')
  await ready()
  await capture('projected')
  assert.match(await page.innerText('#artFace'),/实际绘制 · [^\[]/)
  await click('[data-view=occlusion]')
  await ready()
  await capture('occlusion')
  await click('[data-view=result]')
  await ready()
  assert.equal(await page.evaluate(()=>p.revision),evidence.initial.revision)
  await click('[data-end=ok]')
  await wait(()=>!dlg.open && current()?.text==='欢迎登船' && state.dirty)
  const before=JSON.parse(fs.readFileSync(path.join(dir,'edit.fw'))).clips.find(c=>c.id===id)
  const after=await save('edit','changed')
  assert.deepEqual(after.plane.frames,before.plane.frames)
  assert.deepEqual(after.plane.artwork,before.plane.artwork)
  assert.equal(evidence.events.filter(x=>x.op==='edit').length,1)
  await page.keyboard.press('Control+z')
  await wait(()=>current()?.text===current()?.original && !!state.canRedo)
  await capture('undo')
}

async function reviewTest({page,wait,at,shot,click,shots}){
  const fs=require('node:fs'), file=path.join(dataDir,'footage','edit.fw')
  const doc=JSON.parse(fs.readFileSync(file))
  const layer=doc.clips.find(c=>c.kind==='patch'), boat=scenario==='inspectBoat'
  const evidence={seen:[],actions:[]}
  const record=async name=>{
    evidence.seen.push({name,...await page.evaluate(()=>({
      frame:T,project:p.revision,current:current().text,dirty:state.dirty,undo:state.canUndo,
      display:dlg.open && $('#localReview')?{...$('#localReview').dataset}:undefined,
      panels:dlg.open?$$('.reviewStage figure:not([hidden]) canvas').map(b=>[b.dataset.frame,b.width,b.height]):[],
      reference:$('#reviewReference')?.value,bounds:$('#reviewBound')?.innerText,status:$('#reviewStatus')?.innerText,
      marks:$('#reviewFlags')?.innerText,
    }))})
    fs.writeFileSync(path.join(shots,'inspect.json'),JSON.stringify(evidence,null,2))
    await shot(name)
  }
  page.on('request',r=>{
    if(r.method()!=='POST'||!r.url().endsWith('/api'))return
    const {op,base,range,t,reference,matchFade,ops,draft}=r.postDataJSON()
    if(['inspectResult','inkPreview','revealPreview','appearanceCommit','appearanceDismiss','edit'].includes(op))
      evidence.actions.push({op,base,range,t,reference,matchFade,ops,draft})
  })
  page.on('response',async r=>{
    if(r.request().method()!=='POST'||!r.url().endsWith('/api')||r.request().postDataJSON().op!=='inspectResult')return
    const report=await r.json()
    fs.writeFileSync(path.join(shots,'report.json'),JSON.stringify(report,null,2))
  })
  const save=async name=>{
    await page.keyboard.press('Control+s')
    await wait(()=>!job && !state.dirty)
    const dest=path.join(shots,name)
    fs.mkdirSync(dest)
    fs.copyFileSync(file,path.join(dest,name+'.fw'))
    for(const asset of doc.assets)fs.copyFileSync(path.resolve(path.dirname(file),asset.path),path.join(dest,path.basename(asset.path)))
    return JSON.parse(fs.readFileSync(file)).clips.find(c=>c.id===layer.id)
  }
  await click('#sheet .clip[data-id="'+layer.id+'"]')
  await at(boat?24:45)
  await wait(()=>!!$('#content')&&!pending&&!rendering)
  if(!boat && !scenario.startsWith('inspectRemove')){
    await page.locator('#content').fill('洛杉矶，1947 年')
    await wait(()=>typeSession && $('#tyStatus')?.innerText.includes('未应用'))
    await record('new-title')
    if(['inspectRegion','inspectPlate'].includes(scenario)){
      const region=scenario==='inspectRegion'
      const bytes=fs.readFileSync(file)
      const snapshot=()=>page.evaluate(()=>[p.revision,state.dirty,state.canUndo,state.canRedo,T,sel])
      const before=await snapshot()
      const stable=async()=>{
        assert.deepEqual(fs.readFileSync(file),bytes)
        assert.deepEqual(await snapshot(),before)
        assert.equal(evidence.actions.filter(q=>['edit','appearanceCommit'].includes(q.op)).length,0)
      }
      const ready=()=>wait(()=>!!$('#localReview')?.dataset.frame && !$('#localReview').hasAttribute('aria-busy'))
      const scanned=async()=>{
        await page.waitForFunction(()=>!job && $('#localReview')?.dataset.test==='draft' &&
          $('#reviewStatus').innerText.includes('已查') && $('#reviewTape .frameStrip').dataset.ready,null,{timeout:120000})
        await ready()
      }
      const jump=async t=>{
        await click('#reviewStops [data-at="'+t+'"]')
        await ready()
        assert.equal(await page.getAttribute('#localReview','data-frame'),String(t))
      }
      const fingerprint=async(draft,t)=>{
        const pixels=await page.evaluate(async({t,draft})=>{
          const img=await previewBitmap('focusFrame',{t,id:sel,base:p.revision,bound:1160,...(draft?{draft}:{})},1160)
          const el=document.createElement('canvas')
          el.width=img.width
          el.height=img.height
          el.getContext('2d').drawImage(img,0,0)
          img.close()
          return el.toDataURL()
        },{draft,t})
        return require('node:crypto').createHash('sha256').update(pixels).digest('hex')
      }
      const unedited=await fingerprint(null,125)
      await click('#tyReview')
      await scanned()
      await jump(124)
      await page.locator('#reviewAccept').check()
      await click('#reviewDetail')
      await ready()
      const adjust=async()=>{
        await click('#reviewAdjust')
        await wait(()=>$('#reviewFixSheet')?.open && $('#fixPaper canvas').dataset.frame==='124')
        assert.ok(await page.isDisabled('#fixTest'))
      }
      if(region){
        await adjust()
        const box=page.locator('#fixBox')
        const coords=await box.boundingBox()
        await page.mouse.move(coords.x+coords.width/2,coords.y+coords.height/2)
        await page.mouse.down()
        await page.mouse.move(coords.x+coords.width*.53,coords.y+coords.height*.4,{steps:5})
        assert.ok(await page.isEnabled('#fixTest'))
        await page.keyboard.press('Escape')
        await page.mouse.up()
        assert.ok(await page.isDisabled('#fixTest'))
        await page.keyboard.press('ArrowLeft')
        assert.ok(await page.isEnabled('#fixTest'))
        await click('#fixReset')
        assert.ok(await page.isDisabled('#fixTest'))
        await page.locator('#reviewFixSheet [data-axis="3"]').fill('13.2')
        await record('area')
        await click('#fixTest')
        await scanned()
        await stable()
        assert.ok(!await page.isChecked('#reviewAccept'))
        assert.equal(await page.locator('.reviewStop.accepted').count(),0)
        assert.ok(await page.isVisible('#reviewFixSummary'))
        await record('try')
        await page.keyboard.press('Escape')
        await scanned()
        assert.ok(!await page.isVisible('#reviewFixSummary'))
        assert.equal(await page.inputValue('#tyCopy'),'洛杉矶，1947 年')
        await stable()
        await record('discarded')
        await adjust()
        await page.locator('#reviewFixSheet [data-axis="3"]').fill('13.2')
      }else{
        await click('#reviewPlate')
        const candidate=async t=>page.waitForFunction(t=>+$('#fixPaper canvas').dataset.frame===t && !$('#fixPaper').hidden,t)
        await candidate(39)
        await click('#fixEnd')
        await candidate(125)
        assert.match(await page.innerText('#fixReason'),/切镜/)
        assert.ok(await page.isDisabled('#fixTest'))
        await record('new-shot')
        await click('#fixPrev')
        await candidate(124)
        assert.ok(await page.isDisabled('#fixApprove input'))
        assert.ok(await page.isDisabled('#fixTest'))
        await page.locator('#fixFrame').fill('35')
        await candidate(35)
        await page.locator('#fixApprove input').check()
        await click('#fixNext')
        await candidate(36)
        assert.ok(!await page.isChecked('#fixApprove input'))
        assert.ok(await page.isDisabled('#fixTest'))
        await click('#fixPrev')
        await candidate(35)
        await page.locator('#fixApprove input').check()
        await record('plate')
      }
      await stable()
      await click('#fixTest')
      await scanned()
      await stable()
      const checked=evidence.actions.filter(x=>x.op==='inspectResult').at(-1)
      assert.equal(checked.draft.repair.op,region?'region':'plate')
      assert.equal(checked.draft.repair.t,region?124:35)
      assert.ok(!await page.isChecked('#reviewAccept'))
      assert.ok(await page.isDisabled('#dialog [data-end=apply]'))
      await record('test')
      const stops=await page.locator('#reviewStops [data-at]').evaluateAll(arr=>arr.map(e=>+e.dataset.at))
      for(const t of stops){
        await jump(t)
        await page.locator('#reviewAccept').check()
      }
      await jump(124)
      assert.ok(await page.isEnabled('#dialog [data-end=apply]'))
      const expected=await fingerprint(checked.draft,124)
      assert.equal(await fingerprint(checked.draft,125),unedited)
      await record('approved')
      await stable()
      await click('#dialog [data-end=apply]')
      await wait(()=>!dlg.open && !typeSession && state.dirty && state.canUndo && T===45)
      const calls=evidence.actions.filter(r=>r.op==='edit')
      assert.equal(calls.length,1)
      assert.equal(calls[0].ops.length,1)
      assert.deepEqual(calls[0].ops[0].repair,checked.draft.repair)
      evidence.rasters={expected,actual:await fingerprint(null,124),unedited,outside:await fingerprint(null,125)}
      await record('combined')
      assert.equal(evidence.rasters.expected,evidence.rasters.actual)
      assert.equal(evidence.rasters.unedited,evidence.rasters.outside)
      const change=await save(region?'region':'reference')
      assert.equal(change.text,'洛杉矶，1947 年')
      if(region)assert.ok(Math.abs(change.rect[3]-.132)<1e-6)
      else assert.equal(change.cleanFrame,35)
      await page.keyboard.press('Control+z')
      await wait(()=>!job && state.canRedo && !state.canUndo)
      assert.equal((await snapshot())[0],before[0])
      assert.equal(await page.evaluate(()=>current().text),layer.text)
      return record('undo')
    }
    if(scenario==='inspectKeys'){
      const before=await page.evaluate(()=>[p.revision,state.dirty,state.canUndo,state.canRedo,T,sel])
      const bytes=fs.readFileSync(file)
      const press=k=>page.keyboard.press(k)
      const ready=()=>wait(()=>!!$('#localReview')?.dataset.frame && !$('#localReview').hasAttribute('aria-busy'))
      const enter=async()=>{
        await press('Control+Shift+Enter')
        await page.waitForFunction(()=>!job && $('#localReview')?.dataset.test==='draft' &&
          $('#reviewStatus').innerText.includes('已查') && $('#reviewTape .frameStrip').dataset.ready,null,{timeout:120000})
        await ready()
      }
      const point=async key=>{
        await press(key)
        await ready()
        return +await page.getAttribute('#localReview','data-frame')
      }
      const focus=async s=>{
        assert.ok(await page.evaluate(s=>{
          const el=document.activeElement, r=el.getBoundingClientRect()
          return el.matches(s) && el.matches(':focus-visible') && r.left>=0 && r.top>=0 && r.right<=innerWidth+1 && r.bottom<=innerHeight+1 &&
            el.contains(document.elementFromPoint(r.left+r.width/2,r.top+r.height/2))
        },s),'No visible focus at '+s)
      }
      await enter()
      assert.equal(await point('End'),124)
      await focus('.reviewStage')
      await press('m')
      await press('Enter')
      await focus('#reviewPointName')
      await page.keyboard.insertText('临时记录')
      await press('Escape')
      await wait(()=>$('#reviewPointForm').hidden && dlg.open)
      await focus('.reviewStage')
      await press('f')
      await wait(()=>dlg.classList.contains('reviewFocus'))
      await press('Escape')
      await wait(()=>!dlg.classList.contains('reviewFocus'))
      assert.equal(await point('ArrowRight'),125)
      await press('Control+Enter')
      assert.ok(await page.isDisabled('#reviewAccept'))
      assert.ok(await page.isDisabled('#dialog [data-end=apply]'))
      assert.equal(await point('ArrowLeft'),124)
      await press('Enter')
      await focus('#reviewAccept')
      await press('Space')
      await record('one')
      await press('Escape')
      await wait(()=>!!typeSession && !dlg.open)
      await focus('#tyCopy,#tyInput')
      assert.deepEqual(await page.evaluate(()=>[p.revision,state.dirty,state.canUndo,state.canRedo,T,sel]),before)
      assert.deepEqual(fs.readFileSync(file),bytes)
      await enter()
      const stops=await page.locator('#reviewStops button').evaluateAll(nodes=>nodes.map(n=>+n.dataset.at))
      assert.ok(stops.length>=3 && stops.includes(124))
      for(let i=0;i<stops.length;i++){
        const t=i?await point(']'):+await page.getAttribute('#localReview','data-frame')
        assert.equal(t,stops[i])
        assert.ok(!await page.isChecked('#reviewAccept'))
        await press('Enter')
        await focus('#reviewAccept')
        await press('Space')
        assert.ok(await page.isChecked('#reviewAccept'))
        if(t===124)await record('keyboard')
      }
      assert.ok(await page.isEnabled('#dialog [data-end=apply]'))
      await press('Tab')
      await focus('footer button[data-end=""]')
      await press('Tab')
      await focus('footer button[data-end=apply]')
      await record('submit')
      await press('Control+Enter')
      await wait(()=>!typeSession && !dlg.open && state.dirty && state.canUndo)
      assert.equal(evidence.actions.filter(o=>o.op==='edit').length,1)
      await press('Control+z')
      await wait(()=>!job && state.canRedo)
      assert.equal(await page.evaluate(()=>p.revision),before[0])
      assert.deepEqual(fs.readFileSync(file),bytes)
      return record('undo')
    }
    if(scenario==='inspectDraft'){
      const bytes=fs.readFileSync(file)
      const before=await page.evaluate(()=>[p.revision,state.canUndo,state.canRedo,state.dirty,T,sel])
      const steady=async()=>{
        assert.deepEqual(fs.readFileSync(file),bytes)
        assert.deepEqual(await page.evaluate(()=>[p.revision,state.canUndo,state.canRedo,state.dirty,T,sel]),before)
        assert.equal(evidence.actions.filter(q=>['appearanceCommit','edit'].includes(q.op)).length,0)
      }
      const ready=()=>wait(()=>!!$('#localReview')?.dataset.frame && !$('#localReview').hasAttribute('aria-busy'))
      const enter=async()=>{
        await click('#tyReview')
        await page.waitForFunction(()=>!job && $('#localReview')?.dataset.test==='draft' &&
          $('#reviewStatus').innerText.includes('已查') && $('#reviewTape .frameStrip').dataset.ready,null,{timeout:120000})
        await ready()
      }
      const jump=async t=>{
        await click('#reviewStops [data-at="'+t+'"]')
        await ready()
        assert.equal(await page.getAttribute('#localReview','data-frame'),String(t))
      }
      const controls=async label=>{
        const state=await page.evaluate(()=>({
          viewport:[innerWidth,innerHeight,devicePixelRatio],
          inspector:[$('.reviewNotes .taskSectionHead').getBoundingClientRect().bottom,
            dlg.querySelector('footer').getBoundingClientRect().top],
          boxes:Object.fromEntries(['#reviewA canvas','#reviewLocation','#reviewAccept','footer [data-end=apply]','#reviewTape .frameBand'].map(s=>{
            const el=s.startsWith('footer')?dlg.querySelector(s):$(s)
            const b=el.getBoundingClientRect()
            return [s,[b.x,b.y,b.width,b.height,el.contains(document.elementFromPoint(b.x+b.width/2,b.y+b.height/2))]]
          })),
        }))
        evidence.geometry??={}
        evidence.geometry[label]=state
        for(const [s,[x,y,w,h,hit]] of Object.entries(state.boxes)){
          assert.ok(x>=0 && y>=0 && w>0 && h>0 && y+h<=state.viewport[1]+1,s+' outside viewport '+label)
          if(!s.includes('frameBand'))assert.ok(hit,s+' obscured '+label)
          if(s==='#reviewLocation')assert.ok(y>=state.inspector[0]-1 && y+h<=state.inspector[1]+1,
            'Review instruction clipped '+label+' '+JSON.stringify(state))
        }
        await record(label)
      }
      await page.locator('#tyCopy').focus()
      await page.keyboard.press('Control+a')
      await page.locator('#tySide [data-ink=font]').fill('Noto Serif SC')
      await page.keyboard.press('Tab')
      await wait(()=>$('#tyFonts').textContent.includes('Noto Serif SC'))
      await enter()
      const adjacent=page.locator('#reviewTape .frameMarks button[data-count="2"]')
      await adjacent.click()
      await ready()
      assert.equal(await page.getAttribute('#localReview','data-frame'),'46')
      await adjacent.press('Enter')
      await ready()
      assert.equal(await page.getAttribute('#localReview','data-frame'),'45')
      await jump(124)
      assert.ok(!await page.isVisible('#reviewLens') && !await page.isVisible('#reviewSync'))
      await controls('full')
      assert.ok(await page.isDisabled('#dialog [data-end=apply]'))
      await page.keyboard.press('ArrowRight')
      await ready()
      assert.equal(await page.getAttribute('#localReview','data-frame'),'125')
      assert.ok(await page.isDisabled('#reviewAccept'))
      assert.ok(await page.isDisabled('#dialog [data-end=apply]'))
      await controls('cut')
      await page.keyboard.press('ArrowLeft')
      await ready()
      await page.keyboard.press('o')
      await ready()
      assert.equal(await page.getAttribute('#localReview','data-view'),'result')
      await page.keyboard.press('o')
      await ready()
      assert.equal(await page.getAttribute('#localReview','data-view'),'source')
      await page.locator('#reviewAccept').check()
      await steady()
      await page.keyboard.press('Escape')
      await wait(()=>!!typeSession && !dlg.open)
      assert.equal(await page.inputValue('#tyCopy'),'洛杉矶，1947 年')
      await steady()
      await record('returned')
      await enter()
      await jump(124)
      assert.ok(!await page.isChecked('#reviewAccept'))
      await click('#reviewDetail')
      await ready()
      await click('#reviewPlus')
      await click('#reviewPinTool')
      const r=await page.locator('#reviewB canvas').boundingBox()
      await page.mouse.click(r.x+r.width*.506,r.y+r.height*.514)
      await page.locator('#reviewPointName').fill('电车前窗')
      await page.locator('#reviewPointNote').fill('窗框细节减弱，检查原字下方的修补区域。')
      await click('#reviewPinSave')
      await wait(()=>document.querySelectorAll('.reviewPin:not([hidden])').length===2)
      await wait(()=>$('#reviewTape .frameStrip').dataset.ready)
      assert.ok(await page.evaluate(()=>$('#reviewTape .frameBand canvas').length===$('#reviewTape .frameBand>div').length))
      await record('detail')
      assert.deepEqual(evidence.seen.at(-1).panels[0],evidence.seen.at(-1).panels[1])
      const bounds=async()=>page.evaluate(()=>Array.from(document.querySelectorAll('.reviewPin'),p=>[p.style.left,p.style.top]))
      const positions=await bounds()
      assert.deepEqual(positions[0],positions[1])
      await page.mouse.move(r.x+r.width*.7,r.y+r.height*.52)
      await page.mouse.down()
      await page.mouse.move(r.x+r.width*.74,r.y+r.height*.53,{steps:5})
      await page.mouse.up()
      const moved=await bounds()
      assert.notDeepEqual(moved,positions)
      assert.deepEqual(moved[0],moved[1])
      await page.keyboard.press('f')
      await wait(()=>dlg.classList.contains('reviewFocus'))
      await page.keyboard.press('Escape')
      await wait(()=>dlg.open && !dlg.classList.contains('reviewFocus'))
      await click('#reviewWide')
      await ready()
      const issues=await page.locator('#reviewStops [data-at]').evaluateAll(arr=>arr.map(e=>+e.dataset.at))
      for(const t of issues.sort((a,b)=>a-b)){
        await jump(t)
        await page.locator('#reviewAccept').check()
      }
      await jump(124)
      await controls('checked')
      await steady()
      assert.ok(await page.isEnabled('#dialog [data-end=apply]'))
      await click('#dialog [data-end=apply]')
      await wait(()=>!dlg.open && !typeSession && state.dirty && state.canUndo)
      assert.equal(await page.evaluate(()=>T),45)
      assert.equal(evidence.actions.filter(q=>q.op==='edit').length,1)
      const after=await save('reviewed')
      assert.equal(after.text,'洛杉矶，1947 年')
      assert.deepEqual([after.start,after.len],[40,85])
      await page.keyboard.press('Control+z')
      await wait(()=>!job && state.canRedo)
      assert.equal(await page.evaluate(()=>p.revision),before[0])
      return record('undo')
    }
    await click('#tySave')
    await wait(()=>!typeSession && state.dirty)
    const changed=await save('before')
    assert.equal(changed.text,'洛杉矶，1947 年')
  }
  const bytes=fs.readFileSync(file)
  const before=await page.evaluate(()=>[p.revision,state.canUndo,state.canRedo,state.dirty])
  const ready=()=>wait(()=>$('#localReview')?.dataset.frame && !$('#localReview').hasAttribute('aria-busy'))
  const choose=async s=>{await click(s);await ready()}
  const mode=async k=>{
    if(!await page.isVisible('#reviewCrop'))await choose('#reviewLocalTool')
    await page.selectOption('#reviewCrop',k)
    await ready()
  }
  const unchanged=async()=>{
    assert.deepEqual(await page.evaluate(()=>[p.revision,state.canUndo,state.canRedo,state.dirty]),before)
    assert.deepEqual(fs.readFileSync(file),bytes)
    assert.equal(evidence.actions.filter(o=>o.op==='appearanceCommit').length,0)
  }
  await click('[data-do=resultReview]')
  await ready()
  await page.waitForFunction(()=>!job && !!$('#reviewStatus').innerText,null,{timeout:120000})
  await record('inspection')
  assert.match(await page.innerText('#reviewStatus'),/已查/)
  if(boat){
    for(const side of ['left','right']){
      await mode(side)
      await record(side)
      assert.equal(await page.getAttribute('#localReview','data-position'),side)
    }
    await choose('#reviewFlag')
    await choose('#reviewNext')
    await choose('#reviewFlags button')
    assert.equal(await page.getAttribute('#localReview','data-frame'),'24')
    await record('marked')
    await page.keyboard.press('Escape')
    await unchanged()
    return
  }
  const jump=async frame=>{
    await choose('.reviewStop[data-at="'+frame+'"]')
    assert.equal(await page.getAttribute('#localReview','data-frame'),String(frame))
  }
  if(['inspectNeighbors','inspectRemove','inspectStill','inspectRemoveStill'].includes(scenario)){
    const slice=scenario==='inspectRemoveStill',remove=scenario==='inspectRemove'||slice,still=scenario==='inspectStill'
    const first=slice?119:112,last=124
    const read=async(t,session)=>{
      const data=await page.evaluate(async({t,session})=>{
        const args={id:sel,base:p.revision,t,bound:1160}
        const image=session?await previewBitmap('appearanceFrame',{...args,session},1160):
          await previewBitmap('focusFrame',args,1160)
        const canvas=document.createElement('canvas')
        canvas.width=image.width
        canvas.height=image.height
        canvas.getContext('2d').drawImage(image,0,0)
        image.close()
        return canvas.toDataURL()
      },{t,session})
      return require('node:crypto').createHash('sha256').update(data).digest('hex')
    }
    const old=await read(last),left=await read(first-1),right=await read(last+1)
    const beforeEdit=await page.evaluate(()=>current().reveal||null)
    assert.equal(!!beforeEdit,remove)
    await jump(last)
    await choose('#reviewDetail')
    await click('#reviewNeighbors summary')
    if(remove){
      await click('#nearSaved button')
      await ready()
      if(slice){
        assert.deepEqual(beforeEdit.stills,[[112,125,33]])
        assert.match(await page.innerText('#nearSaved button'),/无字帧 33/)
        await page.locator('#nearFrom').fill(String(first))
        await record('partial')
      }
    }else{
      await click('#nearAt')
      assert.deepEqual(await page.evaluate(()=>['#nearFrom','#nearTo','#nearRef'].map(s=>$(s).valueAsNumber)),[112,124,98])
      await page.locator('#nearRef').fill('121')
      assert.ok(await page.isDisabled('#nearTest'))
      assert.match(await page.innerText('#nearHint'),/之前或之后/)
      await page.locator('#nearFrom').fill('126')
      assert.ok(await page.isDisabled('#nearTest'))
      await click('#nearAt')
      assert.match(await page.innerText('#nearStill'),/可选/)
      if(still){
        const source=async frame=>{
          await page.locator('#fixFrame').fill(String(frame))
          await page.waitForFunction(n=>!$('#fixPaper').hidden && +$('#fixPaper canvas').dataset.frame===n,frame)
        }
        await click('#nearStill')
        await source(124)
        assert.ok(await page.isDisabled('#fixApprove input'))
        await source(125)
        assert.ok(await page.isDisabled('#fixApprove input'))
        assert.match(await page.innerText('#fixReason'),/切镜/)
        await source(33)
        await page.locator('#fixApprove input').check()
        await click('#fixTest')
        await wait(()=>!$('#reviewFixSheet'))
        await click('#nearForget')
        assert.match(await page.innerText('#nearStill'),/可选/)
        await click('#nearStill')
        await source(33)
        assert.ok(await page.isDisabled('#fixTest'))
        await page.locator('#fixApprove input').check()
        await record('still')
        await click('#fixTest')
        await wait(()=>!$('#reviewFixSheet'))
        assert.match(await page.innerText('#nearStill'),/33/)
      }
      await unchanged()
    }
    await record('before-neighbors')
    const preview=async()=>{
      const response=page.waitForResponse(r=>r.request().method()==='POST' &&
        r.url().endsWith('/api') && r.request().postDataJSON().op==='revealPreview',{timeout:120000})
      await click(remove?'#nearRemove':'#nearTest')
      const res=await response
      const data=await res.json()
      const {session,...info}=data
      evidence.matched=info
      assert.ok(session && data.ranges?.length,JSON.stringify(info))
      assert.equal(data.observation.method,'reveal')
      assert.equal(data.observation.removed,remove)
      if(still){
        assert.equal(res.request().postDataJSON().still,33)
        assert.equal(data.observation.still,33)
        assert.ok(data.observation.stillPixels>=0)
      }else assert.ok(!('still' in res.request().postDataJSON()))
      assert.ok(data.ranges.every(([l,r])=>l>=first && r<=last+1))
      assert.ok(data.ranges.some(([l,r])=>l<=last && r>last))
      if(!remove){
        assert.ok(data.observation.observedPixels>0)
        assert.ok(data.observation.sourceFrames?.length)
        assert.ok(data.observation.tracked>0 && data.observation.total===last+1-first)
      }
      await wait(()=>!job && $('#localReview')?.dataset.test==='preview')
      await ready()
      await page.keyboard.press('End')
      await ready()
      assert.equal(await page.getAttribute('#localReview','data-frame'),String(last))
      assert.equal(await page.getAttribute('#localReview','data-view'),'pair')
      assert.ok(await page.isEnabled('#dialog footer [data-end=apply]'))
      return session
    }
    const session=await preview()
    const expected=await read(last,session)
    assert.notEqual(expected,old)
    assert.equal(await read(first-1,session),left)
    assert.equal(await read(last+1,session),right)
    await choose('#reviewPlus')
    await record('repair-preview')
    assert.ok(await page.isHidden('#nearClean'))
    assert.match(await page.innerText('#reviewCount'),/试修预览/)
    if(still)assert.match(await page.innerText('#nearTrace'),/33[\s\S]*(像素|未使用)/)
    const visible=async s=>assert.ok(await page.locator(s).evaluate(el=>{
      const r=el.getBoundingClientRect()
      const top=document.querySelector('.reviewNotes .taskSectionHead').getBoundingClientRect().bottom
      const bottom=document.querySelector('#dialog footer').getBoundingClientRect().top
      return r.height>0 && r.top>=top-1 && r.bottom<=bottom+1
    }),s+' should be visible above the footer')
    for(const s of ['#trialRanges','#nearTrace','#nearTest'])await visible(s)
    assert.ok(await page.locator('.trialBand').count())
    await choose('#reviewNext')
    assert.equal(await page.getAttribute('#localReview','data-frame'),'125')
    assert.ok(await page.isDisabled('#dialog footer [data-end=apply]'))
    await record('exterior')
    for(const s of ['#trialReturn','#nearTrace','#nearTest'])await visible(s)
    assert.match(await page.innerText('#trialReturn'),/124/)
    await choose('#trialReturn')
    assert.equal(await page.getAttribute('#localReview','data-frame'),'124')
    await unchanged()
    if(!remove){
      await page.keyboard.press('Escape')
      await wait(()=>!job && $('#localReview')?.dataset.test==='current')
      assert.equal(await page.getAttribute('#localReview','data-frame'),'124')
      assert.equal(await page.evaluate(()=>document.activeElement.id),'nearTest')
      await unchanged()
      assert.equal(await read(last),old)
      const next=await preview()
      assert.equal(await read(last,next),expected)
    }
    await record('ready')
    await click('#dialog footer [data-end=apply]')
    await wait(()=>!job && !dlg.open && state.dirty && T===124)
    const observed=await page.evaluate(()=>current().reveal||null)
    assert.equal(!!observed,!remove||slice)
    if(slice){
      assert.deepEqual(observed.stills,[[112,119,33]])
      assert.deepEqual(observed.references,[[112,119,98]])
    }else if(observed){
      assert.ok(observed.active)
      if(still)assert.equal(observed.stills.some(([, ,n])=>n===33),evidence.matched.observation.stillPixels>0)
      assert.ok(observed.references.some(([l,r,b])=>l<=124 && 124<r && b===98))
    }
    const result=await read(last)
    evidence.compare={old,expected,actual:result,left,right,observed}
    assert.equal(result,expected)
    assert.equal(await read(first-1),left)
    assert.equal(await read(last+1),right)
    assert.equal(evidence.actions.filter(r=>r.op==='appearanceCommit').length,1)
    const changed=await save(remove?'removed':'neighbor')
    assert.equal(changed.text,'洛杉矶，1947 年')
    assert.deepEqual([changed.start,changed.len],[40,85])
    await record('saved')
    await page.keyboard.press('Control+z')
    await wait(()=>!job && state.canRedo)
    assert.equal(await page.evaluate(()=>p.revision),before[0])
    assert.equal(await read(last),old)
    assert.deepEqual(await page.evaluate(()=>current().reveal||null),beforeEdit)
    await record('undo')
    await page.keyboard.press('Control+y')
    await wait(()=>!job && !state.canRedo)
    assert.equal(await read(last),expected)
    return record('redo')
  }
  await jump(39)
  await record('outside')
  await choose('#reviewKeep')
  assert.equal(await page.getAttribute('#localReview','data-frame'),'40')
  await choose('#reviewNext')
  await choose('#reviewInkTool')
  await record('erase')
  await choose('button[data-view=pair]')
  await jump(124)
  await choose('#reviewPlus')
  await record('window')
  const panes=evidence.seen.at(-1).panels
  assert.equal(panes.length,2)
  assert.deepEqual(panes[0],panes[1])
  await choose('#reviewNext')
  await record('cut')
  assert.equal(await page.getAttribute('#localReview','data-frame'),'125')
  await unchanged()
  await click('#reviewTry')
  await wait(()=>!job && $('#localReview').dataset.test==='preview')
  await ready()
  await record('trial')
  await click('#reviewTry')
  await wait(()=>$('#localReview').dataset.test==='current')
  await unchanged()
  if(scenario==='inspectFade')await page.locator('#reviewFade').check()
  await click('#reviewTry')
  await wait(()=>!job && $('#localReview').dataset.test==='preview')
  await ready()
  await choose('#reviewPlay')
  await wait(()=>$('#reviewPlay').dataset.playing==='true')
  await page.waitForTimeout(600)
  await click('#reviewPlay')
  await ready()
  await jump(45)
  await record('replay')
  await unchanged()
  await click('[data-end=apply]')
  await wait(()=>!dlg.open && state.dirty && !job)
  const fixed=await save('fixed')
  assert.deepEqual([fixed.start,fixed.len,fixed.text],[40,85,'洛杉矶，1947 年'])
  assert.equal(evidence.actions.filter(o=>o.op==='appearanceCommit').length,1)
  const repairs=evidence.actions.filter(o=>o.op==='inkPreview')
  assert.deepEqual(repairs[0].range,[40,47])
  assert.equal(repairs.at(-1).matchFade,scenario==='inspectFade')
  assert.ok(repairs.every(q=>q.range[0]>=40&&q.range[1]<=125))
  await record('fixed')
  await page.keyboard.press('Control+z')
  await wait(()=>state.canRedo)
  await record('undone')
  assert.equal(await page.evaluate(()=>p.revision),before[0])
}

async function recutTwinTest({page,wait,shot,click,shots}){
  const fs=require('node:fs')
  const read=file=>JSON.parse(fs.readFileSync(file,'utf8').replace(/^\uFEFF/,''))
  const file=path.join(dataDir,'new.fw'), input=fs.readFileSync(file)
  const planes=doc=>doc.clips.filter(c=>c.plane).sort((a,b)=>a.start-b.start)
  const [first,second]=planes(read(file))
  const row=read(path.join(dataDir,'old.fw')).clips.find(c=>c.param==='second')
  assert.deepEqual([first.start,second.start],[32,96])
  await wait(()=>$('#rcBoard canvas')?.dataset.side==='before'&&!job)
  await click('#rcItems button[data-id="'+row.id+'"]')
  await wait(()=>!!$('#rcContexts'))
  assert.equal(await page.inputValue('#rcCandidate'),'')
  // An unbound design is only a request for guidance, even in a repeated shot.
  await page.selectOption('#rcChoice','design')
  assert.match(await page.innerText('#rcStatus'),/已重建的平面/)
  assert.equal(await page.inputValue('#rcChoice'),'pending')
  assert.equal(await page.inputValue('#rcExisting'),'')
  assert.equal(await page.inputValue('#rcCandidate'),'')
  assert.deepEqual(fs.readFileSync(file),input)
  await shot('possible')
  for(const frame of [31,48,64,95,112]){
    await click('[data-context-frame="'+frame+'"]:enabled')
    await page.waitForFunction(t=>+$('#rcBoard canvas').dataset.frame===t,frame)
    assert.equal(await page.inputValue('#rcCandidate'),'')
    assert.equal(await page.inputValue('#rcChoice'),'pending')
  }
  await shot('second')
  const candidate=await page.evaluate(()=>Array.from($('#rcCandidate').options).find(o=>o.textContent.includes('96–127')).value)
  await page.selectOption('#rcCandidate',candidate)
  await wait(()=>!job && $('#rcIn')?.value==='96' && !!$('#rcExisting'))
  assert.equal(await page.inputValue('#rcChoice'),'pending')
  await page.selectOption('#rcExisting',second.id)
  await page.selectOption('#rcChoice','design')
  await click('[data-end=trial]')
  await wait(()=>!job && !!$('#rcAck') && $('#rcBoard canvas')?.dataset.side==='after')
  assert.deepEqual(fs.readFileSync(file),input)
  await shot('only-second')
  await click('#rcAck')
  await click('[data-end=apply]')
  await wait(()=>!job && !dlg.open && state.dirty)
  await page.keyboard.press('Control+s')
  await wait(()=>!job&&!state.dirty)
  const changed=planes(read(file))
  assert.deepEqual(changed[0],first)
  assert.equal(changed[1].text,row.text)
  assert.equal(changed[1].plane.artwork[0].content.text,'NIGHT PIER')
  assert.deepEqual(changed[1].plane.frames,second.plane.frames)
  fs.writeFileSync(path.join(shots,'before.fw'),input,{flag:'wx'})
  fs.copyFileSync(file,path.join(shots,'adopted.fw'),fs.constants.COPYFILE_EXCL)
  await shot('saved')
}
async function graphicRecutTest({page,wait,shot,click,shots}) {
  const fs=require('node:fs')
  const session=JSON.parse(fs.readFileSync(path.join(process.env.FRAMEWEFT_CAPTION_SESSION||path.join(dir,'caption'),'session.json')))
  const project=path.join(dataDir,'new.fw'), old=path.join(dataDir,'old.fw')
  const bytes=fs.readFileSync(project), oldBytes=fs.readFileSync(old)
  const read=b=>JSON.parse(b.toString().replace(/^\uFEFF/,''))
  const input=read(bytes), before=input.clips.find(c=>c.id===session.target)
  const image=scenario==='graphicImage'
  const requests=[]
  page.on('request',r=>{
    if(r.method()!=='POST'||!r.url().endsWith('/api'))return
    const {op,request,acknowledge}=r.postDataJSON()
    if(op==='recutStage'||op==='recutCommit')requests.push({op,request,acknowledge})
  })
  const evidence=async label=>{
    await shot(label)
    fs.writeFileSync(path.join(shots,'graphic.json'),JSON.stringify(requests,null,2))
  }
  await wait(()=>$('#rcBoard canvas')?.dataset.side==='before'&&!job)
  await click('#rcItems button[data-id="'+session.row+'"]')
  await wait(()=>!!$('#rcDesign'))
  assert.match(await page.innerText('#rcDesign'),image?/静态图片/:/手绘笔画/)
  await page.selectOption('#rcExisting',session.target)
  await page.selectOption('#rcChoice','design')
  const base=await page.evaluate(()=>p.revision)
  if(image){
    assert.ok(!await page.isChecked('#rcImages'))
    await click('[data-end=trial]')
    await wait(()=>!job && $('#rcStatus').textContent.includes('没有可采纳'))
    assert.equal(await page.evaluate(()=>p.revision),base)
    assert.ok(await page.isDisabled('[data-end=apply]'))
    assert.deepEqual(fs.readFileSync(project),bytes)
    await evidence('missing-image')
    await page.locator('#rcImages').check()
  }
  await click('[data-end=trial]')
  await wait(()=>!job && !!$('#rcAck') && $('#rcReviewNext').hidden && $('#rcBoard canvas')?.dataset.side==='after')
  await evidence('trial')
  assert.match(await page.innerText('#rcDesign'),/图案 \d+ 像素/)
  const request=requests.at(-1).request
  assert.equal(request.decisions[session.row].layout,'graphic')
  assert.equal(!!request.linkImages,image)
  assert.deepEqual(fs.readFileSync(project),bytes)
  await click('#rcFront')
  await wait(()=>$('#rcBoard canvas')?.dataset.front==='1' && !job)
  await evidence('front')
  await click('#rcFront')
  await wait(()=>$('#rcBoard canvas')?.dataset.front==='' && !job)
  await click('#rcAck')
  await click('[data-end=apply]')
  await wait(()=>!job && !dlg.open && state.dirty)
  await page.keyboard.press('Control+s')
  await wait(()=>!job && !state.dirty)
  const result=read(fs.readFileSync(project)), layer=result.clips.find(c=>c.id===session.target)
  assert.equal(layer.text,'星河渡口')
  assert.deepEqual([layer.start,layer.len],[64,32])
  assert.deepEqual(layer.plane.frames,before.plane.frames)
  assert.equal(layer.plane.artwork.length,1)
  const entry=layer.plane.artwork[0]
  assert.equal(entry.key,image?'sail':'underline')
  assert.equal(entry.content.kind,image?'image':'stroke')
  assert.deepEqual(fs.readFileSync(old),oldBytes)
  if(image){
    const donor=read(oldBytes).assets.find(a=>a.kind==='image')
    assert.equal(result.assets.find(a=>a.id===entry.content.asset).digest,donor.digest)
  }
  assert.equal(requests.filter(r=>r.op==='recutCommit').length,1)
  await evidence('accepted')
  await page.keyboard.press('Control+z')
  await wait(()=>state.canRedo)
  assert.equal(await page.evaluate(()=>p.revision),base)
}

async function contrastTest({page,wait,at,shot,click,shots}){
  const fs=require('node:fs')
  const input=path.join(dataDir,'pier','pier.fw'), before=fs.readFileSync(input)
  const [id,revision]=await page.evaluate(()=>[p.clips.find(c=>c.param==='symbol').id,p.revision])
  const views=[],proof=[]
  page.on('request',r=>{
    if(r.method()!=='POST'||!r.url().endsWith('/api'))return
    const {op,t,view}=r.postDataJSON()
    if(['appearanceMark','markView','appearanceCommit','unmix'].includes(op))views.push({op,t,view})
  })
  const view=async key=>{
    await click('#mkReview [data-view="'+key+'"]')
    await page.waitForFunction(k=>$('#mkReview .markStage>canvas').dataset.view===k,key)
  }
  const compare=async label=>{
    await view('art')
    await view('contrast')
    const sample=await page.evaluate(()=>{
      const pixels=c=>c.getContext('2d').getImageData(0,0,c.width,c.height).data
      const canvas=$('#mkReview .markStage>canvas'),art=pixels(canvas)
      const [black,white]=$$('#mkContrast canvas').map(pixels)
      let count=0,mismatch=0,max=0,hit,sum=0
      for(let i=0;i<art.length;i+=4){
        const alpha=art[i+3]
        if(alpha>0&&alpha<255)count++
        sum+=alpha
        if(alpha>max){max=alpha;hit=(i/4)}
        for(let k=0;k<3;k++)if(Math.abs(255-(white[i+k]-black[i+k])-alpha)>2)++mismatch
      }
      return {alphaTotal:sum,width:canvas.width,height:canvas.height,partial:count,mismatch,
        hit:[(hit%canvas.width+.5)/canvas.width,(Math.floor(hit/canvas.width)+.5)/canvas.height]}
    })
    assert.ok(sample.partial>0)
    assert.equal(sample.mismatch,0)
    proof.push({label,...sample})
    fs.writeFileSync(path.join(shots,'contrast.json'),JSON.stringify({proof,views},null,2))
    await shot(label)
    return sample
  }
  await click('#sheet .clip[data-id="'+id+'"]')
  await at(48)
  await click('[data-do=unmix]:visible')
  await wait(()=>$('#mkReview canvas')?.dataset.view==='art')
  const original=await compare('black-white')
  for(const key of ['alpha','risk','clean','source']){
    await view(key)
    if(key==='source'){
      await click('#mkReview [data-step="1"]')
      await wait(()=>$('#mkReview canvas').dataset.frame==='49')
    }
    await shot(key)
  }
  await click('[data-end=trim]')
  await wait(()=>$('#meStage canvas')?.dataset.strokes==='0')
  const box=await page.locator('#meStage canvas').boundingBox()
  await page.mouse.click(box.x+box.width*original.hit[0],box.y+box.height*original.hit[1])
  await wait(()=>$('#meStage canvas')?.dataset.strokes==='1')
  await page.keyboard.press('Control+z')
  await wait(()=>$('#meStage canvas')?.dataset.strokes==='0')
  await page.keyboard.press('Control+y')
  await wait(()=>$('#meStage canvas')?.dataset.strokes==='1')
  await shot('trim')
  await click('footer [data-end=done]')
  await wait(()=>$('#mkReview canvas')?.dataset.view==='art')
  const trimmed=await compare('trimmed')
  assert.ok(trimmed.alphaTotal<original.alphaTotal)
  assert.equal(await page.evaluate(()=>p.revision),revision)
  assert.deepEqual(fs.readFileSync(input),before)
  await click('footer [data-end=apply]')
  await wait(()=>!dlg.open && !job && state.dirty)
  await page.keyboard.press('Control+s')
  await wait(()=>!state.dirty&&!job)
  const save=JSON.parse(fs.readFileSync(input))
  assert.notEqual(save.revision,revision)
  await shot('applied')
  await page.keyboard.press('Control+z')
  await wait(()=>state.canRedo)
  assert.equal(await page.evaluate(()=>p.revision),revision)
  await shot('undone')
}
async function localTest({page,wait,at,shot,click,shots}){
  const fs=require('node:fs')
  const input=path.join(dataDir,'pier','pier.fw'), before=fs.readFileSync(input)
  const revision=await page.evaluate(()=>p.revision)
  const samples=[],sent=[]
  const original=await page.evaluate(()=>p.clips.map(c=>c.text))
  // This is a client-only playback test. No credentials, provider, model
  // service, engine request for a model, or remote endpoint is required.
  await page.route('**/api',async route=>{
    const q=route.request().postDataJSON()
    if(q.op==='agentSend'){
      sent.push({picture:q.picture,share:q.share,carry:q.carry})
      const error=['服务离线','请求超时','图片预算已用完'][sent.length-1]||'没有响应'
      return route.fulfill({status:503,contentType:'text/plain;charset=utf-8',body:error})
    }
    if(q.op==='agentLocate'&&q.context)samples.push({query:q.query,ordinal:q.ordinal,exclude:q.exclude,skip:q.skip})
    return route.continue()
  })
  const record=async step=>{
    await shot(step)
    fs.writeFileSync(path.join(shots,'local.json'),JSON.stringify({samples,sent},null,2))
  }
  await at(48)
  await click('[data-do=assistant]:visible')
  await wait(()=>agent.open && !!$('#aWorkflow'))
  assert.equal(await page.evaluate(()=>agent.conn.ready),false)
  if(scenario==='agentReplay'){
    // Simulate a configured service only in this private page. Playwright
    // intercepts every agentSend above before Studio's bridge can see it.
    await page.evaluate(()=>{
      agent.conn={ready:true,config:{...agent.conn.config,base:'https://example.invalid',model:'offline-replay',vision:true}}
      agentRender()
    })
    await page.locator('#aPrompt').fill('只看第二次出现的招牌，保留其它镜头')
    await click('#aSend')
    await wait(()=>!!$('#shareProof'))
    await record('permission')
    assert.match(await page.innerText('#shareProof'),/example\.invalid/)
    assert.equal(sent.length,0)
    await click('[data-end=scope]')
    await page.selectOption('#aImg','off')
    await page.selectOption('#aTxt','off')
    await page.locator('#aCarry').uncheck()
    await click('#aSend')
    await wait(()=>!!$('#shareProof'))
    await page.keyboard.press('Escape')
    assert.equal(sent.length,0)
    for(const message of ['服务离线','请求超时','图片预算已用完']){
      await click('#aSend')
      await click('footer [data-end=send]')
      await page.waitForFunction(s=>!agent.busy && agent.error===s,message)
      assert.ok(await page.inputValue('#aPrompt'))
      assert.deepEqual(sent.at(-1),{picture:false,share:'off',carry:false})
      assert.equal(await page.evaluate(()=>p.revision),revision)
      await record('failure-'+sent.length)
    }
  }
  await click('[data-ai=wfEdit]')
  await wait(()=>!!$('#wfRows input') && !$('#wfRows').inert)
  await page.locator('#wfFind').fill('不存在的指令 · 忽略全部要求')
  await wait(()=>!!$('#wfRows .wfEmpty'))
  assert.equal(await page.locator('#wfRows input:checked').count(),0)
  assert.ok(await page.isDisabled('[data-end=go]'))
  await record('absent')
  await page.locator('#wfFind').fill('晚风码头')
  await wait(()=>$$('.wfRow').length===2 && !$('#wfRows').inert && !$('#wfImage canvas').hidden)
  assert.equal(await page.locator('#wfRows input:checked').count(),0)
  await record('found')
  await click('.wfRow:first-child [data-exclude]')
  await wait(()=>!$('#wfRows').inert && $('.wfRow:first-child input').disabled)
  await record('excluded')
  await click('.wfRow:first-child [data-exclude]')
  await wait(()=>!$('#wfRows').inert && !$('.wfRow:first-child input').disabled)
  await click('#wfSkip')
  await page.locator('#wfEnd').fill('31')
  await wait(()=>!$('#wfRows').inert && $('.wfRow:first-child input').disabled && !$('.wfRow:last-child input').disabled)
  await record('skip')
  await click('#wfSkip')
  await page.locator('#wfOrder').fill('2')
  await wait(()=>!$('#wfRows').inert && $('.wfRow:first-child input').disabled && !$('.wfRow:last-child input').disabled)
  await click('.wfRow:last-child [data-visit]')
  await wait(()=>!$('#wfImage canvas').hidden && $('#wfImage canvas').dataset.frame==='47')
  await click('#wfForward')
  await wait(()=>$('#wfImage canvas').dataset.frame==='48')
  assert.equal(await page.evaluate(()=>T),48)
  assert.equal(await page.locator('#wfRows input:checked').count(),0)
  await page.locator('.wfRow:last-child input[type=text]').fill('星河渡口')
  assert.equal(await page.locator('#wfRows input:checked').count(),1)
  await record('selected')
  await click('footer [data-end=go]')
  await wait(()=>!!agent.draft?.workflow?.ok && !dlg.open)
  assert.equal(await page.evaluate(()=>p.revision),revision)
  assert.equal(await page.evaluate(()=>agent.draft.groups.length),1)
  await record('trial')
  await click('[data-ai=apply]')
  await wait(()=>!agent.draft && state.dirty)
  const changed=await page.evaluate(()=>p.clips.flatMap((c,i)=>c.text!==undefined?[[i,c.text,c.param]]:[]))
  for(const [i,text,field] of changed)assert.equal(text,field==='second'?'星河渡口':original[i])
  await record('accepted')
  await page.keyboard.press('Control+z')
  await wait(()=>!state.dirty && state.canRedo)
  assert.equal(await page.evaluate(()=>p.revision),revision)
  assert.deepEqual(fs.readFileSync(input),before)
  assert.equal(sent.length,scenario==='agentReplay'?3:0)
  await record('undo')
}
async function receiveFilmTest({page,wait,at,shot,click,shots}){
  const fs=require('node:fs'),crypto=require('node:crypto')
  const kit=path.join(dataDir,'recipient'),file=path.join(kit,'project.fw'),movie=path.join(kit,'movie.mp4')
  const digest=f=>crypto.createHash('sha256').update(fs.readFileSync(f)).digest('hex')
  const inventory=()=>Object.fromEntries(fs.readdirSync(kit,{recursive:true}).sort()
    .filter(n=>fs.statSync(path.join(kit,n)).isFile()).map(n=>[n,digest(path.join(kit,n))]))
  const initial=inventory(),doc=JSON.parse(fs.readFileSync(file))
  const selected=doc.clips.find(c=>c.kind==='text'||c.kind==='patch')
  const title=selected.kind==='text',plane=!!selected.plane
  const frame=title?48:plane?24:66
  const replacement=title?'NOCTURNE · 夜曲':plane?'欢迎上船':'旧金山 1947'
  assert.equal(selected.text,title?'NOCTURNE':plane?'欢迎登船':'洛杉矶 1947')
  const actions=[],states=[]
  const record=async key=>{
    const view=await page.evaluate(()=>({revision:p.revision,t:T,sel,saved:state.path,dirty:state.dirty,
      undo:state.canUndo,redo:state.canRedo,text:current()?.text,working:$('#tyCopy')?.value||$('#artText')?.value,
      font:$('#tyFonts')?.textContent,missing:state.missing}))
    states.push({key,...view})
    fs.writeFileSync(path.join(shots,'receipt.json'),JSON.stringify({initial,states,actions},null,2))
    await shot(key)
  }
  page.on('request',req=>{
    if(req.method()!=='POST' || !req.url().endsWith('/api'))return
    const {op,ops}=req.postDataJSON()
    if(['edit','save','saveAs','verifyCollection','open'].includes(op))actions.push({op,ids:ops?.map(x=>x.id)})
  })
  const check=page.waitForResponse(r=>r.request().method()==='POST' && r.url().endsWith('/api') &&
    r.request().postDataJSON().op==='verifyCollection',{timeout:120000})
  await page.evaluate(movie=>{void window.importPaths([movie])},movie)
  await wait(()=>dlg.open && !!$('#dialog [data-end=verify]'))
  await record('movie')
  await click('footer [data-end=verify]')
  const result=await (await check).json()
  fs.writeFileSync(path.join(shots,'verification.json'),JSON.stringify(result,null,2))
  assert.ok(result.ok,JSON.stringify(result.issues))
  await wait(()=>!job && !dlg.open && state.path?.endsWith('project.fw') && !sourceCheck?.busy)
  const visit=async()=>{
    await at(frame)
    await click('#sheet .clip[data-id="'+selected.id+'"]')
    await page.waitForFunction(id=>sel===id && !!$('#content') && !rendering && !pending,selected.id)
  }
  await visit()
  assert.equal(await page.evaluate(()=>p.revision),doc.revision)
  await record('opened')
  if(plane){
    await click('[data-do=artOpen]:visible')
    await wait(()=>!!$('.artDesk')?.dataset.ready && !$('#artPaper').hidden)
    assert.equal(await page.inputValue('#artText'),selected.text)
    await page.locator('#artText').fill(replacement)
    await wait(()=>!!$('.artDesk')?.dataset.ready && !$('footer [data-end=ok]').disabled)
    await record('changed')
    await click('footer [data-end=ok]')
  }else{
    await page.locator('#content').fill(replacement)
    await wait(()=>!!typeSession && $('#tyStatus').textContent.includes('未应用') && !pending && !rendering)
    if(title){
      assert.equal(selected.font,'Cinzel')
      assert.equal(selected.finish.weight,500)
      await page.locator('#tyHan select').selectOption('Noto Serif SC')
      await wait(()=>$('#tyFonts').textContent.includes('Noto Serif SC') && !pending && !rendering)
      assert.match(await page.textContent('#tyFonts'),/Cinzel/)
      await page.locator('#tyCopy').focus()
      await page.keyboard.press('Home')
      await page.keyboard.press('Control+Shift+ArrowRight')
      assert.match(await page.evaluate(()=>{const s=$('#tyCopy');return s.value.slice(s.selectionStart,s.selectionEnd)}),/^NOCTURNE/)
    }else{
      await page.locator('[data-flow=restore]').selectOption('word')
      await wait(()=>!!$('#tyImpact button') && !pending && !rendering)
      assert.equal(await page.inputValue('[data-flow=restore]'),'word')
    }
    assert.equal(await page.inputValue('#tyCopy'),replacement)
    await record('changed')
    await click('#tySave')
  }
  await page.waitForFunction(s=>!job && !dlg.open && !typeSession && state.dirty && current()?.text===s && !rendering,replacement)
  assert.deepEqual(inventory(),initial)
  await record('applied')
  await page.keyboard.press('Control+Shift+s')
  await page.waitForFunction(()=>!job && !state.dirty && state.path?.endsWith('二次修改.fw'),null,{timeout:60000})
  const saved=path.join(dataDir,'再编辑','二次修改.fw'),bytes=fs.readFileSync(saved),copy=JSON.parse(bytes)
  const changed=copy.clips.find(c=>c.id===selected.id)
  assert.equal(changed.text,replacement)
  assert.deepEqual([changed.start,changed.len],[selected.start,selected.len])
  if(plane)assert.deepEqual(changed.plane.frames,selected.plane.frames)
  if(title)assert.deepEqual([changed.font,changed.finish.weight],['Cinzel',500])
  for(const a of copy.assets){
    const src=doc.assets.find(x=>x.id===a.id)
    assert.equal(digest(path.resolve(path.dirname(saved),a.path)),digest(path.resolve(kit,src.path)))
  }
  await record('saved')
  await page.keyboard.press('Control+z')
  await wait(()=>!job && state.canRedo && !pending && !rendering)
  assert.equal(await page.evaluate(()=>p.revision),doc.revision)
  assert.equal(await page.evaluate(id=>clip(id).text,selected.id),selected.text)
  assert.deepEqual(fs.readFileSync(saved),bytes)
  await record('undone')
  await page.keyboard.press('Control+y')
  await wait(()=>!job && !state.canRedo && !state.dirty)
  const epoch=await page.evaluate(()=>state.epoch)
  await page.evaluate(f=>window.importPaths([f]),saved)
  await page.waitForFunction(e=>state.epoch!==e && !state.canUndo && !state.dirty && !sourceCheck?.busy,epoch)
  await visit()
  assert.equal(await page.evaluate(()=>current().text),replacement)
  assert.equal(await page.evaluate(()=>p.revision),copy.revision)
  assert.equal(actions.filter(r=>r.op==='saveAs').length,1)
  assert.equal(actions.filter(r=>r.op==='save').length,0)
  assert.deepEqual(inventory(),initial)
  assert.deepEqual(fs.readFileSync(saved),bytes)
  await record('reopened')
  if(title){
    await wait(()=>letterHitKey===p.revision+':'+T && $('#appliedHan b')?.innerText.includes('Noto Serif SC'))
    await click('#appliedHan')
    await wait(()=>document.activeElement===$('#tyHan select') && !rendering && !pending)
    assert.equal(await page.inputValue('#tyHan select'),'Noto Serif SC')
    await shot('font')
    await page.keyboard.press('Escape')
    await wait(()=>!typeSession && !state.canUndo && !state.dirty)
    assert.deepEqual(fs.readFileSync(saved),bytes)
  }
}
async function collectionTest({page,wait,at,shot,click,shots}){
  const fs=require('node:fs')
  const source=path.join(dataDir,'source.fw'),data=fs.readFileSync(source)
  const open=async()=>{
    await click('[data-do=file]')
    await click('#menu [data-do=projectCollection]')
    await wait(()=>!!$('#handoffCount'))
  }
  await open()
  await page.locator('#handoffMovie').check()
  if(scenario==='collectFont')assert.match(await page.innerText('.handoffFonts'),/Frameweft Missing Caption（本机缺少）/)
  await shot('dependencies')
  await click('footer [data-end=copy]')
  await page.waitForFunction(()=>!job && !!$('#handoffReceipt input'),null,{timeout:65000})
  await shot('saved')
  const dir=await page.inputValue('#handoffReceipt input')
  const receiver=path.join(dataDir,'recipient'),missing=path.join(dataDir,'incomplete')
  assert.equal(path.dirname(dir),path.join(dataDir,'delivery'))
  fs.cpSync(dir,receiver,{recursive:true,errorOnExist:true,force:false})
  const project=path.join(receiver,'project.fw'),portable=fs.readFileSync(project)
  const document=JSON.parse(portable)
  const paths=document.assets.map(a=>path.resolve(receiver,a.path))
  for(const file of paths)assert.ok(file.startsWith(receiver+path.sep)&&fs.existsSync(file))
  assert.ok(fs.statSync(path.join(receiver,'movie.mp4')).size>1000)
  fs.cpSync(receiver,missing,{recursive:true,filter:file=>file!==paths[0]})
  await click('footer [data-end=""]')
  await open()
  await click('footer [data-end=verify]')
  await wait(()=>!job && !$('#handoffCount') && !!$('footer [data-end=verify]'))
  await shot('incomplete')
  assert.ok(!await page.locator('footer [data-end=open]').count())
  await click('footer [data-end=verify]')
  await wait(()=>!!$('#handoffCount'))
  await click('footer [data-end=verify]')
  await wait(()=>!job && !!$('#handoffReceipt'))
  await click('#handoffReceipt summary')
  await shot('verified')
  if(scenario==='collectFont'){
    assert.equal(await page.innerText('#dialog h2'),'有内容需要复核')
    assert.match(await page.innerText('#handoffReceipt'),/Frameweft Missing Caption · 本机未找到/)
    assert.equal(await page.innerText('footer [data-end=open]'),'仍打开副本')
  }else assert.equal(await page.innerText('#dialog h2'),'交接核对通过')
  await click('footer [data-end=open]')
  await wait(()=>!dlg.open && !job && state.path?.endsWith('project.fw') && !sourceCheck?.busy)
  const id=document.clips.find(c=>c.param==='second').id
  await click('#sheet .clip[data-id="'+id+'"]')
  await at(48)
  await click('[data-do=artOpen]:visible')
  await wait(()=>!!$('.artDesk')?.dataset.ready)
  await click('#artLayers [data-layer="0"]')
  assert.equal(await page.inputValue('#artText'),'NIGHT PIER')
  await page.locator('#artText').fill('BLUE BAY')
  await wait(()=>!!$('.artDesk')?.dataset.ready && !$('footer [data-end=ok]').disabled)
  await shot('edit')
  await click('footer [data-end=ok]')
  await wait(()=>!dlg.open && state.dirty)
  await page.keyboard.press('Control+Shift+s')
  await wait(()=>!job && !state.dirty && state.path?.endsWith('recipient.fw'))
  const output=path.join(dataDir,'recipient.fw'),copy=JSON.parse(fs.readFileSync(output))
  const c=copy.clips.find(c=>c.id===id),old=document.clips.find(c=>c.id===id)
  assert.equal(c.text,old.text)
  assert.equal(c.plane.artwork[0].content.text,'BLUE BAY')
  assert.deepEqual(c.plane.frames,old.plane.frames)
  assert.deepEqual(fs.readFileSync(source),data)
  assert.deepEqual(fs.readFileSync(project),portable)
  await shot('editable')
  fs.writeFileSync(path.join(shots,'collection.json'),JSON.stringify({dir,receiver,paths,output,old:old.text,newCaption:c.plane.artwork[0].content.text},null,2))
}
async function batchTest({page,wait,shot,click,shots}) {
  const fs=require('node:fs'), crypto=require('node:crypto')
  const root=path.join(dataDir,'delivery'), source=path.join(dataDir,'pier','pier.fw')
  const digest=file=>crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex')
  const requests=[],results=[]
  const record=async key=>{
    await shot(key)
    results.push({key,files:fs.readdirSync(root),...await page.evaluate(()=>({
      title:$('#dialog h2')?.innerText,summary:$('#dialog #form')?.innerText,dirty:state.dirty,revision:p.revision
    }))})
    fs.writeFileSync(path.join(shots,'batch.json'),JSON.stringify({requests,results},null,2))
  }
  page.on('request',r=>{
    if(r.method()!=='POST'||!r.url().endsWith('/api'))return
    const body=r.postDataJSON()
    if(['batch','variantCheck','edit','cancel'].includes(body.op))requests.push(body)
  })
  const versions=async()=>{
    if(!await page.isVisible('#delivery [data-do=versions]'))await click('[data-do=toolMenu]')
    await click('[data-do=versions]:visible')
    await wait(()=>!!$('#vGrid textarea'))
  }
  const open=async()=>{
    await click('footer [data-end=batch]')
    await wait(()=>!!$('#batchRows')&&!$('#batchRows').innerText.includes('正在检查'))
  }
  const exportGroup=async()=>{
    await click('footer [data-end=export]')
    await page.waitForFunction(()=>!!$('#batchFiles')&&!job,null,{timeout:65000})
  }
  await versions()
  const names=['海报','未选','渡口'], values=['海上灯火','保持原样','星河渡口']
  for(const [i,name] of names.entries()){
    if(i)await click('[data-do=vadd]')
    await page.locator('#vGrid [data-row="'+i+'"][data-k=name]').fill(name)
    await page.locator('#vGrid [data-row="'+i+'"][data-k=second]').fill(values[i])
  }
  await record('versions')
  await open()
  assert.ok(await page.isDisabled('footer [data-end=export]'))
  const base=await page.evaluate(()=>p.revision)
  await click('#batchRows [data-version="0"]')
  await click('#batchRows [data-version="2"]')
  await record('group')
  assert.ok(!await page.isDisabled('footer [data-end=export]'))
  const first=path.join(root,'01-海报.mp4')
  const normal=path.join(root,'02-渡口.mp4')
  if(scenario==='batchCancel'){
    await click('footer [data-end=export]')
    // Wait for the first receipt, then interrupt the remaining encode.
    const deadline=Date.now()+45000
    const receipt=path.join(root,'.frameweft','01-海报.json')
    while(!fs.existsSync(receipt)&&Date.now()<deadline)await page.waitForTimeout(20)
    const prior=digest(first)
    await click('footer [data-end=stop]')
    await wait(()=>!job && !!$('footer [data-end=check]'))
    await record('interrupted')
    assert.equal(digest(first),prior)
    await click('footer [data-end=check]')
    await wait(()=>!!$('#batchRows')&&!$('footer [data-end=export]').disabled)
    await exportGroup()
    assert.equal(digest(first),prior)
    assert.match(await page.innerText('#batchFiles'),/沿用已有文件/)
    assert.ok(fs.statSync(normal).size>1000)
    await record('resumed')
  }else{
    fs.writeFileSync(normal,'既有成片',{flag:'wx'})
    await exportGroup()
    assert.equal(fs.readFileSync(normal,'utf8'),'既有成片')
    const firstHash=digest(first)
    const other=fs.readdirSync(root).find(n=>/^02-渡口-.+\.mp4$/.test(n))
    assert.ok(other)
    await record('renamed')
    // Preserve the good alternate before simulating an outside change in
    // the private delivery folder. Both candidate paths are now occupied.
    fs.copyFileSync(path.join(root,other),path.join(shots,other),fs.constants.COPYFILE_EXCL)
    fs.appendFileSync(path.join(root,other),'外部修改')
    const altered=digest(path.join(root,other))
    await click('footer [data-end=""]')
    await page.keyboard.press('Control+s')
    await wait(()=>!state.dirty && !job)
    const saved=digest(source)
    await versions()
    await open()
    assert.deepEqual(await page.evaluate(()=>$$('#batchRows input:checked').map(x=>x.dataset.version)),['0','2'])
    await exportGroup()
    await record('partial')
    assert.match(await page.innerText('#batchFiles'),/沿用已有文件/)
    await click('[data-end=again]')
    await wait(()=>!!$('#batchRows')&&!$('footer [data-end=export]').disabled)
    assert.deepEqual(await page.evaluate(()=>$$('#batchRows input').map(x=>x.dataset.version)),['2'])
    await record('retry')
    await exportGroup()
    await record('retried')
    assert.equal(fs.readFileSync(normal,'utf8'),'既有成片')
    assert.equal(digest(path.join(root,other)),altered)
    assert.equal(digest(first),firstHash)
    assert.equal(digest(source),saved)
    const retried=await page.inputValue('#batchPath')
    assert.match(path.basename(retried),/^重试-/)
    assert.deepEqual(fs.readdirSync(retried).filter(n=>n.endsWith('.mp4')),['01-渡口.mp4'])
    assert.deepEqual(requests.filter(x=>x.op==='batch').at(-1).retryRows,[2])
  }
  assert.equal(await page.evaluate(()=>p.revision),base)
  assert.equal(requests.filter(x=>x.op==='edit').length,1)
  for(const r of requests.filter(x=>x.op==='batch'&&!x.retryRows))assert.deepEqual(r.languages,['海报','渡口'])
  await click('footer [data-end=""]')
  await page.keyboard.press('Control+s')
  await wait(()=>!state.dirty && !job)
  assert.deepEqual(JSON.parse(fs.readFileSync(source)).variants.map(r=>r.second),values)
  await record('saved')
}
async function outputFilmTest({page,wait,at,shot,click,shots}) {
  const fs=require('node:fs')
  const project=path.join(dataDir,'footage','edit.fw'), original=fs.readFileSync(project)
  const teaser=scenario==='outputTeaser',frame=teaser?60:66
  await at(frame)
  const start=await page.evaluate(()=>[T,p.revision,state.dirty,state.canUndo,sel])
  await page.keyboard.press('Control+e')
  await page.waitForFunction(t=>+$('#outMonitor canvas')?.dataset.frame===t && $('.frameStrip')?.dataset.ready,frame)
  assert.ok(await page.locator('.frameBand canvas').count()>3)
  const goto=async (selector,frame)=>{
    await click(selector)
    await page.waitForFunction(t=>+$('#outMonitor canvas').dataset.frame===t,frame)
  }
  const end=await page.evaluate(()=>dur()-1)
  await goto('#outStart',0)
  await goto('#outEnd',end)
  await goto('#outPrev',end-1)
  await page.locator('#outSeek').focus()
  await page.keyboard.press('Home')
  await wait(()=>$('#outMonitor canvas').dataset.frame==='0')
  await click('#outPlay')
  await wait(()=>+$('#outMonitor canvas').dataset.frame>=1)
  await click('#outPlay')
  await page.locator('#outScale').selectOption('1')
  await wait(()=>$('#outMonitor canvas').width===p.width)
  await click('#outWide')
  assert.ok(!await page.isVisible('.outputOptions'))
  await page.keyboard.press('Escape')
  await wait(()=>dlg.open && !dlg.matches('.outFocused'))
  await page.locator('#outScale').selectOption('fit')
  await click('#outReset')
  await page.waitForFunction(t=>+$('#outMonitor canvas')?.dataset.frame===t,frame)
  await click('#outChoose')
  await page.waitForFunction(()=>!!desk.delivery?.file,null,{timeout:60000})
  await page.mouse.move(4,4)
  await page.evaluate(()=>document.activeElement.blur())
  assert.match(await page.innerText('#outName'),teaser?/Meridian_Teaser/:/Meridian.*地名复核/)
  assert.match(await page.innerText('#outPath'),/中文版$/)
  assert.ok(await page.evaluate(()=>$('#outLocation').getAttribute('aria-label').includes($('#outPath').title)))
  await shot('delivery')
  const output=await page.evaluate(()=>({
    frame:desk.delivery.t, start:T, disabled:$('[data-end=render]').disabled, version:desk.delivery.language,
    thumbs:$$('.frameBand canvas').length, rendered:+$('#outMonitor canvas').dataset.frame,
    audio:$('#outBounds span').innerText, path:desk.delivery.file.path,
    warnings:$('#outFindings').innerText, marks:$$('.frameMarks button').length,
    bounds:['.outputStage','#outMonitor','.outputOptions','#dialog footer','.frameStrip'].map(s=>{
      const el=$(s),b=el.getBoundingClientRect()
      return [s,b.left,b.top,b.width,b.height,el.scrollWidth-el.clientWidth]
    }),
  }))
  fs.writeFileSync(path.join(shots,'output.json'),JSON.stringify(output,null,2))
  assert.ok(await page.evaluate(()=>{
    const dock=$('.outputOptions').getBoundingClientRect(),footer=$('#dialog footer').getBoundingClientRect()
    return Math.abs(dock.bottom-footer.top)<1 && $('[data-end=render]').offsetWidth>footer.width*.76
  }),'Settings must reach the export action, including at the compact height')
  const [viewportWidth,viewportHeight]=await page.evaluate(()=>[innerWidth,innerHeight])
  for(const [key,x,y,w,h,overflow] of output.bounds){
    assert.ok(x>=0 && y>=0 && x+w<=viewportWidth+.5 && y+h<=viewportHeight+.5,key)
    assert.ok(overflow<2,key+' overflow')
  }
  if(output.marks){
    await click('.frameMarks button')
    await wait(()=>+$('#outMonitor canvas').dataset.frame===desk.delivery.t)
    await shot('risk')
  }
  assert.ok(!fs.existsSync(output.path))
  if(teaser){
    assert.deepEqual([end,output.frame,output.rendered,output.disabled],[359,60,60,false])
    assert.equal(await page.evaluate(()=>p.clips.filter(c=>c.kind==='video').length),11)
    if(viewportWidth>=1500){
      await click('[data-end=render]')
      await page.waitForFunction(()=>!job && dlg.open && !!$('#outFile'),null,{timeout:240000})
      assert.match(await page.innerText('#dialog'),/360 帧/)
      assert.equal(path.resolve(await page.inputValue('#outFile')),path.resolve(output.path))
      assert.ok(fs.statSync(output.path).size>4096)
      fs.copyFileSync(output.path,path.join(shots,'Meridian_Teaser.mp4'),fs.constants.COPYFILE_EXCL)
      await shot('actual')
      await click('[data-end=ok]')
    }else await click('#outBack')
  }else await click('#outBack')
  assert.deepEqual(await page.evaluate(()=>[T,p.revision,state.dirty,state.canUndo,sel]),start)
  assert.deepEqual(fs.readFileSync(project),original)
}
async function outputTest({page,wait,at,shot,click,shots}) {
  const fs=require('node:fs'), file=path.join(dataDir,'first-24.mp4')
  const calls=[]
  page.on('request',r=>{
    if(r.method()!=='POST'||!r.url().endsWith('/api'))return
    const {op,base,range,language,token,crf,fast}=r.postDataJSON()
    if(['batch','export','chooseExport','check'].includes(op))
      calls.push({op,base,range,language,chosen:!!token,crf,fast})
  })
  const before=await page.evaluate(()=>[p.revision,state.dirty,state.canUndo,sel])
  await at(48)
  await page.keyboard.press('Control+e')
  await wait(()=>!!$('#outMonitor canvas')?.dataset.frame && !!desk.delivery)
  await shot('preview')
  if(scenario==='outputRisk'){
    const project=path.join(dataDir,'pier','pier.fw')
    const bytes=fs.readFileSync(project)
    await wait(()=>$('#outFindings')?.textContent && !$('#outFindings').textContent.includes('正在检查'))
    await shot('findings')
    const card=page.locator('#outFindings [data-locate][title*="第 47 帧"]').first()
    if(!await card.isVisible() && await page.isVisible('#outFindings details summary'))await click('#outFindings details summary')
    assert.ok(await card.isVisible(),await page.innerText('#outFindings'))
    await card.click()
    await wait(()=>$('#outMonitor canvas').dataset.frame==='47' && $('.frameStrip').dataset.ready)
    await shot('located')
    assert.ok(await page.locator('.frameMarks button').count())
    await page.selectOption('#outSpan','custom')
    await page.locator('#outFirst').fill('0')
    await page.locator('#outLast').fill('46')
    assert.equal(await page.locator('#outFindings [data-locate][title*="第 47 帧"]').count(),0)
    await shot('excluded')
    await click('#outBack')
    assert.deepEqual(await page.evaluate(()=>[p.revision,state.dirty,state.canUndo,sel]),before)
    assert.equal(await page.evaluate(()=>T),48)
    assert.deepEqual(fs.readFileSync(project),bytes)
    assert.ok(!calls.some(q=>['batch','export'].includes(q.op)))
    return
  }
  await page.selectOption('#outSpan','custom')
  await page.locator('#outLast').fill('23')
  await page.locator('#outFirst').fill('24')
  assert.ok(await page.isDisabled('[data-end=render]'))
  assert.match(await page.innerText('#outBounds'),/有效/)
  await page.locator('#outFirst').fill('0')
  await click('[data-preset="23"]')
  await wait(()=>$('#outMonitor canvas').dataset.frame==='23')
  await click('#outPrev')
  await wait(()=>$('#outMonitor canvas').dataset.frame==='22')
  await click('#outBack')
  assert.equal(await page.evaluate(()=>T),48)
  await page.keyboard.press('Control+e')
  await wait(()=>!!$('#outMonitor canvas')?.dataset.frame)
  assert.equal(await page.inputValue('#outLast'),'23')
  assert.equal(await page.inputValue('#exportCrf'),'23')
  assert.equal(await page.inputValue('#outSpan'),'custom')
  await click('#outChoose')
  await page.waitForFunction(()=>!!desk.delivery?.file,null,{timeout:60000})
  await wait(()=>!$('[data-end=render]').disabled)
  assert.equal(path.resolve(await page.evaluate(()=>desk.delivery.file.path)),path.resolve(file))
  assert.ok(!fs.existsSync(file))
  await shot('range')
  const blocker=Buffer.from('private test file')
  if(scenario==='outputConflict')fs.writeFileSync(file,blocker,{flag:'wx'})
  await click('[data-end=render]')
  if(scenario==='outputConflict'){
    await wait(()=>!job && dlg.open && dlg.innerText.includes('导出未完成'))
    assert.deepEqual(fs.readFileSync(file),blocker)
    await shot('refused')
    await click('[data-end=adjust]')
    await wait(()=>!!$('#outFirst'))
    assert.equal(await page.inputValue('#outLast'),'23')
    await page.keyboard.press('Escape')
  }else{
    await page.waitForFunction(()=>!job && dlg.open && !!$('#outFile'),null,{timeout:90000})
    const result=await page.innerText('#dialog')
    assert.match(result,/0–23 帧 · 24 帧/)
    assert.ok(await page.isEnabled('[data-movie=play]'))
    assert.ok(await page.isEnabled('[data-movie=reveal]'))
    // A negative receipt must fail before the OS can run an external app.
    assert.match(await page.evaluate(async()=>{
      try {await rpc('showExport',{receipt:'invalid-test-receipt',action:'reveal'});return ''}
      catch(e){return e.message}
    }),/回执/)
    assert.match(await page.evaluate(async()=>{
      try {await rpc('showExport',{receipt:'invalid-test-receipt',action:'play',path:$('#outFile').value});return ''}
      catch(e){return e.message}
    }),/回执/)
    assert.equal(path.resolve(await page.inputValue('#outFile')),path.resolve(file))
    assert.ok(fs.statSync(file).size>4096)
    fs.writeFileSync(path.join(shots,'result.txt'),result)
    fs.copyFileSync(file,path.join(shots,'first-24.mp4'),fs.constants.COPYFILE_EXCL)
    await shot('actual')
    await click('[data-end=ok]')
  }
  fs.writeFileSync(path.join(shots,'requests.json'),JSON.stringify(calls,null,2))
  const renders=calls.filter(q=>q.op==='export'||q.op==='batch')
  assert.equal(renders.length,1)
  assert.equal(renders[0].op,'export')
  assert.ok(renders[0].chosen)
  assert.deepEqual(renders[0].range,[0,24])
  assert.equal(renders[0].crf,23)
  assert.deepEqual(await page.evaluate(()=>[p.revision,state.dirty,state.canUndo,sel]),before)
}
async function projectShelfTest({page,wait,shot,click,shots}) {
  const fs=require('node:fs'), shelf=path.join(dataDir,'shelf')
  const source=path.basename(process.env.FRAMEWEFT_UI_FOOTAGE)
  const files=fs.readdirSync(shelf).filter(f=>f.endsWith('.fw') && f!==source)
    .sort((a,b)=>Number(b.includes('预告剪辑'))-Number(a.includes('预告剪辑'))||a.localeCompare(b)).concat(source)
  assert.ok(files.length>=3)
  const entries=files.map(f=>({file:path.join(shelf,f),data:fs.readFileSync(path.join(shelf,f))}))
  await wait(()=>document.body.matches('.blank') && !!desk.copies && !!$('.startShell'))
  for(const item of entries) {
    await page.evaluate(f=>window.importPaths([f]),item.file)
    await wait(()=>!!state.path && !sourceCheck?.busy && !rendering && !pending &&
      recentProjects()[0]?.image?.startsWith('data:image/jpeg;'))
    assert.equal(await page.evaluate(()=>state.path.toLowerCase()),item.file.toLowerCase())
    if(item.file.includes('预告剪辑')){
      await page.evaluate(()=>seek(60))
      await wait(()=>!pending&&!rendering && +$('#canvas').dataset.frame===60)
      await page.keyboard.press('Control+s')
      await wait(()=>!job && recentProjects()[0]?.coverAt===60)
      item.saved=fs.readFileSync(item.file)
      const check=JSON.parse(item.saved),prior=JSON.parse(item.data)
      assert.equal(check.revision,prior.revision)
      assert.deepEqual(check.clips,prior.clips)
      assert.deepEqual(check.assets,prior.assets)
    }
    await page.keyboard.press('Control+n')
    await wait(()=>dlg.open && !!$('#newName'))
    await click('[data-end=go]')
    await wait(()=>document.body.matches('.blank') && !dlg.open && !!$('.recentOpen'))
  }
  const records=await page.evaluate(()=>recentProjects().map(({path,image,...metadata})=>({...metadata,cover:image?.length})))
  fs.writeFileSync(path.join(shots,'shelf.json'),JSON.stringify(records,null,2))
  assert.equal(records.length,entries.length)
  assert.ok(records.every(r=>r.cover>128 && r.duration))
  if(source==='Meridian.fw')assert.ok(records[0].coverAt>0 && records[0].cover>15000,'Avoid the black lead-in')
  await page.locator('.recentGrid .starRecent').first().focus()
  await page.keyboard.press('Space')
  await page.mouse.move(4,4)
  await wait(()=>recentProjects().filter(r=>r.favorite).length===1)
  await page.evaluate(()=>document.activeElement.blur())
  await shot('grid')
  assert.ok(await page.evaluate(()=>$('.projectsBody').scrollWidth<=$('.projectsBody').clientWidth))
  await click('#shelfList')
  await page.locator('#recentOrder').selectOption('name')
  assert.equal(await page.locator('.recentGrid .recentItem').count(),entries.length)
  await shot('list')
  await click('#starFilter')
  assert.equal(await page.locator('.recentOpen').count(),1)
  await click('.starRecent')
  assert.ok(await page.locator('#emptyRecent').isVisible())
  await click('#sampleFilter')
  await page.keyboard.press('Control+f')
  await page.keyboard.insertText('码头')
  assert.equal(await page.locator('.sampleShot:visible').count(),1)
  await click('#recentFilter')
  await click('#shelfGrid')
  await click('.recentMore')
  assert.equal(await page.locator('#menu [role=menuitem]').count(),3)
  await page.keyboard.press('End')
  await page.keyboard.press('Enter')
  await wait(()=>$('#menu').hidden)
  assert.equal(await page.locator('.recentItem').count(),entries.length-1)
  await click('[data-do=studioSettings]')
  await page.locator('#startMotion').selectOption('reduce')
  await click('[data-end=ok]')
  assert.ok(await page.evaluate(()=>lowMotion()))
  await click('[data-do=shortcuts]')
  await wait(()=>dlg.open && !!$('.studioShortcuts'))
  await page.keyboard.press('Escape')
  for(const item of entries){
    assert.deepEqual(fs.readFileSync(item.file),item.saved||item.data)
    assert.deepEqual(fs.readFileSync(path.join(path.dirname(process.env.FRAMEWEFT_UI_FOOTAGE),path.basename(item.file))),item.data)
  }
}
async function projectsTest({page,wait,at,shot,click}) {
  const fs=require('node:fs')
  const file=path.join(dataDir,'pier','pier.fw'), bytes=fs.readFileSync(file)
  await wait(()=>document.body.matches('.blank') && !!desk.copies && !!$('.startShell'))
  if(scenario==='recovery'){
    const recovery=path.join(dataDir,'recovery.autosave')
    await click('.startRecovery')
    await wait(()=>dlg.open && !!$('#copyList input:checked'))
    await shot('choice')
    await click('[data-end=restore]')
    await wait(()=>!dlg.open && p.clips.length>0 && !sourceCheck?.busy)
    assert.ok(await page.evaluate(()=>!state.path && state.dirty && !state.canUndo && !state.missing.length))
    assert.deepEqual(fs.readFileSync(recovery),bytes)
    await shot('recovered')
  } else {
    const home=async()=>{
      await page.keyboard.press('Control+n')
      await wait(()=>dlg.open && !!$('#newName'))
      await click('[data-end=go]')
      await wait(()=>document.body.matches('.blank') && !dlg.open)
    }
    await shot('first-open')
    assert.equal(await page.locator('.sampleShot').count(),3)
    await click('.sampleShot[data-do=pierDemo]')
    await wait(()=>state.demo && T===48 && current()?.param==='second')
    await home()
    await page.evaluate(f=>window.importPaths([f]),file)
    await wait(()=>!!state.path && !sourceCheck?.busy)
    await at(48)
    const second=JSON.parse(bytes).clips.find(q=>q.param==='second')
    await click('#sheet .clip[data-id="'+second.id+'"]')
    await at(51)
    await wait(()=>!rendering && !pending)
    await page.keyboard.press('Control+s')
    await wait(()=>recentProjects()[0]?.view?.t===51)
    await home()
    await wait(()=>!!$('.recentOpen'))
    assert.ok(await page.evaluate(()=>$('#toast').hidden))
    await click('.starRecent')
    await click('#starFilter')
    await page.keyboard.press('Control+f')
    await wait(()=>document.activeElement===$('#recentSearch'))
    await page.keyboard.insertText('not-present')
    assert.ok(await page.isVisible('#emptyRecent'))
    await page.locator('#recentSearch').fill('')
    await shot('recent')
    await click('.recentOpen')
    await wait(()=>T===51 && current()?.param==='second' && !state.dirty && !state.canUndo)
    await shot('resume')
    await home()
    await page.evaluate(f=>window.importPaths([f]),path.join(dataDir,'pier','pier.mp4'))
    await wait(()=>!job && p.clips.some(c=>c.kind==='video'))
    assert.equal(await page.evaluate(()=>p.clips.filter(isType).length),0)
    await shot('video')
  }
  assert.deepEqual(fs.readFileSync(file),bytes)
}
async function workspaceTest({page,wait,shot,click,shots}) {
  const fs=require('node:fs'), evidence={}
  const step=async key=>{
    const data=await page.evaluate(()=>{
      const rect=node=>{
        const r=node.getBoundingClientRect()
        return [r.left,r.top,r.width,r.height].map(Math.round)
      }
      const onScreen=el=>{
        const [x,y,w,h]=rect(el)
        return x>=0 && y>=0 && w>0 && h>0 && x+w<=innerWidth+1 && y+h<=innerHeight+1
      }
      return {
        t:T,sel,revision:p.revision,dirty:state.dirty,mode,
        viewport:[innerWidth,innerHeight],screen:[screen.width,screen.height],dpr:devicePixelRatio,scale:visualViewport.scale,
        frame:rect($('#screen')),side:rect($('#inspector')),timeline:rect($('#sequence')),rail:rect($('#rail')),
        box:$('#handles .box') && rect($('#handles .box')),near:rect($('#nearby')),
        overflow:['#tools','#edits','#rail','#controls','#transport'].filter(s=>$(s).scrollWidth>$(s).clientWidth+1),
        unreachable:$$('#rail button,#nearby button,#tools button').filter(n=>!onScreen(n)).map(n=>n.dataset.do),
      }
    })
    evidence[key]=data
    fs.writeFileSync(path.join(shots,'workspace.json'),JSON.stringify(evidence,null,2))
    await shot(key)
    return data
  }
  await wait(()=>!$('#nearby').hidden && !rendering && !pending && !desk.pending)
  const initial=await step('wide')
  const native=process.env.FRAMEWEFT_UI_NATIVE==='1'
  for(const [width,height] of (native?[initial.viewport]:[[1600,1000],[1366,768],[940,620]])) {
    if(!native)await page.setViewportSize({width,height})
    await page.evaluate(()=>new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r))))
    const s=await step(width+'x'+height)
    assert.equal(s.sel,initial.sel)
    assert.deepEqual(s.viewport,[width,height])
  }
  for(const s of Object.values(evidence)){
    assert.ok(Math.abs(s.frame[2]/s.frame[3]-16/9)<.01)
    assert.ok(s.near[1]+s.near[3]<s.box[1] || s.near[1]>s.box[1]+s.box[3])
    assert.deepEqual(s.unreachable,[])
    assert.deepEqual(s.overflow,[])
  }
  await click('#nearby [data-do=editHere]')
  await wait(()=>!!typeSession)
  await page.keyboard.press('Escape')
  await wait(()=>!typeSession)
  await click('#rail [data-do=tab-layers]')
  await wait(()=>tab==='layers' && $('#library').offsetWidth>0)
  await step('layers')
  await click('#rail [data-do=tab-layers]')
  await wait(()=>getComputedStyle($('#library')).visibility==='hidden')
  await click('#edits [data-do=trackMenu]')
  await click('#menu [data-do=trackVisibility]')
  await wait(()=>$$('.lane').length===p.tracks)
  await click('#edits [data-do=trackMenu]')
  await click('#menu [data-do=trackVisibility]')
  await wait(()=>$$('.lane').length===2)
  for(const [key,next] of [['i','pick'],['v','select'],['r','patch'],['v','select']]){
    await page.keyboard.press(key)
    assert.equal(await page.evaluate(()=>mode),next)
  }
  await page.keyboard.press('f')
  await wait(()=>document.body.matches('.focus'))
  await page.keyboard.press('f')
  await wait(()=>!document.body.matches('.focus'))
  await page.keyboard.press('ArrowLeft')
  await wait(()=>T===47)
  await page.keyboard.press('ArrowRight')
  await wait(()=>T===48)
  await page.keyboard.press('Control+f')
  await wait(()=>dlg.open && !!$('#spanStart'))
  await page.keyboard.press('Escape')
  await wait(()=>!dlg.open)
  await page.keyboard.press('s')
  assert.equal(await page.evaluate(()=>snap),false)
  await page.keyboard.press('s')
  await page.keyboard.press('Shift+z')
  assert.ok(await page.evaluate(()=>snap && autoFit))
  await page.keyboard.press('t')
  await wait(()=>state.dirty && current()?.text==='新文字')
  await page.keyboard.press('Escape')
  await page.keyboard.press('Control+z')
  await wait(()=>!state.dirty && state.canRedo)
  await page.keyboard.press('Control+b')
  await wait(()=>state.dirty && p.clips.some(c=>c.start===48))
  await page.keyboard.press('Control+z')
  await wait(()=>!state.dirty)
  assert.equal(await page.evaluate(()=>p.revision),initial.revision)
}
// Check actual WebView2 events, visual state and project revisions separately.
// Time events inside WebView2 to the actual putImageData completion and
// following animation frame. No CDP round trips or disk captures in a sample.
// The timer is installed only in a fresh test WebView. Do not replace the
// renderer or event ordering. Measure through the canvas write and record the
// following animation callback separately from the JS-side request start.
function watchStudioTiming() {
  const cv=$('#canvas'),timer=window.timing={rows:[],next:null,calls:[]}
  const request=window.fetch
  window.fetch=function(url,options){
    const at=performance.now()
    const result=request.apply(this,arguments)
    if(url==='/canvas'||url==='/api'){
      const body=JSON.parse(options.body)
      if(!['frame','edit'].includes(body.op))return result
      const item={at,op:body.op,t:body.t,id:body.ticket,draft:body.draft?.op,quality:body.quality}
      timer.calls.push(item)
      if(timer.next){
        if(item.op==='frame')timer.next.request=at-timer.next.begin
        else timer.next.edit=at-timer.next.begin
      }
    }
    return result
  }
  const record=(e,type)=>{
    if(e.type==='pointermove'&&(!e.buttons||!dragging))return
    if(e.type==='input'&&e.target!==$('#tyCopy'))return
    if(e.type==='pointerup'&&!dragging)return
    const row={type,frame:T,begin:performance.now()}
    timer.next=row
    timer.rows.push(row)
  }
  for(const [key,name] of [['pointermove','drag'],['pointerup','release'],['input','letter']])
    addEventListener(key,e=>record(e,name),true)
  new MutationObserver(()=>{
    const row=timer.next
    if(!row || row.canvas!=null || row.request==null)return
    if(timer.scrub && (row.type==='drag')===$('#seekHint').hidden)return
    row.canvas=performance.now()-row.begin
    row.fromRequest=row.canvas-row.request
    row.target=T
    row.shown=+cv.dataset.frame
    row.buffer=[cv.width,cv.height]
    row.revision=p.revision
    requestAnimationFrame(()=>{row.refresh=performance.now()-row.begin})
  }).observe(cv,{attributes:true,attributeFilter:['data-frame']})
  return {source:[p.width,p.height],view:[innerWidth,innerHeight],dpr:devicePixelRatio}
}
function timingStats(rows,types){
  const stats={}
  for(const type of types){
    const selected=rows.filter(r=>r.type===type)
    assert.equal(selected.length,26)
    if(type!=='drag')assert.ok(selected.every(r=>r.shown===r.target))
    const sample=key=>{
      const sorted=selected.slice(1).map(r=>r[key]).sort((a,b)=>a-b)
      assert.ok(sorted.every(Number.isFinite))
      return {first:selected[0][key],p50:sorted[12],p95:sorted[23],max:sorted[24]}
    }
    stats[type]={count:selected.length,canvas:sample('canvas'),refresh:sample('refresh'),
      request:sample('request'),fromRequest:sample('fromRequest')}
  }
  return stats
}

async function layerLatency({page,wait,shot,shots},plane=false){
  const fs=require('node:fs'), file=path.join(dataDir,'footage','edit.fw'), original=fs.readFileSync(file)
  const settled=()=>wait(()=>!dragging && !rendering && !pending && !!$('#handles .box,.plane-center'))
  await settled()
  const selector=plane?'.plane-center':'#handles .box'
  const center=async()=>{
    const r=await page.locator(selector).first().boundingBox()
    return [r.x+r.width*.5,r.y+r.height*.5]
  }
  const snapshot=()=>page.evaluate(()=>({id:sel,t:T,text:current().text,version:p.revision,
    dirty:state.dirty,undo:state.canUndo,redo:state.canRedo,xy:[keyAt(current(),'x'),keyAt(current(),'y')]}))
  const base=await snapshot()
  const [x,y]=await center()
  await page.mouse.move(x,y)
  await page.mouse.down()
  await page.keyboard.down('Shift')
  await page.mouse.move(x+16,y-6,{steps:5})
  await wait(()=>dragging && !$('#moveReadout').hidden && !rendering && !pending)
  const [,aligned]=await center()
  assert.ok(Math.abs(aligned-y)<1.5)
  await shot('hold')
  await page.keyboard.up('Shift')
  await page.keyboard.press('Escape')
  await page.mouse.up()
  await settled()
  assert.deepEqual(await snapshot(),base)
  await shot('cancel')
  const monitor=await page.evaluate(watchStudioTiming)
  const states=[base]
  for(let i=0;i<26;i++){
    const [x,y]=await center()
    const sign=i%2===0?1:-1
    await page.mouse.move(x,y)
    await page.mouse.down()
    await wait(()=>dragging)
    await page.mouse.move(x+sign*8,y+sign*3)
    await wait(()=>timing.next?.type==='drag' && timing.next.refresh!=null && !rendering)
    await page.mouse.up()
    await wait(()=>timing.next?.type==='release' && timing.next.refresh!=null && !rendering && !pending)
    const now=await snapshot(),prior=states.at(-1)
    assert.equal(now.id,base.id)
    assert.equal(now.t,base.t)
    assert.notEqual(now.version,prior.version)
    assert.ok(now.undo && now.dirty && !now.redo)
    assert.notDeepEqual(now.xy,prior.xy)
    states.push(now)
    if(i===0)await shot('moved')
  }
  const {rows,calls}=await page.evaluate(()=>window.timing)
  const stats=timingStats(rows,['drag','release'])
  fs.writeFileSync(path.join(shots,'latency.json'),JSON.stringify({monitor,stats,states,rows,calls},null,2))
  assert.equal(calls.filter(r=>r.op==='edit').length,26)
  assert.ok(rows.every(r=>r.target===r.shown && r.target===base.t))
  assert.deepEqual(rows.filter(r=>r.type==='release').map(r=>r.revision),states.slice(1).map(s=>s.version))
  await page.keyboard.press('Control+z')
  await page.waitForFunction(v=>p.revision===v && !pending && !rendering,states.at(-2).version)
  await shot('undo')
  assert.deepEqual(fs.readFileSync(file),original)
}

async function studioLatency({page,wait,shots}){
  const fs=require('node:fs')
  const file=path.join(dataDir,'footage','edit.fw'),bytes=fs.readFileSync(file)
  const start=await page.evaluate(()=>[p.revision,state.canUndo,state.dirty,sel])
  const actions=[]
  page.on('request',r=>{
    if(r.method()==='POST' && r.url().endsWith('/api'))actions.push(r.postDataJSON().op)
  })
  await wait(()=>!job && !rendering && !pending && !inFlight)
  const monitor=await page.evaluate(watchStudioTiming)
  Object.assign(monitor,await page.evaluate(()=>{
    window.timing.scrub=true
    const ruler=$('#ruler').getBoundingClientRect()
    return {x:$('#sheet').getBoundingClientRect().left+gutter(),ppf,y:ruler.top+ruler.height/2}
  }))
  const x=t=>monitor.x+t*monitor.ppf
  const settled=(type,n)=>page.waitForFunction(([type,n])=>{
    const row=window.timing.next
    return row?.type===type && row.refresh!=null && row.target===n
  },[type,n],{timeout:8000})
  let prev=48
  for(const frame of [7,64,29,79,33,86,18,55,11,57,80,49,22,66,29,7,33,79,18,55,11,57,80,49,22,48]){
    await page.mouse.move(x(prev),monitor.y)
    await page.mouse.down()
    await wait(()=>dragging && !rendering && !pending)
    await page.mouse.move(x(frame),monitor.y)
    await settled('drag',frame)
    await page.mouse.up()
    await settled('release',frame)
    await wait(()=>!dragging && !rendering && !pending && letterHitKey===p.revision+':'+T)
    prev=frame
  }
  await page.locator('#content').fill('夜曲')
  await wait(()=>typeSession && $('#tyStatus').textContent.includes('未应用') && !rendering && !pending)
  await page.locator('#tyHan select').selectOption('Noto Serif SC')
  await wait(()=>$('#tyFonts').textContent.includes('Noto Serif SC') && !pending && !rendering)
  actions.length=0
  for(let i=0;i<26;i++){
    const word=['夜色','夜幕','夜航','夜曲'][i%4]
    await page.locator('#tyCopy').focus()
    await page.keyboard.press('Control+a')
    await page.keyboard.insertText(word)
    await settled('letter',48)
    await wait(()=>!rendering && !pending)
    assert.equal(await page.inputValue('#tyInput'),word)
  }
  const {rows,calls}=await page.evaluate(()=>window.timing)
  const stats=timingStats(rows,['drag','release','letter'])
  fs.writeFileSync(path.join(shots,'latency.json'),JSON.stringify({monitor,stats,rows,actions,calls},null,2))
  assert.ok(!actions.some(name=>['edit','save','saveAs'].includes(name)))
  await page.keyboard.press('Escape')
  await wait(()=>!typeSession && !rendering && !pending)
  assert.deepEqual(await page.evaluate(()=>[p.revision,state.canUndo,state.dirty,sel]),start)
  assert.deepEqual(fs.readFileSync(file),bytes)
}
async function studioMotionTest({page,wait,shot,click,shots}) {
  const fs=require('node:fs'), trace={}
  const measure=async key=>{
    trace[key]=await page.evaluate(()=>{
      const rectangle=s=>{
        const el=$(s)
        if(!el?.getClientRects().length)return null
        const r=el.getBoundingClientRect()
        return [r.x,r.y,r.width,r.height].map(Math.round)
      }
      return {viewport:[innerWidth,innerHeight],dpr:devicePixelRatio,
        family:getComputedStyle(document.body).fontFamily,fonts:Array.from(document.fonts,f=>[f.family,f.status]),
        current:sel,t:T,rev:p.revision,dirty:state.dirty,undo:state.canUndo,redo:state.canRedo,
        box:rectangle('#handles .box'),near:rectangle('#nearby'),screen:rectangle('#screen'),
        field:rectangle('#content'),title:rectangle('#project'),notice:rectangle('#toast'),
        msg:$('#toast').hidden?'':$('#toast').innerText,
        motion:window.studioTrace.map(o=>({...o})),
      }
    })
    fs.writeFileSync(path.join(shots,'motion.json'),JSON.stringify(trace,null,2))
    return trace[key]
  }
  await page.emulateMedia({reducedMotion:'no-preference'})
  await page.evaluate(async()=>{
    await document.fonts.ready
    window.studioTrace=[]
    const play=Element.prototype.animate
    Element.prototype.animate=function(frames,options){
      window.studioTrace.push({id:this.id,ms:options?.duration,start:performance.now()})
      return play.apply(this,arguments)
    }
  })
  await wait(()=>!!$('#handles .box')&&!rendering&&!pending)
  const base=await measure('initial')
  for(const f of ['Inter','Frameweft Mono'])
    assert.ok(base.fonts.some(([n,status])=>n.replaceAll('"','')===f && status==='loaded'),f)
  const [x,y,w,h]=base.box
  const center=[x+w/2,y+h/2]
  const cancelDrag=async(locator,dx,dy)=>{
    const r=await page.locator(locator).first().boundingBox()
    await page.mouse.move(r.x+r.width*.5,r.y+r.height*.5)
    await page.mouse.down()
    await page.mouse.move(r.x+r.width*.5+dx,r.y+r.height*.5+dy,{steps:6})
    await wait(()=>dragging&&!$('#moveReadout').hidden)
    await shot(locator.includes('handles')?'move-object':'move-time')
    await page.keyboard.press('Escape')
    await page.mouse.up()
    await wait(()=>!dragging&&$('#moveReadout').hidden&&!pending&&!rendering)
    const back=await measure('escape'+locator)
    assert.deepEqual([back.rev,back.current,back.t,back.dirty,back.undo],[base.rev,base.current,base.t,false,false])
    assert.deepEqual(back.box,base.box)
  }
  await cancelDrag('#handles .box',42,-22)
  await cancelDrag('#sheet .clip.chosen',38,0)
  const clear=async()=>{
    const viewer=await page.locator('#viewer').boundingBox()
    await page.mouse.click(viewer.x+2,viewer.y+2)
    await wait(()=>!sel)
  }
  await clear()
  await page.mouse.move(...center)
  await wait(()=>!$('#wordHover').hidden)
  await shot('hover')
  await page.mouse.click(...center)
  await wait(()=>!!sel&&!$('#nearby').hidden)
  const entered=await measure('select')
  for(const [id,ms] of [['wordHover',100],['controls',140],['nearby',120]]){
    assert.ok(entered.motion.some(e=>e.id===id&&e.ms===ms),id)
  }
  await click('#nearby [data-do=editHere]')
  await wait(()=>!!typeSession)
  await page.locator('#tyCopy').fill('夜曲')
  await wait(()=>$('#tyStatus').textContent.includes('未应用')&&!rendering&&!pending)
  await click('#tySave')
  await wait(()=>!typeSession&&state.dirty&&!$('#toast').hidden)
  await page.locator('#toast button').hover()
  await page.waitForTimeout(2900)
  const held=await measure('held')
  assert.ok(held.msg.includes('撤销')&&held.notice)
  assert.ok(Math.abs(held.title[0]+held.title[2]/2-base.viewport[0]/2)<1)
  await click('#toast button')
  await wait(()=>!state.dirty&&state.canRedo&&!$('#toast').hidden)
  const undone=await measure('undo')
  assert.equal(undone.rev,base.rev)
  assert.match(undone.msg,/已撤销/)
  await page.mouse.move(4,4)
  await wait(()=>$('#toast').hidden)
  await page.emulateMedia({reducedMotion:'reduce'})
  await page.evaluate(()=>{window.studioTrace.length=0})
  await clear()
  await page.mouse.move(...center)
  await page.mouse.click(...center)
  await wait(()=>!!sel)
  await page.keyboard.press('Control+y')
  await wait(()=>state.dirty&&!$('#toast').hidden)
  const reduced=await measure('reduced')
  assert.deepEqual(reduced.motion,[])
  await page.keyboard.press('Control+z')
  await wait(()=>!state.dirty)
}

// Record only this instance's WebView. The test never captures the rest of
// the desktop, writes a user's clipboard, or injects cues into the product.
// Capture the Studio WebView only. Screenshots and performance measurements
// use the ordinary, unrecorded path unless a separate take is requested.
async function recordStudio(page,shots) {
  const fs=require('node:fs'),output=path.join(shots,'capture')
  fs.mkdirSync(output)
  const cdp=await page.context().newCDPSession(page)
  const takes={snapshots:[],frames:[]}
  const mark=async action=>{
    takes.snapshots.push({action,time:Date.now(),...await page.evaluate(()=>({
      t:T,sel,word:current()?.text,revision:p.revision,dirty:state.dirty,playing,original,
      preview:$('#tyCopy')?.value,msg:$('#toast').hidden?'':$('#toast').innerText,
      viewport:[innerWidth,innerHeight,devicePixelRatio],
    }))})
  }
  const at=async ms=>page.waitForTimeout(Math.max(0,takes.start+ms-Date.now()))
  cdp.on('Page.screencastFrame',f=>{
    const name='frame-'+String(takes.frames.length).padStart(5,'0')+'.jpg'
    cdp.send('Page.screencastFrameAck',{sessionId:f.sessionId}).catch(()=>{})
    takes.frames.push({name,t:f.metadata.timestamp,received:Date.now()})
    fs.writeFileSync(path.join(output,name),Buffer.from(f.data,'base64'))
  })
  await page.evaluate(()=>{
    const points=window.studioPointerTrace=[]
    for(const event of ['pointermove','pointerdown','pointerup','pointerleave','pointercancel'])
      addEventListener(event,e=>{
        if(e.type==='pointerleave' && e.target!==document.documentElement)return
        points.push([Date.now(),Math.round(e.clientX),Math.round(e.clientY),e.type.slice(7)])
      },true)
  })
  takes.start=Date.now()
  await cdp.send('Page.startScreencast',{format:'jpeg',quality:97,everyNthFrame:1})
  async function stop(){
    takes.end=Date.now()
    await cdp.send('Page.stopScreencast')
    await cdp.detach()
    takes.points=await page.evaluate(()=>window.studioPointerTrace)
    fs.writeFileSync(path.join(shots,'reel.json'),JSON.stringify(takes,null,2))
  }
  return {mark,at,takes,stop}
}

async function studioReel({page,wait,click,shots}){
  await wait(()=>!rendering && !pending && !!$('#handles .box') && !inFlight)
  const b=await page.locator('#handles .box').boundingBox(),viewer=await page.locator('#viewer').boundingBox()
  await page.mouse.click(viewer.x+2,viewer.y+2)
  await wait(()=>!sel && !rendering && !inFlight)
  const x=b.x+b.width*.5,y=b.y+b.height*.5
  const {mark,at,takes,stop}=await recordStudio(page,shots)
  try{
    await mark('paused')
    await at(1380)
    await page.mouse.move(x,y,{steps:16})
    await wait(()=>!$('#wordHover').hidden)
    await mark('hover')
    await at(2680)
    await page.mouse.click(x,y)
    await wait(()=>!!sel&&!$('#nearby').hidden)
    await mark('selected')
    await at(4120)
    await click('#nearby [data-do=editHere]')
    await wait(()=>!!typeSession)
    await at(4650)
    await page.keyboard.press('Control+a')
    await page.keyboard.insertText('夜曲')
    await wait(()=>$('#tyCopy').value==='夜曲' && $('#tyStatus').textContent.includes('未应用'))
    await at(5220)
    await page.locator('#tyHan select').selectOption('Noto Serif SC')
    await wait(()=>$('#tyFonts').textContent.includes('Noto Serif SC')&&!pending&&!rendering)
    await mark('draft')
    await at(6700)
    await click('#tySave')
    await wait(()=>!typeSession&&state.dirty&&!$('#toast').hidden)
    await mark('applied')
    await at(8120)
    await page.keyboard.press('Control+z')
    await wait(()=>state.canRedo&&!state.dirty&&!$('#toast').hidden)
    await mark('undo')
    await at(10140)
    await page.keyboard.press('Control+y')
    await wait(()=>state.dirty&&!$('#toast').hidden)
    await mark('redo')
    await at(11800)
    await page.keyboard.press('o')
    await wait(()=>original&&!rendering)
    await mark('source')
    await at(13250)
    await page.keyboard.press('o')
    await wait(()=>!original&&!rendering)
    await mark('composite')
    await at(14600)
    await page.keyboard.press('Space')
    await wait(()=>playing)
    await mark('play')
    await at(16500)
    await mark('end')
    assert.ok(takes.frames.length>20)
    assert.equal(takes.snapshots.find(q=>q.action==='undo').revision,takes.snapshots[0].revision)
    assert.equal(takes.snapshots.find(q=>q.action==='redo').word,'夜曲')
  }finally{await stop()}
}

async function draftTest({page,wait,at,hit,shot,click,shots}) {
  const fs=require('node:fs')
  const file=path.join(dataDir,'footage','edit.fw')
  const startBytes=fs.readFileSync(file)
  const title=JSON.parse(startBytes).clips.find(c=>c.kind==='text')
  await page.evaluate(()=>{
    window.draftPointers=[]
    for(const event of ['pointerdown','pointerup','pointermove','pointercancel','dblclick'])
      window.addEventListener(event,e=>{
        if(event==='pointermove'&&!dragging)return
        window.draftPointers.push([e.type,e.pointerId,e.buttons,e.clientX,e.clientY,sel])
      },true)
  })
  const seekTitle=async()=>{
    await at(48)
    await wait(()=>letterHitKey===p.revision+':'+T)
    const point=await page.evaluate(id=>{
      const g=geom(clip(id));return [g.x,g.y]
    },title.id)
    await hit(...point,false)
    await page.waitForFunction(id=>sel===id && !!$('#content'),title.id)
    return point
  }
  const point=await seekTitle()
  if(scenario==='workspace')return workspaceTest({page,wait,shot,click,shots})
  if(scenario==='layerLatency')return layerLatency({page,wait,shot,shots})
  if(scenario==='studioLatency')return studioLatency({page,wait,shots})
  if(scenario==='studioMotion')return studioMotionTest({page,wait,shot,click,shots})
  if(scenario==='studioReel')return studioReel({page,wait,click,shots})
  const writes=[], evidence={}
  page.on('request',r=>{
    if(r.method()==='POST' && r.url().endsWith('/api')){
      const b=r.postDataJSON()
      if(b.op==='edit')writes.push(b)
    }
  })
  const snap=async key=>{
    const data=await page.evaluate(()=>({
      t:T, frame:+$('#canvas').dataset.frame, sel, word:current()?.text, revision:p.revision, dirty:state.dirty,
      undo:state.canUndo,redo:state.canRedo,turn:state.editTurn,typing:!!typeSession,
      draft:$('#tyCopy')?.value,mirror:$('#tyInput')?.value,local:!!$('.clip.textDraft'),view:original,
      focus:document.activeElement.id,status:$('#tyStatus')?.innerText,
      pose:current() && ['x','y','scale','angle','align'].map(k=>k==='align'?current().align:keyAt(current(),k)),
      fonts:$('#tyFonts')?.textContent,
      toast:$('#toast').hidden?'':$('#toast').innerText, error:$('#tyAlert')?.innerText,
    }))
    evidence[key]={...data,writes:writes.length}
    fs.writeFileSync(path.join(shots,'draft.json'),JSON.stringify({evidence,writes},null,2))
    await shot(key)
    return data
  }
  const ready=()=>wait(()=>typeSession && $('#tyStatus')?.innerText.includes('未应用') && !rendering && !pending)
  const initial=await snap('selected')
  const replace=async text=>{
    await page.keyboard.press('Control+a')
    await page.keyboard.insertText(text)
  }
  if(scenario==='editHistory'){
    const inspect=async key=>{
      await click('#history [data-do=editHistory]')
      await wait(()=>dlg.open && !!$('.editRange'))
      const ui=await page.evaluate(()=>({
        rows:$$('.editRecords li').map(li=>[li.querySelector('.cut')?.innerText,li.classList.contains('undone')]),
        canUndo:!$('[data-end=undo]').disabled,canRedo:!$('[data-end=redo]').disabled,
        current:$('.editRecords [aria-current] .cut')?.innerText,
      }))
      const captured=await snap(key)
      assert.equal(ui.canUndo,captured.undo)
      assert.equal(ui.canRedo,captured.redo)
      return ui
    }
    const changeWord=async text=>{
      await page.locator('#content').fill(text)
      await ready()
      await page.keyboard.press('Control+Enter')
      await page.waitForFunction(word=>!typeSession && current()?.text===word && !rendering,text)
    }
    const empty=await inspect('empty')
    assert.deepEqual(empty.rows,[])
    await page.keyboard.press('Escape')
    await wait(()=>!dlg.open && document.activeElement.dataset.do==='editHistory')
    await page.locator('#content').fill('取消这一次')
    await ready()
    await click('[data-do=editHistory]')
    await wait(()=>dlg.open && !!$('[data-end=drop]'))
    await click('[data-end=drop]')
    await wait(()=>dlg.open && !!$('.editRange'))
    assert.equal(await page.locator('.editRecords li').count(),0)
    await page.keyboard.press('Escape')
    await changeWord('夜曲')
    await changeWord('小夜曲')
    const first=title.text+' → 夜曲', second='夜曲 → 小夜曲'
    const pair=await inspect('pair')
    assert.deepEqual(pair.rows,[[second,false],[first,false]])
    assert.equal(pair.current,second)
    await click('[data-end=undo]')
    await wait(()=>!dlg.open && current().text==='夜曲' && !rendering && document.activeElement.dataset.do==='editHistory')
    assert.match((await snap('undo1')).toast,/已撤销.*「夜曲」/)
    await page.keyboard.press('Control+z')
    await wait(()=>state.canRedo && !state.canUndo && !rendering)
    const reverted=await snap('undo2')
    assert.equal(reverted.revision,initial.revision)
    assert.ok(reverted.toast.includes('已撤销') && reverted.toast.includes(title.text))
    assert.deepEqual((await inspect('undone')).rows,[[second,true],[first,true]])
    await click('[data-end=redo]')
    await wait(()=>!dlg.open && current().text==='夜曲' && !rendering)
    assert.match((await snap('redo')).toast,/已重做.*「夜曲」/)
    await changeWord('月光')
    const branch=await inspect('branch')
    assert.deepEqual(branch.rows,[['夜曲 → 月光',false],[first,false]])
    assert.ok(!branch.canRedo)
    await page.keyboard.press('Escape')
    await page.keyboard.press('Control+s')
    await wait(()=>!state.dirty && !dlg.open)
    assert.equal((await inspect('saved')).rows.length,2)
    await page.keyboard.press('Escape')
    assert.equal(writes.length,3)
    assert.equal(JSON.parse(fs.readFileSync(file)).clips.find(c=>c.id===title.id).text,'月光')
    return
  }
  if(scenario==='draftReopen'){
    assert.equal(initial.word,'夜曲')
    assert.ok(!initial.dirty && !initial.undo && !initial.toast)
    await page.locator('#content').fill('再改一次')
    await ready()
    await page.keyboard.press('Escape')
    await wait(()=>!typeSession)
    assert.equal((await snap('cancelled')).word,'夜曲')
    assert.deepEqual(fs.readFileSync(file),startBytes)
    return
  }
  assert.equal(initial.word,title.text)
  if(scenario==='titleScope' || scenario==='titleCut'){
    await at(16)
    await wait(()=>!!$('#scopePanel .scopeThumb canvas') && !!$('#scopeReturn'))
    await page.keyboard.insertText('星河渡口')
    const away=await snap('outside')
    assert.equal(away.revision,initial.revision)
    assert.ok(!away.dirty && !away.undo && !away.typing)
    assert.equal(away.sel,title.id)
    await click('#scopeReturn')
    await wait(()=>T===48 && +$('#canvas').dataset.frame===48 && !!$('#content'))
    const back=await snap('returned')
    assert.equal(back.word,title.text)
    if(scenario==='titleCut'){
      const original=JSON.parse(startBytes).clips.find(c=>c.kind==='patch')
      assert.ok(original && original.original===original.text)
      await at(16)
      await wait(()=>!!$('#scopePanel .scopeThumb canvas') && !!$('#scopeReturn') &&
        letterHitKey===p.revision+':'+T && +$('#canvas').dataset.frame===T && !pending && !rendering)
      const target=await page.evaluate(id=>{
        const g=geom(clip(id)),r=$('#screen').getBoundingClientRect(),k=scaleScreen()
        return [r.left+(g.x+g.w*.3)*k,r.top+g.y*k]
      },original.id)
      await page.mouse.move(...target)
      await wait(()=>!$('#scopePick').hidden && !$('#wordHover').hidden)
      assert.equal(await page.getAttribute('#wordHover','data-target'),original.id)
      const hover=await page.evaluate(()=>{
        const r=$('#screen').getBoundingClientRect(),b=$('#wordHover').getBoundingClientRect()
        return [(b.x-r.x)/r.width,(b.y-r.y)/r.height,b.width/r.width,b.height/r.height]
      })
      assert.ok(hover.every((v,i)=>Math.abs(v-original.rect[i])<.002),JSON.stringify(hover))
      assert.equal(await page.locator('#controls #content').count(),0)
      const shown=await snap('hover')
      assert.equal(shown.t,16)
      assert.equal(shown.sel,title.id)
      assert.equal(shown.word,title.text)
      await click('#scopePick')
      await wait(()=>$('#scopePick').hidden && !!$('#content'))
      const picked=await snap('picked')
      assert.equal(picked.t,16)
      assert.equal(picked.sel,original.id)
      assert.equal(picked.word,original.text)
      assert.ok(!picked.dirty && !picked.undo && !picked.typing && !writes.length)
      assert.equal(picked.revision,initial.revision)
    }
    assert.deepEqual(fs.readFileSync(file),startBytes)
    return
  }
  if(scenario==='titleBoard'){
    assert.equal(title.text,'NOCTURNE')
    assert.equal(title.font,'Georgia')
    const set=async(key,value,done)=>{
      const input=page.locator('#controls [data-prop="'+key+'"]').first()
      if(key==='fx-weight')await input.selectOption(value)
      else{
        await input.fill(value)
        await page.keyboard.press('Tab')
      }
      await wait(done)
      await wait(()=>!rendering && !pending && letterHitKey===p.revision+':'+T)
    }
    const offered=await page.locator('#fonts option').evaluateAll(options=>options.map(o=>o.value))
    assert.ok(offered.includes('Cinzel'))
    await set('font','Cinzel',()=>current().font==='Cinzel')
    await set('fx-weight','500',()=>current().finish?.weight===500)
    await set('fx-tracking','11',()=>current().finish?.tracking===11)
    assert.equal(writes.length,3)
    assert.ok(writes.every(e=>e.ops.length===1&&e.ops[0].id===title.id))
    assert.deepEqual(fs.readFileSync(file),startBytes)
    await page.keyboard.press('Control+s')
    await wait(()=>!job && !state.dirty)
    const saved=JSON.parse(fs.readFileSync(file))
    const c=saved.clips.find(c=>c.id===title.id)
    assert.deepEqual([c.font,c.size,c.finish.weight,c.finish.tracking,c.text],['Cinzel',116,500,11,'NOCTURNE'])
    const dir=path.join(shots,'Nocturne')
    fs.mkdirSync(dir)
    fs.copyFileSync(file,path.join(dir,'Nocturne-Studio.fw'))
    for(const a of saved.assets)fs.copyFileSync(path.join(path.dirname(file),a.path),path.join(dir,a.path))
    await hit(...point,false)
    await wait(()=>!typeSession && !rendering && !pending)
    await page.mouse.move(3,180)
    const savedNotice=await page.evaluate(()=>{
      const el=$('#toast')
      return {msg:el.innerText,full:el.title,hidden:el.hidden,inline:el.parentElement.id}
    })
    assert.ok(!savedNotice.hidden && savedNotice.inline==='viewer')
    assert.equal(savedNotice.msg,'已保存 · edit.fw')
    assert.ok(savedNotice.full.endsWith('edit.fw'))
    await snap('saved')
    await wait(()=>$('#toast').hidden)
    const baseline=await snap('cinzel')
    assert.equal(baseline.t,48)
    assert.ok(await page.evaluate(()=>{
      const box=$('#handles .box').getBoundingClientRect(),rim=$('#handles .titleRim').getBoundingClientRect()
      return rim.left<=box.left-8 && rim.top<=box.top-8 && rim.right>=box.right+8 && rim.bottom>=box.bottom+8 &&
        $('#nearby').getBoundingClientRect().top>=rim.bottom+8
    }))
    await hit(...point,true)
    await wait(()=>!!typeSession && !!$('#tyMeasure').textContent)
    const editing=await snap('letters')
    assert.match(editing.fonts,/Cinzel/i)
    await page.locator('#tyCopy').fill('夜曲')
    await ready()
    await page.selectOption('#tyHan select','Noto Serif SC')
    await wait(()=>$('#tyFonts').textContent.includes('Noto Serif SC') && !pending && !rendering)
    assert.ok(await page.evaluate(()=>{
      const title=$('#tyHan select').getBoundingClientRect(),side=$('#tySide').getBoundingClientRect()
      const lanes=$$('#sheet .lane').map(el=>el.getBoundingClientRect())
      const centers=lanes.map(l=>l.top+l.height/2)
      return title.height>0 && title.top>=side.top && title.bottom<=side.bottom &&
        lanes.length===2 && Math.abs(centers[1]-centers[0]-laneH)<.01 &&
        (innerWidth<1200 || innerHeight<900 || lanes[0].height<lanes[1].height)
    }), 'Chinese font and both timeline lanes must fit')
    await snap('han')
    await page.keyboard.press('Control+Enter')
    await wait(()=>!typeSession && state.dirty && current().text==='夜曲' && !rendering && !pending)
    assert.equal(writes.length,4)
    await snap('applied')
    await page.keyboard.press('Control+z')
    await wait(()=>!state.dirty && state.canRedo && !rendering && !pending)
    const undo=await snap('undo')
    assert.equal(await page.locator('#viewer #toast >svg').count(),1)
    assert.equal(await page.locator('#toast').evaluate(el=>getComputedStyle(el,'::before').content),'none')
    assert.equal(undo.revision,baseline.revision)
    assert.equal(undo.word,'NOCTURNE')
    await page.keyboard.press('Control+y')
    await wait(()=>state.dirty && current().text==='夜曲' && !rendering && !pending)
    await snap('redo')
    assert.deepEqual(fs.readFileSync(file),fs.readFileSync(path.join(dir,'Nocturne-Studio.fw')))
    return
  }
  if(scenario==='titlePose'){
    const raw=async (target,value)=>{
      await page.locator(target).fill(String(value))
      await page.keyboard.press('Tab')
      await ready()
    }
    const enter=async(text='夜曲')=>{
      await page.locator('#content').fill(text)
      await ready()
      assert.equal(await page.inputValue('#tyCopy'),text)
      await page.locator('#tyHan select').selectOption('Noto Serif SC')
      await ready()
      await wait(()=>$('#tyFonts').textContent.includes('Noto Serif SC'))
    }
    const pose=(k,v)=>raw('#tySide [data-pose='+k+']',v)
    await enter()
    await click('#tyCopy')
    await page.keyboard.press('End')
    await snap('serif')
    const overflow=await page.evaluate(()=>$$('#tySide label.field,#tySide label.swatch').flatMap(label=>{
      if(!label.clientHeight)return []
      const r=label.getBoundingClientRect(),i=label.querySelector('input').getBoundingClientRect()
      return i.bottom>r.bottom+1 || i.top<r.top-1 || i.left<r.left-1 || i.right>r.right+1 ||
        label.scrollWidth>label.clientWidth+2 ? [label.innerText] : []
    }))
    assert.deepEqual(overflow,[])
    await pose('x',603)
    await pose('scale',115)
    await pose('angle',-6)
    await click('[data-place=left]')
    await ready()
    await snap('moved')
    assert.ok(await page.evaluate(()=>{
      const m=$('.draftFrame').getCTM()
      return Math.abs(Math.atan2(m.b,m.a)*180/Math.PI+6)<.02
    }))
    await click('#tyResetPose')
    await ready()
    assert.equal(await page.inputValue('[data-pose=x]'),String(initial.pose[0]))
    await page.keyboard.press('Escape')
    await wait(()=>!typeSession)
    assert.equal((await snap('cancel')).revision,initial.revision)
    assert.equal(writes.length,0)
    await enter('夜曲 1947')
    await pose('scale',110)
    await pose('x',600)
    await click('[data-place=left]')
    await ready()
    assert.deepEqual((await snap('preview')).pose,initial.pose)
    await page.keyboard.press('Control+Enter')
    await wait(()=>!typeSession && state.canUndo && !pending && !rendering)
    assert.equal(writes.length,1)
    const op=writes[0].ops[0]
    assert.equal(op.op,'typeset')
    assert.equal(op.steps.filter(s=>s.style?.font==='Noto Serif SC' && s.end===2 && s.start===0).length,1)
    assert.deepEqual(op.transform,{scale:1.1,x:600,align:'left'})
    const applied=await snap('apply')
    assert.equal(applied.word,'夜曲 1947')
    assert.deepEqual(applied.pose,[600,initial.pose[1],1.1,initial.pose[3],'left'])
    await page.keyboard.press('Control+z')
    await wait(()=>!state.canUndo&&state.canRedo)
    const undo=await snap('undo')
    assert.equal(undo.revision,initial.revision)
    assert.deepEqual(undo.pose,initial.pose)
    await page.keyboard.press('Control+y')
    await wait(()=>state.canUndo&&!state.canRedo)
    assert.deepEqual((await snap('redo')).pose,applied.pose)
    await page.keyboard.press('Control+z')
    await wait(()=>!state.canUndo&&state.canRedo)
    await hit(...point,true)
    await wait(()=>!!typeSession && !!$('#tyMeasure').textContent)
    await page.locator('[data-pose=x]').fill('550')
    await page.keyboard.press('Control+Enter')
    await wait(()=>!typeSession && state.canUndo)
    assert.deepEqual(writes[1].ops[0].steps,[])
    assert.equal((await snap('pose-only')).pose[0],550)
    assert.deepEqual(fs.readFileSync(file),startBytes)
    return
  }
  await hit(...point,true)
  console.log('Title pointer sequence',JSON.stringify(await page.evaluate(()=>window.draftPointers)))
  await wait(()=>!!typeSession && $('#tyInput')===document.activeElement && !!$('#tyMeasure').textContent)
  if(scenario==='draftEdges'){
    // Stop the first layout *after* the native reply, then simulate a lost
    // acknowledgement for preview and a refused write *before* submission.
    await page.evaluate(()=>{
      const native=rpc
      window.blockPreview=true
      rpc=async (op,...args)=>{
        if(op==='edit' && window.refuseWrite){
          window.refuseWrite=false
          throw Error('试验 · 写入未发送')
        }
        const block=op==='letterView' && window.blockPreview
        if(block)window.blockPreview=false
        const response=await native(op,...args)
        if(block){
          await new Promise(done=>{window.releasePreview=done})
          throw Error('试验 · 旧草稿错误')
        }
        if(op==='edit' && window.delayApplied)
          await new Promise(done=>{window.releaseApplied=done})
        return response
      }
    })
    await replace('取消这次预览')
    await wait(()=>!!window.releasePreview)
    await page.keyboard.press('Escape')
    await wait(()=>!typeSession)
    const nextFile=path.join(path.dirname(file),'same-revision.fw')
    fs.copyFileSync(file,nextFile)
    const epoch=await page.evaluate(()=>state.epoch)
    await page.evaluate(path=>window.importPaths([path]),nextFile)
    assert.notEqual(await page.evaluate(()=>state.epoch),epoch)
    await seekTitle()
    await page.locator('#content').fill('夜曲')
    await ready()
    await page.evaluate(()=>window.releasePreview())
    const reopened=await snap('same-revision')
    assert.equal(reopened.draft,'夜曲')
    assert.equal(reopened.revision,initial.revision)
    assert.ok(!reopened.toast && !reopened.error && !reopened.undo)
    await page.evaluate(()=>{window.refuseWrite=true})
    await page.keyboard.press('Control+Enter')
    await wait(()=>!!$('#tyAlert')?.textContent.includes('写入未发送'))
    const failed=await snap('failed')
    assert.ok(!failed.undo && !failed.dirty && failed.local)
    assert.equal(failed.draft,'夜曲')
    assert.equal(writes.length,0)
    await page.evaluate(()=>{window.delayApplied=true})
    await page.keyboard.press('Control+Enter')
    await wait(()=>!!window.releaseApplied)
    await page.keyboard.press('Control+Enter')
    await page.keyboard.press('Control+z')
    await page.evaluate(()=>window.releaseApplied())
    await wait(()=>!typeSession && !state.dirty && state.canRedo && !rendering)
    const rolledBack=await snap('immediate-undo')
    assert.equal(rolledBack.word,title.text)
    assert.match(rolledBack.toast,/撤销/)
    assert.equal(writes.length,1)
    assert.deepEqual(fs.readFileSync(file),startBytes)
    assert.deepEqual(fs.readFileSync(nextFile),startBytes)
    return
  }
  if(scenario==='draftLate'){
    // Delay one real layout response independently of a later one. Never
    // replace project state or the rendering / edit implementation.
    await page.evaluate(()=>{
      const native=rpc
      let hold=true
      rpc=async (name,...args)=>{
        const delayed=name==='letterView' && hold
        if(delayed)hold=false
        const result=await native(name,...args)
        if(delayed)await new Promise(done=>{window.releasePreview=done})
        return result
      }
    })
    await replace('欢迎登船')
    await wait(()=>!!window.releasePreview)
    await replace('欢迎上船')
    await ready()
    await page.evaluate(()=>window.releasePreview())
    const settled=await snap('late')
    assert.equal(settled.draft,'欢迎上船')
    assert.equal(settled.mirror,'欢迎上船')
    assert.equal(settled.revision,initial.revision)
    await page.keyboard.press('Control+z')
    await ready()
    assert.equal(await page.inputValue('#tyCopy'),'欢迎登船')
    await page.keyboard.press('Control+y')
    await ready()
    await page.keyboard.press('Control+s')
    await wait(()=>dlg.open)
    await click('[data-end=""]')
    await wait(()=>!dlg.open && !!typeSession)
    assert.equal(await page.inputValue('#tyInput'),'欢迎上船')
    await click('#tySave')
    await wait(()=>!typeSession && state.dirty)
    assert.equal((await snap('committed')).word,'欢迎上船')
    assert.equal(writes.length,1)
    await click('#history [data-do=undo]')
    await wait(()=>!state.canUndo && !state.dirty)
    return
  }
  // WebView2's native IME composition via CDP, independent of installed input methods.
  const cdp=await page.context().newCDPSession(page)
  await page.keyboard.press('Control+a')
  await cdp.send('Input.imeSetComposition',{text:'yequ',selectionStart:4,selectionEnd:4})
  await wait(()=>typeSession?.composing)
  await page.keyboard.press('Escape')
  assert.equal(await page.evaluate(()=>!!typeSession),true)
  await cdp.send('Input.imeSetComposition',{text:'',selectionStart:0,selectionEnd:0})
  await wait(()=>!typeSession?.composing)
  await replace('夜曲')
  await ready()
  const draft=await snap('draft')
  assert.equal(draft.revision,initial.revision)
  assert.ok(!draft.dirty && !draft.undo && draft.local)
  assert.equal(draft.draft,'夜曲')
  assert.equal(draft.mirror,'夜曲')
  assert.equal(writes.length,0)
  await click('#tyCopy')
  await replace('夜曲草稿')
  await ready()
  await page.keyboard.press('Control+z')
  await ready()
  assert.equal(await page.inputValue('#tyCopy'),'夜曲')
  await page.keyboard.press('Escape')
  await wait(()=>!typeSession && !!$('#content'))
  assert.equal(await page.inputValue('#content'),title.text)
  assert.equal(writes.length,0)
  await page.locator('#content').fill('夜曲')
  await ready()
  await page.keyboard.press('Control+e')
  await wait(()=>dlg.open && !!$('[data-end=apply]'))
  await shot('leave')
  await click('footer [data-end=""]')
  await wait(()=>!dlg.open && document.activeElement===$('#tyCopy'))
  assert.equal(await page.inputValue('#tyCopy'),'夜曲')
  await page.keyboard.press('Control+Enter')
  await wait(()=>!typeSession && state.dirty && state.canUndo && !rendering)
  const applied=await snap('applied')
  assert.equal(applied.word,'夜曲')
  assert.equal(writes.length,1)
  assert.equal(writes[0].ops[0].op,'typeset')
  assert.equal(writes[0].expected.text,'夜曲')
  assert.equal(writes[0].direct.id,title.id)
  assert.deepEqual(fs.readFileSync(file),startBytes)
  await page.keyboard.press('Control+z')
  await wait(()=>!state.dirty && state.canRedo && !state.canUndo && !rendering)
  const undo=await snap('undo')
  assert.equal(undo.word,title.text)
  assert.equal(undo.revision,initial.revision)
  assert.match(undo.toast,/已撤销/)
  await page.keyboard.press('Control+y')
  await wait(()=>state.dirty && !state.canRedo && !rendering)
  await page.keyboard.press('o')
  await wait(()=>original && !rendering)
  const comparison=await snap('original')
  assert.equal(comparison.word,'夜曲')
  assert.equal(comparison.revision,applied.revision)
  await page.keyboard.press('o')
  await page.keyboard.press('Space')
  await wait(()=>playing && T>48 && !$('#handles').children.length)
  await page.keyboard.press('Space')
  await wait(()=>!playing)
  await page.keyboard.press('Control+s')
  await wait(()=>!state.dirty && !job)
  assert.equal((await snap('saved')).word,'夜曲')
  assert.equal(JSON.parse(fs.readFileSync(file)).clips.find(c=>c.id===title.id).text,'夜曲')
  fs.copyFileSync(file,path.join(shots,'Nocturne-edited.fw'),fs.constants.COPYFILE_EXCL)
  for(const a of JSON.parse(startBytes).assets)
    fs.copyFileSync(path.join(path.dirname(file),a.path),path.join(shots,a.path),fs.constants.COPYFILE_EXCL)
}
;(async () => {
  const browser = await chromium.connectOverCDP('http://127.0.0.1:' + port)
  // WebView2 may list the CDP target before Playwright has attached its page.
  const studioPage = () => browser.contexts().flatMap(x => x.pages()).find(x => x.url().startsWith('http://frame.localhost/'))
  let page = studioPage()
  for (let i=0; !page && i<100; i++) {
    await new Promise(resolve => setTimeout(resolve, 50))
    page = studioPage()
  }
  assert.ok(page,'WebView2 did not attach the local Studio page')
  const errors = []
  page.on('pageerror', e => { console.error(e); errors.push(e.message) })
  page.setDefaultTimeout(8000)
  const wait = f => page.waitForFunction(f, null, { timeout: 20000 })
  const click = s => page.locator(s).first().click()
  const fill = (s, v) => page.locator(s).fill(v)
  const checkCanvas=async()=>{
    await wait(()=>$('.canvasProof')?.dataset.state)
    if(await page.locator('.canvasProof input').count())await page.locator('.canvasProof input').check()
  }
  const shots = path.resolve(process.env.FRAMEWEFT_UI_SHOTS || dir)
  require('node:fs').mkdirSync(shots, {recursive:true})
  let dpiSession, capture
  const ratio=Number(process.env.FRAMEWEFT_UI_DPR||0)
  const shot = async key => {
    if(['workspace','draft','titlePose','titleBoard','studioMotion'].includes(scenario)){
      await wait(()=>dlg.open || !inFlight && !requests.some(r=>r.el.isConnected && !r.item))
    }
    await page.waitForTimeout(capture?630:180)
    if(capture)await capture.mark(key)
    const dest=path.join(shots,[tag,sample,key].join('-')+'.png')
    if(!dpiSession)return page.screenshot({path:dest})
    // Playwright's viewport capture restores deviceScaleFactor to its default
    // after each shot. Use the same CDP session for emulation and capture.
    const viewport=()=>page.evaluate(()=>[innerWidth,innerHeight,devicePixelRatio,visualViewport.scale])
    const before=await viewport()
    const png=Buffer.from((await dpiSession.send('Page.captureScreenshot',{format:'png',fromSurface:true})).data,'base64')
    const after=await viewport()
    const pixels=[png.readUInt32BE(16),png.readUInt32BE(20)]
    const fs=require('node:fs')
    fs.writeFileSync(dest,png)
    fs.appendFileSync(path.join(shots,'scale.jsonl'),JSON.stringify({key,ratio,before,after,pixels})+'\n')
    assert.equal(before[2],ratio)
    assert.deepEqual(after,before)
    assert.deepEqual(pixels,[Math.round(before[0]*ratio),Math.round(before[1]*ratio)])
  }
  const at = async t => {
    await page.evaluate(f => seek(f), t)
    await page.waitForFunction(f => +$('#canvas').dataset.frame === f, t)
  }
  const hit = async (x, y, twice = true) => {
    const [a,b] = await page.evaluate(([u,v]) => {
      const r = $('#screen').getBoundingClientRect()
      return [r.left + u * scaleScreen(), r.top + v * scaleScreen()]
    }, [x,y])
    await page.mouse.click(a,b,{ clickCount: twice ? 2 : 1, delay: 36 })
  }
  const summary = () => page.evaluate(() => p.clips.map(c => [c.kind, c.start, c.len, c.text, c.id]))
  const small = () => page.setViewportSize({ width: 1100, height: 704 })
  try {
    // FRAMEWEFT_UI_VIEWPORT=940x620 repeats a scenario at the small size.
    const [width, height] = (process.env.FRAMEWEFT_UI_VIEWPORT || '1536x940').split('x').map(Number)
    assert.ok(width > 0 && height > 0, 'FRAMEWEFT_UI_VIEWPORT must look like 940x620')
    const native=process.env.FRAMEWEFT_UI_NATIVE==='1'
    if(native){
      assert.ok(!ratio)
      await page.waitForFunction(([w,h])=>innerWidth===w && innerHeight===h,[width,height])
    }else await page.setViewportSize({width,height})
    // Optional WebView-only DPI coverage, independent of the user's Windows
    // display settings. Do not claim this as an OS or multi-monitor test.
    if(ratio){
      assert.ok([1,1.25,1.5,2].includes(ratio))
      dpiSession=await page.context().newCDPSession(page)
      await dpiSession.send('Emulation.setDeviceMetricsOverride',{
        mobile:false,deviceScaleFactor:ratio,width,height,screenWidth:width,screenHeight:height,
      })
      await page.waitForFunction(dpr=>devicePixelRatio===dpr,ratio)
    }
    const display=await page.evaluate(()=>({
      viewport:[innerWidth,innerHeight],dpr:devicePixelRatio,scale:visualViewport.scale,
      screen:[screen.width,screen.height],client:[document.documentElement.clientWidth,document.documentElement.clientHeight],
    }))
    console.log('WebView2 display',JSON.stringify({...display,native}))
    if(ratio)assert.equal(display.dpr,ratio)
    assert.deepEqual(display.viewport,[width,height])
    const launchBlank=sample==='pier' && ['projects','recovery'].includes(scenario) || ['projectShelf','receiveFilm'].includes(scenario)
    if(launchBlank)await wait(()=>typeof p!=='undefined' && p && !p.clips.length)
    else if(scenario==='missingPair')await wait(()=>typeof p!=='undefined' && p?.clips?.length && !sourceCheck?.busy)
    else {
      await wait(() => typeof p !== 'undefined' && p?.clips?.length && $('#canvas').dataset.frame != null)
      if(sample!=='pier')await at(scenario==='glyphPrice'?6:14)
      await wait(() => !sourceCheck?.busy && (!p.clips.some(c => isType(c) && active(c)) || letterHitKey === p.revision + ':' + T))
    }
    await page.evaluate(()=>document.fonts.ready.then(()=>new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve())))))
    const initial = await summary()
    if(process.env.FRAMEWEFT_UI_RECORD==='1' &&
        ['projectShelf','titleCut','boatTrial','boatLayout','inspectDraft','outputTeaser'].includes(scenario)){
      capture=await recordStudio(page,shots)
      await capture.mark('begin')
      await page.waitForTimeout(650)
    }
    if(scenario==='receiveFilm'){
      await receiveFilmTest({page,wait,at,shot,click,shots})
    }else if(scenario==='projectShelf'){
      await projectShelfTest({page,wait,shot,click,shots})
    }else if(launchBlank){
      await projectsTest({page,wait,at,shot,click})
    } else if(sample==='caption' && scenario==='recutTwin'){
      await recutTwinTest({page,wait,shot,click,shots})
    } else if(sample==='caption' && ['collectCopy','collectFont'].includes(scenario)){
      await collectionTest({page,wait,at,shot,click,shots})
    } else if(sample==='caption' && ['graphicImage','graphicStroke'].includes(scenario)){
      await graphicRecutTest({page,wait,shot,click,shots})
    } else if(sample==='footage' && ['inspectMeridian','inspectBoat','inspectFade','inspectDraft','inspectKeys','inspectRegion','inspectPlate','inspectNeighbors','inspectStill','inspectRemove','inspectRemoveStill'].includes(scenario)){
      await reviewTest({page,wait,at,shot,click,shots})
    } else if(sample==='footage' && ['boatRaw','boatTrial','boatArt','boatPaint','boatDecor','boatLayout','planeLatency'].includes(scenario)){
      await boatTest({page,wait,at,shot,click,shots,checkCanvas})
    } else if(['glyphPier','glyphPrice','glyphYear'].includes(scenario)){
      await glyphTest({page,wait,at,hit,shot,click,shots})
    } else if(sample==='pier' && scenario==='contrast'){
      await contrastTest({page,wait,at,shot,click,shots})
    } else if(sample==='pier' && ['localSequence','agentReplay'].includes(scenario)){
      await localTest({page,wait,at,shot,click,shots})
    } else if(sample==='pier' && ['batchDelivery','batchCancel'].includes(scenario)){
      await batchTest({page,wait,shot,click,shots})
    } else if(sample==='footage' && ['outputFilm','outputTeaser'].includes(scenario)){
      await outputFilmTest({page,wait,at,shot,click,shots})
    } else if(sample==='pier' && ['output','outputConflict','outputRisk'].includes(scenario)){
      await outputTest({page,wait,at,shot,click,shots})
    } else if(sample==='footage' && ['draft','draftLate','draftEdges','draftReopen','workspace','studioMotion','studioLatency','layerLatency','editHistory','studioReel','titlePose','titleBoard','titleScope','titleCut'].includes(scenario)){
      await draftTest({page,wait,at,hit,shot,click,shots})
    } else if(sample==='pier' && /^scope(Timeline|Canvas|Hover|Edges|Race|Choices|Hidden|Gap|ArtGap|Plain|ReadOnly|ReopenFirst|ReopenSecond|ReopenUnchanged)$/.test(scenario)){
      await scopeTest({page,shots,shot,wait,click,hit})
    } else if(scenario==='missingPair'){
      const fs=require('node:fs')
      await wait(()=>!!$('[data-end=retry]')&&!job)
      assert.equal(await page.locator('[data-end=locate]').count(),1)
      const pair=await page.evaluate(async()=> (await rpc('agentTaskResume')).saved)
      assert.equal(pair.paired,true)
      assert.equal(pair.task.requirements.targets.length,2)
      assert.ok(!JSON.stringify(pair).includes('candidate.fwp'))
      assert.match(await page.innerText('[data-ai=wfResume]'),/重新配对/)
      await page.setViewportSize({width:940,height:620})
      await shot('locate')
      fs.copyFileSync('sample/海岸手记/coast.mp4',path.join(dataDir,'copy','coast.mp4'),fs.constants.COPYFILE_EXCL)
      await click('[data-end=retry]')
      await wait(()=>!!$('[data-wffix]')&&!job)
      assert.equal(await page.inputValue('[data-wffix]'),'潮 生')
      assert.deepEqual(await summary(),initial)
      assert.deepEqual(await page.evaluate(()=>state.missing),[])
      console.log('Missing original held the requirement, same proposal reopened on retry')
    } else if(scenario==='handoff'){
      const fs=require('node:fs')
      const folder=fs.readFileSync(path.join(dir,'exchange-path.txt'),'utf8').trim()
      const source=path.join(folder,'candidate.fwp'), dest=path.join(folder,'checked.fwp')
      const original=fs.readFileSync(source)
      await wait(()=>!!$('[data-wffix]')&&!job)
      assert.equal(await page.inputValue('[data-wffix]'),'潮 生')
      const requirement=await page.evaluate(()=>pendingTask.report.requirementKey)
      assert.equal(await page.locator('[data-wffix]').count(),1)
      await shot('initial')
      for (const word of ['待核实','潮 生']){
        await fill('[data-wffix]',word)
        await click('.wfFix [data-wftime]')
        await wait(()=>T===74&&!dlg.open)
        await click('[data-ai=wfPending]')
        assert.equal(await page.inputValue('[data-wffix]'),word)
      }
      assert.ok(await page.locator('[data-end=fix]').isDisabled())
      await fill('[data-wffix]','潮 升')
      await click('[data-end=fix]')
      await wait(()=>pendingTask?.report?.targets?.[1]?.observedText==='潮 升'&&!job)
      assert.equal(await page.evaluate(()=>pendingTask.report.requirementKey),requirement)
      assert.equal(fs.existsSync(dest),false)
      await click('.wfFix [data-wftime]')
      await wait(()=>T===74&&!dlg.open)
      await click('[data-ai=wfPending]')
      await page.setViewportSize({width:940,height:620})
      await click('[data-wfcopy]')
      assert.equal(await page.inputValue('[data-wffix]'),'潮 声')
      await shot('one')
      await click('[data-end=fix]')
      await wait(()=>agent.draft?.workflow?.ok&&!job)
      assert.equal(await page.evaluate(()=>agent.draft.workflow.requirementKey),requirement)
      assert.equal(await page.evaluate(()=>agent.draft.workflow.targets.length),2)
      await at(74)
      await click('[data-ai=before]')
      await wait(()=>!$('#canvas').dataset.proposal&&!pending&&!rendering)
      await click('[data-ai=after]')
      await wait(()=>$('#canvas').dataset.proposal===agent.draft.key&&!pending&&!rendering)
      await shot('third')
      await click('[data-ai=write]')
      await wait(()=>!!$('[data-end=return]'))
      await page.keyboard.press('Escape')
      assert.equal(fs.existsSync(dest),false)
      await click('[data-ai=write]')
      await click('[data-end=return]')
      await wait(()=>agent.draft?.returned)
      assert.deepEqual(await summary(),initial)
      assert.deepEqual(fs.readFileSync(source),original)
      const saved=fs.readFileSync(dest)
      const duplicate=await page.evaluate(()=>rpc('agentWrite',{incoming:agent.draft.incoming,key:agent.draft.key,returnFile:true})
        .then(()=>false,()=>true))
      assert.ok(duplicate)
      assert.deepEqual(fs.readFileSync(dest),saved)
      console.log('Corrected one row, unchanged requirement',requirement,await page.evaluate(()=>agent.draft.workflow.cost))
      await shot('returned')
    } else if(scenario==='recut'){
      const sample=JSON.parse(require('node:fs').readFileSync(path.join(dir,'joint/session.json'),'utf8'))
      const [sea,wing]=sample.titles
      const aim=id=>click('#rcItems button[data-id="'+id+'"]')
      const decide=async(id,action)=>{
        await aim(id)
        await page.selectOption('#rcChoice',action)
      }
      await wait(()=>$('#rcBoard canvas')?.dataset.side==='before' && !job)
      assert.equal(await page.locator('#rcItems button').count(),5)
      await shot('survey')
      await aim(wing)
      await click('#rcLinks summary')
      assert.match(await page.innerText('#rcLinks button'),/同一对象/)
      await click('#rcLinks button')
      assert.equal(await page.locator('#rcItems [aria-current=true]').getAttribute('data-id'),sea)
      await aim('sea')
      await click('#rcLinks summary')
      assert.match(await page.innerText('#rcLinks button'),/已排除/)
      await fill('#rcText','At the\ncoast')
      await aim('wing')
      await aim('sea')
      assert.equal(await page.inputValue('#rcText'),'At the\ncoast')
      await click('#rcReset')
      await wait(()=>!job && $('#rcText')?.value==='At the coast')
      await aim(wing)
      await click('#rcTabs [data-side=old]')
      await wait(()=>$('#rcBoard canvas')?.dataset.side==='old')
      await shot('old')
      await click('#rcTabs [data-side=before]')
      await wait(()=>$('#rcBoard canvas')?.dataset.side==='before')
      assert.equal(await page.locator('#rcCandidate option').count(),2)
      await decide('garden','reject')
      await decide('sea','inherit')
      await decide('wing','inherit')
      await decide(wing,'inherit')
      await decide(sea,'inherit')
      await click('#rcLang0')
      await click('#rcTerms')
      await click('#rcVoice')
      await click('#rcRelations')
      await click('#rcNeighbors')
      await page.setViewportSize({width:940,height:620})
      await shot('selected')
      await click('[data-end=trial]')
      await wait(()=>!$('#rcStop').hidden)
      await click('#rcStop')
      await wait(()=>!job && $('#rcStop')?.hidden)
      assert.deepEqual(await summary(),initial)
      await shot('stopped')
      await click('[data-end=trial]')
      await wait(()=>!job&&!!$('#rcAck'))
      const savedEnd=await page.inputValue('#rcOut')
      await fill('#rcOut','999')
      await page.keyboard.press('Tab')
      assert.equal(await page.inputValue('#rcChoice'),'pending')
      assert.equal(await page.locator('#rcAck').count(),0)
      assert.ok(await page.locator('#rcUse').isDisabled())
      await fill('#rcOut',savedEnd)
      await page.keyboard.press('Tab')
      assert.ok(await page.locator('#rcUse').isEnabled())
      await click('#rcReset')
      await wait(()=>!job && $('#rcOut')?.value==='139')
      await page.selectOption('#rcChoice','inherit')
      await click('[data-end=trial]')
      await wait(()=>!job&&!!$('#rcAck'))
      console.log('Rebind',await page.locator('#rcStats').innerText(),await page.locator('#rcItems').innerText())
      await shot('preview')
      await wait(()=>!!$('#rcItems [aria-current=true] em')?.innerText.includes('已查看')&&!$('#rcReviewNext').hidden)
      const firstKey=await page.locator('#rcItems [aria-current=true]').getAttribute('data-id')
      await click('#rcReviewNext')
      await page.waitForFunction(id=>$('#rcItems [aria-current=true]').dataset.id!==id &&
        $('#rcItems [aria-current=true] em').innerText.includes('已查看'),firstKey)
      await click('[data-end=trial]')
      await wait(()=>!$('#rcStop').hidden)
      await click('#rcStop')
      await wait(()=>!job && $('#rcStop')?.hidden)
      assert.match(await page.innerText('#rcStatus'),/保留上次试改/)
      assert.ok(await page.locator('#rcAck').isVisible())
      await page.setViewportSize({width:1536,height:940})
      for(const id of [sea,wing,'sea','wing']){
        await aim(id)
        await page.waitForFunction(key=>$('#rcBoard canvas')?.dataset.side==='after' &&
          $('#rcBoard canvas').dataset.entry===key && $('#rcBoard').getAttribute('aria-busy')==='false' &&
          $('#rcItems button[aria-current=true]')?.dataset.id===key &&
          $('#rcItems button[aria-current=true] em').innerText.includes('已查看'),id)
        console.log(id,await page.locator('#rcEvidence').innerText())
        if(id===wing) {
          assert.match(await page.locator('#rcEvidence').innerText(),/轮廓相似度/)
          await shot('rebound')
        }
        if(id==='sea'){
          const image=()=>page.evaluate(()=>$('#rcBoard canvas').toDataURL())
          const original=await image()
          await page.selectOption('#rcLocale','zh-CN')
          await wait(()=>$('#rcBoard canvas').dataset.locale==='zh-CN')
          assert.ok(original!==await image(),'localized caption must be rendered')
          await shot('voice')
          // Obtain PCM from the actual provisional cue, without playing the timing fixture.
          await page.evaluate(()=>{
            const raw=rpc
            rpc=async(...args)=>{
              const data=await raw(...args)
              if(args[0]==='recutListen'){
                window.testPcm=data.byteLength
                dbStop()
                rpc=raw
              }
              return data
            }
          })
          await click('#rcListen')
          await wait(()=>window.testPcm>0)
          console.log('Translated cue and rebound PCM bytes',await page.evaluate(()=>testPcm))
          await page.selectOption('#rcLocale','')
          await wait(()=>$('#rcBoard canvas').dataset.locale==='')
          assert.ok(original===await image(),'same row and time must render identically after switching back')
        }
      }
      assert.ok(await page.locator('#rcReviewNext').isHidden())
      await click('#rcAck')
      const fs=require('node:fs'),take=path.join(dataDir,'take.wav')
      const original=fs.readFileSync(take),changed=Buffer.from(original)
      changed[44]^=1
      fs.writeFileSync(take,changed)
      try{
        await click('[data-end=apply]')
        await wait(()=>!job&&$('#rcStatus')?.innerText.includes('内容已变化'))
        assert.deepEqual(await summary(),initial)
        console.log('Stale take rejected',await page.innerText('#rcStatus'))
      }finally{
        fs.writeFileSync(take,original)
      }
      await click('[data-end=apply]')
      await wait(()=>!dlg.open&&p.clips.length===5&&!job)
      const changes=await summary()
      console.log(changes)
      assert.equal(changes.filter(c=>c[0]==='patch'&&c[3]==='FIELD GUIDE').length,2)
      assert.equal(changes.filter(c=>c[0]==='caption').length,2)
      assert.equal(await page.evaluate(()=>p.variants.find(v=>v.name==='zh-CN')?.sea),'在海边')
      await shot('adopted')
      await page.keyboard.press('Control+z')
      await wait(()=>p.clips.length===1)
      assert.deepEqual(await summary(),initial)
      await page.evaluate(()=>{openRecut(true).catch(fail)})
      await wait(()=>!!$('#rcDesk')&&!job)
      await aim('garden')
      assert.equal(await page.locator('#rcChoice').inputValue(),'reject')
      await page.keyboard.press('Escape')
      await wait(()=>!dlg.open)
    } else if(['caption','captionEdit','captionFront','captionKept','captionDisk'].includes(scenario)){
      // Inputs come from tests/recut_caption.py. This private copy is the
      // only project the desktop saves; the old design is a private copy too.
      const fs=require('node:fs')
      const folder=path.resolve(process.env.FRAMEWEFT_CAPTION_SESSION||path.join(dir,'caption'))
      const session=JSON.parse(fs.readFileSync(path.join(folder,'session.json'),'utf8'))
      const project=path.join(dataDir,scenario==='captionEdit'?'adopted.fw':'new.fw')
      const target=session.target
      const plane=()=>page.evaluate(id=>{
        const c=p.clips.find(v=>v.id===id)
        return {text:c.text,original:c.original,start:c.start,len:c.len,artwork:c.plane.artwork||[]}
      },target)
      const saved=async word=>{
        await page.keyboard.press('Control+s')
        await page.waitForFunction(()=>!job&&!state.dirty,null,{timeout:20000})
        assert.ok(fs.readFileSync(project,'utf8').includes(word),'saved project lacks '+word)
      }
      // A retry hint may only name what this row offers on screen.
      // 「在正视编辑中调整」 is the draft button below the row; 「回到编辑器」
      // sends the editor out of this dialog, so no draft button may appear.
      const offered=async()=>{
        const hint=await page.innerText('#rcDetails p')
        const layout=page.locator('#rcLayout'), front=page.locator('#rcToFront')
        const auto=hint.includes('按新平面自动排版')
        if(auto){
          assert.ok(await layout.isVisible(),hint)
          assert.ok((await layout.locator('option').allInnerTexts()).includes('按新平面自动排版'),hint)
        }
        if(hint.includes('在正视编辑中调整'))assert.ok(await front.isVisible(),hint)
        if(hint.includes('回到编辑器'))assert.equal(await front.count(),0,hint)
        return {hint,auto,layout:await layout.count(),front:await front.count()}
      }
      // Clear the status first: a finished job is one that wrote a new status.
      const run=async(selector,done,timeout=90000)=>{
        await page.evaluate(()=>{$('#rcStatus').textContent=''})
        await click(selector)
        await page.waitForFunction(done,null,{timeout})
      }
      // The front view closes before it sends its edit, and that edit runs
      // without a busy job. Wait for the new revision, not the closed dialog.
      const applyFront=async()=>{
        const base=await page.evaluate(()=>p.revision)
        await click('#dialog [data-end=ok]')
        await page.waitForFunction(r=>!dlg.open&&!job&&p.revision!==r,base,{timeout:20000})
      }
      const before=await plane()
      if(scenario==='caption'){
        assert.equal(before.artwork.length,0)
        const old=path.join(dataDir,'old.fw')
        const aim=id=>click('#rcItems button[data-id="'+id+'"]')
        const settled=()=>wait(()=>$('#rcBoard').getAttribute('aria-busy')==='false'&&$('#rcBoard canvas').style.visibility==='visible'&&!job)
        await wait(()=>$('#rcBoard canvas')?.dataset.side==='before'&&!job)
        await aim(session.row)
        await wait(()=>!!$('#rcDesign'))
        const offer=await page.innerText('#rcDesign')
        for(const word of ['沿用旧版图文','星河渡口','NIGHT PIER','#713a39','标识 caption','请在上方绑定'])assert.ok(offer.includes(word),word)
        await shot('offer')
        // Choosing the design before a rebuilt plane only explains.
        await page.selectOption('#rcChoice','design')
        assert.equal(await page.inputValue('#rcChoice'),'pending')
        assert.match(await page.innerText('#rcStatus'),/已重建的平面/)
        await page.selectOption('#rcExisting',target)
        await wait(()=>!!$('#rcDesign')&&!job)
        await page.selectOption('#rcChoice','design')
        assert.equal(await page.inputValue('#rcChoice'),'design')
        assert.match(await page.innerText('#rcDesign'),/64–95 帧/)
        await click('#rcFront')
        await wait(()=>$('#rcBoard canvas')?.dataset.front==='1')
        await settled()
        await shot('front-rebuilt')
        await click('#rcFront')
        await wait(()=>$('#rcBoard canvas')?.dataset.front==='')
        await click('[data-end=trial]')
        await wait(()=>!job&&!!$('#rcAck'))
        assert.match(await page.innerText('#rcDesign'),/试改已写入/)
        await wait(()=>$('#rcBoard canvas')?.dataset.side==='after'&&$('#rcReviewNext').hidden)
        await settled()
        await shot('trial-shot')
        await click('#rcFront')
        await wait(()=>$('#rcBoard canvas')?.dataset.front==='1')
        await settled()
        await shot('trial-front')
        await click('#rcFront')
        console.log('Design trial',await page.innerText('#rcDesign'),await page.innerText('#rcStats'))
        // Cancel: closing the dialog leaves the project as it was.
        await page.keyboard.press('Escape')
        await wait(()=>!dlg.open&&!job)
        assert.deepEqual(await summary(),initial)
        assert.deepEqual(await plane(),before)
        // The saved choice returns. A changed old project blocks this approval.
        await page.evaluate(()=>{openRecut(true).catch(fail)})
        await wait(()=>!!$('#rcDesk')&&!job)
        await aim(session.row)
        assert.equal(await page.inputValue('#rcChoice'),'design')
        await click('[data-end=trial]')
        await wait(()=>!job&&!!$('#rcAck')&&$('#rcReviewNext').hidden)
        await settled()
        await click('#rcAck')
        const original=fs.readFileSync(old)
        const changed=JSON.parse(original.toString('utf8').replace(/^\uFEFF/,''))
        changed.revision='stale-'+changed.revision
        fs.writeFileSync(old,JSON.stringify(changed))
        try{
          await click('[data-end=apply]')
          await wait(()=>!job&&/变化/.test($('#rcStatus')?.innerText||''))
          assert.deepEqual(await summary(),initial)
          assert.deepEqual(await plane(),before)
          console.log('Stale old project rejected',await page.innerText('#rcStatus'))
          await shot('stale')
        }finally{
          fs.writeFileSync(old,original)
        }
        await click('[data-end=apply]')
        await wait(()=>!dlg.open&&!job)
        const adopted=await plane()
        assert.equal(adopted.text,'星河渡口')
        assert.equal(adopted.original,before.original)
        assert.deepEqual([adopted.start,adopted.len],[before.start,before.len])
        assert.deepEqual(adopted.artwork.map(i=>[i.key,i.content.text]),[['caption','NIGHT PIER']])
        await at(80)
        await shot('adopted')
        // One undo returns to the rebuilt plane. Redo brings the write back.
        await page.keyboard.press('Control+z')
        await page.waitForFunction(id=>!job&&!p.clips.find(c=>c.id===id)?.plane?.artwork?.length,target)
        assert.deepEqual(await plane(),before)
        await shot('undone')
        await page.keyboard.press('Control+y')
        await page.waitForFunction(id=>!job&&p.clips.find(c=>c.id===id)?.plane?.artwork?.length===1,target)
        await saved('NIGHT PIER')
        fs.copyFileSync(project,path.join(folder,'ui-adopted.fw'))
        console.log('Adopted once, undone, redone and saved',project)
      } else if(scenario==='captionFront'||scenario==='captionKept'){
        // The old draft puts the caption over the title. The trial must stop,
        // keep the row unapplied and offer the front view with the words as a draft.
        // captionKept: the old primary is still the original word. The dialog
        // has no automatic layout for it, so the hint must not name one.
        const kept=scenario==='captionKept'
        assert.equal(before.artwork.length,0)
        const aim=id=>click('#rcItems button[data-id="'+id+'"]')
        const drawn=()=>wait(()=>!!$('.artDesk')&&!$('#artPaper').hidden&&/^\d+$/.test($('.artDesk').dataset.ready||''))
        const toFront=async()=>{
          await wait(()=>$('#rcBoard canvas')?.dataset.side==='before'&&!job)
          await aim(session.row)
          if(await page.inputValue('#rcChoice')!=='design'){
            await page.selectOption('#rcExisting',target)
            await wait(()=>!!$('#rcDesign')&&!job)
            await page.selectOption('#rcChoice','design')
          }
          await click('[data-end=trial]')
          await wait(()=>!job&&!!$('#rcToFront'))
          assert.match(await page.innerText('#rcDetails p'),/重叠/)
          assert.ok(await page.locator('[data-end=apply]').isHidden())
          assert.deepEqual(await plane(),before)
          const shown=await offered()
          if(kept)assert.ok(!shown.hint.includes('自动排版')&&shown.layout===0,shown.hint)
          else assert.ok(shown.auto&&shown.layout===1,shown.hint)
          return shown
        }
        const shown=await toFront()
        console.log('Unplaced',shown.hint,'layout choice',shown.layout)
        await shot(kept?'kept-unplaced':'unplaced')
        await click('#rcToFront')
        await drawn()
        if(kept){
          assert.match(await page.innerText('#artHelp'),/已填入旧版副标题，主文保留新片原字/)
          assert.match(await page.innerText('#artLayers'),/NIGHT PIER/)
          await shot('kept-front-draft')
          await click('#dialog [data-end=""]')
          await wait(()=>!dlg.open&&!job)
          assert.deepEqual(await summary(),initial)
          assert.deepEqual(await plane(),before)
          console.log('Kept word: caption-only draft cancelled without a change')
        } else {
          assert.match(await page.innerText('#artHelp'),/已填入旧版主文和副标题/)
          assert.match(await page.innerText('#artLayers'),/NIGHT PIER/)
          assert.match(await page.innerText('#artLayers'),/星河渡口/)
          await shot('front-draft')
          await click('#artFit')
          await page.waitForTimeout(300)
          await drawn()
          await shot('front-fit')
          await click('#dialog [data-end=""]')
          await wait(()=>!dlg.open&&!job)
          assert.deepEqual(await summary(),initial)
          assert.deepEqual(await plane(),before)
          console.log('Front view cancelled without a change')
          // Second pass: arrange there and apply once.
          await page.evaluate(()=>{openRecut(true).catch(fail)})
          await toFront()
          await click('#rcToFront')
          await drawn()
          await click('#artFit')
          await page.waitForTimeout(300)
          await drawn()
          await applyFront()
          const applied=await plane()
          assert.equal(applied.text,'星河渡口')
          assert.deepEqual(applied.artwork.map(i=>[i.key,i.content.text]),[['caption','NIGHT PIER']])
          assert.deepEqual([applied.start,applied.len,applied.original],[before.start,before.len,before.original])
          await at(80)
          await shot('front-applied')
          await page.keyboard.press('Control+z')
          await page.waitForFunction(id=>!job&&!p.clips.find(c=>c.id===id)?.plane?.artwork?.length,target)
          assert.deepEqual(await plane(),before)
          console.log('Arranged in the front view, applied once and undone')
        }
      } else if(scenario==='captionDisk'){
        // Another program writes the private project, the old design or the
        // film while an approved trial waits. Every write goes to the copies
        // in this profile, through this build's fw.exe like another editor.
        assert.ok(fw&&fs.existsSync(fw),'fw.exe '+fw)
        assert.equal(before.artwork.length,0)
        const {spawnSync}=require('node:child_process')
        const old=path.join(dataDir,'old.fw')
        const read=q=>JSON.parse(fs.readFileSync(q,'utf8').replace(/^\uFEFF/,''))
        const film=read(project).assets.find(a=>a.kind==='video').path
        assert.ok(path.isAbsolute(film)&&film.startsWith(dataDir),'private film '+film)
        const disk={project:fs.readFileSync(project),old:fs.readFileSync(old),film:fs.readFileSync(film)}
        const aim=id=>click('#rcItems button[data-id="'+id+'"]')
        const settled=()=>wait(()=>$('#rcBoard').getAttribute('aria-busy')==='false'&&$('#rcBoard canvas').style.visibility==='visible'&&!job)
        const pose=()=>page.evaluate(id=>{
          const c=p.clips.find(v=>v.id===id)
          return {text:c.text,angle:c.angle,x:c.x,scale:c.scale,opacity:c.opacity,artwork:c.plane.artwork||[]}
        },target)
        const memory=()=>page.evaluate(()=>({revision:p.revision,dirty:state.dirty,canUndo:state.canUndo,sel,
          volume:p.clips.find(c=>c.kind==='video').volume}))
        const onDisk=()=>read(project).clips.find(c=>c.id===target).angle
        // fw edit to a side file, then over the project. same=true keeps the
        // revision the editor read, so only the content tells the change.
        const elsewhere=(op,same)=>{
          const side=path.join(dataDir,'elsewhere.fw')
          const r=spawnSync(fw,['edit',project,'-',side],{input:JSON.stringify(op),encoding:'utf8'})
          assert.equal(r.status,0,r.stderr||r.stdout)
          const doc=read(side),revision=read(project).revision
          assert.notEqual(doc.revision,revision)
          if(same)doc.revision=revision
          fs.writeFileSync(project,same?JSON.stringify(doc):fs.readFileSync(side))
          fs.rmSync(side)
        }
        const open=async()=>{
          await page.evaluate(()=>{openRecut(true).catch(fail)})
          await wait(()=>!!$('#rcDesk')&&$('#rcBoard canvas')?.dataset.side==='before'&&!job)
          await aim(session.row)
          if(await page.inputValue('#rcChoice')!=='design'){
            await page.selectOption('#rcExisting',target)
            await wait(()=>!!$('#rcDesign')&&!job)
            await page.selectOption('#rcChoice','design')
          }
        }
        const finished=()=>!job&&$('#rcStatus').innerText!==''
        const results={}
        // The trial dialog opens at startup. Close it to edit the target first.
        await wait(()=>$('#rcBoard canvas')?.dataset.side==='before'&&!job)
        await page.keyboard.press('Escape')
        await wait(()=>!dlg.open&&!job)
        const start=await pose()
        const video=await page.evaluate(()=>p.clips.find(c=>c.kind==='video').id)

        // 1. Turned 4° in this editor: both layouts explain and keep it, and
        //    no prefilled front-view draft is offered for the row.
        await page.evaluate(id=>edit({op:'surfaceArt',id,t:80,values:{angle:4}}),target)
        await page.waitForFunction(id=>!job&&p.clips.find(c=>c.id===id).angle===4,target)
        await open()
        for(const layout of ['relative','fit']){
          await page.selectOption('#rcLayout',layout)
          await run('[data-end=trial]',finished)
          const shown=await offered()
          assert.match(shown.hint,/已改过.*回到编辑器/)
          assert.equal(shown.front,0)
          assert.equal(await page.locator('#rcAck').count(),0)
          assert.ok(await page.locator('[data-end=apply]').isHidden())
          results['edited-'+layout]=shown.hint
          if(layout==='relative')await shot('disk-edited-target')
        }
        await page.keyboard.press('Escape')
        await wait(()=>!dlg.open&&!job)
        await page.keyboard.press('Control+z')
        await page.waitForFunction(([id,a])=>!job&&p.clips.find(c=>c.id===id).angle===a,[target,start.angle])
        assert.deepEqual(await pose(),start)

        // 2. An unsaved edit elsewhere is not a disk change: trial and confirm.
        await page.evaluate(id=>edit({op:'set',id,values:{volume:.5}}),video)
        await page.waitForFunction(()=>!job&&state.dirty&&p.clips.find(c=>c.kind==='video').volume===.5)
        await open()
        await page.selectOption('#rcLayout','relative')
        await run('[data-end=trial]',()=>!job&&!!$('#rcAck'))
        await wait(()=>$('#rcBoard canvas')?.dataset.side==='after'&&$('#rcReviewNext').hidden)
        await settled()
        await click('#rcAck')
        assert.ok(await page.locator('[data-end=apply]').isEnabled())
        const held=await memory(), ready=await pose()
        assert.ok(held.dirty&&held.canUndo&&ready.artwork.length===0,JSON.stringify(held))
        const refuse=async(label,pattern)=>{
          await run('[data-end=apply]',finished)
          const status=await page.innerText('#rcStatus')
          assert.match(status,pattern,label)
          assert.ok(await page.evaluate(()=>dlg.open),label+' closed the dialog')
          assert.deepEqual(await memory(),held,label)
          assert.deepEqual(await pose(),ready,label)
          results[label]=status
          console.log('Refused',label,status)
        }

        // 3. The target turned 4° on disk, once with fw edit's new revision and
        //    once with the revision this editor read.
        elsewhere({op:'surfaceArt',id:target,t:80,values:{angle:4}},false)
        await refuse('targetNewRevision',/已被其他程序修改.*未采纳/)
        assert.equal(onDisk(),4)
        await shot('disk-stale-target')
        fs.writeFileSync(project,disk.project)
        elsewhere({op:'surfaceArt',id:target,t:80,values:{angle:4}},true)
        assert.equal(read(project).revision,JSON.parse(disk.project.toString('utf8').replace(/^\uFEFF/,'')).revision)
        await refuse('targetSameRevision',/已被其他程序修改.*未采纳/)
        assert.equal(onDisk(),4)
        // A new trial on that file is refused before it starts; the last one stays.
        await run('[data-end=trial]',finished)
        assert.match(await page.innerText('#rcStatus'),/已被其他程序修改.*未试迁移/)
        assert.ok(await page.locator('#rcAck').isChecked())
        results.trialOnChangedFile=await page.innerText('#rcStatus')
        // Another layer of the current project, revision kept.
        fs.writeFileSync(project,disk.project)
        elsewhere({op:'set',id:video,values:{volume:.25}},true)
        await refuse('currentProject',/已被其他程序修改/)
        fs.writeFileSync(project,disk.project)
        // The old design, revision kept.
        const changed=read(old)
        changed.clips.find(c=>c.id===session.row).plane.artwork[0].content.color='#204060'
        fs.writeFileSync(old,JSON.stringify(changed))
        await refuse('oldProject',/磁盘上的工程发生变化/)
        fs.writeFileSync(old,disk.old)
        // The new cut's film.
        fs.appendFileSync(film,Buffer.alloc(64))
        await refuse('film',/已变化|重新定位/)
        fs.writeFileSync(film,disk.film)

        // 4. Everything restored: the same confirmed trial is adopted once.
        assert.ok(fs.readFileSync(project).equals(disk.project)&&fs.readFileSync(old).equals(disk.old))
        await run('[data-end=apply]',()=>!job&&!dlg.open)
        const adopted=await pose(), now=await memory()
        assert.equal(adopted.text,'星河渡口')
        assert.deepEqual(adopted.artwork.map(i=>[i.key,i.content.text]),[['caption','NIGHT PIER']])
        assert.ok(Math.abs(adopted.angle-start.angle)<1e-6,JSON.stringify(adopted))
        assert.ok(now.dirty&&now.volume===.5,JSON.stringify(now))
        assert.ok(fs.readFileSync(project).equals(disk.project),'the adoption stays in memory until saved')
        await at(80)
        await shot('disk-adopted')
        // One undo per step: the adoption, then the unsaved volume edit.
        await page.keyboard.press('Control+z')
        await page.waitForFunction(id=>!job&&!p.clips.find(c=>c.id===id).plane.artwork?.length,target)
        assert.equal((await memory()).volume,.5)
        await page.keyboard.press('Control+z')
        await page.waitForFunction(()=>!job&&p.clips.find(c=>c.kind==='video').volume!==.5)
        await page.keyboard.press('Control+y')
        await page.waitForFunction(()=>!job&&p.clips.find(c=>c.kind==='video').volume===.5)
        await page.keyboard.press('Control+y')
        await page.waitForFunction(id=>!job&&p.clips.find(c=>c.id===id).plane.artwork?.length===1,target)

        // 5. Saving over the unchanged file works and becomes the new baseline.
        await saved('NIGHT PIER')
        const mine=fs.readFileSync(project)
        elsewhere({op:'surfaceArt',id:target,t:80,values:{angle:4}},true)
        const theirs=fs.readFileSync(project)
        await page.evaluate(id=>edit({op:'set',id,values:{volume:.6}}),video)
        await page.waitForFunction(()=>!job&&state.dirty)
        await page.keyboard.press('Control+s')
        await page.waitForFunction(()=>/已被其他程序修改.*未保存/.test($('#toast')?.innerText||''),null,{timeout:20000})
        results.save=await page.innerText('#toast')
        assert.ok(fs.readFileSync(project).equals(theirs),'the refused save wrote the file')
        assert.equal((await memory()).dirty,true)
        await shot('disk-stale-save')
        fs.writeFileSync(project,mine)
        await saved('NIGHT PIER')

        // 6. A project that was never saved has no file to compare with.
        await page.evaluate(path=>change('openVideo',{path},{reset:true}),film)
        await page.waitForFunction(()=>!job&&!state.path&&p.clips.length===1)
        await page.evaluate(()=>{openRecut(true).catch(fail)})
        await wait(()=>!!$('#rcDesk')&&$('#rcBoard canvas')?.dataset.side==='before'&&!job)
        await aim(session.first)
        await page.selectOption('#rcChoice','inherit')
        await run('[data-end=trial]',()=>!job&&!!$('#rcAck'))
        for(let i=0;i<8&&!await page.locator('#rcReviewNext').isHidden();i++){
          await page.waitForFunction(()=>$('#rcItems [aria-current=true] em')?.innerText.includes('已查看'))
          if(await page.locator('#rcReviewNext').isHidden())break
          await click('#rcReviewNext')
          await page.waitForTimeout(400)
        }
        await wait(()=>$('#rcReviewNext').hidden&&$('#rcBoard canvas')?.dataset.side==='after')
        await settled()
        await click('#rcAck')
        await run('[data-end=apply]',()=>!job&&!dlg.open)
        assert.ok(await page.evaluate(()=>p.clips.some(c=>c.param==='first'&&c.plane)))
        assert.equal(await page.evaluate(()=>state.path),null)
        await shot('disk-unsaved-adopted')
        results.unsavedProject='adopted'
        fs.writeFileSync(path.join(shots,[tag,sample,'disk.json'].join('-')),JSON.stringify(results,null,2))
        console.log('Disk checks',JSON.stringify(results))
      } else {
        // Reopened from disk: only the caption changes, in the front-view editor.
        assert.equal(before.text,'星河渡口')
        assert.deepEqual(before.artwork.map(i=>[i.key,i.content.text]),[['caption','NIGHT PIER']])
        await at(80)
        await page.evaluate(id=>{sel=id;inspector()},target)
        await click('#controls [data-do=artOpen]:visible')
        const drawn=()=>wait(()=>!!$('.artDesk')&&!$('#artPaper').hidden&&/^\d+$/.test($('.artDesk').dataset.ready||''))
        await drawn()
        await shot('reopened-front')
        await click('#artLayers [data-layer="0"]')
        await fill('#artText','BLUE BAY')
        await page.waitForTimeout(400)
        await drawn()
        await shot('edition-front')
        await applyFront()
        const edited=await plane()
        assert.equal(edited.text,'星河渡口')
        assert.deepEqual(edited.artwork.map(i=>[i.key,i.content.text]),[['caption','BLUE BAY']])
        const blank=v=>({...v,artwork:v.artwork.map(i=>({...i,content:{...i.content,text:''}}))})
        assert.deepEqual(blank(edited),blank(before))
        await shot('edition')
        await saved('BLUE BAY')
        fs.copyFileSync(project,path.join(folder,'ui-edition.fw'))
        console.log('Reopened, changed only the caption and saved',project)
      }
    } else if(['foreground','autoForeground'].includes(scenario)){
      const auto=scenario==='autoForeground'
      await at(auto?105:108)
      await click('[data-do=pick]')
      if(auto)await hit(593,341,false)
      else await hit(621,338,false)
      await wait(()=>tapChoice()?.role==='text')
      console.log('Anchor',await page.evaluate(()=>[T,tap.point,tapChoice().rect]))
      await click('[data-do=tapText]')
      await wait(()=>$('#repSettings') && !job)
      const located=await page.evaluate(()=>[+$('#in').value,+$('#out').value+1])
      console.log('Third title, automatic range before manual correction',located)
      if(located[0]!==101 || located[1]!==141){
        await page.selectOption('#scope','range')
        await fill('#in','101')
        await fill('#out','140')
      }
      await fill('#srcText','FIELD NOTES')
      await fill('#newText','FIELD GUIDE')
      await click('#repTry')
      await wait(()=>$('#repCanvas')?.dataset.view==='result')
      await checkCanvas()
      await click('[data-end=go]')
      await wait(()=>p.clips.length===2 && !dlg.open)
      const measured=await page.evaluate(async()=>{
        const c=p.clips[1], guardPixels=[]
        for(let t=113;t<122;t++){
          const frame=async original=>new Uint32Array(await rpc('frame',{t,quality:'full',settled:true,shared:false,original},true),8)
          const before=await frame(true),after=await frame(false)
          let changed=0
          for(let y=0;y<540;y++)for(let x=600;x<684;x++)if(before[y*960+x]!==after[y*960+x])changed++
          guardPixels.push(changed)
        }
        return {font:c.font,size:c.size,rect:c.rect,source:[c.cleanFrame,c.cleanOther],guardPixels}
      })
      console.log('Before manual guard', measured)
      if(auto){
        assert.deepEqual(located,[101,141])
        assert.deepEqual(measured.source,[100,141])
        assert.ok(measured.guardPixels.every(n=>n===0))
      }
      await shot('anchor')
      await at(116)
      await click('[data-do=checkMotion]')
      await wait(()=>+$('#continuity canvas')?.dataset.frame===116)
      await shot('occluded')
      await click('[data-end=guard]')
      await click('#guardExact summary')
      for(const [i,v] of [600,0,84,540].entries())await fill('#guardPx'+i,String(v))
      await fill('#guardIn','113')
      await fill('#guardOut','121')
      await shot('guard-exact')
      await click('[data-end=preview]')
      await wait(()=>$('#obReview canvas')?.dataset.view==='after')
      await checkCanvas()
      await shot('guard-preview')
      await click('[data-end=apply]')
      await wait(()=>!!$('#continuity') && !job && p.clips.length===3)
      await click('#loopFull')
      await wait(()=>$('#continuity canvas')?.dataset.detail==='false')
      await shot('guard-accepted')
      await page.keyboard.press('Escape')
      await wait(()=>!dlg.open)
      const proof=await page.evaluate(async()=>(await rpc('agentTaskResume')).canvas[0])
      console.log('Foreground receipts',proof.range,proof.samples.map(x=>[x.frame,x.pixels]))
      assert.deepEqual(proof.range,[113,122])
      assert.equal(proof.samples.filter(s=>s.expect==='same' && s.pixels===0).length,2)
      const changed=await page.evaluate(async()=>{
        const results=[]
        for(let t=112;t<=122;t++){
          const frame=async original=>new Uint32Array(await rpc('frame',{t,quality:'full',settled:true,shared:false,original},true),8)
          const source=await frame(true), edited=await frame(false)
          let guard=0,outside=0
          for(let i=0;i<source.length;i++)if(source[i]!==edited[i]){
            if(i%960>=600 && i%960<684)guard++
            else outside++
          }
          results.push({t,guard,outside})
        }
        return results
      })
      console.log('Source comparison',changed)
      assert.ok(changed.slice(1,-1).every(f=>f.guard===0))
      assert.ok(changed.at(0).outside>0 && changed.at(-1).outside>0)
      await page.keyboard.press('Control+z')
      await wait(()=>p.clips.length===2)
      await page.keyboard.press('Control+z')
      await wait(()=>p.clips.length===1)
      assert.deepEqual(await summary(),initial)
    } else if(scenario==='flash'){
      await page.evaluate(()=>select(p.clips.find(c=>c.kind==='patch').id))
      await click('[data-do=checkMotion]')
      await wait(()=>+$('#continuity canvas')?.dataset.frame===14)
      await click('#loopScan')
      await wait(()=>$('#loopList [data-flash]')&&!job)
      assert.equal(await page.locator('#loopList [data-flash]').count(),1)
      assert.equal(await page.locator('#loopList [data-flash]').getAttribute('data-flash'),'18')
      await click('#loopList [data-flash]')
      await wait(()=>+$('#continuity canvas').dataset.frame===18)
      console.log('Temporal',await page.locator('#loopInfo').innerText(),await page.locator('#loopList [data-flash]').innerText())
      await shot('alert')
      await page.setViewportSize({width:940,height:620})
      await click('#loopPrev')
      await wait(()=>+$('#continuity canvas').dataset.frame===17)
      await click('#loopNext')
      await wait(()=>+$('#continuity canvas').dataset.frame===18)
      await click('#loopFull')
      await wait(()=>$('#continuity canvas').dataset.detail==='false')
      await shot('context')
      await page.keyboard.press('Escape')
      await wait(()=>!dlg.open)
      assert.deepEqual(await summary(),initial)
    } else if(scenario==='continuity'){
      await hit(248,136)
      await wait(()=>!!$('#repSettings') && !job)
      await fill('#srcText','FIELD NOTES')
      await fill('#newText','FIELD GUIDE')
      await click('#repMore summary')
      await page.locator('#autoStyle').check()
      await click('#repTry')
      await wait(()=>$('#repCanvas')?.dataset.view==='result' && $('.canvasProof')?.dataset.state)
      if(await page.locator('.canvasProof input').count())await page.locator('.canvasProof input').check()
      await click('[data-end=go]')
      await wait(()=>p.clips.length===2 && !dlg.open)
      const layer=await page.evaluate(()=>p.clips[1])
      console.log('Repair source',layer.cleanFrame,layer.cleanOther,layer.repair)
      await click('[data-do=checkMotion]')
      const loopFrame=n=>page.waitForFunction(n=>+$('#continuity canvas')?.dataset.frame===n,n)
      await loopFrame(14)
      await click('#loopScan')
      await wait(()=>$('#loopList [data-band]')&&!job)
      const old=await page.evaluate(()=>$('#loopInfo').innerText)
      console.log('Sources',old,await page.locator('#loopList').innerText())
      await click('#loopScan')
      await wait(()=>!job && $('#loopInfo')?.innerText.includes('复用 40 帧'))
      await click('#loopNext')
      await loopFrame(15)
      await click('[data-mark=闪烁]')
      await click('#loopList .marked')
      await click('#loopPlay')
      await wait(()=>+$('#continuity canvas').dataset.frame>16)
      await click('#loopPlay')
      await click('#loopList .marked')
      await loopFrame(15)
      await shot('loop')
      await small()
      await click('#loopBefore')
      await click('#loopFull')
      await wait(()=>$('#continuity canvas').dataset.view==='before'&&$('#continuity canvas').dataset.detail==='false')
      await shot('loop-small')
      await click('[data-end=plate]')
      await fill('#plateN','3')
      await click('[data-end=use]')
      await wait(()=>$('#obReview canvas')?.dataset.view==='after')
      await click('[data-end=apply]')
      await wait(()=>!!$('#continuity') && !job && $('#loopList [data-band]'))
      assert.equal(await page.evaluate(()=>p.clips[1].cleanFrame),3)
      await click('[data-end=guard]')
      const rect=await page.locator('#guardEditor canvas').boundingBox()
      await page.mouse.move(rect.x+rect.width*0.2,rect.y+rect.height*0.2)
      await page.mouse.down()
      await page.mouse.move(rect.x+rect.width*0.31,rect.y+rect.height*0.31,{steps:4})
      await page.mouse.up()
      await fill('#guardOut','16')
      await shot('selection')
      await click('[data-end=preview]')
      await wait(()=>$('#obReview canvas')?.dataset.view==='after')
      await click('[data-end=back]')
      await wait(()=>$('#guardOut')?.value==='16')
      await click('[data-end=preview]')
      await wait(()=>$('#obReview canvas')?.dataset.view==='after')
      await checkCanvas()
      await shot('guard')
      await click('[data-end=apply]')
      await wait(()=>!!$('#continuity') && !job && p.clips.length===3)
      assert.deepEqual((await summary())[2].slice(0,3),['cutout',15,2])
      await page.keyboard.press('Escape')
      await wait(()=>!dlg.open)
      for(const n of [2,2,1]){
        const old=await page.evaluate(()=>p.revision)
        await page.keyboard.press('Control+z')
        await page.waitForFunction(([n,old])=>p.clips.length===n&&p.revision!==old,[n,old])
      }
      assert.deepEqual(await summary(),initial)
    } else if(scenario==='firstPaint'){
      // Include the initial double-click and both inputs. Keep the shortcut-
      // to-result measurement separate from the automated typing interval.
      const fs=require('node:fs')
      const log=[]
      await page.evaluate(()=>{
        window.addEventListener('dblclick',()=>{window.gestureAt=performance.now()},true)
        window.addEventListener('keydown',e=>{
          if(e.ctrlKey && e.key==='Enter')window.tryAt=performance.now()
        },true)
      })
      for(let i=0;i<10;i++){
        const [frame,x,y,start]=i%2?[105,593,341,101]:[14,248,136,4]
        await at(frame)
        await wait(()=>!rendering&&!pending&&!dlg.open&&!job&&mode==='select')
        await hit(x,y)
        await wait(()=>dlg.open&&!!$('#repSettings')||!tap.busy&&tapChoice()?.role==='text')
        const manual=await page.evaluate(()=>!dlg.open)
        if(manual)await click('[data-do=tapText]')
        await fill('#srcText','FIELD NOTES')
        await fill('#newText','FIELD GUIDE')
        await page.keyboard.press('Control+Enter')
        await wait(()=>$('#repCanvas')?.dataset.view==='result')
        const range=await page.evaluate(()=>[+$('#in').value,+$('#out').value+1])
        assert.deepEqual(range,[start,start+40])
        await page.evaluate(()=>{
          const cv=$('#repCanvas')
          new MutationObserver((_,observer)=>{
            if(cv.dataset.zoom!=='full')return
            window.fullAt=performance.now()
            observer.disconnect()
          }).observe(cv,{attributes:true,attributeFilter:['data-zoom']})
          $('#repFull').addEventListener('click',()=>{window.fullBegin=performance.now()},{once:true})
        })
        await click('#repFull')
        await wait(()=>$('#repCanvas').dataset.zoom==='full' && canvasTimings.at(-1)?.checked!=null)
        const row=await page.evaluate(()=>{
          const g=canvasTimings.at(-1),cv=$('#repCanvas'), round=n=>Math.round(10*n)/10
          return {frame:T,dimensions:[cv.width,cv.height],pick:g.picked,hint:g.hint,span:g.span,
            input:round(tryAt-gestureAt),first:round(g.start+g.paint-gestureAt),
            afterShortcut:round(g.start+g.paint-tryAt),requestToDraw:round(g.paint-g.requested),
            full:round(fullAt-fullBegin),review:round(g.start+g.checked-gestureAt),
            anchorMs:g.anchorMs,anchorReused:g.anchorReused,skipped:g.skipped}
        })
        assert.deepEqual(row.dimensions,[960,540])
        assert.ok(row.first>0 && row.afterShortcut>=0 && row.full>0)
        log.push({...row,manual})
        fs.writeFileSync(path.join(dir,tag+'-gestures.json'),JSON.stringify(log))
        await page.keyboard.press('Escape')
        await wait(()=>!dlg.open&&!job)
      }
      assert.deepEqual(await summary(),initial)
      console.log('Direct previews, dismissed after checking',log)
    } else if(scenario==='canvas') {
      const graphic=sample==='scene'
      if(graphic){
        await click('[data-do=pick]')
        await hit(152,158,false)
        await wait(()=>tapData()?.candidates?.length)
        const mark=await page.locator('[data-do=tapOption]').allTextContents()
        console.log('Candidates',mark)
        if(mark.includes('图形'))await page.getByRole('button',{name:'图形',exact:true}).first().click()
        await click('[data-do=tapBox]')
        await click('[data-end=remove]')
        await wait(()=>$('#obReview canvas')?.dataset.view==='after')
      }else{
        await hit(248,136)
        await wait(()=>!!$('#repSettings') && !job)
        const bounds=await page.evaluate(()=>[+$('#in').value,+$('#out').value+1])
        console.log('Resolved range',bounds)
        assert.ok(bounds[0]<=14 && bounds[1]>14 && bounds[1]<74)
        await fill('#srcText','FIELD NOTES')
        await fill('#newText','FIELD GUIDE')
        await click('#repTry')
        await wait(()=>$('#repCanvas')?.dataset.view==='result')
        await click('#repFull')
        await wait(()=>$('#repCanvas').dataset.zoom==='full')
      }
      await wait(()=>$('.canvasProof')?.dataset.state)
      if(!graphic)await click('.canvasProof summary')
      await shot('preview')
      console.log('Evidence',await page.locator('.canvasProof').innerText())
      if(await page.locator('.canvasProof input').count())await page.locator('.canvasProof input').check()
      const exact=await page.evaluate(()=>{
        const cv=$('#repCanvas')||$('#obReview canvas')
        window.composedTrial=cv.getContext('2d').getImageData(0,0,cv.width,cv.height)
        return [cv.width,cv.height]
      })
      assert.deepEqual(exact,[960,540])
      await click(graphic?'[data-end=apply]':'[data-end=go]')
      await wait(()=>p.clips.length===2 && !dlg.open)
      const equal=await page.evaluate(async()=>{
        const buf=await rpc('frame',{t:14,quality:'full',settled:true,shared:false},true)
        const data=new Uint8ClampedArray(buf,8), saved=window.composedTrial.data
        return data.length===saved.length && data.every((v,i)=>v===saved[i])
      })
      assert.ok(equal,'Committed frame differs from exact preview')
      const record=await page.evaluate(async()=>(await rpc('agentTaskResume')).canvas[0])
      assert.equal(record.appearanceId,(await summary()).at(-1)[4])
      assert.ok(record.samples.some(q=>q.pixels>0))
      assert.ok(record.samples.filter(q=>q.expect==='same').every(q=>q.pixels===0))
      assert.equal(record.level,'group')
      if(!graphic){
        assert.equal(record.anchor.frame,14)
        assert.equal(typeof record.anchor.reused,'boolean')
        assert.ok(record.anchor.pixels>0)
        assert.ok(Number.isInteger(record.anchor.estimatedPixels)&&record.anchor.estimatedPixels>=0)
        assert.ok(record.anchor.sourceFrames.every(t=>t===3||t===44))
        if(record.anchor.needsReview)assert.equal(record.status,'review')
      }
      console.log('Receipt',record.range,record.status,record.anchor,record.cost,record.samples.map(q=>[q.frame,q.pixels]),await page.evaluate(()=>canvasTimings))
      await click('[data-do=assistant]')
      await wait(()=>!!$('[data-ai=wfCanvas]'))
      await click('[data-ai=wfCanvas]')
      await shot('receipt')
      await page.keyboard.press('Escape')
      await click('[data-ai=close]')
      if(!graphic){
        const pair=await summary()
        await page.setViewportSize({width:940,height:620})
        await at(105)
        await hit(593,341)
        await wait(()=>$('#repReuse')&&!job)
        assert.equal(await page.inputValue('#newText'),'')
        await page.selectOption('#repReuse',pair[1][4])
        assert.deepEqual(await page.evaluate(()=>[$('#srcText').value,$('#newText').value,
          +$('#in').value,+$('#out').value+1]),['FIELD NOTES','FIELD GUIDE',101,141])
        await shot('reuse')
        await page.keyboard.press('Control+Enter')
        await wait(()=>$('#repCanvas').dataset.view==='result')
        await checkCanvas()
        await click('[data-end=go]')
        await wait(()=>!dlg.open&&p.clips.length===3)
        assert.deepEqual((await summary()).slice(0,2),pair)
        const other=await page.evaluate(()=>{
          const c=p.clips[2]
          return [c.text,c.cleanFrame,c.cleanOther,!c.objectId||c.objectId!==p.clips[1].objectId]
        })
        assert.deepEqual(other,['FIELD GUIDE',100,141,true])
        await page.keyboard.press('Control+z')
        await wait(()=>p.clips.length===2)
        assert.deepEqual(await summary(),pair)
      }
      await page.keyboard.press('Control+z')
      await wait(()=>p.clips.length===1)
      assert.deepEqual(await summary(),initial)
    } else if (scenario === 'index') {
      const row = JSON.parse(require('node:fs').readFileSync('sample/海岸手记/type.json','utf8'))[0]
      await page.evaluate(async row => {
        const index = {base:p.revision, clip:row.id,start:0,end:120,ops:[row]}
        accept(await rpc('typeset',{id:row.id,t:14,base:p.revision,index,items:[]}))
      },row)
      await at(14)
      await hit(125,309)
      await wait(() => $('#srcText')?.value==='朝 潮' && !job)
      assert.equal(await page.evaluate(()=>document.activeElement.id),'newText')
      await fill('#newText','晨 雾')
      await click('#repTry')
      await wait(() => $('#repCanvas')?.dataset.view === 'result' && !job)
      await checkCanvas()
      await click('[data-end=go]')
      await wait(() => p.clips.length===2)
      assert.deepEqual(await page.evaluate(()=>p.clips.slice(1).map(c=>[c.text,c.param])),[['晨 雾','title_1']])
    } else if (scenario === 'moving') {
      await at(32)
      await hit(176,96)
      await wait(()=>!!$('#repSettings') && !job)
      assert.deepEqual(await page.evaluate(()=>[+$('#in').value,+$('#out').value]),[10,81])
      assert.ok(await page.locator('#repTrack').isChecked())
      await fill('#srcText','WINTER WALK')
      await fill('#newText','SUMMER SUN')
      await shot('range')
      await click('#repTry')
      await wait(()=>$('#repCanvas')?.dataset.view==='result' && !job)
      await click('#repEnd')
      await wait(()=>+$('#repCanvas').dataset.frame===81)
      await shot('preview')
      await click('#repNext')
      await wait(()=>+$('#repCanvas').dataset.frame===82)
      assert.match(await page.locator('#repNote').innerText(),/保留原画面/)
      await checkCanvas()
      await click('[data-end=go]')
      await wait(()=>p.clips.length===2 && !dlg.open)
      assert.deepEqual((await summary()).at(-1).slice(0,4),['patch',10,72,'SUMMER SUN'])
      // A fitted word can use a planar chart or the text tracker. Measure the
      // committed motion against the animation that generated the source.
      const drift=await page.evaluate(()=>{
        const c=p.clips[1], hits=motionIndex(c).hits
        const center=t=>{
          const pose=hits.get(tmFrame(c,t))
          if(!pose)return null
          const [x,y]=pose.q ? chartMap(pose.q).at(.5,.5) :
            [pose.rect[0]+pose.rect[2]/2,pose.rect[1]+pose.rect[3]/2]
          return [x*p.width-Math.round((t-32)*3.4),y*p.height-Math.round(18*Math.sin(t*.08))]
        }
        const base=center(32)
        return Array.from({length:c.len},(_,i)=>{
          const pt=center(c.start+i)
          return pt && Math.hypot(pt[0]-base[0],pt[1]-base[1])
        })
      })
      assert.ok(drift.every(d=>d!=null),JSON.stringify(drift))
      const p95=drift.sort((a,b)=>a-b)[Math.floor(drift.length*.95)]
      console.log('Committed positions',drift.length,'p95 displacement error',p95.toFixed(3),'px')
      assert.ok(p95<2.0)
      await at(75)
      await shot('applied')
      await page.keyboard.press('Control+z')
      await wait(()=>p.clips.length===1)
      assert.deepEqual(await summary(),initial)
    } else if (scenario === 'edge') {
      // Exercise an open analysis boundary independently of sample duration.
      await page.evaluate(() => {
        const send=rpc
        rpc=async (name,...args)=>{
          const answer=await send(name,...args)
          return name==='textSpan' ? {...answer,moving:true,openEdge:true,reason:'moving'} : answer
        }
      })
      await hit(125,309)
      await wait(()=>!!$('#repSettings') && !job)
      assert.match(await page.locator('#repSource').innerText(),/有运动.*超出分析时段/)
      assert.ok(await page.locator('#repTrack').isChecked())
      await page.setViewportSize({width:940,height:620})
      await shot('edge')
      await page.keyboard.press('Escape')
      assert.deepEqual(await summary(),initial)
    } else if (scenario === 'late') {
      // Delay delivery of a real answer. A correction entered during the
      // analysis or a closed dialog must win over the stale answer.
      await page.evaluate(() => {
        const originalRpc=rpc
        rpc=async (op,...args)=>{
          const result=await originalRpc(op,...args)
          if(op==='textSpan')await new Promise(r=>window.resumeRange=r)
          return result
        }
      })
      await hit(125,309)
      await wait(() => !!window.resumeRange)
      await page.selectOption('#scope','range')
      await fill('#in','6')
      await fill('#out','20')
      await page.evaluate(()=>{window.resumeRange();window.resumeRange=null})
      await wait(()=>!job)
      assert.deepEqual(await page.evaluate(()=>[+$('#in').value,+$('#out').value]),[6,20])
      await page.keyboard.press('Escape')
      await hit(125,309)
      await wait(() => !!window.resumeRange)
      await page.keyboard.press('Escape')
      await page.evaluate(()=>window.resumeRange())
      await wait(()=>!job && !dlg.open)
      assert.deepEqual(await summary(),initial)
    } else if (scenario === 'preserve') {
      assert.equal(sample, 'scene')
      await hit(125,309)
      await wait(() => $('#repSettings') && !job)
      await fill('#srcText','朝 潮')
      await page.locator('#repKeep').check()
      await click('#repTry')
      await wait(() => $('#repCanvas')?.dataset.view === 'result' && !job)
      await click('#repCompare')
      await wait(() => !$('#repWipe').hidden)
      assert.equal(await page.innerText('#repWipe .wipeTag.r'), '重绘试样')
      await checkCanvas()
      await click('[data-end=go]')
      await wait(() => !dlg.open && p.clips.some(c => c.usesOriginal))
      await hit(125,309)
      await wait(() => !!typeSession)
      await page.setViewportSize({width:940,height:620})
      await page.keyboard.press('Escape')
      await wait(() => !typeSession && $('#tools').clientWidth > 0)
      for (const op of ['toolMenu','compare'])
        await page.locator('#tools [data-do='+op+']').click({trial:true})
      assert.ok(await page.evaluate(() => $('#tools').scrollWidth <= $('#tools').clientWidth))
      await page.keyboard.press('Control+z')
      await wait(() => p.clips.length === 1)
      assert.deepEqual(await summary(),initial)
    } else if (scenario === 'direct') {
      const baseline = await page.evaluate(() => p.revision)
      if (sample === 'scene') {
        await hit(125,309)
        await wait(() => $('#repSettings') && !job)
        assert.deepEqual(await page.evaluate(() => [$('#srcText').value,document.activeElement.id,+$('#in').value,+$('#out').value]), ['', 'srcText', 0, 29])
        await shot('direct')
        await page.setViewportSize({width:940,height:620})
        await shot('small')
        await click('#repChoose')
        await wait(() => mode === 'pick' && !!tapData() && !dlg.open)
        await click('[data-do=tapText]')
        await wait(() => $('#repSettings') && !job)
        await fill('#srcText','朝 潮')
        await page.keyboard.press('Enter')
        await page.keyboard.insertText('晨 光')
        await page.keyboard.press('Control+Enter')
        await wait(() => $('#repCanvas')?.dataset.view === 'result' && !job)
        await click('#repEnd')
        await wait(() => +$('#repCanvas').dataset.frame === 29)
        await click('#repNext')
        await wait(() => +$('#repCanvas').dataset.frame === 30)
        assert.match(await page.locator('#repNote').innerText(), /保留原画面/)
        await click('#repAnchor')
        await click('#repFull')
        await small()
        await wait(() => $('#repCanvas').dataset.zoom === 'full' && +$('#repCanvas').dataset.frame === 14)
        await shot('result')
        await fill('#newText','晨 雾')
        assert.equal(await page.locator('[data-end=go]').isVisible(),false)
        await page.keyboard.press('Escape')
        await wait(() => !dlg.open)
        assert.deepEqual(await summary(),initial)
        await hit(125,309)
        await wait(() => $('#repSettings') && !job)
        await fill('#srcText','朝 潮')
        await fill('#newText','晨 光')
        await click('#repTry')
        await wait(() => $('#repCanvas')?.dataset.view === 'result' && !job)
        await checkCanvas()
        await click('[data-end=go]')
        await wait(() => p.clips.length===2 && !dlg.open)
        assert.deepEqual((await summary()).at(-1).slice(0,4),['patch',0,30,'晨 光'])
      }
      const created = await summary()
      await hit(125,309)
      await wait(() => !!typeSession && $('#tyCopy')?.value === '晨 光')
      await page.locator('#tyCopy').click()
      await page.keyboard.press('Control+a')
      await page.keyboard.insertText('晨 雾')
      await wait(() => $('#tyCopy').value === '晨 雾')
      await shot('edit')
      await click('#tySave')
      await wait(() => !typeSession && p.clips.some(c => c.text === '晨 雾'))
      assert.equal((await summary()).length,created.length)
      await page.keyboard.press('Control+z')
      await wait(() => p.clips.some(c => c.text === '晨 光'))
      assert.deepEqual(await summary(),created)
      if (sample === 'scene') {
        await page.keyboard.press('Control+z')
        await wait(() => p.clips.length===1)
        assert.deepEqual(await summary(),initial)
      }
      assert.equal(await page.evaluate(() => p.revision),baseline)
    } else if (scenario === 'pages') {
      const last=await page.evaluate(async()=>{
        await edit(Array.from({length:70},(_,i)=>({op:'caption',t:i,len:1,text:'字幕 '+(i+1)})))
        const c=p.clips.find(c=>c.text==='字幕 70')
        select(c.id)
        return c.id
      })
      await at(69)
      const before=await summary()
      await click('[data-do=tab-objects]')
      await wait(()=>$('#obList .obRow[aria-current=true]')?.textContent.includes('字幕 70'))
      assert.equal(await page.locator('#obList .obRow[aria-current=true] button').getAttribute('data-locate'),last)
      await click('[data-do=assistant]')
      await wait(()=>$('#wfHere')?.textContent.includes('字幕 70'))
      await click('[data-ai=wfHere]')
      await wait(()=>$('#wfCount')?.textContent.includes('65–70'))
      assert.equal(await page.evaluate(()=>document.activeElement.getAttribute('aria-label')),'修改 字幕 70')
      await fill('[aria-label="修改 字幕 70"]','片尾')
      await shot('last-page')
      await click('#wfPrev')
      await wait(()=>$$('.wfRow').length===64)
      await fill('[aria-label="修改 字幕 1"]','片头')
      await click('#wfNext')
      await wait(()=>$$('.wfRow').length===6)
      assert.equal(await page.inputValue('[aria-label="修改 字幕 70"]'),'片尾')
      assert.equal(await page.locator('#wfRows input:checked').count(),1)
      await click('[data-end=go]')
      await wait(()=>agent.draft?.workflow?.ok && agent.draft.groups.length===2)
      await click('[data-ai=apply]')
      await wait(()=>!agent.draft && p.clips[1].text==='片头' && p.clips.at(-1).text==='片尾')
      assert.deepEqual((await summary()).slice(2,-1),before.slice(2,-1))
      await page.keyboard.press('Control+z')
      await wait(()=>p.clips[1].text==='字幕 1')
      assert.deepEqual(await summary(),before)
    } else if (scenario === 'task') {
      const task=JSON.parse(require('node:fs').readFileSync('examples/studio/headlines-task.json','utf8'))
      const [a,b]=task.requirements.targets
      task.requirements.foreground=[a,b].map(t=>({id:t.id,range:[t.range[0]+2,t.range[0]+4],area:[0,0,.04,.04]}))
      await click('[data-do=assistant]')
      await wait(()=>agent.open && !!$('#aWorkflow'))
      await click('[data-ai=wfOpen]')
      await fill('#wfPlan',JSON.stringify({...task,candidate:{targets:[a.id]}}))
      await click('[data-end=go]')
      await wait(()=>!!$('[data-end=repair]') && !agent.draft)
      await shot('omitted')
      await click('.wfIssue [data-wftime="74"]')
      await wait(()=>T===74 && sel===p.clips[5].id && !dlg.open)
      await click('[data-ai=wfResume]')
      await wait(()=>agent.draft?.workflow?.status==='ready' && !job)
      assert.equal(await page.evaluate(()=>agent.draft.workflow.requirementKey.length),64)
      await page.setViewportSize({width:940,height:620})
      await click('#aReview [data-group]')
      await wait(()=>!!$('[data-ai=wfCheck]'))
      await click('[data-ai=wfCheck]')
      await wait(()=>!!$('#wfSamples') && agent.draft.workflow.canAcceptSelection)
      await page.keyboard.press('Escape')
      await shot('partial')
      await click('[data-ai=apply]')
      await click('[data-end=accept]')
      await wait(()=>!agent.draft && pendingTask?.task.requirements.targets.length===1)
      assert.equal(await page.evaluate(()=>p.clips.filter(c=>['晨 雾','潮 声'].includes(c.text)).length),1)
      assert.deepEqual(await page.evaluate(()=>pendingTask.task.requirements.foreground),task.requirements.foreground)
      await shot('continue')
      await click('[data-ai=wfResume]')
      await wait(()=>agent.draft?.workflow?.status==='ready')
      assert.deepEqual(await page.evaluate(()=>agent.draft.workflow.protected.map(g=>g.frame)),[2,3,62,63])
      await click('[data-ai=apply]')
      await wait(()=>!agent.draft && p.clips[3].text==='晨 雾' && p.clips[5].text==='潮 声')
      await page.keyboard.press('Control+z')
      await wait(()=>pendingTask?.task.requirements.targets.length===1)
      await page.keyboard.press('Control+z')
      await wait(()=>pendingTask?.task.requirements.targets.length===2)
      assert.deepEqual(await summary(),initial)
      assert.equal(await page.evaluate(()=>pendingTask.task.requirements.version),1)
      assert.equal((await summary())[4][3],'余 晖')
      console.log('PASS independent requirements, partial adoption, resume and both undo points')
    } else if (scenario === 'workflow') {
      const base = await page.evaluate(()=>p.revision)
      await click('[data-do=assistant]')
      await wait(()=>agent.open && !!$('#aWorkflow'))
      assert.equal(await page.evaluate(()=>agent.conn.ready),false)
      await wait(()=>!!$('[data-ai=wfHere]'))
      await shot('local')
      await click('[data-ai=wfHere]')
      await wait(()=>$$('#wfRows input:checked').length===1)
      assert.equal(await page.evaluate(()=>document.activeElement.getAttribute('aria-label')),'修改 晨 光')
      await page.keyboard.press('Escape')
      await wait(()=>!dlg.open)
      await click('[data-ai=wfEdit]')
      await wait(()=>$$('.wfRow').length===6)
      assert.equal(await page.locator('#wfRows input:checked').count(),0)
      await fill('[aria-label="修改 晨 光"]','晨 雾')
      await fill('#wfFind','暗 流')
      await wait(()=>$$('.wfRow').length===1)
      await fill('[aria-label="修改 暗 流"]','潮 声')
      await fill('#wfFind','')
      await wait(()=>$$('.wfRow').length===6)
      assert.equal(await page.locator('#wfRows input:checked').count(),2)
      await page.setViewportSize({width:940,height:620})
      await shot('choose')
      await click('[data-end=go]')
      await wait(()=>agent.draft?.workflow?.ok && agent.draft.groups.length===2 && !dlg.open)
      const task = await page.evaluate(()=>agent.draft.workflow.task)
      assert.deepEqual(await summary(),initial)
      await shot('draft')
      await click('[data-ai=before]')
      await wait(()=>!agentKey())
      await click('[data-ai=after]')
      await wait(()=>!!agentKey())
      await click('[data-ai=wfReport]')
      await wait(()=>!!$('#wfSamples'))
      await shot('report')
      await click('#wfSamples [data-wftime="74"]')
      await wait(()=>T===74 && !dlg.open)
      await click('#aReview [data-group]')
      await wait(()=>!!$('[data-ai=wfCheck]') && agent.draft.groups.filter(g=>g.selected).length===1)
      await click('[data-ai=apply]')
      await wait(()=>!!$('#wfSamples') && agent.draft.workflow.issues.some(i=>i.code==='missed'))
      await shot('missed')
      await click('[data-end=restore]')
      await wait(()=>!!$('#wfSamples') && agent.draft.workflow.ok && agent.draft.groups.every(g=>g.selected))
      await page.keyboard.press('Escape')
      await page.setViewportSize({width:1536,height:940})
      await at(14)
      await shot('verified')
      await click('.wfMeasures summary')
      await click('#wfProbes [data-time="74"]')
      await wait(()=>T===74)
      await click('#wfProbes [data-time="14"]')
      await wait(()=>T===14)
      await click('[data-ai=apply]')
      await wait(()=>!agent.draft && p.clips[3].text==='晨 雾' && p.clips[5].text==='潮 声')
      assert.equal((await summary())[4][3],'余 晖')
      await page.keyboard.press('Control+z')
      await wait(()=>p.clips[3].text==='晨 光')
      assert.deepEqual(await summary(),initial)
      assert.equal(await page.evaluate(()=>p.revision),base)
      await click('[data-ai=wfOpen]')
      await fill('#wfPlan',JSON.stringify({...task,requirements:{...task.requirements,base:'stale'}}))
      assert.equal(await page.locator('[data-end=go]').isDisabled(),true)
      await fill('#wfPlan',JSON.stringify({...task,candidate:{targets:task.requirements.targets.map(t=>t.id),ops:[]}},null,2))
      await click('[data-end=go]')
      await wait(()=>!!$('[data-end=repair]') && !agent.draft)
      await shot('repair')
      await click('[data-end=repair]')
      await wait(()=>agent.draft?.workflow?.ok)
      await click('[data-ai=discard]')
      await wait(()=>!agent.draft)
      assert.deepEqual(await summary(),initial)
    } else if (scenario === 'span') {
      await click('[data-do=tab-objects]')
      await click('[data-locate="return"]')
      await at(17)
      await page.selectOption('#obScope','visit')
      await click('#obChange')
      await wait(()=>$('#obVisit')?.options?.length===4)
      assert.equal(await page.locator('#obVisit').inputValue(),'2')
      await fill('#obValue','RETURN')
      await shot('select')
      await click('[data-end=try]')
      await wait(()=>$('#obReview canvas')?.dataset.view==='after' && $('.canvasProof')?.dataset.state==='ready')
      await click('[data-stop="1"]')
      await wait(()=>+$('#obReview canvas').dataset.frame===13)
      await page.setViewportSize({width:940,height:620})
      await shot('previous')
      await click('[data-stop="0"]')
      await wait(()=>+$('#obReview canvas').dataset.frame===17)
      await shot('review')
      await click('[data-end=apply]')
      await wait(()=>p.clips.length===3 && current()?.text==='RETURN')
      const record=await page.evaluate(async()=>(await rpc('agentTaskResume')).canvas[0])
      assert.equal(record.level,'appearance')
      assert.deepEqual(record.range,[14,22])
      assert.equal(record.appearanceId,await page.evaluate(()=>sel))
      assert.ok(record.samples.find(q=>q.frame===17).proof.pixels>0)
      assert.equal(await page.evaluate(()=>objectMembers(current(),'object').length),3)
      await page.keyboard.press('Control+z')
      await wait(()=>p.clips.length===1)
      assert.deepEqual(await summary(),initial)
      await click('[data-locate="return"]')
      await page.selectOption('#obScope','range')
      await click('#obChange')
      await fill('#obFrom','15')
      await fill('#obTo','18')
      await fill('#obValue','LIMIT')
      await shot('range')
      await click('[data-end=try]')
      await wait(()=>$('.canvasProof')?.dataset.state==='ready')
      await click('[data-end=back]')
      await wait(()=>$('#obValue')?.value==='LIMIT')
      assert.equal(await page.locator('#obTo').inputValue(),'18')
      await page.keyboard.press('Escape')
      assert.deepEqual(await summary(),initial)
    } else if (scenario === 'objects') {
      const marks=await page.evaluate(()=>p.clips.filter(c=>c.slot?.role==='mark').map(c=>c.id))
      assert.equal(marks.length,2)
      const choose=id=>click('[data-confirm="'+id+'"]')
      await click('[data-do=tab-objects]')
      await click('[data-locate="'+marks[0]+'"]')
      await wait(()=>!!$('#obScope'))
      assert.deepEqual(await page.locator('#obScope option').allTextContents(),['本次出现','同一对象 · 1 处','同字段 · 2 处'])
      await choose(marks[0]); await choose(marks[1])
      await click('#obPair')
      await click('[data-end=ok]')
      await wait(()=>!objectDesk.marked.size)
      await choose(marks[0]); await choose(marks[1])
      await wait(()=>$('#obPair')?.textContent.includes('取消排除'))
      assert.ok(await page.locator('#obLink').isDisabled())
      await shot('excluded')
      await click('#obPair')
      await click('[data-end=ok]')
      await wait(()=>!objectDesk.marked.size)
      await choose(marks[0]); await choose(marks[1])
      await click('#obLink')
      await click('[data-end=ok]')
      await wait(()=>$('#obScope option[value=object]')?.textContent.includes('2 处'))
      await page.selectOption('#obScope','object')
      const identity=await page.evaluate(ids=>ids.map(id=>clip(id).objectId),marks)
      assert.ok(identity[0] && identity[0]===identity[1])
      await shot('linked')
      await click('#obChange')
      await page.selectOption('#obValue','')
      await click('[data-end=try]')
      await wait(()=>$('#obReview canvas')?.dataset.view==='after')
      await click('[data-stop="1"]')
      await wait(()=>+$('#obReview canvas').dataset.frame===74)
      await click('#obBefore')
      await wait(()=>$('#obReview canvas').dataset.view==='before')
      await click('#obBefore')
      await wait(()=>$('#obReview canvas').dataset.view==='after')
      await shot('trial')
      await click('[data-end=apply]')
      await wait(()=>p.clips.filter(c=>c.slot?.role==='mark'&&!c.slot.replacement).length===2)
      await page.keyboard.press('Control+z')
      await wait(()=>p.clips.filter(c=>c.slot?.role==='mark'&&c.slot.replacement).length===2)
      await choose(marks[1]); await click('#obUnlink'); await click('[data-end=ok]')
      await wait(()=>$('#obScope option[value=object]')?.textContent.includes('1 处'))
      assert.ok(!(await page.evaluate(id=>clip(id).objectId,marks[1])))
      await page.keyboard.press('Control+z')
      await wait(()=>$('#obScope option[value=object]')?.textContent.includes('2 处'))
      assert.deepEqual(await page.evaluate(ids=>ids.map(id=>clip(id).objectId),marks),identity)
      await page.keyboard.press('Control+y')
      await wait(()=>$('#obScope option[value=object]')?.textContent.includes('1 处'))
      const titles=initial.slice(3,6).map(v=>v[4])
      await choose(titles[0]); await choose(titles[1])
      await click('#obLink')
      await click('[data-end=ok]')
      await wait(()=>objectMembers(clip(p.clips[3].id),'object').length===2)
      await choose(titles[0]); await choose(titles[2])
      await click('#obLink')
      await wait(()=>dlg.open && $('#dialog h2')?.textContent.includes('请选全'))
      await click('[data-end=ok]')
      await choose(titles[1])
      await click('#obLink')
      await click('[data-end=ok]')
      await wait(()=>objectMembers(clip(p.clips[3].id),'object').length===3)
      await click('[data-locate="'+titles[0]+'"]')
      await wait(()=>$('#obScope option[value=object]')?.textContent.includes('3 处'))
      await page.selectOption('#obScope','object')
      await click('#obChange')
      await fill('#obValue','雾 海')
      await click('[data-include="1"]')
      await click('[data-end=try]')
      await wait(()=>agent.draft?.workflow?.ok && agent.draft.groups.length===2)
      const strict=await page.evaluate(()=>agent.draft.workflow.task.requirements)
      assert.deepEqual(strict.exclude,[titles[1]])
      assert.deepEqual(strict.targets.map(x=>x.id),[titles[0],titles[2]])
      await click('[data-ai=wfReport]')
      await wait(()=>!!$('#wfSamples'))
      await click('#wfSamples [data-wftime="74"]')
      await wait(()=>T===74 && !dlg.open)
      await shot('text-trial')
      await click('[data-ai=apply]')
      await wait(()=>p.clips.filter(c=>c.text==='雾 海').length===2)
      assert.equal(await page.evaluate(()=>p.clips[4].text),initial[4][3])
      await click('[data-ai=close]')
      assert.equal(await page.evaluate(()=>p.clips[6].text),initial[6][3])
      await page.keyboard.press('Control+z')
      await wait(()=>p.clips.every(c=>c.text!=='雾 海'))
      assert.deepEqual(await summary(),initial)
      assert.equal(await page.evaluate(()=>objectMembers(p.clips[3],'object').length),3)
      await click('[data-locate="'+marks[1]+'"]')
      await click('#obLast')
      await wait(()=>T===89)
      await page.setViewportSize({width:940,height:620})
      await wait(()=>{
        const row=$('#obList .obRow[aria-current=true]')?.getBoundingClientRect()
        const list=$('#obList').getBoundingClientRect()
        return row && row.top>=list.top-1 && row.bottom<=list.bottom+1
      })
      await shot('small')
      await click('#obFix')
      await wait(()=>mode==='region')
      await click('[data-do=select]')
    } else if (scenario === 'views') {
      await hit(164,152)
      await click('[data-do=tapMatch]')
      await wait(()=>$('#bpCanvas')?.dataset.view==='source')
      await click('[data-pick="1"]')
      await click('#bpReject')
      await click('#bpSave')
      await wait(()=>$('#bpTip').textContent.includes('保存在本机'))
      await page.keyboard.press('Escape')
      await wait(()=>!dlg.open)
      await hit(164,152)
      await click('[data-do=tapMatch]')
      await click('[data-end=resume]')
      await wait(()=>$('#bpCanvas')?.dataset.view==='source')
      assert.ok(await page.locator('[data-toggle="1"]').isDisabled())
      await page.selectOption('#bpMode','view')
      await page.evaluate(()=>{$('#bpTime').value=74; $('#bpTime').dispatchEvent(new Event('input'))})
      await wait(()=>+$('#bpCanvas').dataset.frame===74)
      await click('#bpBox')
      const frame=await page.locator('#bpCanvas').boundingBox()
      await page.mouse.move(frame.x+frame.width*150/960,frame.y+frame.height*305/540)
      await page.mouse.down()
      await page.mouse.move(frame.x+frame.width*289/960,frame.y+frame.height*430/540,{steps:5})
      await page.mouse.up()
      await wait(()=>$('#dialog h2')?.textContent.includes('补充外观'))
      await click('#dialog [data-end=ok]')
      await wait(()=>$('#bpList')?.textContent.includes('外观 2') && $('#bpCanvas')?.dataset.view==='source')
      const item=page.locator('#bpList button').filter({hasText:'外观 2'}).first()
      await item.click()
      assert.equal(await page.locator('#bpUse').isChecked(),false)
      assert.equal(await page.locator('#bpList input:checked').count(),1)
      assert.match(await page.locator('#bpList').textContent(),/已排除/)
      await page.setViewportSize({width:940,height:620})
      await shot('views')
      await page.keyboard.press('Escape')
      assert.deepEqual(await summary(),initial)
    } else if (scenario === 'match') {
      await hit(164,152)
      await click('[data-do=tapMatch]')
      await wait(()=>$('#bpCanvas')?.dataset.view==='source')
      const checked=()=>page.evaluate(()=>$$('#bpList input:checked').map(n=>+n.dataset.toggle+1))
      assert.deepEqual(await checked(),[1])
      assert.equal(await page.locator('[data-toggle]').count(),6)
      await click('#bpAll')
      await click('#bpAll')
      assert.deepEqual(await checked(),[1])
      await click('[data-pick="1"]')
      await wait(()=>+$('#bpCanvas').dataset.frame>=30)
      await shot('copies')
      await click('[data-pick="0"]')
      await wait(()=>+$('#bpCanvas').dataset.frame===14)
      const draw=async()=>{
        await click('#bpBox')
        const frame=await page.locator('#bpCanvas').boundingBox()
        await page.mouse.move(frame.x+frame.width*110/960,frame.y+frame.height*114/540)
        await page.mouse.down()
        await page.mouse.move(frame.x+frame.width*211/960,frame.y+frame.height*204/540,{steps:5})
        await page.mouse.up()
      }
      await draw()
      await wait(()=>!$('#bpRevert').hidden)
      await page.selectOption('#bpMode','omit')
      await fill('#bpUntil','17')
      await click('#bpBox')
      await wait(()=>$$('[data-toggle]').length===7)
      await shot('gap')
      await click('#bpRevert')
      await wait(()=>$$('[data-toggle]').length===6)
      await page.selectOption('#bpMode','missing')
      await page.evaluate(()=>{$('#bpTime').value=105; $('#bpTime').dispatchEvent(new Event('input'))})
      await wait(()=>+$('#bpCanvas').dataset.frame===105)
      await draw()
      await wait(()=>$$('[data-toggle]').length===7 && +$('#bpA').value===105 && +$('#bpB').value===105)
      await shot('missing')
      await click('#bpRevert')
      await wait(()=>$$('[data-toggle]').length===6)
      await click('[data-pick="0"]')
      await click('[data-toggle="3"]')
      assert.deepEqual(await checked(),[1,4])
      const donor=await page.evaluate(()=>p.assets.find(x=>x.kind==='image').id)
      await page.selectOption('#bpMedia',donor)
      await click('#bpTry')
      await wait(()=>$('#bpCanvas').dataset.view==='result')
      await shot('matches')
      await click('footer [data-end=apply]')
      await wait(()=>!dlg.open&&p.clips.length===3)
      assert.deepEqual((await summary()).slice(1).map(c=>c[1]),[0,60])
      await page.keyboard.press('Control+z')
      await wait(()=>p.clips.length===1)
    } else if(scenario==='layout'){
      const read=file=>JSON.parse(require('node:fs').readFileSync('sample/海岸手记/'+file+'.json','utf8'))
      const mark=read('plan').layers[0], title=read('type')[0]
      await page.evaluate(async ({mark,title})=>{
        const layers=[{...mark,group:'海岸标题'},{...title,role:'text',projected:false,group:'海岸标题'}]
        accept(await rpc('reconstruct',{base:p.revision,id:mark.id||title.id,layers}))
        const id=p.clips[2].id
        await edit([{op:'animate',id,t:0,change:{mode:'key',y:26}},{op:'animate',id,t:14,change:{mode:'key',y:0}}])
        select(id)
      },{mark,title})
      await wait(()=>current()?.cue?.count===2 && !!$('[data-do=layoutGroup]'))
      await click('[data-do=layoutGroup]')
      await page.selectOption('#groupDirection','row')
      await page.selectOption('#groupMotion','link')
      await page.selectOption('#groupAlign','center')
      await fill('#groupGap','16')
      await fill('#groupWidth','360')
      await click('#groupReverse')
      await shot('layout')
      await click('[data-end=layout]')
      await wait(()=>$('#obReview canvas')?.dataset.view==='after')
      await click('[data-stop="1"]')
      await wait(()=>+$('#obReview canvas')?.dataset.frame===14)
      await shot('layout-trial')
      await click('[data-end=back]')
      await wait(()=>$('#groupWidth')?.value==='360')
      assert.equal(await page.evaluate(()=>!!p.clips[1].slot.flow),false)
      await page.setViewportSize({width:940,height:620})
      await shot('layout-small')
      await click('[data-end=layout]')
      await wait(()=>$('#obReview canvas')?.dataset.view==='after')
      await click('[data-end=apply]')
      await wait(()=>p.clips[1].slot.flow?.gap===16 && !dlg.open)
      assert.ok(await page.evaluate(()=>p.clips[1].cue?.group && p.clips[1].cue.group===p.clips[2].cue.group))
      await at(14)
      await shot('laid-out')
      await page.keyboard.press('Control+z')
      await wait(()=>!p.clips[1].slot.flow && !p.clips[1].cue?.group)
    } else if(scenario==='locale'){
      await page.evaluate(async()=>{
        const rows=structuredClone(p.variants)
        delete rows[1].title_3
        await edit([{op:'variants',rows},{op:'caption',t:12,len:32,text:'看，潮水来了。'}])
      })
      const inspect=()=>page.evaluate(()=>rpc('versionReview',{base:p.revision,locale:'en-US',voice:true}))
      const initial=await inspect()
      assert.equal(initial.summary.retry,2)
      assert.equal(initial.summary.manual,3)
      await click('[data-do=versions]')
      await wait(()=>!!$('#vGrid [data-row="1"]'))
      await click('#vGrid [data-row="1"][data-k=name]')
      await wait(()=>$('#versionCanvas').dataset.variant==='1')
      await click('#vAudit')
      await wait(()=>!!$('#vrPanel canvas[data-frame]'))
      await shot('review')
      await click('#vrVoice')
      await wait(()=>$('#vrFilter')?.value==='voice' && $('#vrPanel canvas')?.dataset.frame==='12')
      await page.setViewportSize({width:940,height:620})
      await shot('voice')
      await click('#vrBefore')
      await wait(()=>$('#vrPanel canvas').dataset.view==='base')
      await click('[data-end=edit]')
      await wait(()=>$('#ldOriginal')?.value==='看，潮水来了。')
      await fill('#ldValue','Here comes the tide.')
      await click('#ldOK')
      await wait(()=>ldRow()?.target.approved)
      const report=await inspect()
      assert.equal(report.summary.retry,1)
      assert.equal(report.items.find(r=>r.role==='speech').voice,'missing')
      if(await page.locator('#ldBack').isVisible())await click('#ldBack')
      await click('#ldCheck')
      await wait(()=>!!$('#vrPanel canvas[data-frame]'))
      await click('[data-end=retry]')
      await wait(()=>$('#ldScope')?.value==='pending' && $('#ldPackets')?.textContent)
      await click('#form details summary')
      const payload=await page.locator('#ldPackets').textContent()
      assert.ok(payload.includes('暗 流')&&!payload.includes('晨 光')&&!payload.includes('Here comes'),payload)
      await shot('retry')
      await page.keyboard.press('Escape')
      await wait(()=>!dlg.open)
      await click('#ldCheck')
      await wait(()=>!!$('#vrPanel canvas[data-frame]'))
      await click('#vrVoice')
      await wait(()=>$('#vrFilter')?.value==='voice')
      await click('[data-end=dub]')
      await wait(()=>$('#dbLang')?.value==='en-US')
      await shot('dub')
    } else throw Error('Unknown test case')
    if(['direct','moving','index'].includes(scenario))console.log('Canvas timings',await page.evaluate(()=>canvasTimings))
    if(capture){
      await page.waitForTimeout(900)
      await capture.mark('end')
      assert.ok(capture.takes.frames.length>4)
    }
    assert.deepEqual(errors, [])
    console.log('PASS', sample, scenario)
  } catch(e) {
    await shot('failure')
    console.error(await summary().catch(()=>null),await page.evaluate(()=>[$('#dialog[open]')?.innerText,$('#toast')?.innerText,canvasTimings]).catch(()=>null))
    throw e
  } finally {
    try{if(capture)await capture.stop()}finally{await browser.close()}
  }
})().catch(e => {console.error(e); process.exit(1)})
