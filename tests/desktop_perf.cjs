// Run against a dedicated test process and its own WEBVIEW2_USER_DATA_FOLDER.
const { chromium } = require(process.env.PLAYWRIGHT_CORE || 'playwright-core')
const fs = require('fs'),
  path = require('path')
const [port, out, first, mode, duration] = process.argv.slice(2)
const root = path.resolve(process.env.FRAMEWEFT_PERF_ROOT || '.ai-work/deep')
function traceFrames() {
  const calls = window.frameTrace = [], active = new Map()
  const cv = document.querySelector('#canvas')
  let latest
  const raw = rpc, request = window.fetch
  window.fetch = async function (...args) {
    const sent = performance.now()
    const response = await request(...args)
    const received = performance.now()
    const header = response.headers.get('X-Frameweft-Timing')
    if (header) {
      const native = Object.fromEntries(header.split(',').map((pair) => {
        const [k, v] = pair.split('=')
        return [k, +v]
      }))
      const call = active.get(native.ticket)
      if (call) Object.assign(call, { sent, received, native })
    }
    return response
  }
  rpc = async function (op, ...args) {
    if (op !== 'frame') return raw(op, ...args)
    const { ticket, t, quality, settled } = args[0]
    const row = { ticket, t, quality, settled, playing, start: performance.now() }
    calls.push(row)
    active.set(ticket, row)
    try {
      const bytes = await raw(op, ...args)
      row.returned = performance.now()
      latest = row
      return bytes
    } finally {
      active.delete(ticket)
    }
  }
  const paint = CanvasRenderingContext2D.prototype.putImageData
  CanvasRenderingContext2D.prototype.putImageData = function (...args) {
    if (this.canvas !== cv || !latest) return paint.apply(this, args)
    latest.writing = performance.now()
    const out = paint.apply(this, args)
    latest.written = performance.now()
    return out
  }
  new MutationObserver(() => {
    if (latest?.written) {
      latest.shown = +cv.dataset.frame
      latest.completed = performance.now()
    }
  }).observe(cv, { attributes:true, attributeFilter:['data-frame'] })
}

// Native offsets and browser timestamps use unrelated clock origins.
// Subtract only durations for the *same* request, never independent percentiles.
function frameSummary(rows) {
  const q = (fn) => {
    const a = rows.map(fn).filter(Number.isFinite).sort((a,b) => a-b)
    return [a.length, ...[.5,.95,1].map((p) => +a[Math.ceil(a.length*p)-1]?.toFixed(2))]
  }
  const span = (a,b) => q(({native:n}) => (n[b] - n[a]) / 1000)
  return {
    shared: rows.filter(({ native:n }) => n.shared != null).length,
    dispatch: q(r=>r.native.native / 1000),
    editLock: span('editWait','edit'), view: span('edit','view'),
    rendererLock: span('drawWait','drawBegin'), draw: span('drawBegin','drawEnd'),
    resize: span('drawEnd','pack'), pack: span('pack','packed'),
    native: q(r=>r.native.reply / 1000),
    transport: q(r=>r.received - r.sent - r.native.reply / 1000),
    read: q(r=>r.returned - r.received),
    write: q(r=>r.written - r.writing),
    visible: q(r=>r.completed - r.start)
  }
}

