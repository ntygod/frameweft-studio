const { chromium } = require(process.env.PLAYWRIGHT_CORE || 'playwright-core')
const fs = require('fs'),
  path = require('path')
const [port, tag] = process.argv.slice(2),
  root = path.resolve('.ai-work/deep/matrix')
;(async () => {
  const b = await chromium.connectOverCDP('http://127.0.0.1:' + port)
  const page = b
    .contexts()
    .flatMap((c) => c.pages())
    .find((p) => p.url().startsWith('http://frame.localhost'))
  page.setDefaultTimeout(10000)
  const trace = { errors: [] }
  page.on('pageerror', (e) => {
    console.error(e.stack)
    trace.errors.push(e.message)
  })
  const shot = async (n) => {
    await page.waitForTimeout(160)
    await page.screenshot({ path: path.join(root, tag + n + '.png') })
  }
  const resize = async (width, height) => page.setViewportSize({ width, height })
  const click = (s) => page.locator(s).first().click()
  const fill = (s, v) => page.locator(s).fill(v)
  const wait = (fn) => page.waitForFunction(fn)
  try {
    await resize(1480, 896)
    await wait(() => typeof p !== 'undefined' && p && p.clips.length && $('#canvas').dataset.frame != null)
    await page.evaluate(() => {
      select(p.clips[0].id)
      seek(32)
    })
    await click('[data-do=blueprint]')
    const start = Date.now()
    await click('[data-end=scan]')
    await wait(() => $('#bpCanvas')?.dataset.frame != null)
    trace.analysisMs = Date.now() - start
    await click('[data-pick="7"]')
    await wait(() => +$('#bpCanvas')?.dataset.frame >= 30)
    await shot('-layers')
    await resize(1090, 696)
    await click('[data-pick="0"]')
    await click('[data-toggle="0"]')
    await click('[data-toggle="4"]')
    await click('[data-toggle="11"]')
    await shot('-small')
    trace.selected = await page.locator('#bpCount').innerText()
    await click('dialog [data-end=apply]')
    await wait(() => $('#versionCanvas')?.dataset.frame != null)
    trace.buildMs = Date.now() - start - trace.analysisMs
    await click('[data-do=vadd]')
    await fill('#vGrid [data-row="1"][data-k="name"]', '沿岸版')
    await fill('#vGrid [data-row="1"][data-k="text_01"]', '沿岸观察')
    await fill('#vGrid [data-row="1"][data-k="text_02"]', 'LOW TIDE')
    for (const [k, n] of Object.entries({
      mark_06: 'emblem.png',
      inset_07: 'portrait.mp4',
      inset_08: 'flight.mp4',
      shot_10: 'dive.png',
    }))
      await page.locator('#vGrid [data-row="1"][data-k="' + k + '"]').selectOption({ label: n })
    await click('#vGrid button[title$=text_01]')
    await wait(() => +$('#versionCanvas').dataset.frame < 70 && $('#versionCanvas').dataset.variant === '1')
    await shot('-grid')
    await resize(1480, 896)
    await click('#vGrid button[title$=text_01]')
    await wait(() => +$('#versionCanvas').dataset.frame > 155)
    await shot('-gridFull')
    await click('#vApply')
    await wait(() => p.variants?.length === 2 && p.clips.some((c) => c.text === '沿岸观察'))
    await page.evaluate(() => {
      seek(32)
      select(p.clips.find((c) => c.slot?.role === 'inset').id)
    })
    await wait(() => $('#canvas').dataset.frame === '32')
    await shot('-applied')
    trace.frames = await page.evaluate(() =>
      p.clips.filter((x) => x.param === 'text_01').map((c) => [c.start, c.len, c.text]),
    )
    await click('[data-do=detachInset]')
    await fill('#refInset', '13')
    await click('[data-end=bake]')
    await wait(() => p.clips.some((c) => c.slot?.detached))
    await page.evaluate(() => set({ x: -693, y: -54, scale: 0.92 }))
    await wait(() => p.clips.some((c) => c.x === -693))
    await page.waitForTimeout(260)
    await shot('-float')
    await click('[data-do=undo]')
    await wait(() => !p.clips.some((c) => c.x === -693))
    await click('#project')
    await page.locator('#preset').selectOption('720,1280')
    await page.locator('#cover').selectOption('adaptive')
    await click('dialog [data-end=apply]')
    await wait(() => p.height === 1280 && p.clips.some((c) => c.slot?.dock))
    await page.waitForTimeout(330)
    await shot('-stack')
    trace.reflow = await page.evaluate(() => p.clips.filter((q) => q.slot?.dock).map((q) => q.param))
    await click('[data-do=undo]')
    await wait(() => p.height === 720)
    await click('[data-do=undo]')
    await wait(() => !p.clips.some((c) => c.slot?.detached))
    await page.evaluate(() => select(p.clips.find((c) => c.param === 'text_02').id))
    await click('[data-do=layoutGroup]')
    await fill('#groupX', '98')
    await fill('#groupY', '32')
    await fill('#groupScale', '82')
    await click('[data-end=layout]')
    await wait(() => p.clips.some((c) => c.param === 'text_02' && Math.abs(c.scale - 0.82) < 0.01))
    await page.waitForTimeout(260)
    await shot('-group')
    await click('[data-do=undo]')
    await wait(() => p.clips.some((c) => c.param === 'text_02' && c.scale === 1))
    await click('[data-do=undo]')
    await wait(() => p.variants?.length === 0)
    trace.undo = await page.evaluate(() => p.clips.length)
    await click('[data-do=undo]')
    await wait(() => p.clips.length === 1)
    trace.back = true
    console.log(JSON.stringify(trace))
    fs.writeFileSync(path.join(root, tag + '.json'), JSON.stringify(trace))
  } catch (e) {
    await shot('-failure')
    console.error(await page.evaluate(() => document.body.innerText.slice(-320)))
    throw e
  } finally {
    await page.evaluate(() => window.ipc.postMessage('exit')).catch(() => {})
    await b.close()
  }
})().catch((e) => {
  console.error(e.stack)
  process.exitCode = 1
})
