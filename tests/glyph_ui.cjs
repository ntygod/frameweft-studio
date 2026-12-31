const { chromium } = require(process.env.PLAYWRIGHT_CORE || 'playwright-core')
const fs = require('fs'),
  path = require('path')
const [port, tag] = process.argv.slice(2),
  root = path.resolve('.ai-work/deep/glyph')
;(async () => {
  const b = await chromium.connectOverCDP('http://127.0.0.1:' + port)
  const page = b
    .contexts()
    .flatMap((c) => c.pages())
    .find((p) => p.url().startsWith('http://frame.localhost'))
  page.setDefaultTimeout(17000)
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
  const action = '[data-do=discover]'
  try {
    await resize(1480, 896)
    await wait(() => typeof p !== 'undefined' && p && p.clips.length && $('#canvas').dataset.frame != null)
    await page.evaluate(() => seek(22))
    await wait(() => $('#canvas').dataset.frame === '22')
    await click(action)
    const start = Date.now()
    await click('[data-end=start]')
    await wait(() => $('#spanPreview')?.dataset.frame != null)
    trace.ms = Date.now() - start
    trace.count = await page.locator('#reviewList [data-row]').count()
    await shot('-rows')
    await fill('#textFind', '1,290')
    await wait(() => $('#observed')?.value.includes('1,290') && +$('#spanPreview').dataset.frame >= 39)
    trace.price = await page.locator('#fromFrame').inputValue()
    const previous = await page.locator('#spanPreview').getAttribute('data-frame')
    await click('#showReading')
    await page.waitForFunction((f) => $('#spanPreview').dataset.frame !== f, previous)
    trace.evidence = await page.locator('#spanHint').innerText()
    await resize(1024, 664)
    await shot('-small')
    await fill('#textFind', '潮汐')
    await click('#reviewList button')
    await wait(() => $('#observed').value === '潮汐图志' && +$('#spanPreview').dataset.frame < 39)
    await resize(1480, 896)
    await page.locator('#glyphTime').evaluate((el) => {
      el.value = '22'
      el.dispatchEvent(new Event('change'))
    })
    await wait(() => $('#spanPreview').dataset.frame === '22')
    const box = await page.locator('#spanPreview').boundingBox()
    await page.mouse.click(box.x + box.width * 0.2, box.y + box.height * 0.19)
    await fill('#liveType', '深海手记')
    const first = Date.now()
    await page.keyboard.press('Enter')
    await wait(() => $('#spanPreview').dataset.trial === 'true')
    trace.firstTrial = Date.now() - first
    trace.trialFrame = await page.locator('#spanPreview').getAttribute('data-frame')
    await shot('-trial')
    await click('#sampleGlyph')
    await wait(() => $('#spanPreview').dataset.trial === 'false')
    await fill('#replacement', '深海')
    const again = Date.now()
    await click('#sampleGlyph')
    await wait(() => $('#spanPreview').dataset.trial === 'true')
    trace.retry = Date.now() - again
    await click('#sampleGlyph')
    await wait(() => $('#spanPreview').dataset.trial === 'false')
    await fill('#replacement', '深海手记')
    await click('dialog [data-end=apply]')
    await wait(() => !job && current()?.kind === 'patch' && current().finish && p.clips[0].catalog)
    await wait(() => $('#canvas').dataset.frame === String(T))
    await shot('-layer')
    trace.text = await page.evaluate(() => current().text)
    trace.appliedFrame = await page.evaluate(() => T)
    await page.keyboard.press('Control+z')
    await wait(() => p.clips.length === 1)
    await page.keyboard.press('Control+y')
    await wait(() => p.clips.length === 2)
    await page.keyboard.press('Control+s')
    await wait(() => !state.dirty)
    trace.file = await page.evaluate(() => state.path)
    await page.evaluate(() => window.importPaths([state.path]))
    await wait(() => p.clips[0].catalog)
    const q = Date.now()
    await click(action)
    await wait(() => $('#spanPreview')?.dataset.frame != null)
    trace.reuse = Date.now() - q
    await fill('#textFind', 'TIDE')
    trace.hits = await page.locator('#reviewList [data-row]').count()
    await click('dialog [data-end=jump]')
    await wait(() => T >= 94 && T < 150)
    trace.jump = await page.evaluate(() => T)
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
