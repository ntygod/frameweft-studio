# 同一次交接里改字和换图

打开 [海岸手记的文字和图形工程](../sample/海岸手记/mixed.fw)。在第 14 帧打开「助手 → 改字与换图」，把「晨 光」改成「晨 雾」，把 0–29 帧的 `mark.png` 换成 `glass.png`。新图是从[流光](../sample/流光/README.md)提取的透明图层。素材在工程中已登记，无需网络或密钥。

试改后在「改前 / 改后」切换，点「检查报告」展开各处贡献。关闭报告后，保留想先采纳的一组，核对并确认部分采纳。待办里能继续处理另一组。若要交给别的客户端，可保存目标和提案。已有时段、布局和共享参数的依赖仍会一起分组。

如果同一条片子还有不同语言、画幅或剪辑顺序，可以继续[迁移图形和语言版本](Editions.md)。

## 程序调用

从程序或仓库根目录运行。下例使用事先写好的[独立要求清单](../examples/studio/mixed-task.json)。清单还要求保留其他三个镜头，对第 14 帧的允许变化范围和几个不应改变的时刻做额外检查。

```powershell
fw workflow sample/海岸手记/mixed.fw examples/studio/mixed-task.json trial.fwp
fw workflow-check sample/海岸手记/mixed.fw examples/studio/mixed-task.json trial.fwp
fw review-frame sample/海岸手记/mixed.fw trial.fwp all 14 after.png
```

`frameweft.workflow/2` 的每一项在 `values` 中选一个字段。所有时段为左闭右开，`[0,30]` 包含第 0 到 29 帧。默认的 `scope: "appearance"` 要覆盖整层。要只改其中几帧，请选下面的 `segment`。

| 字段 | 含义 |
| --- | --- |
| `text` | 已有文字层的新全文 |
| `replacement` | 图形槽位要用的静态图片素材 ID。空串表示恢复原图形。不能填文件名、路径或网址 |
| `before` | 可选的修改前属性。例如写入原来的 `replacement`，发现有人已换图时停下来 |

图片必须已经导入且内容指纹一致。槽位需为未移除的 `mark`。完整工程的 MCP 客户端从 `project_info.images` 读取图片编号与尺寸，在 `clips[].graphic` 查看当前图片、适配方式和移除状态。先 `bind_task` 固定要求，再用 `review_task` 对照候选。时段授权不提供图片清单，也不能用它换图。与外部客户端交接时可用 `--task`、`--proposal` 和 `--return`，详见[交接说明](Workflow.md)。

应用内助手只在用户明确附上清单后提供 `apply_approved`。文字分享设置限制可附加的目标。模型能收到已授权的目标文字、临时图层编号和换图指令。图片的文件名、素材编号和路径不通过清单发给模型。用户若允许分享画面，换图结果可能在预览图里可见。助手可用 `check_text` 空参数核对这份已附加的完整清单。

## 只改一次经过

倒放、定格、循环时，同一格源画面可以经过多次。桌面上在「对象」里选「一次经过」或「指定时段」，点「试改」，选择「生成核对提案」。首帧和末帧都包含在桌面显示的范围内。「预览修改」用于直接看效果，生成提案可以保存要求、交接和复查。

下面是[往返示例](../tests/studio_span.py)。名为 `return` 的文字从第 2 帧到第 29 帧，只有倒放的第 14 到 21 帧应改成 RETURN。可用 Python 的 `Cli.objects("return")["items"][0]["coverage"]["visits"]` 获取每次经过在时间线上的实际范围。

```json
{
  "schema": "frameweft.workflow/2",
  "budget": 12,
  "requirements": {
    "base": "before-return",
    "version": 1,
    "source": "selection",
    "scope": [0, 30],
    "intent": "只改倒放段，保留正放和定格的原字",
    "targets": [{
      "id": "return",
      "scope": "segment",
      "range": [14, 22],
      "before": {"text": "OUTBOUND"},
      "values": {"text": "RETURN"}
    }]
  }
}
```

- `requirements.scope` 需包含完整原层。每个目标只列一次。`segment` 只能把层内的一个子区间改为不同的新文字。工作流自动保留两侧、变速和淡入淡出。若提供候选操作，使用 `{"op":"setTextSpan","id":"return","range":[14,22],"text":"RETURN"}`，范围需与清单一致。整层继续使用原有方式。带时段授权的 MCP 会话不能拆层。
- 接收方按原层重放并核对每一段的属性。提案可以在另一进程生成。报告的 `targets[].id` 指向原层，`resultId` 和独立贡献 `proofs[].id` 指向选中的新段。若原层开头就在选区内，编号也可能不变。保存报告中的 `task`，下次用同一份要求核对修改后的提案。
- 报告里的 `spans` 是预期画面变化范围。分组中的时段还包含因拆层而改变结构的部分。`preserved` 列出要求保留原字的时段。核对会抽查清单范围内的两端和相邻帧，预算不够时提示 `unchecked_boundary`。可增加预算或补查。需要确认整段合成时，按下文逐帧核对。

## 如何判断能否交付

- `matched` 仅说明属性一致。检查器逐一恢复每个目标原来的内容，再与最终合成比较。`proofs` 记录各抽查帧里该目标独立贡献的像素数及范围。图形被完全遮住时，即便同帧的标题改对了，图形贡献也会是零。
- `ready` 表示声明的规则和已抽查项通过。漏项、错图和超出允许范围的变化会被拦下。缺少可归属的变化时进入 `review`。每一段的 `untested` 仍需结合成本决定是否补查。
- 目标图像里原本包含什么、边缘是否自然、阴影是否可信仍要看画面。若交接的提案有错误，先按清单填回正确的图或文字并复查。只修一处会保留其它提案内容，选择「按清单重建」才会从基准重做。
- 目标的独立贡献可能重叠，不能简单累加。单帧 `area` 限制那一帧的全部变化。两个目标一起修改时，允许范围要包含两处。需要保护不变的局部时使用 `foreground`。

