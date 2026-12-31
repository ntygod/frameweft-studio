// Isolated WebView2 exerciser. Only a purpose-made, single-layer fixture may
// reach the optional live mode. No keys or model reasoning via CDP.
const { chromium } = require(process.env.PLAYWRIGHT_CORE || 'playwright-core')
const fs = require('fs'),
  path = require('path'),
  http = require('http'),
  assert = require('assert/strict')
const [port, tag] = process.argv.slice(2),
  root = path.resolve('.ai-work/deep/agent'),
  live = process.env.FRAMEWEFT_AGENT_LIVE === 'fixture'
async function stub(trace) {
  const server = http.createServer(async (req, res) => {
    let s = ''
    for await (const part of req) s += part
    if (req.url === '/v1/models') {
      res.writeHead(200, { 'Content-Type': 'application/json' })
      res.end(JSON.stringify({ data: [{ id: 'loopback-check' }] }))
      return
    }
    const d = JSON.parse(s),
      responses = req.url.endsWith('/responses')
    const back = responses
      ? d.input.some((o) => o.type === 'function_call_output' && o.call_id === 'u1')
      : d.messages.some((o) => o.tool_call_id === 'u1')
    const task = JSON.stringify(d)
    trace.mock.push({
      responses,
      back,
      imgs: (task.match(/data:image/g) || []).length,
      noPaths: !/[cC]:\\\\|\.mp4|\.fw"/.test(task),
    })
    if (task.includes('验证失败')) {
      res.writeHead(401)
      res.end('private diagnostic')
      return
    }
    if (task.includes('验证中断')) await new Promise((ok) => setTimeout(ok, 2700))
    const args = JSON.stringify({
      actions: responses
        ? [
            { op: 'add_caption', text: '山谷夜色', start: 5, end: 52 },
            { op: 'set', id: 'L1', brightness: 0.05 },
          ]
        : [{ op: 'set', id: 'L1', saturation: 0.8 }],
    })
    if (back && task.includes('局部预览协议测试')) await new Promise((ok) => setTimeout(ok, 1300))
    const fn = task.includes('多版协议测试')
      ? {
          name: 'versions',
          arguments: JSON.stringify({
            rows: [
              { name: '中文版', cells: [{ id: 'L2', text: '夜游步道' }] },
              { name: '英文版', cells: [{ id: 'L2', text: 'Night walk' }] },
            ],
          }),
        }
      : { name: 'edit', arguments: args }
    res.writeHead(200, { 'Content-Type': 'text/event-stream' })
    if (responses) {
      const output = back
        ? [{ type: 'message', content: [{ type: 'output_text', text: '测试字幕和亮度调整。' }] }]
        : [{ type: 'function_call', call_id: 'u1', ...fn }]
      const body =
        'data: ' +
        JSON.stringify({
          type: 'response.completed',
          response: { output, status: 'completed', usage: { input_tokens: 15, output_tokens: 6 } },
        }) +
        '\r\n\r\n'
      for (const byte of Buffer.from(body)) res.write(Buffer.from([byte]))
    } else {
      const pieces = back
        ? [{ content: '已调整。' }]
        : [
            { tool_calls: [{ index: 0, id: 'u1', function: { name: 'edit', arguments: args.slice(0, 8) } }] },
            { tool_calls: [{ index: 0, function: { arguments: args.slice(8) } }] },
          ]
      for (const delta of pieces) res.write('data: ' + JSON.stringify({ choices: [{ delta }] }) + '\n\n')
      res.write(
        'data: ' +
          JSON.stringify({ choices: [{ delta: {}, finish_reason: back ? 'stop' : 'tool_calls' }] }) +
          '\n\ndata: [DONE]\n\n',
      )
    }
    res.end()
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
  const trace = { mode: live ? 'service' : 'loopback', mock: [], runs: [] }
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
        error: agent.error,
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
          p.assets[0].name === '漫游指南.mp4' &&
          p.width === 1440 &&
          p.clips[0].len === 96 &&
          !p.clips[0].catalog &&
          !p.clips[0].text,
      ),
    )
    await page.evaluate(() => {
      select(p.clips[0].id)
      seek(24)
    })
    await click('[data-do=assistant]')
    await wait(() => agent.open)
    if (live) {
      assert(
        await page.evaluate(
          () =>
            agent.conn.ready &&
            agent.conn.config.base === 'https://hub.betterzai.com/v1' &&
            agent.conn.config.model === 'kimi-k3.2-flash' &&
            agent.conn.config.protocol === 'chat',
        ),
      )
      await send('只把右边的价格改成 99。左边和下一个镜头保持原样。')
      await shot('-first')
      await click('[data-ai=before]')
      await wait(() => !$('#canvas').dataset.proposal)
      await shot('-before')
      await click('[data-ai=after]')
      await wait(() => !!$('#canvas').dataset.proposal)
      await apply()
      fs.writeFileSync(path.join(root, tag + '-initial.fw'), JSON.stringify(await page.evaluate(() => p)))
      await undo()
      await click('[data-do=redo]')
      await wait(() => p.clips.length > 1)
      // Human adjustment between turns, followed by a text-only compound instruction.
      await page.evaluate(() =>
        edit({
          op: 'set',
          id: p.clips.find((c) => c.kind === 'patch').id,
          t: T,
          values: { color: '#12364a' },
        }),
      )
      await click('#aPicture')
      await page.selectOption('#aImg', 'off')
      await click('#aPicture')
      await send('把它再往上挪 8 像素，保留我刚调的颜色。同时在相同时间加一句底部字幕「入场请出示预约码」。')
      await shot('-second')
      await size(1100, 704)
      await shot('-narrow')
      await size(1536, 940)
      await apply()
      trace.applied = await page.evaluate(() =>
        p.clips.slice(1).map(({ kind, text, rect, start, len, x, y, font, size }) => ({
          kind,
          text,
          rect,
          start,
          len,
          x,
          y,
          font,
          size,
        })),
      )
      await shot('-applied')
      await click('[data-do=undo]')
      await wait(() => p.clips.length === 2 && p.clips[1].color === '#12364a')
      trace.undo = true
      await click('[data-do=redo]')
      await wait(() => p.clips.length > 2)
      const safeProject = await page.evaluate(() => p)
      fs.writeFileSync(path.join(root, tag + '-edit.fw'), JSON.stringify(safeProject))
    } else {
      srv = await stub(trace)
      await shot('-intro')
      await click('[data-ai=settings]')
      await shot('-settings')
      await page.selectOption('#aService', '3')
      await fill('#aBase', 'http://127.0.0.1:' + srv.address().port + '/v1/responses')
      await fill('#aSecret', 'local-fixture')
      await page.selectOption('#aProtocol', 'responses')
      await page.check('#aStream')
      await click('[data-ai=models]')
      await page.selectOption('#aList select', 'loopback-check')
      await click('[data-ai=connect]')
      await wait(() => agent.conn.ready)
      await click('#aPicture')
      await page.selectOption('#aImg', 'off')
      await shot('-share')
      await click('#aPicture')
      await send('测试复合编辑')
      await shot('-mock')
      await apply()
      await send('多版协议测试')
      const prior = await page.evaluate(() => $('#canvas').toDataURL())
      await page.selectOption('#aVersion', '2')
      await wait(() => $('#canvas').dataset.proposal === agentKey())
      assert(prior !== (await page.evaluate(() => $('#canvas').toDataURL())))
      await shot('-versions')
      await apply()
      trace.variant = await page.evaluate(() => p.variants.map((row) => row[p.clips[1].param]))
      assert.deepEqual(trace.variant, ['夜游步道', 'Night walk'])
      await click('[data-do=undo]')
      await wait(() => p.clips.length === 2 && !p.variants.length)
      await undo()
      await click('[data-ai=settings]')
      await page.selectOption('#aProtocol', 'chat')
      await click('[data-ai=connect]')
      await wait(() => agent.conn.config.protocol === 'chat')
      await size(1090, 700)
      await click('#aMark')
      const r = await page.locator('#canvas').boundingBox()
      await page.mouse.move(r.x + r.width * 0.45, r.y + r.height * 0.25)
      await page.mouse.down()
      await page.mouse.move(r.x + r.width * 0.78, r.y + r.height * 0.68, { steps: 8 })
      await page.mouse.up()
      await shot('-crop')
      const revise = send('局部预览协议测试')
      await wait(() => agent.busy && agent.trial && $('#canvas').dataset.proposal === agent.trial)
      trace.preflight = true
      await shot('-trial')
      await revise
      await shot('-small')
      await click('[data-ai=discard]')
      await fill('#aPrompt', '验证失败')
      await click('#aSend')
      await wait(() => !!agent.error)
      trace.retry = await page.inputValue('#aPrompt')
      await shot('-retry')
      await click('[data-ai=settings]')
      await click('[data-ai=connect]')
      await wait(() => !$('#aiSettings').open)
      assert.equal(await page.inputValue('#aPrompt'), '验证失败')
      await fill('#aPrompt', '验证中断')
      await click('#aSend')
      await wait(() => agent.busy)
      await page.waitForTimeout(350)
      await click('#aSend')
      await wait(() => !agent.busy)
      trace.cancel = await page.inputValue('#aPrompt')
      await send('重试')
      await click('[data-ai=discard]')
      await page.waitForTimeout(2400)
      trace.noLate = await page.evaluate(
        () => !agent.busy && !agent.draft && p.clips.length === 1 && p.clips[0].saturation === 1,
      )
      await click('[data-ai=settings]')
      await click('[data-ai=forget]')
      await wait(() => !agent.conn.ready)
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
