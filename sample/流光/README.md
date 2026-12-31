# 流光 · 让一枚半透明图形离开原来的画面

这段自制短片有 96 帧，画面尺寸为 960 × 540。图形在第 12 帧出现，第 83 帧最后一次出现。三段背景的光线不同。中间的太阳在图形下方，观察它的轮廓就能判断补底效果。

## 动手移动一次

在桌面选「文件 → 透明图形 · 流光」。打开的是 `moved.fw`，第 48 帧已把图形右移 445 像素。按 O 对照原片。在右侧选择「查看透明图形」，用深色、浅色或自选底色检查边缘。切到「底图」拖动时间，留意太阳的圆弧和阴影，也可导出整张透明 PNG。修改后请另存工程。

从零开始可以打开 `scene.fw`。选中视频，停在第 48 帧。在画面上方选「更多 → 框选图形」，从左上 (94, 92) 到右下 (412, 275) 框住图形和阴影。选「提取透明图形」。核对后保留图层，再移动它。原地、原大小和完全显示时会直接保留原片像素。

## 交给脚本

在本目录运行，`fw` 指向本版命令行程序。输出请使用新文件名。

```powershell
fw edit scene.fw move.json try.fw
fw preview try.fw 48 moved.png
$id = (Get-Content try.fw -Raw | ConvertFrom-Json).clips[-1].id
fw layer try.fw $id 48 art.png
```

[move.json](move.json) 先找回图形，再移动刚创建的层。仅查询估计区间可将第一个操作传给 `fw unmix scene.fw - --range` 的标准输入。移除 `--range` 会求解并返回依据，加输出路径时才写工程。已有图形层可传该层的 `id` 重新取证。独立 PNG 包含局部颜色和透明度，画布位移、遮挡和后续替换不会烘进图像。

- `rect` 为原片里的左、上、宽、高，按原片宽高归一化。给出 `t` 可自动找出现范围。手工指定 `start` 和 `end` 时本例取 12 和 84，含首不含尾。
- `pairs` 可指定 2 至 8 对时间线帧号。每对先填带图形的画面，再填同一背景露出的位置，例如 `[[12,11],[83,84]]`。各对之间的背景应有明显差异。返回的 `references` 使用原片帧号，便于剪辑后回查。
- `unknownPixels` 缺少依据，原位置保留。`inferredPixels` 借用了邻近笔画的估计。`densePixels` 表示几乎看不到底图，需要补绘。「疑点」分别以橙色、蓝色、紫色提示。`residualP95` 反映参考帧的拟合误差，无法证明被挡住的真实画面已经恢复。
- 适用对象是位置、形状、颜色和透明度稳定的叠加图形。前后都看不到背景、强烈变形、淡入淡出或背景完全相同时，请换参考或手工修正。原片的色度抽样与压缩也会在重合边缘留下轻微色差。

## 修整图层边缘

如果看到误带进来的树叶或窗框，在「查看透明图形」里点「修边」。滚轮放大，按住中键移动，切换透明网格、浅色和深色检查边缘。「擦除」把误选部分留在原片上，「恢复」找回提取出来的图形。可在本次修边里撤销、重做，点「核对修边」后再检查底图，点「应用图层」才会改动工程。打开保存过的工程也能重置。

笔画以图层本身为坐标，覆盖本层有效的全部帧。要保护原片中短暂经过的物体，请用下方的前景保护。

脚本可在已有图形上执行 `unmix`，仅传 `id` 和 `trim`，不重新提取。以下示例用半径 6 个图层像素的笔刷擦掉右侧一小块，`points` 为相对图层左上角的归一化坐标，`softness` 为 0 至 1。把 `mode` 改成 `restore` 可局部恢复，`[{"mode":"reset"}]` 可清除全部修边。

```powershell
@{id=$id; trim=@(@{mode='erase'; radius=6; softness=0.2; points=@(@(0.84,0.28),@(0.84,0.36))})} |
    ConvertTo-Json -Depth 6 -Compress | fw unmix try.fw - edges.fw
fw layer edges.fw $id 48 edges.png
```

## 让小船从图形前经过

打开 [sail.fw](sail.fw)，停在第 48 帧。选图形层，点「保护前景」，在「保护前」和「保护后」之间切换。图形从天空移到了水面。三笔分别保留左帆、右帆和船身，只对第 32 至 63 帧生效。可逐笔删除、重新绘制或慢放观察。取消会放弃本轮试改，应用后可一步撤销。

[对应操作](sail.json) 能从原始工程直接重放。以下命令会另存一份工程。逐帧检查返回单层变化最集中的位置，可在桌面点击相应帧查看。

```powershell
fw edit scene.fw sail.json water.fw
$id = (Get-Content water.fw -Raw | ConvertFrom-Json).clips[-1].id
fw shield-scan water.fw $id 32 64
```

