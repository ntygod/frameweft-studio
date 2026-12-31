// Use the isolated desktop_perf.ps1 launcher in vos mode. The project is
// an independent fixture. Do not touch any other WebView2 process/profile.
const { chromium } = require(process.env.PLAYWRIGHT_CORE || 'playwright-core')
const fs = require('fs'),
  path = require('path')
const [port, tag] = process.argv.slice(2),
  root = path.resolve('.ai-work/deep/vos')
;(async () => {
  const b = await chromium.connectOverCDP('http://127.0.0.1:' + port)
  const page = b
    .contexts()
    .flatMap((c) => c.pages())
    .find((p) => p.url().startsWith('http://frame.localhost'))
  page.setDefaultTimeout(18000)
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

    await to(46)
    await click('#tools [data-do=subject]')
    const canvas = page.locator('#maskCanvas')
    const box = await canvas.boundingBox()
    let start = Date.now()
    const mark = async (x, y) => {
      const now = Date.now()
      await page.mouse.click(box.x + x * box.width, box.y + y * box.height)
      await page.waitForFunction(
        () => !job && document.querySelector('button[data-end=moving]')?.disabled === false,
      )
      return Date.now() - now
    }
    trace.firstPoint = await mark(0.545, 0.47)
    trace.secondPoint = await mark(0.552, 0.208)
    trace.thirdPoint = await mark(0.566, 0.152)
    trace.method = await page.locator('#maskMethod').inputValue()
    await shot('-seed')
    start = Date.now()
    await click('dialog [data-end=moving]')
    await page.waitForFunction(() => !job && current()?.rig?.videoMatte)
    trace.solve = Date.now() - start
    trace.frames = await page.evaluate(() => current().rig.frames.length)
    await to(112)
    await shot('-editor')
    await click('[data-do=edges]')
    await page.waitForSelector('#edgeBitmap[data-frame="112"]')
    await shot('-view')
    await click('#edgePlay')
    await page.waitForTimeout(1000)
    await click('#edgePlay')
    trace.loop = await page.evaluate(() => [+$('#edgeTime').value, +$('#edgeBitmap').dataset.frame])
    await page.locator('#edgeTime').evaluate((el) => {
      el.value = 112
      el.dispatchEvent(new Event('input'))
    })
    await page.waitForSelector('#edgeBitmap[data-frame="112"]')
    await resize(1100, 700)
    await click('button[data-bg=dark]')
    await click('#edgeNext')
    await page.waitForSelector('#edgeBitmap[data-frame="113"]')
    await page.locator('#edgeSpill').focus()
    await page.keyboard.press('Home')
    await page.keyboard.press('ArrowRight')
    await page.locator('#edgeBias').focus()
    await page.keyboard.press('ArrowLeft')
    await shot('-small')
    await click('button[data-bg=alpha]')
    await shot('-alpha')
    await click('dialog [data-end=apply]')
    await page.waitForFunction(() => current()?.spill === 0.01 && T === 113)
    trace.settings = await page.evaluate(() => [current().spill, current().alphaBias])
    await click('[data-do=undo]')
    await page.waitForFunction(() => current()?.spill == null)
    await click('[data-do=redo]')
    await page.waitForFunction(() => current()?.spill === 0.01)
    await click('[data-do=paintSubject]')
    await page.waitForSelector('#paintCanvas')
    await click('#paintAlpha')
    await page.locator('#brushSize').focus()
    await page.keyboard.press('Home')
    for (let i = 0; i < 10; i++) await page.keyboard.press('ArrowRight')
    const brush = await page.locator('#paintCanvas').boundingBox()
    await page.mouse.click(brush.x + brush.width * 0.5, brush.y + brush.height * 0.57)
    await shot('-brush')
    await click('dialog [data-end=ok]')
    await page.waitForFunction(() => current()?.rig?.keys.length === 2)
    await to(102)
    await shot('-keys')
    await click('[data-do=between]')
    await page.waitForFunction(() => !job && current()?.rig?.frames.some((h) => h.paired))
    trace.paired = await page.evaluate(() => current().rig.frames.filter((h) => h.paired).length)
    trace.guided = await page.evaluate(() => current().rig.frames.filter((h) => h.guided).length)
    await shot('-pair')
    await click('[data-do=memory]')
    await page.waitForSelector('dialog [data-end=stop]')
    await page.waitForTimeout(300)
    await click('dialog [data-end=stop]')
    await page.waitForFunction(() => !job)
    trace.cancelPreserved = await page.evaluate(() => current().rig.frames.filter((h) => h.paired).length)
    await to(8)
    await click('[data-do=play]')
    await page.waitForTimeout(2500)
    trace.play = await page.evaluate(() => ({ t: T, frame: $('#canvas').dataset.frame }))
    await page.evaluate(() => stop())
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
