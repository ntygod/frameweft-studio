// Use the isolated desktop_perf.ps1 launcher in plane mode. The project is
// an independent fixture. Do not touch any other WebView2 process/profile.
const { chromium } = require(process.env.PLAYWRIGHT_CORE || 'playwright-core')
const fs = require('fs'),
  path = require('path')
const [port, tag] = process.argv.slice(2),
  root = path.resolve('.ai-work/deep/plane')
;(async () => {
  const b = await chromium.connectOverCDP('http://127.0.0.1:' + port)
  const page = b
    .contexts()
    .flatMap((c) => c.pages())
    .find((p) => p.url().startsWith('http://frame.localhost'))
  page.setDefaultTimeout(6000)
  page.on('pageerror', (e) => console.error(e.stack))
  const shot = async (n) => {
    await page.waitForTimeout(180)
    await page.screenshot({ path: path.join(root, tag + n + '.png') })
  }
  const resize = async (w, h) => page.setViewportSize({ width: w, height: h })
  const click = (s) => page.locator(s).first().click()
  const pin = JSON.parse(fs.readFileSync(path.join(root, 'pin.json'), 'utf-8'))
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
    await to(pin.t)
    await click('#tools [data-do=plane]')
    const canvas = page.locator('#chartCanvas')
    const box = await canvas.boundingBox()
    await page.mouse.move(box.x + (350 / 1280) * box.width, box.y + (251 / 720) * box.height)
    await page.mouse.down()
    await page.mouse.move(box.x + (976 / 1280) * box.width, box.y + (463 / 720) * box.height, { steps: 13 })
    await page.mouse.up()
    await click('#chartFit')
    await page.waitForSelector('#chartFit:enabled')
    await page.waitForFunction(() => $('#chartHint').textContent.includes('绿框'))
    await page.fill('#chartText', '珊瑚海')
    await shot('-corners')
    await click('[data-view=final]')
    await page.waitForFunction(() => $('#chartHint').textContent.includes('替换内容'))
    await shot('-preview')
    await click('dialog [data-end=all]')
    await page.waitForFunction(() => !job && !!current()?.plane)
    trace.first = await page.evaluate(() => current().plane.report)
    await page.waitForTimeout(2000)
    await shot('-editor')
    await click('[data-do=undo]')
    await page.waitForFunction(() => !p.clips.some((c) => c.plane))
    await click('[data-do=redo]')
    await page.waitForFunction(() => current()?.plane)
    await resize(1100, 700)
    await to(40)
    await shot('-small')
    await click('[data-do=planeLook]')
    await click('#chartNext')
    await click('[data-view=source]')
    await page.waitForFunction(
      () => $('#chartFrame').textContent.includes('41') && $('#chartHint').textContent.includes('未应用'),
    )
    await click('#chartPrev')
    await click('[data-view=occlusion]')
    await page.waitForFunction(() => $('#chartHint').textContent.includes('蓝色'))
    await shot('-check')
    await click('dialog [data-end=at]')
    await page.waitForSelector('#chartMargin')
    await shot('-adjust')
    await page.locator('#chartCanvas').focus()
    await page.keyboard.press('ArrowRight')
    await click('dialog [data-end=save]')
    await page.waitForFunction(() => !job && !dlg.open)
    trace.keys = await page.evaluate(() => current().plane.report.anchors)
    await to(35)
    await click('[data-do=planeSpan]')
    await page.waitForFunction(() => !job && !dlg.open)
    await page.fill('#content', 'DEEP BLUE')
    await page.keyboard.press('Tab')
    await page.waitForTimeout(300)
    trace.text = await page.evaluate(() => current().text)
    await page.evaluate(() => seek(0))
    await click('[data-do=play]')
    await page.waitForTimeout(2000)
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
