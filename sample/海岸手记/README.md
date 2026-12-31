# 海岸手记 · 从成片恢复编辑能力

这是一条 5 秒、960 × 540、24 fps 的无声测试片。四个镜头的山形、印章和文字原本都在同一幅画面中。示例从编码后的 `coast.mp4` 出发，使用提供的中文原文和替换图 `mark.png`，无需联网或识别文字。

## 一起改字和换图

打开 [mixed.fw](mixed.fw)，在「助手 → 改字与换图」为第一镜头选择 `glass.png`，把「晨 光」改成「晨 雾」。这张图来自[流光的半透明图层](../流光/README.md)。可以分别采纳并撤销，也可以把[同一份清单](../../examples/studio/mixed-task.json)交给脚本。操作与核对见[混合工作流](../../docs/Mixed.md)。

## 在桌面试一次

1. 从空白画面点「体验成片编辑 · 海岸手记」，或用「文件 → 重建示例 · 海岸手记」打开 `headlines.fw`。停在第一镜头，双击「晨 光」并选中已有的改字层。把它改成「晨 雾」，查看边缘，再按 **Ctrl+Z**。另存可以保留修改。
2. 用「文件 → 原片 · 海岸手记」打开 `scene.fw`。到第 14 帧，按 **I** 点一下左上方的蓝色图形，选「查找其他镜头」。对照画面确认第 1 和第 4 个候选。这两处位于第 1、3 镜头。第 2 镜头同屏有两个副本，第 4 镜头中间有间断，均保留原状。可与 `replaced.fw` 对照。
3. 点「审阅 → 审阅示例 · 海岸手记」。选第一组，再点「只选此组」。第 14 帧的「朝 潮」会变为「晨 光」，第 74 帧仍是「回 澜」。采纳后可以撤销。这份提案只涉及标题，与替换图形的操作分开。

| 帧号（含首尾） | 参考帧 | 标题点击坐标 | 原文 | 重建后的标题 |
| --- | ---: | --- | --- | --- |
| 0–29 | 14 | 125, 309 | 朝 潮 | 晨 光 |
| 30–59 | 44 | 125, 317 | 落 日 | 余 晖 |
| 60–89 | 74 | 125, 160 | 回 澜 | 暗 流 |
| 90–119 | 104 | 125, 205 | 夜 航 | 星 夜 |

`headlines.fw` 里的 `title_1` 到 `title_4` 可以分别修改。版本表包含简体、繁体和英文标题，未改下方的小号英文。英文版前两处自动缩小了字号，可在「检查」中定位。字形使用本机的 Noto Serif SC，缺少该字体时效果可能不同。原片没有隐藏的分层数据，框选、边缘修复和风格匹配的结果都需要核对。

## 用 PowerShell 7 重放

在便携版的 `sample\海岸手记` 中运行。如果安装目录不可写，请先将本文件夹完整复制到可写位置，并把第一行改成 `fw.exe` 的实际路径。每次运行请使用新的输出文件名。

```powershell
$fw = (Resolve-Path ..\..\fw.exe).Path
& $fw edit scene.fw plan.json my-graphics.fw
& $fw edit my-graphics.fw type.json my-title.fw
& $fw preview my-title.fw 14 first.png
& $fw check my-title.fw
& $fw export my-title.fw my-video.mp4 14
```

`plan.json` 保存六个图形候选及两处选择。`type.json` 包含四次 `patch` 和版本表。若只想从原片修改标题，可以直接对 `scene.fw` 执行 `type.json`。两个图形共用 `motif` 字段。输入中的片段、素材和版本号属于这条视频，用自己的视频时须重新点选并分析。

单独试用提案时，在同一个 PowerShell 窗口运行以下命令。`review.json` 是操作清单，配套的 `review.fwp` 已经由 `fw propose` 生成。

```powershell
& $fw review scene.fw review.fwp
& $fw review-frame scene.fw review.fwp g1 14 proposal.png
& $fw adopt scene.fw review.fwp g1 accepted.fw
& $fw audit scene.fw accepted.fw 74
```

最后一步应返回 `pixels = 0`。把 `g1` 改成 `all` 可以采纳两组。MCP 客户端可用 `fw.exe mcp scene.fw` 试改字。要试图形替换，请改用 `agent.fw`，其中额外的第 120–239 帧放有可见的替换图。图形搜索范围设为 `[0,120)`。详见[画面编辑与接口](../../docs/Restore.md#外部-agent-与应用内助手)。

保存或移动示例时，请将媒体与工程放在同一目录。原片为本项目合成的示例，图形来自仓库的 `art/mark.png`。

## 在重剪片里找回编辑

`recut.mp4` 从 `coast.mp4` 取第三、第一、第二个镜头，依次重新编码成 90 帧。打开 `recut.fw`，时间线上只有一条成片。媒体库中的 `mark.png` 供图形替换，工程里没有旧位置、蒙版或运动轨迹。

从「文件 → 重剪迁移 · 海岸手记」直接打开新旧版对照。也可在程序目录打开 PowerShell，运行下面这条命令。

```powershell
.\Frameweft.exe .\sample\海岸手记\recut.fw --from-cut .\sample\海岸手记\mixed.fw
```

1. 对照旧版和新版原样。点「批选明确对应」同时选中三个保留标题和两处「替换图形」。将「星 夜」设为「本次跳过」。点「试迁移」。
2. 逐项查看试改。新版第 14 帧应为「暗 流」，第 44 帧为「晨 光」，第 74 帧为「余 晖」。前两镜只替换原来选过的图形，第三镜同屏的两个相似图形都要保留。原图右上角的印刷编号仍沿用原片。
3. 检查笔画、旧字边缘和图形底下的补绘，核对提示后采纳。这批新建的图层可继续编辑，两个标记图共用 `motif`，三个标题保留各自的 `title_1`、`title_2` 和 `title_3`。一次 Ctrl+Z 可以退回单片工程。要试换另一句译文，先另存一份。

要连同两种语言的图片一起迁移，见[换片与换语言](../../docs/Editions.md)。英文版使用透明的 `glass.png`，繁体版还原片内图形。

同样的对应关系可以在本机只读查询。空请求只分析两条原片，既不改写工程，也不生成提案。

```powershell
'{}' | .\fw.exe recut .\sample\海岸手记\recut.fw .\sample\海岸手记\mixed.fw -
```
