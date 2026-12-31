// node examples/studio/workflow.ts [fw.exe] [new-proposal.fwp]
import { fileURLToPath } from 'node:url'
import { TASK, Cli, Session, type Task } from '../../clients/typescript/frameweft.ts'

const [, , exe, output] = process.argv
const project = fileURLToPath(new URL('../../sample/海岸手记/headlines.fw', import.meta.url))
const session = await Session.open(project, { exe, window: [0, 30] })
let plan: Task
try {
  const hits = await session.locate('晨 光', 14)
  const hit = hits.items[0]
  if (hits.total !== 1 || !hit?.editable || !hit.exact) throw new Error('请先在 Studio 确认第 14 帧的标题')
  plan = {
    schema: TASK,
    requirements: {
      version: 1, source: 'selection', scope: [0, 30], base: hits.base,
      intent: '只把首张标题的晨光改为晨雾',
      targets: [{id: hit.id, range: hit.range, before: {text: hit.text}, values: {text: '晨 雾'}}],
      checks: [{frame: 14, expect: 'changed', area: [.04, .32, .36, .45]}],
    },
  }
  const key = await session.bindTask(plan)
  const incomplete = await session.reviewTask(key, {candidate: {targets: [hit.id], ops: []}})
  console.log('初次检查', incomplete.issues.map(i => i.code))
  if (!incomplete.issues.some(i => i.code === 'missed')) throw new Error('未复现漏改，停止')
  const repaired = await session.reviewTask(key)
  if (!repaired.ok || !repaired.draft) throw new Error(JSON.stringify(repaired.issues))
  const changed = await session.frame(14, repaired.draft)
  if (changed.equals(await session.frame(14)) || !(await session.reviewTask(key, {draft: repaired.draft})).ok)
    throw new Error('请在 Studio 核对实际画面')
  console.log('草稿检查', repaired.spans, '风险数', repaired.riskCount)
} finally {
  session.close()
}

// Reuse the same requirements in a separate local CLI process.
// Omit output for a read-only demonstration.
const cli = new Cli(project, exe)
const result = cli.workflow(plan, output)
if (!result.ok || (output && !cli.check(plan, output).ok)) throw new Error(JSON.stringify(result.issues))
console.log('重放通过', result.samples.map(x => [x.frame, x.pixels]))
if (output) console.log('待审提案', result.file)
