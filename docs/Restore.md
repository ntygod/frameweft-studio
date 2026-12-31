# 从画面恢复图层 · Frameweft 0.1.0

点选改字、局部时段、连续帧检查和重剪版迁移的桌面操作见程序目录中的 `docs/Workflow.md`。

便携版的「文件 → 原片 · 海岸手记」和「文件 → 重建示例 · 海岸手记」分别打开下文的 `scene.fw` 和 `headlines.fw`。也可从「审阅 → 审阅示例 · 海岸手记」试用分组采纳。工程、素材和可重放的 JSON 都在程序目录的 `sample/海岸手记`。

工程会保存已确认的对象关系。原片中的候选需先创建图层，再在「对象」中勾选同类出现并关联。编辑时可选择本次出现、同一对象或同一模板字段。对象列表与工作流按有效帧段核对，跟踪中断处保留原片。对应命令为 `fw objects` 和 `fw frames`，完整示例见程序或源码目录的 `docs/Workflow.md`。

## 先在画面上确认

双击字行直接修改，已有图层可继续编辑。按 **I** 后点画面，可以在已有层、字行、图形和区域之间选择。准备改原片时，检查范围是否包住完整的目标，再拖动角点或换一个候选。

- **改画面里的字**　有索引时优先核对原文、字形和出现时段。没有索引也可以手填。对有透视或弯曲的载体，使用「表面贴合」，在清晰的帧修正四角。新建平面的「成像」默认跟随镜头，也可选「保持清晰」或「旧版采样」。
- **替换反复出现的图形**　点「查找其他镜头」。默认只勾选参考位置。逐处核对画面上的编号、时间和运动。遇到同屏的多个副本尤其要分清。可以把一处设成独立字段，或用相同字段名关联几处。
- **核对图形边缘**　实心标牌可用「修复整个矩形」。带透明空隙的图案应取消该项。创建后也可从「槽位设置」调整。替换素材可从项目中选取，也可以直接导入图片或视频。导入会将素材放入项目媒体，取消创建图层后仍能使用它。
- **提交前对比**　选择素材后点「预览替换」。拖动时间或点选左侧镜头可检查实际合成，切换「替换前」对比。确认会一次写入所预览的整组图层。后续在属性里改素材默认只改当前图层，勾选「同时替换同字段」才会联动。改变运动轨迹、开始或结束帧仍只影响当前图层。
- **切出主体**　用「抠主体」校对前景和边缘，切出并补底。在「查看底图与投影」检查底图来源。轻微漂移可开启「局部对齐底图」。始终没有露出的内容只能估计，需要人工核对。
- **借帧补底**　如果移动的矩形图形盖住了字、细线或纹理，创建后选中图形图层，点「借帧补底」和「计算底图」。可以在「原片」里定位到同一镜头没有这个图形的帧，再点「取此帧」。在「来源」里青色来自原片，橙色依赖补绘。来回逐帧查看「底图」和「合成」，留意视差、遮挡、错位和残边。必要时调整「向外去边」或换一帧重新计算。画中画可从「分离并补底」进入。

原片保留。图层改动可撤销，外部素材需要随工程保管。首次打开旧工程建议先另存。未指定新成像或对齐模式的旧图层沿用旧行为。

## 先检查一个标题

选中清楚的一帧，点文字候选。输入原文和新字，或将新字留空以擦除。点「定位时段」估计当前字行所在的连续时段。这个操作只比较本机解码的画面，不识读内容。静止标题的效果较好，滚动文字、淡入淡出、遮挡和紧接的相似字幕需手调首末帧。

勾选「匹配原字字体、字距与阴影」及「贴合单行文字的角度与范围」后点「预览替换」。在「局部」对照笔画和底纹，在「全画面」检查版面与其他图层。按「首帧」「参考帧」「末帧」跳转，用逐帧按钮越过边界确认没有误改。参数变更后需重新预览。「应用预览」采纳已经渲染过的草稿，不再计算跟踪。取消不会创建改字层。

匹配基于本机可用的字体。对于清楚的单行字，程序会尝试不同字重，并用原文的排版结果校准位置和缩放。匹配百分比表示候选字形与原片字形的相似度，不代表识读正确。可在图层的「字形与光影」中调整字重。目标字体缺失、特殊字形和多行版式仍需人工调整。高反差标题压在运动色块上时，程序会尝试分别修复笔画下的亮度和边缘颜色。推测的底图可能与实际背景有差别。

## 一次可复现的命令行编辑

以下示例使用 960 × 540、24 fps 的四镜头测试片。在便携版的 `sample/海岸手记` 目录中，用 PowerShell 7 运行。请使用可写目录和新的输出文件名。换到其他工作目录时将首行改成 `fw.exe` 的实际路径。

