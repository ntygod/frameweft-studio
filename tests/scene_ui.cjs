// Isolated WebView2 exerciser. Only a purpose-made, single-layer fixture may
// reach the optional live mode. No keys or model reasoning via CDP.
const { chromium } = require(process.env.PLAYWRIGHT_CORE || 'playwright-core')
const fs = require('fs'),
  path = require('path'),
  http = require('http'),
  assert = require('assert/strict')
const [port, tag] = process.argv.slice(2),
  root = path.resolve('.ai-work/deep/sequence7'),
  live = process.env.FRAMEWEFT_AGENT_LIVE === 'fixture'

// The loopback fixture only checks tool wiring and UI. It is never used for
// the live evaluation. No original filenames, expected answers or boxes sent.
async function stub(trace) {
  const server = http.createServer(async (req, res) => {
    let s = ''
    for await (const part of req) s += part
    const body = JSON.parse(s)
    const n = body.messages.filter((m) => m.role === 'assistant').length
    trace.mock.push({
      imgs: (s.match(/data:image/g) || []).length,
      noPaths: !/[cC]:\\\\|\.mp4|\.fw"/.test(s),
    })
    const calls = [
      [['view', { shot: 4 }]],
      [
        [
          'replace_print',
          { shot: 4, view_id: 1, id: 'L1', original: 'NATURE', text: 'RAIL', box: [812, 70, 953, 126] },
        ],
        ['edit', { actions: [{ op: 'add_caption', text: '沿铁路线出发', shot: 4 }] }],
      ],
    ]
    const plan = s.includes('多属性测试')
      ? [
          [
            [
              'edit',
              {
                actions: [
                  { op: 'set', id: 'L1', volume: 0.65 },
                  { op: 'set', id: 'L1', saturation: 0.5 },
                ],
              },
            ],
          ],
        ]
      : calls
    const message = plan[n]
      ? {
          role: 'assistant',
          content: null,
          tool_calls: plan[n].map(([name, args], i) => ({
            id: 'op' + n + i,
            type: 'function',
            function: { name, arguments: JSON.stringify(args) },
          })),
        }
      : { role: 'assistant', content: '回环完成。' }
    res.writeHead(200, { 'Content-Type': 'application/json' })
    res.end(JSON.stringify({ choices: [{ message }] }))
  })
  await new Promise((ok) => server.listen(0, '127.0.0.1', ok))
  return server
}
;(async () => {
  const b = await chromium.connectOverCDP('http://127.0.0.1:' + port)
  const page = b
    .contexts()
    .flatMap((c) => c.pages())
    .find((p) => p.url().startsWith('http://frame.localhost'))
  const trace = {
    mode: tag.startsWith('Evidence') ? 'local-replay' : live ? 'service' : 'loopback',
    mock: [],
    runs: [],
  }
  let srv
  const shot = async (n) => {
    await page.waitForTimeout(250)
    await page.screenshot({ path: path.join(root, tag + n + '.png') })
  }
  const click = (s) => page.locator(s).first().click(),
    fill = (s, v) => page.locator(s).fill(v)
  const wait = (f, t = 9500) => page.waitForFunction(f, null, { timeout: t })
  const size = (width, height) => page.setViewportSize({ width, height })
  page.setDefaultTimeout(8000)
  page.on('pageerror', (e) => {
    if (!live) console.error(e.message)
    trace.uiError = true
  })
  async function send(message) {
    await fill('#aPrompt', message)
    await click('#aSend')
    await wait(() => !agent.busy, 175000)
    const report = await page.evaluate(() => {
      const r = agent.last
      return {
        error: !!agent.error,
        samples: r?.samples,
        groups: r?.groups?.length,
        issues: r?.issues,
        choices: r?.choices?.map(({ shot, t }) => [shot, t]),
        changed: r?.changed,
        model: r?.model,
        diagnostics: r?.diagnostics,
        metrics: r?.metrics,
        steps: r?.steps,
        changes: r?.changes?.map(({ action, kind, text, start, end }) => ({
          action,
          kind,
          text,
          start,
          end,
        })),
      }
    })
    trace.runs.push(report)
    if (report.error || !report.changed) throw Error('No draft')
    await wait(() => $('#canvas').dataset.proposal === agentKey())
  }
  const apply = async () => {
    await click('[data-ai=apply]')
    await wait(() => !agent.draft && state.canUndo)
  }
  const undo = async () => {
    await click('[data-do=undo]')
    await wait(() => p.clips.length === 1 && !state.canUndo)
  }
  try {
    await size(1536, 940)
    await wait(() => typeof p !== 'undefined' && p && p.clips.length && $('#canvas').dataset.frame != null)
    assert(
      await page.evaluate(
        () =>
          p.clips.length === 1 &&
          p.assets.length === 1 &&
          p.assets[0].name === '镜头手记.mp4' &&
          p.width === 1280 &&
          p.clips[0].len === 301 &&
          !p.clips[0].text &&
          !p.clips[0].catalog,
      ),
    )

    if (tag.startsWith('Evidence') && !live) {
      const file = path.join(root, 'correction.fwp')
      await page.evaluate((file) => {
        openReview('file', file)
      }, file)
      await wait(() => $('#review').open && $('#rvStage').dataset.ready)
      await fill('#rvFrame', '180')
      await page.locator('#rvFrame').press('Enter')
      await wait(() => $('#rvStage').dataset.ready === '180')
      trace.detail = await page.evaluate(() => $('#review').innerText)
      assert(
        trace.detail.includes('NATURE → RAIL') &&
          trace.detail.includes('37 px') &&
          !trace.detail.includes('[object Object]') &&
          !trace.detail.includes('0,0,0'),
      )
      delete trace.detail
      await shot('-review')
      await click('[data-focus="1"]')
      await wait(() => !$('#rvApply').disabled)
      await shot('-caption')
      await click('#rvApply')
      await wait(() => p.clips.length === 3)
      await shot('-applied')
      trace.edits = await page.evaluate(() => p.clips.map((c) => [c.kind, c.start, c.len, c.text]))
      await undo()
      trace.undo = true
      return
    }

    await click('[data-do=assistant]')
    await wait(() => agent.open)
    if (live) {
      assert(tag === 'LiveSequence')
      assert(
        await page.evaluate(
          () =>
            agent.conn.ready &&
            agent.conn.config.base === 'https://hub.betterzai.com/v1' &&
            agent.conn.config.protocol === 'chat' &&
            agent.conn.config.model === 'kimi-k3.2-flash' &&
            agent.conn.config.vision,
        ),
      )
    } else {
      srv = await stub(trace)
      await click('[data-ai=settings]')
      await page.selectOption('#aService', '3')
      await fill('#aBase', 'http://127.0.0.1:' + srv.address().port + '/v1')
      await fill('#aSecret', 'local-fixture')
      await page.selectOption('#aProtocol', 'chat')
      await fill('#aModel', 'loopback')
      await page.evaluate(() => ($('#aStream').checked = false))
      await click('[data-ai=connect]')
      await wait(() => agent.conn.ready)
    }
    await click('#aBrowse')
    await wait(() => reel.rows.length > 0)
    trace.scan = await page.evaluate(() => ({
      ms: reel.ms,
      cuts: reel.rows.map((s) => s.start),
      cache: reel.cached,
    }))
    await shot('-board')
    if (!live) {
      await fill('#aFind', '4')
      assert.deepEqual(await page.evaluate(() => [...reel.chosen]), [4])
      await fill('#aFind', '')
      await click('#aAll')
      assert.equal(await page.evaluate(() => reel.chosen.size), 6)
    }
    await click('#aAttach')
    await wait(() => reel.armed)
    await page.evaluate(() => {
      agent.scope = 'off'
      agent.carry = false
      agentScope()
    })
    await send(
      '找到第一次以列车为主画面的镜头，画中画不算。只把这段右上角的英文改成 RAIL，再给这段加字幕“沿铁路线出发”。左上角和其它镜头都不要动。',
    )
    await shot('-draft')
    await click('[data-ai=before]')
    await wait(() => !$('#canvas').dataset.proposal)
    await shot('-before')
    await click('[data-ai=after]')
    await wait(() => $('#canvas').dataset.proposal === agentKey())
    trace.originalGroups = await page.evaluate(() => agent.draft.groups.map((x) => x.selected))
    if (trace.originalGroups.length >= 2) {
      await click('[data-group=g2]')
      await wait(() => !agent.draft.groups[1].selected && $('#canvas').dataset.proposal === agentKey())
      await shot('-subset')
      await click('[data-group=g2]')
      await wait(() => agent.draft.groups[1].selected && $('#canvas').dataset.proposal === agentKey())
    }
    await size(1100, 704)
    await shot('-small')
    await size(1536, 940)
    await apply()
    const data = await page.evaluate(() => p)
    fs.writeFileSync(path.join(root, tag + '-accepted.fw'), JSON.stringify(data))
    trace.applied = data.clips.map((x) => [x.kind, x.start, x.len, x.text])
    await undo()
    trace.undo = true
    if (!live) {
      await page.evaluate(() => edit({ op: 'set', id: p.clips[0].id, values: { volume: 0.88 } }))
      await send('多属性测试')
      await page.evaluate(() =>
        edit({ op: 'set', id: p.clips[0].id, values: { volume: 0.51, contrast: 1.23 } }),
      )
      await wait(() => agent.draft?.groups[0]?.selected === false)
      assert(await page.evaluate(() => agent.draft.groups[1]?.selected))
      await shot('-conflict')
      await click('[data-group=g1]')
      await wait(() => agent.draft.groups[0].selected)
      await apply()
      trace.reconciled = await page.evaluate(() => [
        p.clips[0].volume,
        p.clips[0].contrast,
        p.clips[0].saturation,
      ])
      assert.deepEqual(trace.reconciled, [0.65, 1.23, 0.5])
      await click('[data-do=undo]')
      await wait(() => p.clips[0].volume === 0.51)
      await click('[data-do=assistant]')
      await page.evaluate(
        (file) => {
          openReview('file', file)
        },
        path.join(root, 'external.fwp'),
      )
      await wait(() => $('#review').open && $('#rvStage').dataset.ready)
      await click('[data-tick="0"]')
      await wait(() => !$('#rvApply').disabled)
      trace.ratio = await page.evaluate(async () => {
        const calls = []
        const orig = window.rpc
        return await new Promise((resolve, reject) => {
          window.rpc = async (...args) => {
            const b = await orig(...args)
            if (args[0] === 'reviewSound') {
              const v = new Float32Array(b)
              calls[+args[1].after] = Math.sqrt(v.reduce((a, x) => a + x * x, 0) / v.length)
              if (calls[0] > 0 && calls[1] > 0) {
                window.rpc = orig
                resolve(calls[1] / calls[0])
              }
            }
            return b
          }
          $('#rvPlay').click()
          setTimeout(() => {
            window.rpc = orig
            reject(Error('sound'))
          }, 6000)
        })
      })
      assert(Math.abs(trace.ratio - 1 / 3) < 0.004)
      await page.waitForTimeout(480)
      await click('#rvAudition')
      await shot('-ab')
      trace.a = await page.evaluate(() => +$('#rvStage').dataset.ready)
      await page.waitForTimeout(620)
      trace.b = await page.evaluate(() => +$('#rvStage').dataset.ready)
      assert(trace.b > trace.a)
      await click('#rvPlay')
      await wait(() => !$('#rvApply').disabled)
      await shot('-pause')
      await click('[data-tick="0"]')
      await wait(() => !$('#rvApply').disabled)
      await click('#rvApply')
      await wait(() => !$('#review').open && p.clips.length === 2)
      trace.external = await page.evaluate(() => [p.clips[0].volume, p.clips[0].contrast, p.clips[1].text])
      assert.deepEqual(trace.external, [0.51, 1.23, '外部提议'])
    }
  } catch (e) {
    await shot('-fail').catch(() => {})
    if (!live) console.error(e.message)
    process.exitCode = 1
  } finally {
    fs.writeFileSync(path.join(root, tag + '.json'), JSON.stringify(trace))
    console.log(JSON.stringify(trace))
    srv?.close()
    await page.evaluate(() => window.ipc.postMessage('exit')).catch(() => {})
    await b.close()
  }
})().catch((e) => {
  if (!live) console.error(e)
  process.exitCode = 1
})
