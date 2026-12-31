/** node --experimental-strip-types examples/studio/handoff.ts <folder> [fw.exe] */
import {readFileSync} from 'node:fs'
import {resolve} from 'node:path'
import {fileURLToPath} from 'node:url'
import {Cli, Session, type Task} from '../../clients/typescript/frameweft.ts'

const [folder, exe] = process.argv.slice(2)
if (!folder) throw Error('请指定 Python 示例中选择的交接目录。')
const project = fileURLToPath(new URL('../../sample/海岸手记/headlines.fw', import.meta.url))
const task = fileURLToPath(new URL('headlines-task.json', import.meta.url))
const proposal = resolve(folder, 'checked.fwp')
const plan = JSON.parse(readFileSync(task,'utf8')) as Task
const cli = new Cli(project, exe)
const first = cli.check(plan, resolve(folder,'candidate.fwp'))
const check = cli.check(plan, proposal)
const session = await Session.open(project, {exe, handoff:{task, proposal}})
try {
  const report = await session.reviewHandoff()
  if (first.ok || !check.ok || !report.ok || report.requirementKey !== check.requirementKey ||
      check.requirementKey !== first.requirementKey || !report.draft)
    throw Error('交接检查有未解决的问题，请回到桌面核对。')
  for (const frame of [14,30,47,74,90]) {
    const before = await session.frame(frame)
    const after = await session.frame(frame, report.draft)
    if (before.equals(after) === [14,74].includes(frame))
      throw Error('画面与要求不一致，帧 ' + frame)
  }
  console.log('已核对两处修改、三处保护帧，原工程未修改。')
} finally {
  session.close()
}
