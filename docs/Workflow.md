# 桌面和脚本核对同一个任务

[双标题练习](#验证已经建层的文字) · [任务清单](#接口) · [局部授权](#受限客户端) · [对象与取帧](#读对象和批量取帧) · [跨工具交接](#在脚本桌面和-agent-间交接)

Studio、命令行和客户端共用 `frameweft.workflow/2`。用一份清单记录所有要求，候选可以反复改。机器报告列出执行和画面证据，编辑者决定采纳哪些组。

使用便携包时，请先解压，在含 `Frameweft.exe`、`fw.exe`、`sample` 和 `examples` 的解压目录打开 PowerShell 7。下文的 `./fw.exe` 和示例相对路径均从此目录执行。使用源码构建时，在仓库根目录执行，把 `./fw.exe` 换成本地构建出的程序路径。仓库里的测试脚本、工作目录和外部样片需另行准备。

## 验证已经建层的文字

用 [双标题工作清单](../examples/studio/headlines-task.json) 打开 [海岸手记](../sample/海岸手记/headlines.fw)。在「助手 → 打开工作流」读取 JSON，或在「本机改字」直接选中文字并填写新值。未配置服务也能操作。第一和第三张应该改变，第二、第四张及指定相邻帧保持原样。

1. 要复现计划漏项，在 JSON 顶层加入 `"candidate":{"targets":["6639b071b2c1f3"]}`。原始要求清单两项都保留。第三张显示「尚未加入计划」，可直接跳到第 74 帧。按要求补回并重新核对。
2. 查看改前和改后。在「检查报告」里分别展开两处文字的独立贡献，查看已抽查帧、仍未逐帧检查的范围、变化像素和边界。确认新字可读、没有残字、前景仍在文字前面。
3. 取消勾选一组再核对。能恢复全部，也能在剩余问题仅为漏执行且已选部分独立合格时明确采纳这一部分。再次打开助手可继续剩下的要求。Ctrl+Z 一次撤销一次采纳。
4. 「保存目标」用于保留完整要求。「提案」保存可供人审阅的工程差异。两者可以配套交接，媒体和字体需要接收方另行具备。任务可能含原文和用户要求，请只向获准的接收者提供。

桌面按工程内容在本机数据目录的 `tasks` 下保存最近一次要求。部分采纳后记录上一版要求、已采纳的出现位置和新的任务版本。重新打开相同修订或撤销后，继续时会重新核对画面。已变化的工程需要重新定位。仅更改 JSON 的修订号不能证明仍指向原目标。

## 接口

[清单格式](../src/review/workflow.schema.json)接受 UTF-8 JSON。命令行可以从文件或标准输入读取。退出码 0 表示机器核对通过，2 表示需要复核或修改，1 表示输入、媒体或运行错误。生成提案、采纳到工程和提交给另一人分开执行。

```powershell
$base='sample/海岸手记/headlines.fw'
$task='examples/studio/headlines-task.json'
./fw.exe workflow-schema
./fw.exe workflow-schema --range
./fw.exe workflow $base $task
./fw.exe workflow $base $task titles.fwp --repair
./fw.exe workflow-check $base $task titles.fwp all
./fw.exe workflow-check $base $task titles.fwp g1
```

输出文件必须是新路径。`--repair` 仅撤掉候选并以原要求重建操作。它不会推测用户忘记声明的事项。调用者在交给规划器前应独立保管要求，模型从同一候选生成的清单和断言都算作推断。

| 字段 | 含义 |
|---|---|
| `requirements` | 包含版本 `version`、工程修订 `base`、原始要求 `intent`、授权内半开区间 `scope` 和来源 `source`。来源取 `selection`、`list`、`search` 或 `inferred`。仅有模型推断时保持待确认 |
| `targets` | 逐处写明已有文字层 ID、目标值 `values.text`，可加原值条件 `before` 和包含整层的区间 `range`。同一个对象或模板字段要先确认并展开成各次出现，最多 512 处 |
| `preserve`、`exclude`、`uncertain` | 分别记录要保持的层、明确排除的层、待人工判断的要求。目标外写入和意外结构修改会阻断采纳 |
| `search` | `query` 为查找词，`analyzed` 和 `unread` 分别为已分析和未识读区间。剩余范围及未明确取舍的同名文字需复核。这里核对用户给出的检索覆盖和已有文字层，无法证明原片没有未识别文字 |
| `checks` | 最多 48 条显式规则。沿用 `changed`、`same`、`inspect`。归一化画布矩形 `area` 规定整帧的允许变化范围 |
| `foreground` | `{id,range,area}` 指定被遮挡的目标或已保留的图层、时段和保护框。各条要求分别检查区域内部和时段边界，即使时间重叠或只采纳部分目标也保留。目标始终不可见时仍需复核 |
| `candidate` | 可选的计划，`targets` 为计划涉及的 ID，`ops` 为可选的实际 set 操作。空数组表示未执行。原要求里的检查点仍然生效 |
| `budget`、`probes` | 自动抽样预算默认 12，可设为 1–512。显式规则和遮挡边界优先保留。补查帧与已选样本合并去重，实际检查数可超过预算。增大预算可继续检查遗漏的经过 |

`status` 分为 `blocked`、`review`、`ready`。分别表示有确定性问题、证据不足、已达到机器核对条件并可交人判断。`missing_plan` 与 `missed` 分别表示没列入计划、列入但没有执行。目标的 `proofs` 比较完整候选和仅撤回这一处文字改动的合成画面。像素为 0 时没有独立变化，空值表示无法单独判断。查看 `coverage` 中每次经过的 `checked`、`untested` 和整段未抽到的 `unchecked`。同帧多条规则只增加规则数。抽查通过无法证明每帧可读。光晕、混合、残影和字形仍需人工判断。

## 受限客户端

用[Python 示例](../examples/studio/workflow.py)或 [TypeScript 示例](../examples/studio/workflow.ts)试一次漏改和纠正。脚本只向 MCP 授权前 30 帧，定位「晨 光」，先交空操作，再按同一份要求生成「晨 雾」。最后用本机命令行独立复核。以下命令不写提案，若要另存，可在末尾追加一个新的 `.fwp` 路径。

```powershell
python -B -X utf8 examples/studio/workflow.py ./fw.exe
node --experimental-strip-types examples/studio/workflow.ts ./fw.exe
```

MCP 先调用 `bind_task`，只传没有候选的用户任务。一份会话绑定一份要求。用 `review_task` 提供 `taskId` 及 `candidate`，省略候选可按原要求纠正。传 `draft` 和可选 `groups` 可检查已有草稿。同一会话内，已完成的补查会保留，预算只增不减。子集核对后不能直接提审整份草稿，须重新核对完整候选。只有宿主开启发件目录时才有显式 `submit_proposal`，同一草稿只提交一次。

受限会话要求每个目标都在窗口内，可见并允许自动修改。只使用明确出现 ID 和白名单属性。报告不返回原始任务、完整索引、外部目标、未授权帧和相关数量。只获准局部会话的应用请勿调用完整本机 CLI。对话内助手分享文字与分享画面各自授权。附到下次指令的目标只向服务提供临时图层编号和已授权的新文字。对附带独立清单的 `check_text`，只分享文字、局部画面或不完整时段时，属性可以显示 `matched`，整项仍留给用户在本机复核。无需扩大分享。模型自行声明的目标不能证明任务完整。

## 读对象和批量取帧

`fw locate FILE.fw TEXT [--frame N] [--offset N]` 在已建层文字中忽略大小写找子串，每次最多 64 条。`exact` 表示全文是否一致。先核对时段、有效经过与可编辑状态。需要同时改多处时，把已确认的每次出现分别列入 `requirements.targets`，用 `exclude` 记录明确跳过的目标。

对象查询的 ID 是一次出现的片段 ID。示例里的图形共用模板字段，尚未由人确认为同一个对象。

```powershell
$fw = './fw.exe'
$p = 'sample/海岸手记/headlines.fw'
$dir = New-Item -ItemType Directory -Path (Join-Path '.ai-work/frames' ([guid]::NewGuid().ToString('N'))) -Force
$index = & $fw objects $p --frame 14 | ConvertFrom-Json
$mark = ($index.items | Where-Object field -eq 'motif')[0]
& $fw objects $p $mark.appearanceId appearance --frame 14
& $fw objects $p $mark.appearanceId object --frame 74
& $fw objects $p $mark.appearanceId field --frame 74
$req = @{frames=@(74,14,48,14,91);width=720;base=$index.base}
$req | ConvertTo-Json -Compress | & $fw frames $p - (Join-Path $dir.FullName 'frames')
```

- `fw objects FILE.fw [ID appearance|object|field] [--frame N] [--offset N]` 每次最多返回 64 处。根据 `total` 和已取条数翻页。`visits` 保留分开的时间段，帧号从 0 开始，区间不含结束帧。未关联时 `confirmed` 为假，`object` 只返回这一处。完整版 MCP 的 `object_index` 使用同一对象表。
- 指定帧时，`observation.state` 可为 `outside`、`gap`、`hidden`、`present`。`present` 表示本层有观测，仍可能被上层挡住。仅有几何数据时才返回原片坐标。用实际合成帧核对可见性。
- `fw frames FILE.fw REQUEST.json|- NEW_FOLDER` 在新目录中生成 PNG 与 `frames.json`。上述五次请求只需四张图，清单保留原顺序。可选的 `base` 防止读到另一次修改，`original:true` 使用原片对照。默认宽度为工程宽度。
- 两个客户端都提供 `Cli.objects`、`Cli.frames` 和完整会话的 `Session.objects`。本机批量取帧需要工程文件，受限 MCP 会话请使用 `preview_frame`。

## 在原片上点选

1. 打开 [单片工程](../sample/海岸手记/scene.fw)，到第 14 帧双击主标题。已有改字层会直接进入原位编辑。遇到多个候选，先看右侧的文字、图形和原片，拖动角点修正，必要时重新框选。手动输入原文「朝 潮」，按回车，再输入「晨 光」。
2. 定位先看点击点附近最多 25 帧。有未决边界时继续查找，用户可以同时输入。手改的时段优先，范围按界面显示的首帧到末帧（含）填写。原片定位资料采用时间线帧与归一化原片矩形。运动跟随会复用内核测得的轨迹。字形近似度只描述匹配结果，原字体身份仍需人判断。
3. 按 Ctrl+Enter 预览，在局部和全画面中查看修改前后。可定位首帧、参考帧、末帧及相邻帧。检查跟踪缺口、补底和原字。更改文案、范围、修复方式时，旧预览失效。取消会放弃临时项目。按「应用预览」保留刚刚核对的工程，Ctrl+Z 一次恢复。
4. 在「点选」中点中图形，选择「分离图形」。有边框时选矩形，实色标记可试自动贴合。预览分离或移除，查看底图来源和前后画面。持续被挡住的区域可能需要补绘。复核不满意可返回调整或取消。原片和音轨保留。

同一原片中另一处也要改相同内容时，双击该处，使用「从本片其他位置填入文字」。选择已完成的一处即可取用原文与替换值。新位置独立定位、跟踪、修复和撤销。没有自动关联，确认是同一对象后可在「对象」里关联。

文字与图形的本机试改在构建草稿前固定选框、要求、源片和参考帧。候选只作用于该次选择。临时会话绑定工程和素材，核对记录用 `frameweft.canvas/1` 表达。它比较该组操作前后的完整画面，列出抽查、缺口和未查区间。分离到原位可能看不出差异。修复层、字形和背景的贡献无法分别归因。相邻帧意外改变会阻断，证据不足时需要人工复核。已采纳的画布记录保存在本机任务目录，在对应工程修订的「助手」里可查看，点击帧定位或从新建的文字层继续建任务。回顾的证据只针对采纳当时的画面，不能授予后续写入权限。

## 一次经过、局部时段与跨镜头身份

打开「对象」，点文字层选择范围。默认只动本次出现。「一次经过」按时间线帧解析，正放、定格、倒放和再次正放分开列出。下拉框给出该段的源时间首末样本。可换成「指定时段」手填首末帧。预览中有选中位置和切点两侧的按钮。只有按「应用预览」才切分图层。应用后会选中新段，原对象的各段仍可一起选用，撤销一次恢复切分前的内容。

「同一对象」只包含已确认身份，「同字段」按模板字段展开。列表可取消个别勾选。文字选择会交给本机任务核对，未勾选处作为本次要求的排除项，身份与字段保持不变。开启「助手」可逐组对照、另存目标或继续纠正。更改身份请用「关联」或「拆开」。

勾选同类、不同身份的两个位置后可选「不是同一对象」。这条排除保存在工程中，关联会被拒绝，后续切分的各段也沿用排除。选其中一段和另一侧，点「取消排除」可解除原关系，包括之后切出的各段。解除排除不会自动关联。本机 `fw object-pair FILE.fw ID1 ID2`、Python `Cli.object_pair` 和 TypeScript `Cli.objectPair` 可查询这两个位置。通过 `fw edit` 的 `{"op":"setObjectExclusion","ids":["a","b"],"excluded":true,"base":"当前修订"}`、Python `Cli.set_object_exclusion` 或 TypeScript `Cli.setObjectExclusion` 另存新工程。受限会话不返回排除关系。

在原片点图形 → 查找其他镜头。未建层的位置可以标为「排除此处」，再次点击「恢复候选」才可勾选。补充参考只增加待确认项，保留当前选择和手动校正。候选有歧义时逐处检查，尤其注意同屏副本。可单帧纠偏、跳过遮挡或手补漏跟。「保存选择」把这次查找的草稿保存在本机。重开相同工程修订和素材，再次查找同一片段可继续。不同工程或素材变化后不沿用该草稿。它不改变工程对象关系。

本机 `fw objects FILE.fw ID appearance` 中的 `coverage.visits` 给出半开区间、方向和首末源帧，`gaps` 是无有效观测的区间。在源码仓库运行 `python tests/studio_span.py <fw.exe>` 会生成往返工程。以下两条命令分别预览一次倒放、只修改定格中的两帧。需要确认时只返回报告，只有状态为 `ready` 且显式指定新路径时才保存。预览生成的临时 ID 不能用于其他事务。保存后使用回执里的新 ID。切点外比较完整画面，切点内按本次事务的前后 ID 对检查文字贡献。

```powershell
$work = $env:FRAMEWEFT_STUDIO_WORK ?? '.ai-work/studio-tests'
$base = Join-Path $work 'repeat.fw'
'{"op":"setTextSpan","base":"before-return","id":"return","visit":17,"text":"RETURN"}' | ./fw.exe span-review $base -
'{"op":"setTextSpan","base":"before-return","id":"return","range":[10,12],"text":"HOLD"}' | ./fw.exe span-review $base - hold.fw
```

Python 的 `Cli.review_span` 传 `visit` 或 `interval`，TypeScript 的 `Cli.reviewSpan` 传 `visit` 或 `range`，两种选择互斥。`fw edit` 可显式执行相同事务。局部命令不加入受限 MCP 和助手白名单，整层目标的 `range` 仍须包含整个图层。

## 连续核对与手动保护

在改字层点「连续核对」，或在「检查」中选中改字问题再打开。空格循环或暂停，左右键逐帧查看。选局部看字边、残字和抖动，选全画面看遮挡和周围变化。「隐藏此层」会保留其他已应用的图层。循环包含前后约 0.4 秒，逐帧调度，慢机器会减速。按「残字」「闪烁」「穿透」「漂移」可记住当前显示帧，点同一按钮取消。手动标记只保留在本次会话当前工程修订，工程更改后重新检查。

- 「检查来源」按实际时间线检查笔画和底图。点问题段可缩小循环，按「全段」恢复。原片参考、局部补绘、缺口与无有效笔画分别显示。即使使用实帧，部分区域也可能靠周边推算。锚帧与局部对比显示推算像素数，全段检查和换版按含推算的帧数计，同一帧可同时计入待复核。参考存在仍需确认是否残留阴影或闪烁。本机直接编辑会在完整定位、未手动改过时段、匹配字形且采用非透视笔画修复时，把相邻的两帧作为可选参考，实际采用由匹配结果决定。
- 「补背景参考」从同一原片选不含原字的一帧。预览确认后替换这一层旧的背景参考。定位到原字修复面板可清除参考、校正参考帧、重算锚点之间的范围。
- 「保护前景」在原片上框选矩形或椭圆。也能展开精确选区，以工程中原片工作尺寸的像素填写左、上、宽、高。默认仅当帧，首末帧均包含。它会用原片覆盖选区内的下层修改。查看前后对照、切点与相邻帧，确认后得到独立、静音的抠像层。选区随原片时钟取样，位置固定，遇到移动前景需缩短时段或再做跟踪与蒙版校正。补参考和前景保护可各自用 Ctrl+Z 撤销。

直接改字的试改面板会后台检查点击帧。在笔画修复有参考帧时，可以看到实际采用的原片帧、补绘和冲突提示。这个结果只覆盖当前参考点，不代表上下层叠加后的画面，也无法判断一整段的稳定性。

「检查来源」的 `temporal.samples` 是相邻三帧都可判断时得到的对照数。零次表示无法判断。`worstFrames` 只列值得优先查看的瞬时亮度异常，分数为局部残差。点提示回到对应帧，慢放观察遮挡边缘和背景纹理。请同时查看最终合成，原片修复记录无法判断上层是否又挡住了文字。

## 把已确认的编辑迁到重剪版

第一次试用可以打开[随附的《海岸手记》](../sample/海岸手记/README.md)。从「文件 → 重剪迁移 · 海岸手记」打开，或在程序目录执行下面的命令，把 `headlines.fw` 中的改字和换图迁到调换了镜头顺序、删去最后一镜的 `recut.fw`。新工程只含一条视频和媒体库中的替换图。交接记录中的连续遮挡与保护区测量另用了外部测试片，未随包分发。

```powershell
.\Frameweft.exe .\sample\海岸手记\recut.fw --from-cut .\sample\海岸手记\headlines.fw
```

1. 打开新片工程，选「复用编辑 → 从旧版迁移」，再选包含原有修改的旧工程。有多条原片时先明确哪两条视频对应。也可以从命令行打开 `Frameweft.exe new.fw --from-cut old.fw`。附加 `--rebind plan.json` 可读取之前导出的决定。
2. 在左边看旧标题、字幕、图形或步骤。在中间切换旧版和新版，先处理被删镜头、相似副本和时序不明的条目。在右边展开「旧版关联与排除」可前往其他相关位置。选择候选，必要时重设首末帧、参考帧，或在新版重新框选。如果填写的帧超出新版原片，旧预览随即失效。更正后请重新确认该项并试迁移。选择「迁移到新版」「保留新版已有值」「本次跳过」或「排除此处对应」。仅当用户选择了具体位置，软件才会试改。新镜头单列，可留到主画布编辑。
3. 要复用一组已有设计，点「＋ 步骤」加载 `.fwsteps`，核对旧时段和新版生效位置。属性步骤需绑定到已有图层。标题组合按新时段重排，记住的文字布局会随版本重新计算。`layout` 的 `flow.barPadding` 用工程像素指定底条留白。保留入退场时序，仍需逐版检查长文案的可读性和碰撞。
4. 确认语言、相关术语、已导入的同一录音、关联与排除。四者都按选择处理。录音只引用新版工程里已经存在、内容指纹相同的音频。缺少录音、换了说话人、使用了不同译文或须重选混音轨时，请先处理该条。采纳前会再核对本次新绑定的替换图、录音与步骤素材。如果试听后文件内容变了，可以恢复原文件再试。新片已有值优先，旧版的人工锁定状态可继承，译文须在新构图中重新确认。
5. 点「试迁移」，通过「查看下一处」逐条看主版本和语言预览，试听已绑定的录音。每项需要等试改后画面显示出来，图上的字和提示仍要由人核对。核实原片印字、不同镜头的相似图形、前景和边缘。勾选确认后再点「采纳已核对项」。同一组选择重新试迁移时，可以停止并回到上次试改。更换选择后需要重新核对。已完成项合为一次可撤销操作。打开相同旧工程可继续处理剩余项。要转到另一台机器，请另存工程、导出清单并准备获授权的素材和字体。
6. 时间和位置来自新片。旧轨迹、底图、蒙版、录音对齐和画面回执都要重新求解或核对。位置不明、复杂前景、网格变形或透视贴图可先在新片建立对应层，再绑定并保留。图形分离与移除会在新片重新取样，补绘仍需复核。开启「允许同镜前后各 1 帧补底」后，自动完整定位的普通印字可尝试相邻原片帧。手改时段后不自动取邻帧。

单行平面文字标为 `projected: true` 时，会在指定的新片位置核对笔画。局部轮廓对应可靠才会重新估计四角、样式和运动。原文已变、只剩半行或有同屏副本时，先核对选区，必要时单独建层。图形项 `graphic: "replace"` 只沿用换图选择和适配方式。请先把同一张替换图导入新片媒体库。若图片缺失、内容变化或重新查找不到唯一对应的图形，该项会提示重试。其他成功项可以先采纳。

同一次试迁移里，原本共用模板字段的印字或标记图会在新版保留同类字段。已有同名字段、保留层和版本表的值不会被覆盖。冲突时右侧显示旧字段和新的名称，脚本可读 `preview.rows[].field`。分批采纳的条目默认与先前批次隔开。共用模板字段只影响后续按字段批量修改，对象身份和排除仍须单独确认。

### 本机换版协议

同一份 `frameweft.recut/1` 由桌面、CLI、Python 和 TypeScript 使用。两个完整工程和素材都在本机授权范围内。受限 MCP 工具不接受工程文件名或清单路径。

```powershell
'{}' | ./fw.exe recut new.fw old.fw -
./fw.exe recut new.fw old.fw plan.json
./fw.exe recut new.fw old.fw plan.json migrated.fw --accept $token
```

首次用空对象取得 `shots`、`rows` 和 `request`。多原片时传 `{"sourceId":"旧原片层 ID","targetId":"新原片层 ID"}`。将返回的 `request` 单独保存为 `plan.json`，保留 `origin`、`base`、`key` 和两条原片 ID，按下表填写。再次调用后查看 `preview.rows`、`summary`、`relationIssue` 和 `status`。明确决定写出哪一批之后，取同一次 `preview.token` 作为 `$token`，指定新的 `.fw` 路径。结果会返回更新到新修订的 `resume`，用它和刚写出的工程重试。`conflict` 表示存在失败或冲突，`partial` 表示还有未决定项，`review` 仍须人工看画面。凭据只绑定这次输入与结果，不代表人工认可画质。

| 清单位置 | 填写方法 |
|---|---|
| `decisions` | 旧版出现 ID 到决定的映射。`action` 取 `pending`、`inherit`、`keep`、`skip`、`reject`。`keep` 用 `existing` 指定新版已有层 |
| `candidate`、`range`、`at`、`rect` | 每条决定可选。候选为本行 `options` 的零基序号。时间线帧区间采用左闭右开，`at` 为参考帧。`rect` 为新版原片坐标系的归一化左、上、宽、高。时序无法确认需给出新时段 |
| `text`、`original` | 本次新文字与新版画面中的原字。纯擦除时将 `text` 留为 `""`。文字和局部轮廓相似度只用于核对外观，相同外观可能出现在其他镜头 |
| `templates` | 每项含 `oldRange` 和 `recipe`，可指定 `words`、`media`。在 `decisions` 中通过 `steps/0` 等位置选择 |
| `relations`、`neighbors`、`language` | 前两项为布尔值，默认关闭。`language` 使用 `{"locales":["zh-CN"],"terms":true,"voices":true}` 等明确选择。只处理两边都已绑定的位置 |

Python 的 `Cli(new, fw).recut(old, request)` 和 TypeScript 的 `new Cli(newFile, fw).recut(oldFile, request)` 都先返回试迁移结果。写文件时 Python 增加关键字参数 `output`、`accept`，TypeScript 第三个参数为 `{output, accept}`。需要上述两条测试片的逐项迁移示例位于源码仓库的 `tests/studio_recut.py`。

## 在脚本、桌面和 Agent 间交接

[Python 示例](../examples/studio/handoff.py) 和 [TypeScript 示例](../examples/studio/handoff.ts) 共用本机 CLI 和随附的「海岸手记」，无需外部测试片、联网、API Key 或本地模型。请先准备 Python 3 和支持直接执行 TypeScript 的 Node.js。便携包从解压目录执行下列命令。若在源码仓库运行，先把 `$bin` 改为同时包含两个程序的构建目录，例如 `(Resolve-Path '.\target\release').Path`。

```powershell
$bin = $PWD.Path
$fw = Join-Path $bin 'fw.exe'
$folder = Join-Path $PWD ('.ai-work\handoff\exchange-' + [guid]::NewGuid().ToString('N'))
$base = 'sample\海岸手记\headlines.fw'
$task = 'examples\studio\headlines-task.json'
python -B -X utf8 examples/studio/handoff.py prepare $folder --fw $fw
& "$bin\Frameweft.exe" $base --task $task --proposal "$folder\candidate.fwp" --return "$folder\checked.fwp"
```

1. 示例先独立加载要求，再生成初稿。第三张标题错误地写成「潮 生」。报告只列出需要改动的一项。可以跳到第 74 帧，点「查看问题」返回，点「填入要求值」或手动改成「潮 声」，再点「核对修正」。保留第一张的操作和原要求中的保护帧。另选「按清单重建」会放弃原候选，按原要求生成新的候选。
2. 检查两张标题和相邻帧，切换修改前后。点「交还提案」，确认保存到 `checked.fwp`。取消确认不会写出文件。核对同一份清单时，`requirementKey` 应始终相同。源工程与初稿都不会被覆盖。
3. 工程或素材丢失时，先检查路径。把缺失的原片放回可点「重试」。重新打开同一基准的助手后点「重新配对提案」，选择文件重新核对。保存的清单包含目标与配对状态，外部文件路径、会话句柄和未交还的文本修正不会作为永久授权保存。修改工程版本后要重新做对应。
4. 收到交还的文件后，运行以下两条命令。Python 对照 CLI 和 MCP，TypeScript 检查两帧预期变化和三帧保护画面。通过后仍应人工确认文字可读性和最终画面。

```powershell
python -B -X utf8 examples/studio/handoff.py check $folder --fw $fw
node --experimental-strip-types examples/studio/handoff.ts $folder $fw
```

不用启动参数时，可在桌面「助手 → 打开工作流」中选择不含候选的 `workflow/2` 清单，再点「配对提案…」。命令行的 `--return` 可省略，交还时自行选路径。

宿主启动 `fw mcp BASE.fw --task REQUIREMENTS.json --proposal DRAFT.fwp` 后可调用 `review_handoff`，接受可选的 `groups`、`budget` 和 `probes`。路径由启动宿主指定。工具调用不能更换清单、读取任意文件或获得提交权限。`--range` 会话不提供完整提案交接。Python 使用 `Session(base, fw, handoff=(task, proposal))` 和 `review_handoff()`。TypeScript 使用 `Session.open` 的 `handoff: {task, proposal}` 和 `reviewHandoff()`。没有外部提案时继续用 `bind_task`、`review_task`。

### 分享前检查

工程、换版清单、步骤、字幕、录音和核对清单可能含原文、手填译文、素材引用与决策记录。只给已授权的接收方提供所需部分。示例只写本机文件，不会把文件发给另一个人。接入在线服务时，文字、画面与外部操作分别授权，API Key 留在本机配置里。
