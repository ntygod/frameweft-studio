# 把修改交给人审阅 · Frameweft 0.1.0

需要保留用户最初要求、独立核对每个目标时，请同时保存[任务清单](Workflow.md)。单独一份提案只包含已生成的修改。

**随包示例**　点「审阅 → 审阅示例 · 海岸手记」。左边是原片，右边是勾选后的结果。只勾第一组，第 14 帧出现「晨 光」，第 74 帧保留「回 澜」。点「采纳 1 组修改」后可以继续改字，按 **Ctrl+Z** 可以撤销。首次保存需另存。命令行与素材见[海岸手记](../sample/海岸手记/README.md)。

## 仓库中的四组修改示例

以下「寻潮」示例使用仓库或源码包里的 `sample/逐浪`。把整个「逐浪」目录复制到程序的 `sample` 目录，重新启动即可使用。只使用便携包时可直接使用上面的两组示例。

先打开 Frameweft.exe，点右上 **审阅 → 审阅示例 · 寻潮**。默认勾选四组，左边是原工程，右边是勾选后的结果。点第一句字幕和 **只选此组**，再跳到第 68 帧。此时鱼、标题和第二句字幕都应与原版一致。采纳后可在时间线上继续编辑，按 Ctrl+Z 一次撤回整次采纳，首次保存需选新文件名。打开示例无需配置 Agent。

## 第一次使用命令行

以下命令在包含「逐浪」的程序目录用 PowerShell 7 运行。先选一个可写位置，下面会在当前目录新建一个名称唯一的工作文件夹。也可直接用 `sample/逐浪/寻潮.fwp`，这是同一份 JSON 指令通过 Rust CLI 实际生成的结果。

```powershell
$fw = Join-Path $PWD 'fw.exe'
$base = Resolve-Path 'sample\逐浪\审阅起点.fw'
$req = Resolve-Path 'sample\逐浪\寻潮修改.json'
$work = (New-Item -ItemType Directory -Path ("审阅-" + [guid]::NewGuid().ToString('N'))).FullName
$change = "$work\寻潮.fwp"

& $fw propose $base $req $change
& $fw review $base $change
& $fw preview $base 24 "$work\原图.png"
& $fw review-frame $base $change g3 24 "$work\只改第一句.png"
& $fw review-frame $base $change all 24 "$work\全部.png"
```

交给人时，只需把 `.fwp` 给已有同一工程和素材的审阅者。对方先打开 **审阅起点.fw**，再拖入提案或点“审阅 → 打开修改提案”。工程已手动改动时先另存，让 Agent 基于新文件重新提审。提案不会自带视频、启动模型、导出或发送结果。

经人确认后也可用命令行选择性生成新工程。g1 是主体、g2 是标题、g3 和 g4 是两句字幕。编号由当前差异决定，其他提案请先查 `review` 的结果。这里保留第二句原文。

```powershell
& $fw adopt $base $change 'g1,g2,g3' "$work\采纳三组.fw"
& $fw check "$work\采纳三组.fw"
& $fw export "$work\采纳三组.fw" "$work\采纳三组.mp4" 18
```

已有 `fw edit` 流程时，在桌面打开基准后点“审阅 → 比较工程版本”并选择候选 `.fw`。也可以生成便于分享的小提案。

```powershell
& $fw edit $base $req "$work\候选.fw"
& $fw diff $base "$work\候选.fw" "$work\两版差异.fwp" '调整标题、字幕与游鱼'
```

**版本比较的前提**　两份工程须来自相同素材和编辑结构。它只能比较现状，不能证明候选从哪次保存分支而来。若人在此期间修改了同一段文字，旧候选可能会把文字改回去。协作时优先从已确认的修订号直接生成提案。

## 指令和数据

`fw propose BASE.fw REQUEST.json|- NEW.fwp` 接受 UTF-8 JSON。用 `-` 从标准输入读。可用 `fw inspect` 读取修订号、对象 ID 和参数。以下是对随包审阅起点的最小指令。

```json
{
  "base": "review-1-4-v1",
  "intent": "保留第二句，第一句换成短句，在第 24 帧调整主体位置",
  "ops": [
    {"op": "set", "id": "line1", "values": {"text": "鱼鳞映着月光。"}},
    {"op": "set", "id": "fish", "t": 24, "key": true, "values": {"x": 388}}
  ]
}
```