更多细节见 [前景保护](../../docs/Foreground.md)。

## 复现误差

运行 `python tests/unmix.py 路径/fw.exe`，需要 NumPy 与 OpenCV。检查只用到已压平的 `prism.mp4`，另用生成公式计算第 48 帧的独立对照。以原图形透明通道大于 2 的像素计，8 位通道的平均绝对误差约为透明度 2.25、补底 3.80、移到右侧后 2.91。最差边缘像素的单个补底通道误差达到 80。数据只描述这个受控例子。

## 晚风码头

[pier.mp4](pier.mp4) 是这次专门制作的 4 秒无声短片，960 × 540，24 帧/秒。招牌经历三次运镜。前两次写着「晚风码头」，最后一次是「晚风港口」。[sails.png](sails.png) 是供替换的帆船标记。短片、标记和工程按仓库许可证随附。

### 直接修改

选「文件 → 原片建层 · 晚风码头」。第 48 帧会选中第二块招牌。双击文字，改为「星河渡口」，应用后回看第 16、48、80 帧。只有中间的招牌应当改变。按 Ctrl+Z 回到原片，另存为新工程后仍可继续编辑。

[pier.fw](pier.fw) 已经从压制过的视频中建好三段文字层和一层透明图形。保留原文和初始样式时直接使用底下的视频画面。要自己试一次，请直接打开 `pier.mp4`，停到第 48 帧，双击第二个字附近。填入原文，勾选「只建文字层」，检查区间和「重绘试样」。点击「保留原片建层」保存定位和样式信息。试样用来判断以后改字的效果，建层时不会把它烙进视频。

### 从视频交给另一位编辑

在便携包根目录执行。用 Python 3.10 或更高版本即可，无需安装包或配置密钥。输出路径请用新文件夹。从源码仓库运行时，将 `$fw` 和桌面程序指向实际构建位置，`$work` 可设为 `.ai-work/pier-demo/run1`。

```powershell
$fw = './fw.exe'
$work = './pier-work'
python -B -X utf8 examples/studio/recover.py $work --exe $fw
if ($LASTEXITCODE) { throw '建层或交接失败，请检查输出' }
$d = "$work/handoff"
./Frameweft.exe "$d/project.fw" --task "$d/task.json" --proposal "$d/draft.fwp"
```

[示例脚本](../../examples/studio/recover.py) 只读取短片和替换图，按已知点击点、原文和图形框重新定位、跟踪、拟合、建层。脚本先逐帧核对建层结果，再准备只改第二次出现的「晚风码头」和左上图形的提案。基准、清单、提案与两份素材都在 `handoff` 内，可以把整个文件夹移走。

图形挡住的背景有一部分需要推算。点击「核对并应用」时查看底图，拖到太阳经过的位置检查边缘。若有残影可返回试改。确认会应用为一次可撤销的编辑。使用「提案」则另存候选文件，保留基准。重新打开或换组以后需重新核对。这里的逐帧一致只覆盖建层后的合成画面，未判断替换字形或背景是否自然。

### 核对只改第二块招牌的范围

接着使用上一步生成的文件。在同一个 PowerShell 会话中，只选文字变更组另存测试副本。图形换成帆船的部分仍留在提案中等待复核。

```powershell
$review = & $fw review "$d/project.fw" "$d/draft.fwp" | ConvertFrom-Json
$text = @($review.groups | Where-Object { $_.items.fields.key -contains 'text' })
if ($text.Count -ne 1 -or $text[0].items.fields.key -contains 'slot') { throw '请先核对文字与图形的分组' }
& $fw adopt "$d/project.fw" "$d/draft.fwp" $text[0].id "$work/only-sign.fw"
if ($LASTEXITCODE) { throw '未能生成新的测试副本' }
& $fw audit "$work/source.fw" "$work/only-sign.fw" --range 0 96 0.54 0.39 0.46 0.60
```

预期 `frames` 为 96，`total.changedFrames` 为 32，`first` 与 `last` 分别为 32 和 63，`outside.pixels` 为 0。最后四个参数指定招牌所在矩形的归一化左上角、宽和高。结果只说明变化发生在哪些帧、是否超出该矩形。还需回放检查矩形内有没有旧字残影或闪烁。

### 使用已有工程

以下操作从包根目录运行。随附[任务](../../examples/studio/pier-task.json)绑定随附工程的修订与图层编号。重新建层后请使用脚本新生成的清单。

```powershell
$p = './sample/流光/pier.fw'
$t = './examples/studio/pier-task.json'
./fw.exe workflow $p $t pier.fwp --for-review
./Frameweft.exe $p --task $t --proposal pier.fwp
```

这份提案预期返回 `status=review`、`ok=false` 和退出码 2。机器人应保留复核状态。请查阅[交接和逐帧核对](../../docs/Mixed.md)了解确认边界。