// Record real pointer-up to the precise canvas write. The FPS sample above
// uses the original 2.0 workload and finishes before these extra seeks.
async function measurePointer(page, count) {
  const { x, y, width } = await page.evaluate(() => {
    const cv = document.querySelector('#canvas')
    const ruler = document.querySelector('#ruler').getBoundingClientRect()
    const start = document.querySelector('#sheet').getBoundingClientRect().left + gutter()
    const log = window.pointerLog = { releases: [], calls: [], drags: 0 }
    const raw = rpc
    let last
    rpc = async function (op, ...args) {
      if (op !== 'frame') return raw(op, ...args)
      const { ticket, t, quality, settled } = args[0]
      const call = { ticket, t, quality, settled, start: performance.now() }
      log.calls.push(call)
      try {
        const bytes = await raw(op, ...args)
        call.returned = performance.now()
        last = call
        return bytes
      } catch (e) {
        call.error = e.message
        throw e
      }
    }
    window.addEventListener('pointerdown', () => {
      log.down = performance.now()
      log.drags++
    }, true)
    window.addEventListener('pointerup', () => {
      if (dragging) log.releases.push({ t: T, up: performance.now(), down: log.down })
    }, true)
    new MutationObserver(() => {
      if (!last) return
      last.shown = +cv.dataset.frame
      last.drawn = performance.now()
      const hint = document.getElementById('seekHint')
      if (hint && (last.quality === 'scrub' ? hint.hidden || !hint.textContent.includes('第 ' + last.shown + ' 帧') : !hint.hidden))
        log.wrongHint = true
      const r = log.releases.at(-1)
      if (last.settled && r && last.start >= r.up && r.t === last.shown && r.ticket == null) {
        Object.assign(r, { ticket: last.ticket, ms: last.drawn - r.up, width: cv.width, height: cv.height })
      }
    }).observe(cv, { attributes: true, attributeFilter: ['data-frame'] })
    return { x: start, y: ruler.top + ruler.height * 0.45,
      width: Math.min(document.querySelector('#timeline').clientWidth - gutter() - 28, dur() * ppf) }
  })
  for (let i = 0; i < count; i++) {
    const a = ((i * 7 + 4) % 17 + 1) / 18, b = (a + .37 + (i % 4) / 18) % .92 + .04
    await page.mouse.move(x + width * a, y)
    await page.mouse.down()
    await page.mouse.move(x + width * b, y, { steps: 8 })
    await page.mouse.up()
    await page.waitForFunction((n) => pointerLog.releases[n]?.ticket && !pending && !rendering, i, { timeout: 12000 })
  }
  return page.evaluate(() => {
    const log = pointerLog
    const ms = log.releases.map((r) => r.ms).sort((a, b) => a - b)
    const quantile = (q) => Math.round(10 * ms[Math.ceil(q * ms.length) - 1]) / 10
    if (log.releases.some((r) => r.width !== p.width || r.height !== p.height))
      throw Error('Paused preview did not return to project size')
    if (log.wrongHint) throw Error('Incorrect transient sample label')
    log.summary = [ms.length, quantile(.5), quantile(.95), quantile(1)]
    log.scrubSkipped = log.calls.filter((c) => c.quality === 'scrub' && !c.drawn).length
    log.scrubPainted = log.calls.filter((c) => c.quality === 'scrub' && c.drawn).length
    return log
  })
}