- `base` 是当前工程修订号。CLI 允许省略，MCP 必填。修改说明 1–480 字，1–512 条操作，最多 512 组对象差异，提案上限 24 MiB。每条操作在内存副本上执行并校验。失败会终止整笔事务。
- 时间从第 0 帧起，JSON 区间为左闭右开。界面中的 **4–45 帧** 对应 `[4,46)`。坐标、轨道、蒙版和字号见 [完整编辑协议](Agent.md)。有运动参考的对象，改文字和样式会保留参考。普通位移、缩放、旋转、透明度及音量有关键帧时，务必明确传入片段内的全局帧号 `t`。
- `fw review BASE.fw PROPOSAL.fwp` 给出 `base`、`intent`、`fps`、`duration` 及 `groups`。组内有 `id`、受影响对象 `objects`、可能受影响的时间段 `spans` 和每一项 `items`。字段差异有 `key`、`before`、`after`。密集蒙版和跟踪数据会汇总记录数和内容指纹。运动记录的 `detail` 给出发生变化的可见时段记录数，优先列出人工参考，最多抽取 16 帧并标明时间线位置。完整值保存在提案中。
- 时段合并调整前后范围，去除没有有效轨迹的空隙。插值和叠层可能影响整段，因此这里列的是编辑涉及范围。查看具体像素变化请在桌面选择“变化区域”。变化图基于缩放后的预览。局部遮挡、音量、表格或设置变化可能没有画面差异。审阅不播放声音，试听请在采纳后的编辑器操作。
- 改同一对象的字段一起采纳。父片和关联修复层、共用参数的变更、结构性剪辑及轨道调整按依赖合组。版本表只更新数据，应用某一行后才会改变当前画面或配音。未勾选项不会写入工程。依赖分组偏保守，可分次提出较小的改动。
- `fw review-frame BASE.fw PROPOSAL.fwp all|g1,g3 FRAME NEW.png` 与 `fw adopt BASE.fw PROPOSAL.fwp all|g1,g3 NEW.fw` 共用选取和合成。逗号连接的组名在 PowerShell 中加引号。所有新审阅命令只新建文件，传入 `--overwrite` 也不覆盖。普通 `edit` 与 `export` 仍遵循原有规则。