```powershell
$fw = (Resolve-Path ..\..\fw.exe).Path
$scene = '.\scene.fw'
$hit = & $fw pick $scene 14 164 152 | ConvertFrom-Json
$rect = $hit.candidates[0].rect
$plan = & $fw motif $scene $hit.source.id 0 120 14 @rect | ConvertFrom-Json
$plan.layers | Format-Table start,end,reference,ambiguous,confidence,solid

$donor = (Get-Content $scene -Raw | ConvertFrom-Json).assets |
    Where-Object kind -eq 'image' | Select-Object -First 1
foreach ($layer in $plan.layers) {
    $layer.enabled = $layer.start -in 0,60
    if ($layer.enabled) {
        $layer | Add-Member -NotePropertyName replacement -NotePropertyValue $donor.id -Force
    }
}
$plan | ConvertTo-Json -Depth 100 -Compress | & $fw edit $scene - .\picked.fw
& $fw preview .\picked.fw 65 .\after.png
& $fw check .\picked.fw
```

第 14 帧的点击位于蓝色图形内部。先检查列出的候选，再执行后半段。这里只确认从第 0 帧和第 60 帧开始的两处，跳过第 2 镜头的两个相似图形和第 4 镜头中断续出现的图形。换一条视频时应重新选择坐标、范围与候选。

| 步骤 | 输入与输出 |
| --- | --- |
| `pick` | 输入为工程画布的像素坐标。`layers` 是已有图层，`source.id` 是原片片段 ID，`source.uv` 是原片的归一化坐标。可在命令末尾指定下层片段 ID。 |
| `motif` | 用 `source.id`、时间线起止帧、参考帧和候选的 `rect`。矩形为原片归一化 `[左,上,宽,高]`。`canvas` 只供显示。返回的 `reconstruct` 计划含版本 `base`、切点 `cuts` 和候选 `layers`。 |
| `layers` | `reference` 标出参考位置，`ambiguous` 提醒同屏歧义，`confidence` 表示外观相似程度。`matchedRange` 是直接观测到的区间，淡入淡出估计可能延长图层。`motion` 按时间线帧记录位置。 |
| `edit` | 将未选候选的 `enabled` 设为 `false`，省略该字段会创建图层。`param` 控制字段关联。选填的 `replacement` 使用工程 **素材 ID**。保留 `base` 可防止旧计划套用到新版本。返回 `effects[].after` 列出新图层，`ranges` 保留分开的时间段，`id` 保持指向最后创建的一层。 |

帧从 0 开始。命令和 JSON 使用含首帧、不含末尾的区间，`[60,90)` 对应编辑器显示的 60–89 帧。

### 重建图形下方的背景

对已创建的不透明矩形图形或画中画，给 `fw edit` 传入如下操作。将 `id` 换成对应图层 ID。默认自动找背景。只有实际检查过同一镜头里干净的参考帧，才加上 `"reference":3` 这样的时间线帧号。设置 `"clear":true` 可移除已计算的底图，保留图层。

```json
{"op":"backgroundPlate","id":"SLOT_ID","expand":3,"localAlign":true}
```

用 `fw lift-info 新工程.fw SLOT_ID` 检查来源帧、实际采样和补绘量。用 `fw lift-view 新工程.fw SLOT_ID 65 来源.png evidence` 导出来源图，帧号需在该层的时段内。将 `evidence` 换成 `clean` 可查看底图，最终合成用 `fw preview`。

## 把原片文字变成可重复修改的字段

下面使用配套示例里的 `scene.fw`，定位第一个镜头中的「朝 潮」。原文由操作者提供。沿用上节的 `$fw` 和 `$scene`。先读出 `$visit`，核对首尾后再创建图层。

```powershell
$line = & $fw pick $scene 14 125 309 | ConvertFrom-Json
$r = $line.candidates[0].rect
$visit = & $fw text-span $scene $line.source.id 14 @r | ConvertFrom-Json
$visit | Format-List start,end,frame,needsReview
$change = @{
    op='patch'
    id=$visit.id
    t=$visit.frame
    rect=$r
    start=$visit.start
    end=$visit.end
    original='朝 潮'
    text='晨 光'
    fitStyle=$true
    projected=$true
    param='title_1'
}
$change | ConvertTo-Json -Depth 8 | & $fw edit $scene - .\title.fw
& $fw preview .\title.fw 14 .\title.png
```

`text-span` 输出一段待核对的 `[start,end)` 和参考帧 `frame`。`projected=true` 时可额外传入 `quad`，四角按左上、右上、右下、左下排列，使用原片归一化坐标。省略时由 `rect` 生成。`text=""` 表示只擦除。原工程已建索引时，优先用 `text_find` 和 `reading` 修改对应条目，避免叠加一层。

## 外部 Agent 与应用内助手

在受信任的客户端使用 `fw.exe mcp scene.fw`，通过标准输入输出调用。配套示例中如需替换素材，请用 `agent.fw`，其中把图像作为可见片段放在原片结束后。需要保存待审提案时，启动命令加 `--outbox <已有目录>`。每个会话使用打开时的工程版本。

