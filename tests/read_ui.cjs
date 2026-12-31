// Drives the real executable in a fresh isolated WebView profile. Only the
// transcription reply is replayed here, from a previous authorized CLI run.
const {chromium}=require(process.env.PLAYWRIGHT_CORE || 'playwright-core')
const fs=require("fs"),path=require("path"),http=require("http"),assert=require("assert/strict")
const [port,tag]=process.argv.slice(2), dir=path.resolve(".ai-work/deep/read7")
;(async()=>{
 const browser=await chromium.connectOverCDP('http://127.0.0.1:'+port)
 const page=browser.contexts().flatMap(x=>x.pages()).find(x=>x.url().startsWith('http://frame.localhost'))
 const click=s=>page.locator(s).first().click(), fill=(s,v)=>page.locator(s).fill(v), wait=(f,t=14000)=>page.waitForFunction(f,null,{timeout:t})
 const shot=async n=>{if(tag.includes('Revise')&&n!=='error')return;await page.waitForTimeout(280);await page.screenshot({path:path.join(dir,tag+"-"+n+".png")})}
 const log={mode:'local replay of one recorded transcription',pages:[]}
 page.on('pageerror',e=>{console.error(e.message);log.error=true})
 page.setDefaultTimeout(5000)
 const kind=tag.includes('Mat')?'source':tag.includes('Field')?'field':'voyage'
 const partial=tag.includes('Partial')
 const answer=JSON.parse(fs.readFileSync(path.join(dir,'live-'+kind+'.json'),'utf8')).requests[0]
 const server=http.createServer(async(req,res)=>{
  let raw='';for await(const part of req)raw+=part
  const payload=JSON.parse(raw)
  const question=payload.messages.at(-1).content.find(s=>s.type==='text').text
  const ids=JSON.parse(question.match(/清单 (\[[^\]]+\])/)[1])
  log.pages.push(ids)
  assert.equal((raw.match(/data:image\/jpeg/g)||[]).length,1)
  if(partial&&log.pages.length===2){res.writeHead(503);res.end();return}
  const rows=answer.rows.filter(([i])=>ids.includes(i)).reverse()
  res.writeHead(200,{'Content-Type':'application/json'})
  res.end(JSON.stringify({choices:[{message:{role:'assistant',content:JSON.stringify({rows})}}]}))
 })
 await new Promise(r=>server.listen(0,'127.0.0.1',r))
 try{
  await page.setViewportSize({width:1536,height:940})
  await wait(()=>typeof p!=='undefined'&&p?.clips?.length===1&&$('#canvas').dataset.frame!=null)
  if(tag.includes("Manual")){
    await page.evaluate(()=>{select(p.clips[0].id);seek(25)})
    await wait(()=>+$('#canvas').dataset.frame===25)
    // Manually pick a local rectangle. Derive the lifetime in Rust.
    await page.evaluate(()=>{replaceDialog({rect:[.776,.108,.126,.042]},true)})
    await click('[data-end=readRegion]')
    await wait(()=>$('#readProof')&&$('.proofStage img')&&!$('.proofStage img').hidden)
    await shot('single')
    await click('[data-end=manual]')
    await fill('#readManual input','35.28 km')
    await click('[data-end=accept]')
    await wait(()=>$('#srcText')?.value==='35.28 km')
    log.range=await page.evaluate(()=>[$('#scope').value,+$('#in').value,+$('#out').value])
    await fill('#newText','24.80 km');await shot('select')
    await click('[data-end=go]');await wait(()=>p.clips.length===2)
    log.created=await page.evaluate(()=>p.clips.slice(1).map(c=>[c.original,c.text,c.start,c.len]))
    await shot('applied')
    assert.equal(log.pages.length,0)
    return
  }
  await click('[data-do=assistant]');await wait(()=>agent.open)
  await click('[data-ai=settings]');await page.selectOption('#aService','3')
  await fill('#aBase','http://127.0.0.1:'+server.address().port+'/v1')
  await fill('#aSecret','local-fixture');await page.selectOption('#aProtocol','chat')
  await fill('#aModel','图像识读回放')
  await page.evaluate(()=>{$('#aStream').checked=false;$('#aRemember').checked=false;$('#aVision').checked=true})
  await click('[data-ai=connect]');await wait(()=>agent.conn.ready&&!$('#aiSettings').open)
  if(kind==='source'){
    await click('[data-ai=close]')
    await click('[data-do=blueprint]');await click('[data-end=scan]')
  }else{
    await click('[data-ai=read]')
    await click('[data-end=start]')
  }
  await wait(()=>$('#readProof')&&!$('[data-end=send]').disabled)
  assert.equal(log.pages.length,0)
  await shot('proof')
  await page.setViewportSize({width:1100,height:704});await shot('small')
  if(partial){
    await click('#readDetail')
    await wait(()=>!$('[data-end=send]').disabled)
    await page.selectOption('#readLimit','2')
  }
  await click('[data-end=send]')
  if(kind==='source'){
    await wait(()=>$('#blueprint'));await shot('blueprint');return
  }
  if(partial){
    await wait(()=>$('[data-end=ok]'));await click('[data-end=ok]')
    await wait(()=>$('#readMore'));await shot('partial');await click('#readMore')
    await wait(()=>$('#readProof')&&!$('[data-end=send]').disabled);await click('[data-end=send]')
  }
  await wait(()=>$('#reviewList [data-row]'))
  await shot('small-rows')
  log.lines=await page.locator('#reviewList [data-row]').count()
  await page.setViewportSize({width:1536,height:940})
  const query=kind==='voyage'?'12:05':'潮汐图志'
  await fill('#textFind',query)
  await wait(()=>document.querySelectorAll('#reviewList [data-row]').length===2)
  await click('#reviewList [data-row]:last-child button')
  await shot('rows')
  if(kind==='voyage'){
    await fill('#replacement','16:48')
  }else{
    await click('#flipAll');await fill('#manyText','涌浪');await click('#manyApply')
  }
  await click('#sampleGlyph');await wait(()=>$('#sampleGlyph').textContent==='看原片')
  await shot('compare')
  await click('[data-end=apply]')
  await wait(()=>p.clips.length>1&&state.canUndo)
  log.created=await page.evaluate(()=>p.clips.slice(1).map(c=>[c.original,c.text,c.start,c.len]))
  await shot('accepted')
  await click('[data-do=undo]');await wait(()=>p.clips.length===1)
  await click('[data-do=redo]');await wait(()=>p.clips.length>1)
  await page.evaluate(()=>select(p.clips[0].id))
  await click('[data-ai=read]');await wait(()=>$('#reviewList [data-row]'))
  log.reopened=await page.locator('#reviewList [data-row]').count()
  if(tag.includes('Revise')){
    const before=await page.evaluate(()=>p.clips[1].id)
    await fill('#textFind','12:05')
    await wait(()=>document.querySelectorAll('#reviewList [data-row]').length===2)
    await click('#reviewList [data-row]:last-child button')
    assert.equal(await page.inputValue('#replacement'),'16:48')
    await fill('#replacement','18:30')
    await click('#sampleGlyph')
    await wait(()=>$('#sampleGlyph').textContent==='看原片')
    await click('[data-end=apply]')
    await wait(()=>p.clips.length===2&&p.clips[1].text==='18:30')
    assert.equal(await page.evaluate(()=>p.clips[1].id),before)
    await click('[data-do=undo]')
    await wait(()=>p.clips.length===2&&p.clips[1].text==='16:48')
    log.reusedLayer=true
  }
  assert.equal(log.pages.length,partial?3:1)
 }catch(e){await shot('error');console.error(e.message.slice(0,350));process.exitCode=1}
 finally{console.log(JSON.stringify(log));fs.writeFileSync(path.join(dir,tag+'.json'),JSON.stringify(log));server.close();await page.evaluate(()=>window.ipc.postMessage('exit')).catch(()=>{});await browser.close()}
})().catch(e=>{console.error(e.message);process.exitCode=1})
