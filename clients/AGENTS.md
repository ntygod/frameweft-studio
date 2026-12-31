# Python 与 TypeScript 客户端

同时参考[脚本示例](../examples/studio)和[接口约定](../docs/Workflow.md)。客户端负责传递调用、类型、结果与错误。工程编辑和权限判断由同一份 `fw.exe` 执行。

## 保持两端语义一致

- 对照 [Python](python/frameweft.py) 和 [TypeScript](typescript/frameweft.ts) 的 `Cli` 与 `Session`。调整参数时核对缺省值、空数组、Unicode 路径和返回字段的可选性。例如省略候选操作可由引擎规划，显式的 `ops: []` 表示一次也没执行。
- 任务清单使用 [`frameweft.workflow/2`](../src/review/workflow.schema.json)。在 PowerShell 中用 `& $fw workflow-schema` 核对当前构建。协议标识、要求里的 `version` 与产品版本各有含义。
- [受限会话](../docs/Workflow.md#受限客户端)先用 `bind_task` 或 `bindTask` 绑定独立要求，再用 `review_task` 或 `reviewTask` 检查候选。受限响应可能省略完整清单和磁盘路径。保留授权范围，不用本机命令替受限调用取回被省略的数据。
- `workflow` 与 `workflow-check` 的退出码 0 表示核对通过，2 要保留复核报告，1 表示执行错误。区分生成提案、按组核对和人工采纳。只核对部分组不能替整份提案作结论。

## 最小验证

在仓库根按[测试说明](../tests/README.md)设置 `$fw`，选修改过的语言运行。下面两个例子使用本地样片，先复现漏改，再按同一要求纠正，不传输出路径时不保存提案。

```powershell
python -B -X utf8 examples/studio/workflow.py $fw
node --experimental-strip-types examples/studio/workflow.ts $fw
```

Node 需要支持 TypeScript 类型擦除。涉及类型变化时另做类型检查。改授权逻辑再看 [studio_scope.py](../tests/studio_scope.py)。
