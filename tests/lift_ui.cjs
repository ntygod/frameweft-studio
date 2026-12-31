// Use the isolated desktop_perf.ps1 launcher in lift mode. The project is
// an independent fixture. Do not touch any other WebView2 process/profile.
const { chromium } = require(process.env.PLAYWRIGHT_CORE || 'playwright-core')
const fs = require('fs'),
  path = require('path')
const [port, tag] = process.argv.slice(2),
  root = path.resolve('.ai-work/deep/lift')
;(async () => {
  const b = await chromium.connectOverCDP('http://127.0.0.1:' + port)
  const page = b
    .contexts()
    .flatMap((c) => c.pages())
    .find((p) => p.url().startsWith('http://frame.localhost'))
  page.setDefaultTimeout(45000)
  page.on('pageerror', (e) => console.error(e.stack))
  const shot = async (n) => {
    await page.waitForTimeout(180)
    await page.screenshot({ path: path.join(root, tag + n + '.png') })
  }
  const resize = async (w, h) => page.setViewportSize({ width: w, height: h })
  const click = (s) => page.locator(s).first().click()
  const to = async (n) => {
    await page.evaluate((f) => seek(f), n)
    await page.waitForFunction((t) => $('#canvas').dataset.frame === String(t), n)
  }
  const trace = {}
  try {
    await resize(1480, 896)
    await page.waitForFunction(
      () => typeof p !== 'undefined' && p && p.clips.length > 0 && $('#canvas').dataset.frame != null,
    )

    await to(59)
    await page.evaluate(() => select(p.clips.find((c) => c.kind === 'cutout').id))
    await shot('-start')
    const panel = '[data-do=liftOpen]',
      ok = 'dialog [data-end=ok]'
    const waitView = async (s) =>
      page.waitForFunction((v) => $('#liftImage')?.dataset.view === v && $('#liftImage').complete, s)
    await click(panel)
    await waitView('source')
    await click('#liftSuggest')
    trace.radius = await page.locator('#liftShade').inputValue()
    if (+trace.radius < 1) throw Error('No calculated shadow radius')
    await page.locator('#liftExpand').fill('6')
    await shot('-before')
    const now = Date.now()
    await click(ok)
    await page.waitForFunction(() => !job && current()?.lift)
    trace.elapsed = Date.now() - now
    await waitView('clean')
    await shot('-plate')
    await click('[data-lift-view=evidence]')
    await waitView('evidence')
    await shot('-map')
    await resize(1100, 700)
    await click('[data-lift-view=shadow]')
    await waitView('shadow')
    await page.locator('#liftTime').focus()
    for (let i = 0; i < 12; i++) await page.keyboard.press('ArrowRight')
    await page.waitForFunction(() => $('#liftImage')?.dataset.frame === '71')
    await shot('-small')
    await page.locator('#liftDX').fill('7')
    await waitView('composite')
    await click(ok)
    await page.waitForFunction(() => !dlg.open && current()?.lift?.shift[0] === 7)
    await page.waitForTimeout(250)
    await click('[data-do=liftRemove]')
    await page.waitForFunction(() => current()?.lift?.mode === 'remove')
    await shot('-remove')
    await click('[data-do=undo]')
    await page.waitForFunction(() => current()?.lift?.mode === 'lift')
    await page.waitForSelector('#handles .box')
    const box = await page.locator('#handles .box').boundingBox()
    const x = box.x + box.width * 0.5,
      y = box.y + 0.64 * box.height
    trace.previous = await page.evaluate(() => current().x)
    await page.mouse.move(x, y)
    await page.mouse.down()
    await page.mouse.move(x + 91, y - 10, { steps: 7 })
    await page.mouse.up()
    await page.waitForFunction((x) => current()?.x > x + 25, trace.previous)
    trace.moved = await page.evaluate(() => current().x)
    await shot('-moved')
    await click('[data-do=undo]')
    await page.waitForFunction((x) => current().x === x, trace.previous)
    await click('[data-do=redo]')
    await page.waitForFunction((x) => current().x === x, trace.moved)
    await click(panel)
    await waitView('clean')
    await click('dialog [data-end=redo]')
    await page.waitForSelector('dialog [data-end=stop]')
    await page.waitForTimeout(250)
    await click('dialog [data-end=stop]')
    await page.waitForFunction(() => !job)
    trace.state = await page.evaluate(() => ({
      x: current().x,
      mode: current().lift.mode,
      shift: current().lift.shift,
      frame: T,
      painted: current().lift.painted,
    }))
    if (trace.state.x !== trace.moved) throw Error('Cancelled operation changed the layer')
    console.log(JSON.stringify(trace))
    fs.writeFileSync(path.join(root, tag + '.json'), JSON.stringify(trace))
  } catch (e) {
    await shot('-failure')
    console.error(await page.evaluate(() => document.body.innerText.slice(-350)))
    throw e
  } finally {
    await page.evaluate(() => window.ipc.postMessage('exit')).catch(() => {})
    await b.close()
  }
})().catch((e) => {
  console.error(e.stack)
  process.exitCode = 1
})