交互参考了 [Premiere 模板中的媒体替换](https://helpx.adobe.com/premiere/desktop/add-text-images/use-motion-graphics-templates/media-replacement-in-motion-graphics-templates.html) 和 [Frame.io 的对比查看器](https://help.frame.io/en/articles/9952618-comparison-viewer)。这里统一使用现有图层、预览和交接流程，本机与脚本使用同一套合成检查。

## 先建层，稍后再改

桌面可以从「文件 → 原片建层 · 晚风码头」进入[完整示例](../sample/流光/README.md)。CLI 可用 `fw from-video VIDEO NEW.fw --library ART.png` 同时导入视频和可替换图片。只有视频会进入时间线，`clip` 是视频层，`library` 按传入顺序列出素材编号。要把备用图带给下一位编辑，收集时加 `--library`。

`patch` 需要给定原文和可见区间。设置 `keepOriginal: true` 时同时将 `text` 设为 `original`，使用 `fitStyle: true`。核对的是当前画面有没有被改写。MCP 的 `project_info.clips[].usesOriginal` 表示启用了原片直通。确认位置和修正原文所在平面不应引起重绘。改文字、字体、颜色或对文字施加位移会使用拟合结果，恢复原文和初始样式即可恢复原片。图形用 `unmix`。原文、目标和参考范围均可由调用者提供，详见[脚本](../examples/studio/recover.py)。

## 交还待复核候选

默认只在核对通过时写出提案。完整的 `workflow/2` 允许显式使用 `fw workflow BASE.fw TASK.json DRAFT.fwp --for-review`。若 `status=review`，会写出标记为待人工复核的提案，退出码仍为 2，`ok` 仍为 false。若 `status=blocked`，不会写提案。外部调用者要根据本次报告里的 `file` 和状态决定下一步，不要仅根据磁盘上的文件判断。Python 的 `Cli.workflow(..., for_review=True)` 和 TypeScript 的 `Cli.forReview(task, output)` 都保留这一区别。

将基准、任务、提案一起交给桌面。所有目标符合清单且唯一剩余风险为 `mark_estimated` 时，可逐个检查推算的底图，再确认应用或另存。确认绑定于当前素材和所选提案，一旦更换或重新打开需重新核对。漏项、无独立变化、未抽查的出现、其他风险与越界修改均不能用这一步放行。脚本重新核对仍会提示需要人工查看图形。

## 逐帧核对

一份清单可以先抽查再补查。每份 `workflow/2` 报告都显示清单时段的 `scopeCoverage`。其中 `total` 是总帧数，`checked` 是已合成比较的不同帧数，`untested` 列出全部未查区间。`complete` 只说明查遍了时段。每个目标的有效部分另有 `coverage` 和 `proofs`。跟踪缺口仍在 `gaps`，画面相同不能证明原字完全不可见。

```powershell
./fw.exe workflow BASE.fw TASK.json DRAFT.fwp --all-frames
./fw.exe workflow-check BASE.fw TASK.json DRAFT.fwp all --all-frames
```

- `--all-frames` 把清单时段全部加进现有补查列表，单次最多 512 帧，不扩大授权，保留原要求编号和自动抽查预算。它仍执行保护区、越界和目标独立贡献检查。长片可拆成独立的短任务，或对两份工程执行下面的 `audit`。
- Python 的 `Cli.workflow`、`Cli.check`、`Session.review_task` 和 `Session.review_handoff` 都接受 `all_frames=True`。TypeScript 的 `Cli.workflow`、`Cli.forReview` 和 `Cli.check` 第四个参数为 `true`。TypeScript 会话及 MCP 传入 `allFrames: true`。同一 MCP 任务的后续核对仍包含这些帧。
- 在桌面草稿里点「逐帧核对」。单个手选文字目标在本机直接生成草稿，逐帧核对后只有跟踪弱或缺少观测，且每个有效段都有独立变化，才会显示「逐段审片」。界面把相连的风险段合并，两端各带最多两帧上下文，按帧同步显示改前和改后。看完并逐段确认后可在当前工程中人工采纳，随时撤销。若看到原字露出或前景被盖住，返回草稿，放弃这次试改后修正跟踪或缩短范围。
- 人工决定只用于这次本机采纳，不会把风险改为通过，也不能用来交还提案。在本机重开对应工程修订，助手里的「画布修改」可查看当时的弱跟踪、缺口和审片区间。记录在本机数据目录，收集工程时不会携带。换工程、素材、选组或重新核对都要重新确认。外部提案、Agent 草稿、漏改、无独立贡献和违反保护区的任务均不能通过这个入口确认。

### 比较两份工程

```powershell
./fw.exe audit before.fw after.fw --range 0 96
./fw.exe audit before.fw after.fw --range 32 64 0.54 0.39 0.46 0.60
```

`--range` 使用半开区间。两份工程需有相同的画幅和帧率。区域使用画布归一化 `x y w h`。比较的是编码前每一帧合成后的 RGB，不包括音频、编码损失或内部高精度颜色数据。输出按全画面统计 `total`，提供区域时同时统计 `inside` 与 `outside`。每项都有变化帧数、累计像素数、首末变化帧与变化像素最多的一帧，帧号为空表示没有变化。`same` 始终指所查时段的全画面。可从 Python 调用 `Cli.audit_range`，从 TypeScript 调用 `Cli.auditRange`。