1. 调用 `project_info` 查看工程版本和片段。用 `pick_object` 传 `{"frame":14,"point":[164,152]}`。检查返回的 `source` 和 `candidates`。
2. 给 `find_appearances` 传 `id`、`frame`、`rect`，必要时加 `start`、`end`。读取 `base`、`plan` 和带 `number` 的 `items`。每页最多 48 个。翻页时只传 `plan` 与 `offset`。新搜索会替换旧计划。
3. 让操作者检查歧义。向 `draft_appearances` 传原样的 `base`、`plan`、描述用途的 `intent` 和明确选择的编号 `include`，如 `[1,4]`。编号从 1 开始。可选的 `replacement` 在 MCP 中使用已有可见图片或视频的 **片段 ID**，服务端解析出素材。省略时只建立可编辑的关联图层。
4. 用返回的 `draft` 调用 `quality_report`。用 `audit_frame` 传 `draft`、`frame` 对照具体帧的 `delta.pixels` 和 `delta.rect`。除了目标内部，务必检查首尾、间隙和容易混淆的另一处。
5. 草稿在内存中。配置了收件目录才能用 `submit_proposal` 写出新的 `.fwp`。操作者可审阅或拒绝提案。原工程不会被该会话覆盖。

没有文字索引时，将 `pick_object` 提供的原片 `id`、`rect` 和参考帧 `frame` 传给 `text_span`。核对时段后，将上节 `$change` 对应的对象放进 `draft_proposal` 的 `ops` 数组，同时提供 `base` 和 `intent`。提案要求 `fitStyle=true`、可见片段内的明确时段、时段内的 `t` 和 1–120 字的单行原文。每项可以有不同的 `param`。独立标题可以按组查看或采纳，关联字段与有结构依赖的修改仍由同一组控制。用 `audit_frame` 传入 `draft`、`frame` 和要保留的组 ID 数组 `groups`，核对选中和未选中的帧。`delta.rect` 为画布像素边界 `[左,上,右,下]`。

`--range FIRST END` 用于只分享指定时段。局部 MCP 会话不开放上面的原片点选、全片搜索、图形草拟和全片检查工具。需要这些能力时应主动授予完整工程访问权。分享前应检查工程内的文字、图像和其他素材。

应用内助手独立使用设置中的在线服务和 API Key。它基于用户分享的画面和镜头工作，使用临时图层编号。即使同一个原片贯穿多个镜头，查找也只处理分享的时段，跳过未分享的间隙。工作版本变化后需要重新查看或查找。手工操作、CLI 和本机 MCP 无须配置服务。在线识读、翻译或助手会把相应内容发给所选服务。

## 检查和修正

左栏「检查」、导出前复核和 `fw check` 使用同一套区间计算。`findings` 中的 `code`、`level` 与 `action` 可供程序分类。`clip` 是可选中的外层片段，`path` 进一步标识复合片段内的实际成员。`ranges` 可以包含多个时段，例如倒放后再次经过同一处缺口。`versionFindings` 按版本顺序给出填入各版本后计算的结果。旧接口 `warnings` 和 `versions` 仍可用。

跟踪缺口 `track_gap` 与低置信度 `track_weak` 应分别处理。前者检查缺帧和可见性，后者核对位置与轮廓。`plate_estimated` 提醒底图含推测纹理。版式检查可能只覆盖抽样帧。MCP 的 `quality_report` 将连续时段逐条返回，每页至多 64 条。全局提示的 `range` 可为空。检查通过不能保证视觉无误。

检查界面将条目、播放头、对应帧和修正工具放在同一个工作区。条目导航参考 [Final Cut Pro 的时间线索引](https://support.apple.com/guide/final-cut-pro/view-your-project-in-the-timeline-index-ver4e30596/mac)，候选与画面并排查看参考 [Windows 列表与详情布局](https://learn.microsoft.com/en-us/windows/apps/develop/ui/controls/list-details)。在小窗口中，预览时收起参数区，把空间留给画面和时间尺。

## 复现实验和能力边界

在源码根目录运行，需 Python 3、NumPy 和 OpenCV。请保留 `fw.exe` 旁的 `bin` 目录。脚本把测试数据写入 `.ai-work/appearances`、`.ai-work/plane-focus` 和 `.ai-work/background-plate`。

```powershell
python tests/appearances.py <fw.exe的实际路径>
python tests/plane_focus.py <fw.exe的实际路径>
python tests/background_plate.py <fw.exe的实际路径>
```

- 第一个实验含 120 帧、6 个出现时段、139 个已知图形框、同屏副本、空白间隙和相似干扰项。按帧比较框的交并比和边界误差，再用 MCP 检查选择两处后的像素变化和分开审阅两个标题的结果。
- 第二个实验在 7 档已知模糊下以黑白两次渲染分离新字覆盖率，对照已知高斯核。
- 第三个实验将图形压在平移的文字和曲线上，用自动追踪得到的图层做擦除。比较单帧修复、自动借帧和指定参考帧。取 14 帧遮挡区内部 96 × 86 像素，与未添加图形时的 RGB 值计算平均绝对误差，通道范围 0–255。此处背景可以完整露出。三组实验都是合成素材，不能代表任意实拍视频。

查找依据外观和局部几何。透视剧变、强遮挡、严重压缩、过短的出现和相似图案仍可能漏检或误配。必须人工核对身份。成像估计、补底和背景边缘延续也不能证明复原了被遮挡的真实内容。