;(async () => {
  const b = await chromium.connectOverCDP('http://127.0.0.1:' + port, { timeout: 10000 })
  const page = b
    .contexts()
    .flatMap((c) => c.pages())
    .find((p) => p.url().startsWith('http://frame.localhost'))
  if (!page) throw Error('test window not found')
  if (out.startsWith('screenNarrow')) await page.setViewportSize({ width: 1100, height: 700 })
  else if (out.startsWith('screen')) await page.setViewportSize({ width: 1480, height: 896 })
  page.on('pageerror', (e) => console.error(e.stack))
  try {
    await page.waitForFunction(
      () =>
        typeof p !== 'undefined' &&
        p &&
        p.clips.length > 0 &&
        document.querySelector('#canvas')?.dataset.frame != null,
      null,
      { timeout: 30000 },
    )
    const begin = Date.now() - Number(first)
    if (mode === 'hands') {
      const check = await page.evaluate(() => ({
        rate: hz(),
        df: [0, 1799, 1800, 17982, 107892].map((n) => [tc(n), readTimecode(tc(n))]),
        skipped: Number.isNaN(readTimecode('00:01:00;00')),
      }))
      await page.locator('#now').dblclick()
      await page.locator('dialog #entry').fill('00:00:02;05')
      await page.locator('dialog [data-end=ok]').click()
      await page.waitForFunction(() => document.querySelector('#canvas').dataset.frame === '65')
      await page.locator('[data-do=proxy]').click()
      await page.locator('#proxySource').waitFor()
      await page.screenshot({ path: path.join(root, out + '-dialog.png') })
      await page.locator('dialog [data-end=ok]').click()
      await page.waitForFunction(() => document.querySelector('#quality').value === 'proxy')
      await page.locator('[data-do=play]').click()
      await page.waitForFunction(() => playing && T > 80)
      await page.locator('[data-do=play]').click()
      await page.waitForFunction(() => !rendering && !pending && !playing)
      check.paused = await page.evaluate(() => [
        T,
        +document.querySelector('#canvas').dataset.frame,
        document.querySelector('#quality').value,
      ])
      await page.screenshot({ path: path.join(root, out + '.png') })
      console.log(check)
      fs.writeFileSync(path.join(root, out + '.json'), JSON.stringify(check))
      return
    }
    const traced = process.env.FRAMEWEFT_FRAME_TRACE === '1'
    if (traced) await page.evaluate(traceFrames)
    const result = await page.evaluate(
      async ({ mode, duration, out, fromStart, withAudit }) => {
        const ms = () => performance.now(),
          delay = (n) => new Promise((r) => setTimeout(r, n)),
          cv = document.querySelector('#canvas')
        async function settle(n) {
          const s = ms()
          while (rendering || pending || +cv.dataset.frame !== n) {
            if (ms() - s > 10000)
              throw Error(
                'not settled ' +
                  n +
                  ' ' +
                  cv.dataset.frame +
                  ' ' +
                  document.querySelector('#toast').innerText,
              )
            await delay(3)
          }
        }
        const q = (q) => Math.round(q * 10) / 10
        const stats = (list) => {
          const s = [...list].sort((a, b) => a - b)
          return [s.length, ...[0.5, 0.95, 1].map((x) => q(s[Math.ceil(x * s.length) - 1] || 0))]
        }
        const clock = () => {
          let n = 0
          const data = cv.getContext('2d').getImageData(0, 0, cv.width, Math.min(90, cv.height)).data
          const r = cv.width / (p.name === 'long' ? 480 : p.width)
          for (let i = 0; i < (p.name === 'long' ? 11 : 12); i++)
            if (data[4 * (Math.round(30 * r) * cv.width + Math.round((34 + i * 39) * r))] > 140) n += 1 << i
          return n
        }
        const log = {
          name: p.name,
          initial: cv.dataset.frame,
          viewport: [innerWidth, innerHeight],
          objects: p.clips.length,
          dom: document.querySelectorAll('.clip').length,
        }
        await delay(1400)
        if (mode !== 'default' && typeof setPlaybackQuality === 'function') setPlaybackQuality(mode)
        const raw = rpc
        let rpcs = [],
          images = [],
          paints = [],
          sounds = []
        rpc = async function (op, ...args) {
          const t = ms(),
            res = await raw(op, ...args)
          if (op === 'frame') rpcs.push([args[0].t, q(ms() - t), res.byteLength])
          if (op === 'sound') sounds.push(q(ms() - t))
          return res
        }
        const old = CanvasRenderingContext2D.prototype.putImageData
        CanvasRenderingContext2D.prototype.putImageData = function (...args) {
          const s = ms(),
            r = old.apply(this, args)
          if (this.canvas === cv) paints.push(q(ms() - s))
          return r
        }
        new MutationObserver(() => {
          images.push([Number(cv.dataset.frame), q(ms()), T, cv.width, cv.height])
        }).observe(cv, { attributes: true, attributeFilter: ['data-frame'] })
        const count = dur()
        async function locate(n) {
          const now = ms()
          seek(n)
          await settle(n)
          const elapsed = q(ms() - now)
          return [n, elapsed, clock()]
        }
        // Preserve the original 2.0 workload by default. Measure uninterrupted
        // playback from frame 0 separately from playback after many seeks.
        log.playOrder = fromStart ? 'first' : 'afterSeeks'
        if (fromStart) {
          // A project with a keyed repair can open on its reference frame.
          if (T !== 0) log.rewind = await locate(0)
          await settle(0)
        } else {
          const points = (
            count > 2000
              ? [240, 32102, 42001, 18640, 2300, 30707, 53910, 40001, 45, 53000]
              : [18, 438, 101, 351, 275, 82, 408, 144, 296, 45, 531, 88, 207, 457, 133, 333]
          ).map((n) => n % count)
          log.random = []
          log.return = []
          log.step = []
          for (const n of points) log.random.push(await locate(n))
          for (const n of points.slice(-6).reverse()) log.return.push(await locate(n))
          for (let i = 0; i < 12; i++) log.step.push(await locate(points.at(-6) - i - 1))
          const numbers = (a) => stats(a.map((x) => x[1]))
          log.seek = [numbers(log.random), numbers(log.return), numbers(log.step)]
          const drags = []
          for (let i = 0; i < 3; i++) {
            const len = Math.min(count - 1, 550),
              n = (i * 157 + 93) % len
            if (mode === 'proxy') dragging = true
            const before = images.length
            for (let j = 0; j < 20; j++) {
              seek((i * 157 + j * 19) % len, false)
              await delay(13)
            }
            dragging = false
            ;(log.scrubUpdates ??= []).push(images.length - before)
            drags.push(await locate(n))
          }
          log.release = drags
          await locate(0)
          if (count > 2000) {
            let t = ms()
            zoomTime(1)
            log.zoom = q(ms() - t)
            log.zoomDOM = document.querySelectorAll('.clip').length
            t = ms()
            await edit({ op: 'set', id: 'cap0', values: { text: '这是一句新字幕。' } })
            await settle(0)
            log.edit = q(ms() - t)
            t = ms()
            await change('undo')
            await settle(0)
            log.undo = q(ms() - t)
          }
        }
        if (+duration > 0) {
          rpcs = []
          images = []
          paints = []
          sounds = []
          const start = ms()
          async function auditPatches() {
            const layers = p.clips.filter(c => c.kind === 'patch' && c.repair === 'detail')
            if (layers.length < 2) throw Error('Use a project with multiple detail repairs')
            const rows = []
            for (const c of layers) {
              const begin = ms()
              const r = await raw('audit', { id: c.id, base: p.revision })
              rows.push({ frames: c.len, onset: q(begin - start), end: q(ms() - start),
                review: r.reviewFrames, reused: r.reusedFrames, samples: r.temporal?.samples })
            }
            return rows
          }
          const audits = withAudit ? auditPatches().catch(e => ({ error: e.message })) : null
          await play()
          log.startPlay = q(ms() - start)
          const time = ms()
          await delay(+duration * 1000)
          stop()
          log.wall = q(ms() - time)
          log.t = T
          log.actual = images.length
          log.missed = log.t - new Set(images.filter(([f]) => f > 0 && f <= log.t).map(([f]) => f)).size
          log.updatesHz = q((images.length * 1000) / log.wall)
          log.gap = stats(images.slice(1).map((a, i) => a[1] - images[i][1]))
          log.gapMax = log.gap.at(-1)
          log.rpc = stats(rpcs.map((x) => x[1]))
          log.paint = stats(paints)
          log.audio = sounds
          log.sizes = Array.from(new Set(images.map((x) => x[3] + 'x' + x[4])))
          log.trace = images.slice()
          log.rpcTrace = rpcs.slice()
          await delay(700)
          log.paused = [T, Number(cv.dataset.frame), clock(), cv.width, cv.height]
          if (audits) {
            log.audit = await audits
            if (log.audit.error) throw Error(log.audit.error)
            if (log.audit.at(-1).end <= log.startPlay) throw Error('No overlap with playback')
          }
        }
        return log
      },
      { mode, duration, out, fromStart: process.env.FRAMEWEFT_FIRST_PLAY === '1',
        withAudit: process.env.FRAMEWEFT_AUDIT_PLAY === '1' },
    )
    result.launchUpper = begin
    if (+process.env.FRAMEWEFT_POINTER_RUNS > 0) {
      result.pointer = await measurePointer(page, +process.env.FRAMEWEFT_POINTER_RUNS)
    }
    if (traced) {
      const rows = result.timings = await page.evaluate(() => window.frameTrace)
      const valid = rows.filter(r => r.native && r.returned)
      if (!valid.length) throw Error('No frame timing header on any response')
      result.breakdown = {
        play: frameSummary(valid.filter(r => r.playing)),
        settled: frameSummary(valid.filter(r => r.settled)),
        scrub: frameSummary(valid.filter(r => r.quality === 'scrub'))
      }
    }
    console.log(
      JSON.stringify({
        ...result,
        timings: undefined,
        pointer: result.pointer?.summary,
        trace: undefined,
        rpcTrace: undefined,
        random: undefined,
        return: undefined,
        step: undefined,
      }),
    )
    fs.writeFileSync(path.join(root, out + '.json'), JSON.stringify(result))
    if (out.startsWith('screen')) await page.screenshot({ path: path.join(root, out + '.png') })
  } finally {
    await page.evaluate(() => window.ipc.postMessage('exit')).catch(() => {})
    await b.close()
  }
})().catch((e) => {
  console.error(e.stack)
  process.exitCode = 1
})