| 可直接提审的操作 | 用途 |
| --- | --- |
| `set` | 文字、原文、字体、字号、字色、原字色、样式、模板参数、透明度、变换、调色、音量、隐藏、静音、淡变、修复方法与底色等 |
| `key`、`unkey`、`set` 加 `t` 和 `key:true` | 切换当前位置的关键帧、按此时数值清掉全部关键帧或写入指定属性 |
| `region`、`unpin`、`untrack`、`typeKey`、`dropTypeKey`、`plate` | 原字或简单蒙版范围、平移锚点、运动文字参考、无字背景源帧 |
| `text`、`caption`、`move`、`trim`、`split`、`copy`、`delete` | 新增文字和字幕、时间线剪辑。可用 `$last` 指代前一步产生的对象 |
| `patch` | [重建原片中的单行文字](Restore.md#把原片文字变成可重复修改的字段)。需可见的原片、`rect`、`start ≤ t < end`、`fitStyle=true`、1–120 字的单行 `original` 和 `text`。仅限 CLI 提案和未指定 `--range` 的 MCP 会话 |
| `variants` | 用 `rows` 传入完整的版本表，列是参数名及 `name`。配音须引用工程已有音频 |

新主体轮廓、区域修复、重新跟踪、字幕文件或 CSV 导入等操作，可先在桌面或原有 CLI 上生成合法候选工程，再用 `diff` 对比。提审指令不接受路径导入、下载、识别任务、脚本、外部命令和自动导出。工程改名、画布或帧率变化、素材增删替换、引用路径变化、已有对象换类型和直接重排内部列表均被拒绝。无变化也会报错。

## 可选的本地 MCP 会话

按 [MCP 初始化流程](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle) 协商 2025-11-25 或 2025-06-18。按 [stdio 传输](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports) 由客户端启动 `fw.exe mcp BASE.fw`，UTF-8，每条消息一行 JSON-RPC 2.0。标准输出只有协议数据，关闭输入后退出。不监听端口，不注册服务，不改客户端配置。

以下为常见客户端配置片段，供选择使用。替换为你的本机绝对路径，先创建空的收件文件夹。删去最后两个参数即可禁用写文件的工具。普通用户无需做这一步。

```json
{
  "mcpServers": {
    "frameweft": {
      "command": "C:\\Tools\\Frameweft-Open\\fw.exe",
      "args": [
        "mcp", "C:\\Tools\\Frameweft-Open\\sample\\逐浪\\审阅起点.fw",
        "--range", "4", "46",
        "--outbox", "C:\\Tools\\Frameweft-Open\\提案收件"
      ]
    }
  }
}
```

**范围与授权**　启动时只指定一份可信的本机工程。可选 `--range FIRST END` 限定可查询、预览的成片时段和可改对象。此时只允许 `set` 修改整段都在授权范围内的可见画面层，限制为文字样式、位置、变换与调色。在本例中只能修改第一句字幕。想提议全部四组时需在启动参数中去掉 `--range 4 46`。区间限制的是工具输出与编辑范围。完整性校验仍会在本机读取整份工程及其素材，合成可能用到区间外的原片参考帧。强隔离场景请使用单独整理过的工程，并限制客户端本身的文件和网络权限。

按 [工具规范](https://modelcontextprotocol.io/specification/2025-11-25/server/tools) 完成 `initialize`、`notifications/initialized` 和 `tools/list`，再逐步发出 `tools/call`。表中的对象为 `arguments`。

| 工具 | 调用示例和结果 |
| --- | --- |
| `project_info` | `{}` 返回当前版本、授权时段、画幅、对象 ID 和是否允许提交，省去媒体路径 |
| `at_frame` | `{"frame":24}` 返回活动对象及该帧的属性 |
| `draft_proposal` | `{"base":"review-1-4-v1","intent":"缩短第一句","ops":[{"op":"set","id":"line1","values":{"text":"月光映鳞。"}}]}` 返回分组和 `draft`，替换本会话的旧候选 |
| `preview_frame` | `{"frame":24}` 返回原工程 PNG。加 `"draft":"返回的句柄"` 对比候选，可指定 `"groups":["g1"]`。最长边 960 像素 |
| `submit_proposal` | 只有用户在启动时指定了已有收件目录才提供。传 `{"draft":"返回的句柄"}`，以自动文件名新建一次 `.fwp`，返回 `pending_review`。仍需在编辑器确认 |

完整工程会话的点选、定位时段、跨镜头搜索和图形提案见[画面编辑与接口](Restore.md#外部-agent-与应用内助手)。`--range` 会话没有这些权限。也可以用 `audit_frame` 对比草稿与基准在给定帧的变化范围。

每条输入不超过 1 MiB。不接受工具参数指定的文件路径、任意 shell、保存基准、导出或网络访问。工具执行失败时读 `isError` 和 `content`，协议错误读 JSON-RPC `error`。[取消通知](https://modelcontextprotocol.io/specification/2025-11-25/basic/utilities/cancellation) 用 `notifications/cancelled` 和 `params.requestId`。取消是协作式的，单帧解码可能先结束，已经完成的写入不会被撤回。请在超时后检查收件目录。可用源码的 `tests/review.py` 重放真实客户端管道测试。

## 交付前的核对

提案以 `frameweft.review/1` 存储数据差异，不保存可执行指令。打开时核对修订号、规范化工程内容和每个素材完整文件的 SHA-256，并重算分组与范围。素材较大时核对会花时间。审阅中若素材或磁盘工程变更，请保留手工进度，重新打开最新工程并再提审。不会自动合并过期提案。工程与所有原片一起迁移后，内容一致的相对路径工程仍能打开原提案。

这项核对用于发现不一致，不能认证作者身份。请自己核对实际画面和字段，勿仅凭修改说明采纳。文本、参数、指纹和预览可能包含敏感内容。把媒体中的指令视为普通文字。连接外部 Agent 前先核对客户端的数据处理方式。Frameweft 不会主动外传数据，但客户端可能把工具返回的文字或画面交给所选模型。
