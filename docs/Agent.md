# Frameweft Agent 协议 · schema 1

需要让人接手脚本草稿时，请先读 [任务交接](Workflow.md)。清单版本、提案和工程修订分别检查。无密钥示例仅在本机处理，受限客户端继续按启动时授权工作。

从[客户端示例](Workflow.md#在脚本桌面和-agent-间交接)开始。用 `bind_task` 固定要求，用 `review_task` 试改、纠正并复查。目标、提案与帧检查都绑定当前工程修订。完整会话可用 `object_index` 读取已确认的对象和出现时段，`version_review` 核对多语言版本。受限会话只允许逐处定位与授权内修改。

[点选、定位文字时段、跨镜头图形与结构化检查](Restore.md)可用于从原片建层。完整工程 MCP 会话可使用 `pick_object`、`text_span`、`find_appearances`、`draft_appearances` 和 `quality_report`。未建文字索引时可在 `draft_proposal` 中使用 `patch`，提供原文、目标文字、选框、起止帧与参考帧。

初次使用可从[海岸手记](../sample/海岸手记/README.md)重放图形和标题修改。便携包和源码包均包含此示例。下文「潮汐图志」「逐浪」等开发用例位于仓库和源码包的 `sample` 目录。在程序目录执行对应命令时，先将所需样片与同目录的工程和素材一起复制到 `sample` 下。

`fw edit` 建立平面，`fw planar` 离线求解，`fw motion` 查看逐帧四角，`fw repair --occlusion` 查看前景保护区域。

`fw.exe` 是 Rust 命令行前端，与桌面版共享工程校验、编辑命令、解码、合成和编码。命令结果是 UTF-8 JSON，进度走标准错误。退出码 0 表示完成，1 表示请求失败，2 表示批处理内至少一项报错。成功输出会保留。可用 `fw.exe help` 查看参数顺序。路径参数均为本机路径。

## 在本机找出候选并核对建议

在完整工程上运行 `fw candidates 工程.fw 请求.json`。它查已有文字层、原文和保存的索引。没有识读过的片段保留为未知。这个本机命令不增加受限 MCP 会话可见的内容。

```powershell
$find = @{query='晚风码头'; ordinal=2; budget=4; skip=@(,@(64,96))}
$find | ConvertTo-Json -Depth 5 | & $fw candidates .\sample\流光\pier.fw -
```

- `ordinal` 从 1 数起。已排除的图层、与锚点标为不同对象的图层、整次跳过的时段不计入。多个候选同时出现时共享序号，仍需选择。反复经过同一图层时检查每项 `events`，直接整层替换会影响其他经过。
- 用 `frame` 限定当前帧，用 `anchor` 提供对象锚点、`exclude` 指定要排除的层 ID。开启 `graphics` 才按已有图形的名称查找。保护项和已改过的稿件会单独提示。
- `context.samples` 是当前页建议查看的帧号。预算默认 6，最多 48，去重计数。`probes` 在预算内优先保留指定帧。`unplanned` 是预算没容纳的建议帧数。`observed` 是原片索引读数，`unindexed`、`outdated`、`pending` 分别记录缺索引、已过期和待处理的情况。不能由零个结果推断全片没有目标。

要比较本地检索与外部建议，先用 `"evidence":true` 只看编号。明确需要查看画面时，在同一请求后加 `--sheet 检查.jpg`，把 1–12 帧的整幅画面排成一张本机拼图。它可能含有不属于目标的内容。命令不联网。任何外发都要另行确认服务、内容和范围。

可以用 `--reply 回应.json` 离线回放一次已有的判断。回应中的 `key` 来自 `evidence.packet.key`，`target` 是同批临时编号。下例仅说明格式。

```json
{
  "key": "替换为本次查找返回的值",
  "status": "ok",
  "decisions": [{"target": 1, "verdict": "unsure", "reason": "需核对是不是回顾镜头"}],
  "requestFrames": []
}
```

建议只接受 `include`、`exclude`、`unsure`。`evidence.bindings` 留在本机，把临时编号还原到候选和经过。未知和未回答的目标记入 `pending`。追加帧要重新列入 `probes`，回应不会自动取图。故障录制可用 `offline`、`timeout`、`budget`、`declined`，此时不附决定或追加帧。可选的 `usage` 记录 `elapsedMs`、`inputTokens`、`outputTokens` 和带币种的 `charge` 字符串。这些值由录制方提供，缺失时费用未知。

检索和回放都不写工程。核对后，由操作者单独确定目标、排除项、允许时段和保护区，经现有提案流程试改。换工程修订、查询条件或抽样清单后重新取号。画面文字、索引、模型理由一律当作内容，不能据此扩大读写权限。

### 用一次手选找回原片上的小字

在原片上画一组四角，可以不建层、不做全片识读，先查同一视频片段的其他镜头。坐标相对于未变换的片源，顺序为左上、右上、右下、左下。正面拍摄也可用 `rect: [x,y,w,h]`。时间都用从零开始的时间线帧号，右端不含。

下面用[机车样例](../sample/机车号)在第 45 帧指定车号，查后面 24 帧。把参数传给 Python 客户端的 `candidates` 或 TypeScript 同名方法也可以。

```python
import json
import subprocess
from pathlib import Path
from frameweft import Cli

fw = Path("fw.exe").resolve()
project = Path("查找.fw")
subprocess.check_output([fw, "from-video", "sample/机车号/train.mp4", project])
video = json.loads(project.read_bytes())["clips"][0]["id"]
example = dict(clip=video, t=45, search=[46, 70], read=True, extraReads=2,
               quad=[[453/960,257/540],[515/960,259/540],
                     [512/960,286/540],[450/960,283/540]])
result = Cli(project, fw).candidates("31042", example=example, evidence=True)
print(result["context"]["checks"], result["context"]["unsampled"])
for item in result["items"]:
    for event in item["events"]:
        print(event["frame"], event["status"], event["reading"])
```

- 引擎在指定片段上找镜头，每段用参考帧或可用区间的中间帧比对。先试局部配准，找不到时再搜索位移、不同大小和宽高变化。仅在拉正后的纹理也相似时报告位置。画面里同款标识可能有多处，目前每段只返回一个位置。每个命中都要核对身份、遮挡和持续时间。
- `example.limit` 限制检查多少个取样段，默认 24，最多 96。镜头分析仍需读取搜索范围的缩略画面。`unsearched` 是因段数限制未搜索的部分，`unsampled` 是所有未实际检查的帧段，另列 `skipped`。零命中只能说明本次抽样没有找回。
- `ordinal` 按未跳过的相似画面顺序数，可能包含同一次长镜头的不同角度。`split` 标记长镜头分段。这里的 `query` 用于核对读数，不能代替视觉查找，也不会拿来修正模型读出的字符串。选第二次会保留首处的排除记录，首处不进入读字和拼图。
- 默认只比画面。`read=true` 按需运行可用的本机识别器。开发环境装有 PP-OCRv6 扩展时只加载 CPU 识读模型，跳过整帧文字检测。普通包使用 Windows 识别，结果受已装语言影响。缺识别器时仍可核对位置。`confidence` 为模型自身读数，Windows 没有对应数值。
- 读数较弱或与要求不同，才使用显式给出的 `extraReads`。默认 0，整个查找最多 24 次额外尝试，每个位置最多补两帧。只在同一未跳过的连续时段内补看，停帧的同一片源帧只算一次。记录见 `context.reader.extra`、`reading.samples`。有分歧保留每次读数，`conflict=true`，仍须人工复核。已有子层相交时也保留复核提示。
- 返回的是只读观测，`id` 指向源视频。不能把它当文字层提交替换。按需查看 `events[].quad`、`observed` 和已有关联层 `layers`，核对范围后另行建层。此入口只在本机完整工程可用。

### 只取指定区域的连续画面

对 `example` 的查找，`--sheet` 只列定位后的正视图。为了看清前后动作，可用同一份请求再加 `motion`。填入上次 `evidence.packet.key` 和本次选中的临时目标编号，单独为每段指定原片矩形。先预览范围，再使用 `--sequence 新文件.mp4`。短片在本机生成，任何外发都需要另外授权。

```python
packet = result["evidence"]["packet"]
if packet["targets"]:
    motion = dict(key=packet["key"], windows=[
        dict(target=packet["targets"][0]["target"], range=[54, 63], rect=[.28,.36,.32,.30])])
    preview = Cli(project, fw).candidates("31042", example=example, motion=motion,
                                         sequence="机车局部.mp4")
    print(preview["evidence"]["packet"]["sequence"])
```

总计最多 8 秒、240 帧。每段都要落在该目标允许的一段连续范围内。裁切框按原分辨率向内取整，裁完再缩放到最长边 640 像素以内。统一时间线帧率，按给出的次序拼接，空余区域填黑，全程无声。固定框内可能含有别的对象。用 `segments` 对照短片和时间线，用 `sequence.checked` 查看实际成片读回结果。静帧与短片的回应编号不同。回放时保留 `motion`，省去 `--sequence`，不会再次生成文件。

### 本机查找的复查记录

[实拍字位脚本](../tests/field_prints.py)加 `--search` 后从原视频和手工标注开始，对参考帧前、后两段分别运行。给出 `--extra-reads 2` 可复查补看。对八段录像各取两帧，其中包括机车、停车牌、商店招牌和车身编号。最初的局部查找配合同一识读模型有 5 / 16 处首选文字完全正确，多尺度查找后为 15 / 16。把新位置交给这台机器的中文 Windows 识别器，第一候选有 9 / 16 处读对。拖拉机第 131 帧读到 876，第 125、137 帧读到 816，结果保留冲突。计分不把补看计入单帧命中。这些片段参与了开发，不能由此估算未知素材上的准确率。

[实拍重剪复查](../tests/example_search.py)用重复的船牌、空结果、受限抽样、不同局部的 48 帧连续画面和手写的故障回应检查边界。运行 `python tests/example_search.py 路径/fw.exe 实拍重剪 新目录`。这次没有对外发片、调用原生视频模型或测量实际服务费用。

## 修改提案与 MCP

请先阅读 [审阅、CLI 示例及本地 MCP](Review.md)。`fw propose` 对已保存工程生成数据提案，`fw diff` 把前后两份工程转为提案，`fw review` 列出差异，`fw review-frame` 生成同帧预览，`fw adopt` 只把选中组写入新工程。可选的 `fw mcp` 通过 stdio 访问启动时指定的工程。它只提供查询、预览、候选和可选提审。下文的完整版 CLI 在本机运行，需要用户直接授权文件和操作。

## 画面文字跟踪与修复

以下路径相对于便携目录。请用新的输出名。把示例中的标题换成自己的文字即可完成保留轨迹的单次修改或多版本导出。

```powershell
$fw = Join-Path $PWD 'fw.exe'
$demo = 'sample\潮汐图志\潮汐图志.fw'
& $fw motion $demo title
& $fw audit $demo title
& $fw repair $demo title 48 erased.png
& $fw repair $demo title 48 ink.png --mask
@{op='set'; id='title'; t=48; values=@{text='海流日记';color='#ffe6bc'}} | ConvertTo-Json -Depth 8 | & $fw edit $demo - changed.fw
& $fw preview changed.fw 48 new.png
& $fw export changed.fw changed.mp4
& $fw check $demo 'sample\潮汐图志\多语言.csv'
& $fw batch $demo 'sample\潮汐图志\多语言.csv' versions
```

要从压制的原片重新跟踪，先在第 48 帧框住一行字，然后根据单行笔画估计方向。下例直接使用原片中的矩形，追踪时程序只读取视频和选区。素材可换成同一帧率下的其他文件，记得更新尺寸、位置、字色和时段。

```powershell
$fw = Join-Path $PWD 'fw.exe'
$src = & $fw new map.fw 960 540 24 'sample\潮汐图志\海图·原片.mp4' | ConvertFrom-Json
@(
    @{op='patch';id=$src.clips[0].id;t=48;start=11;end=107;rect=@(0.26,0.365,0.447,0.213);text='海流手记';param='title';repair='detail'}
    @{op='fitLine';id='$last';t=48;initialStyle=$true}
    @{op='set';id='$last';values=@{halo=3.5;color='#ffe6bc';inkColor='#faf7e8';tolerance=75}}
    @{op='plate';id='$last';t=3}
) | ConvertTo-Json -Depth 12 | Set-Content -Encoding utf8 steps.json
$id = (& $fw edit map.fw steps.json seed.fw | ConvertFrom-Json).id
& $fw lettering seed.fw $id 48 tracked.fw
& $fw audit tracked.fw $id
@{op='typeKey';id=$id;t=72;tilt=0.7} | ConvertTo-Json | & $fw edit tracked.fw - two.fw
& $fw lettering two.fw $id 60 refined.fw --between
& $fw preview refined.fw 72 check.png
& $fw queue 'sample\潮汐图志\运动改字任务.json' queue-result
```

- 所有命令行时间均为时间线帧号，从 0 开始，区间左闭右开。工程中 `typeTrack[].f` 是未裁切的本地帧号，换算为 `start + f - offset`。每条记录保存原字的 `rect`、`tilt`、`zoom`、`key`、`score` 和 `support`。参考帧的分数固定为 1。匹配分数表示跟踪质量，不等于识别准确率。
- `patch` 或未跟踪时的 `region` 接受 `tilt`，单位为顺时针度。矩形取旋转前的左上角与宽高，按父素材适配画布后的尺寸归一化，绕中心旋转。新字的偏移使用字行坐标，缩放乘以跟踪倍率，旋转叠加在原字角度上。只改新字时用 `set`，支持文字、字体、字色、样式、关键帧及参数。避免直接改轨迹数组。
- `fitLine` 使用原字色估算单行范围与倾角。默认保留排版。仅在未跟踪且传入 `initialStyle=true` 时初始化字号和宽度。复杂背景可手工传 `rect` 与 `tilt`。旧版 `track` 只做平移。
- 第一次 `lettering` 从指定帧或旧手工点开始。已跟踪的图层沿用已有参考。用 `typeKey` 在单帧补充或校正参考，可带 `rect`、`tilt` 和 `zoom`。调整已跟踪的 `region` 同样只更新该帧。局部重算时将播放头放在两个参考之间，并传 `--between`。不插补缺失区间。移除参考用 `dropTypeKey`，最后一个参考需用 `untrack` 连同轨迹一起清除。清除后固定范围将作用于全层。
- `motion` 输出含时间线帧号的 `frames`、人工参考 `anchors`、缺失 `lost` 和复核 `review`。建议优先查看区间首尾及缺口处的原图。跟踪最长边 1280 像素，单次至多 18000 帧，每层最多 50000 条观测。明显透视变化、低对比度、颜色接近背景的字需手工参考。
- `repair=detail` 用 `inkColor` 和 RGB 距离 `tolerance` 找原字，`halo` 是以适配后原片像素为单位的扩边，范围 0–16。局部像素不足或原字色覆盖过大时跳过。选区连外圈最多 450 万像素，过大请分行或缩小。若可借用原片的干净背景，`plate` 的 t 必须在父视频内，且位于改字窗口之外或跟踪缺口。保存为源帧 `cleanFrame`，用 `clear=true` 移除。
- `repair` 在父素材的适配尺寸输出擦除后或红色笔画图，不叠加新字和其他图层。JSON 给出裁切范围、当前姿态、修复像素、适配字号、背景位移与拒绝原因。最终画面用 `preview`。背景对齐仅检查小范围平移，估计光照差并拒绝匹配不足的帧。
- `audit` 逐帧报告 `plate`（对齐成功）、`detail`（局部重建）、`skip`（无有效笔画）和 `gap`（跟踪缺失）。检查结果限当前改字层，不能判断读起来是否正确。队列的 `patches[]` 支持 `track:"lettering"`、`fitLine:true` 和 `plate:3`。旧清单的 `track:true` 保持平移行为。

## 一次可复核的改动

以下示例在解压后的便携目录运行，使用 PowerShell 7。输出名称首次运行时应为空闲。所有编辑都写入新的文件，便于回退。可将 JSON 传给标准输入，命令第三个参数改为 `-`。

```powershell
$fw = Join-Path $PWD 'fw.exe'
& $fw engines
& $fw new source.fw 1280 720 24 'sample\岬角·原片.mp4'
$p = & $fw inspect source.fw | ConvertFrom-Json
$clip = $p.clips[0].id
& $fw scan source.fw $clip 24
$ops = @{
    base = $p.revision
    ops = @(
        @{op='patch';id=$clip;t=24;start=0;end=120;rect=@(0.0703125,0.16944,0.32656,0.175);original='夏日来信';text='海上清晨';param='title'}
        @{op='set';id='$last';t=24;values=@{size=94;color='#ffe49a';repair='surface'}}
    )
}
$ops | ConvertTo-Json -Depth 12 | Set-Content change.json -Encoding utf8
& $fw edit source.fw change.json review.fw
& $fw preview review.fw 24 before.png original
& $fw preview review.fw 24 after.png
& $fw check review.fw
& $fw export review.fw final.mp4 18
```

`base` 是输入工程修订号。输入已变化时事务失败。操作逐项作用于工作副本，全部通过才保存。单条命令、命令数组和带 `base` 的对象均可用。`$last` 表示上一条命令返回的 ID。`--overwrite` 允许明确替换已有单项目标，仍禁止覆盖项目媒体。批处理不会通过这个开关覆盖已有视频。让 Agent 写出候选工程，先打开基准工程，再用“审阅 → 比较工程版本”检查候选。桌面撤销不跨进程，保留输入工程即可回滚。

## 时间和空间

`start` 与 `t` 为从 0 开始的时间线帧号，`len` 为帧数，区间左闭右开。片段的本地帧为 `offset + t - start`，关键帧和运动点保存在此坐标中。工程使用固定整数 fps。高编号轨道在上。普通对象中心 `x,y` 以画布像素表示。改字层的 `x,y` 为相对于原片修复框中心的偏移。修复与抠像中的 `rect` 为原片可见图像归一化坐标 `[左,上,宽,高]`，不包括留黑。`scan` 给出同坐标系的候选。所有修复都绑定某一次片段使用，不改变素材文件。

| 编辑操作 | 主要字段 |
|---|---|
| `import` | `path` 与 `append`，默认追加，false 仅入库 |
| `place` | `asset,t,track` |
| `move` / `trim` / `split` | `id,start,track` / `id,start,end` / `id,t` |
| `delete` / `copy` / `forget` | 删除或复制片段，或移除未使用的素材 ID |
| `track` | 新建空轨道。运动跟踪另用下文的 CLI 子命令 |
| `text` / `caption` | `t,len,text,track` |
| `patch` / `cutout` | `id,rect,t,start,end`，改字支持 `original,text,param,repair`，抠像支持 `mask` |
| `set` | `id,t,values`，可选 `key=true`。可改 x、y、angle、scale、opacity、volume、hidden、muted、fadeIn、fadeOut、text、font、color、inkColor、size、width、bold、outline、shadow、backdrop、align、param |
| `key` / `unkey` | `id,t`，切换当前帧关键点或以当前值清空动画 |
| `region` | `id,t,rect,pin`，pin 为 true 时保留为手工锚点 |
| `unpin` / `untrack` | `id,t`，取消当前校正标记，或以当前区域清除轨迹及手工点 |
| `name` / `reframe` | `name` 或 `w,h,cover`，画幅改变时同步更新变换和关键帧 |
| `captions` / `csv` / `relink` | `path`，重新定位还需 `id` 为素材 ID |
| `variants` / `apply` | `rows` 字符串映射数组，或从 0 开始的行号 `row` |

`scale,opacity,volume,contrast,saturation` 用倍率，1 表示 100%。旋转以度为单位。颜色用 `#RRGGBB`。`repair` 支持 surface、flat、horizontal、vertical、ink、blur。ink 使用独立的原字色 `inkColor` 和容差 `tolerance`。`mask` 可取 rect、ellipse、chroma。用 `fw track 输入.fw 改字层ID 参考帧 输出.fw` 做双向平移跟踪，检查返回的丢失区间。运动点在 `motion`，校正点在 `pins`，有效本地区间在 `coverage`，空数组表示未做跟踪限制。

## 字幕与版本

```powershell
.\fw.exe template 'sample\向海而行.fw' table.csv
.\fw.exe check 'sample\向海而行.fw' table.csv
.\fw.exe batch 'sample\向海而行.fw' table.csv localized
.\fw.exe translate 'sample\向海而行.fw' English draft.fw
.\fw.exe subtitles draft.fw draft.srt
```

`translate` 在本机生成一行草译，并将它应用到输出工程。相同文字参数共用一个值。批量版本 CSV 的首行为列名，保留 `name` 作为版本名。配音列使用工程内音频的名称或素材 ID。缺少列时沿用原值并报告，空白文字格将清除文字。`fw batch 输入.fw - 目录` 使用工程内的版本表。

对有对白的工程运行 `fw transcribe input.fw zh captions.fw`。语言可以为 auto、zh、en、ja 等。默认保留现有字幕，`--replace` 可替换，`--english` 使用 Base 模型把语音译为英文，`--turbo` 需要兼容的本机大模型，不能和译英组合。用 `fw engines` 查询声音列表，再运行 `fw voice input.fw line.txt 0 24 new.wav out.fw`，以第一个本机声音在第 24 帧插入新配音。脚本为 UTF-8 文本。

## 多条输入队列

```powershell
.\fw.exe queue sample\jobs.json deliveries
```

每一行任务的 `input` 可为视频或已有工程。清单内的媒体、字幕与配音路径相对于 JSON。任务名唯一，用文字、数字、空格、下划线或连字符。每项先在临时目录输出，成功才公布子目录和 `edit.fw`、`video.mp4`。字幕另写 `captions.srt`。输入缺失、识别歧义、导出失败互不阻塞，目录下的 `queue-*.json` 记录逐项结果。修正清单后对同一目录重跑，已有视频跳过。输入文件需要变更时换任务名称。成片保留，工程原媒体依旧是引用。

```json
{
  "schema": 1,
  "jobs": [
    {
      "name": "01 主标题",
      "input": "岬角·原片.mp4",
      "fps": 24,
      "patches": [
        {"t": 36, "find": "夏日来信", "text": "Seaward", "param": "title",
         "track": true, "style": {"color": "#fff1cd", "size": 94}}
      ]
    },
    {
      "name": "02 字幕",
      "input": "海边车站.mp4",
      "subtitles": "station.srt",
      "values": {"sub_001": "Next stop, the sea."}
    }
  ]
}
```

用 `rect` 代替 `find` 可跳过 OCR。自动匹配只接受唯一一条相同文字，允许忽略空格。多个重叠片段可指定每个补丁的父片段 `id`。可选 `speech` 为语音语言，`english` 为语音译英开关，`voice` 为配音文件，`muteOriginal` 控制原音，`translate` 为内置翻译的目标语言，`values` 放人工覆写。默认按改字、语音转写、导入字幕、加入配音、机器翻译、人工覆写的顺序处理。

## 主体蒙版与时间分析

在便携目录用 PowerShell 7 运行。输入的 points 是最多 6 个三元组组成的 JSON 数组。坐标为归一化原图 x、y，第三个数为 1 表示前景，0 为背景。矩形提示用左上角 2、右下角 3 两点。单个前景点会参考边缘、前背景区分度和子区域嵌套关系排序，保留原始 score 与综合 rank。其他提示按原始模型分数排序。分数只用于相对比较，需检查导出的实际轮廓。

```powershell
$p = .\fw.exe inspect 'sample\向海而行.fw' | ConvertFrom-Json
$id = $p.clips[0].id
'[[0.816,0.26,1],[0.815,0.44,1]]' | Set-Content points.json -Encoding utf8
.\fw.exe masks 'sample\向海而行.fw' $id 0 points.json > choices.json
$cut = .\fw.exe segment 'sample\向海而行.fw' $id 0 points.json tower.fw 0 | ConvertFrom-Json
.\fw.exe layer tower.fw $cut.id 0 tower.png
.\fw.exe track tower.fw $cut.id 0 tower-motion.fw
```

`masks` 给出最多三个候选的 score、area、rect 和 matte。也可以将选好的 rect、matte 通过一条 `cutout` 编辑传回，mask 取 `subject`。固定轮廓可以用 `set` 的 matte 字段，已用 follow 计算运动的层请用下文的 anchor。matte 中 w、h 是采样宽高，runs 是逐行按顺序、不重叠的 [y, left, right) 二值前景。蒙版写入工程，透明 PNG 是原始裁切后的着色对象。固定轮廓平移、手工定位和取消平移的命令与改字层相同。

```powershell
$src = 'sample\分层与模板\提取前.fw'
$p = .\fw.exe inspect $src | ConvertFrom-Json
$r = .\fw.exe discover $src $p.clips[0].id 0 105 8 | ConvertFrom-Json
$r.ops | Select-Object original,start,end,shot,observations,needsReview,existing
$r.ops = @($r.ops | Where-Object { -not $_.needsReview -and -not $_.existing })
$r.ops[0].text = '海岸日记'
$r | ConvertTo-Json -Depth 15 | Set-Content selection.json -Encoding utf8
.\fw.exe edit $src selection.json titles.fw
.\fw.exe template titles.fw titles.csv
.\fw.exe preview titles.fw 20 review.png
```

`discover` 的最后三个数为开始帧、排他结束帧和 OCR 采样间隔。每帧估计显著切镜，合并相邻的同文和相近位置，对首尾做局部亮度相关性检查。输出 base、ops、samples、cuts、step，可在校对后直接提交给 edit。待复核是启发式标记，来源包括观测不足、文字小、位移、单字等，不是模型概率。切镜、相似背景、闪烁和模糊都可能影响分组。自行调用 edit 会执行 ops 中的所有条目，务必先筛选。
### 保留前段，只从刚纠正的位置向后传播

先在第 63 帧放好主体参考，再执行 `fw follow 已有参考.fw 主体ID 63 新稿.fw --adaptive --range 63 88`。对应编辑请求的 `change` 为 `{"task":"subject","range":[63,88]}`，由 `solve` 执行。遇到其他参考帧会缩短传播范围。时间映射或共享底图要改动范围外画面时，先分开对应的经过或调整范围。

`--nearby` 和显式区间只替换新解算命中的蒙版。没有追到的帧沿用上稿，原本为空的仍为空。看 `visits` 和 `unresolved` 区分时间线上命中和没能解决的部分。`sourceRanges` 是对应的层内源帧区间。共享底图另看 `affected`。流苏受控例中，从第 63 帧往回追到第 60 帧时，旧程序丢了第 39–43 帧已有蒙版。修正后五帧与旧稿 RGBA 逐像素一致，指定 [63,88) 时只改变这 25 帧。后段的相似对象误选仍需检查。

## 运动主体与透明序列

在便携版根目录可以直接试跑。路径以 PowerShell 7 为例，新建的结果文件均应选用未被占用的名字。

```powershell
$doc = 'sample\逐浪\逐浪.fw'
$m = .\fw.exe motion $doc fish | ConvertFrom-Json
$m | Select-Object tracked,total,anchors,lost,review
$m.frames | Where-Object t -eq 63
.\fw.exe sequence $doc fish '.\游鱼 透明序列' 24 72
.\fw.exe preview $doc 50 合成帧.png
.\fw.exe export $doc 逐浪.mp4 18

# 从一条原始视频、一个点重新分割，再做双向运动分析
$p = .\fw.exe new 基底.fw 960 540 24 'sample\逐浪\游鱼·原片.mp4' | ConvertFrom-Json
$id = $p.clips[0].id
$cut = .\fw.exe segment 基底.fw $id 24 'sample\逐浪\选点.json' 分层.fw | ConvertFrom-Json
.\fw.exe follow 分层.fw $cut.id 24 运动.fw

# 在第二个位置增加参考帧。先预览候选，再选定索引，默认编号为 0
'[[0.56,0.455,1]]' | Set-Content 补点.json -Encoding utf8
.\fw.exe masks 运动.fw $cut.id 60 补点.json > 新轮廓.json
.\fw.exe anchor 运动.fw $cut.id 60 补点.json 双参考.fw 0
.\fw.exe follow 双参考.fw $cut.id 42 修正.fw --between
.\fw.exe motion 修正.fw $cut.id > 运动报告.json
.\fw.exe check 修正.fw
```

- `follow FILE ID FRAME OUT [--between]` 对视频主体层计算相似变换、稀疏局部形变和可选颜色边界。第一次优先采用创建主体时保存的校正点。已有运动结果时用人工参考帧。单独传入帧号不会悄悄新增参考。默认双向计算当前片段，`--between` 只计算包住 FRAME 的相邻两个参考帧之间。在非首个参考帧上优先选前一段。指定时间用工程绝对帧号，从 0 开始。
- `motion` 中 `anchors` 是参考帧号，`lost` 与 `review` 是左闭右开区间。丢失帧没有姿态且透明。每个 frames 项中 t 是时间线帧，reference 是所用轮廓的源参考在当前时间线上的对应帧。center 为归一化原片坐标，bounds 为取样包围矩形，subject 是画布控制框在原片上的范围，angle 为顺时针度数，scale 为相对于参考的倍率，support 为参与一致拟合的点数。score 是 0 到 1 的匹配质量指标，低于 0.64 建议复核。人工帧为 1，support 为 0。local 表示有局部残差，refined 表示当前采用了附加的修边轮廓。
- `mask-at FILE ID FRAME` 输出实际源画面的 rect 与 matte。可将修正后的结果用 `edit` 的 `{"op":"anchor","id":"fish","t":48,"rect":[...],"matte":{...}}` 提交。也可像上例用 `fw anchor` 从新提示点生成。此操作只改指定帧。在两帧之间重算前，可将新旧工程逐帧比较。用 `dropAnchor` 加 id、t 移除参考标志，原轨迹保留至重算。用 `untrack` 移除运动跟踪并还原基础轮廓。切换传统 `track` 前要清除运动跟踪。
- `set` 中 rawMotion 设 true 暂停颜色修边，false 恢复。画布变换和不透明度等用户属性独立存在。请通过专用命令改动运动数据。工程 rig 内 f 使用片段局部时间，与 `motion` 命令的绝对帧不同。多条独立修改可沿用带 base 的事务提交。follow、anchor 和 sequence 是独立 CLI 调用，不会写回输入媒体。
- `sequence FILE ID NEW_FOLDER [FIRST END]` 写入新目录。默认整段，支持截取半开区间。每帧为工程尺寸的 8 位 straight RGBA PNG（含当前图层的画布变换、调色、淡变，无其他图层或音频），用补足六位的工程帧号命名，另有 sequence.json。空白帧保持时间对齐。目录已经存在时即使使用 --overwrite 也会拒绝。单帧 `layer` 仍输出源取样区域的 PNG。
