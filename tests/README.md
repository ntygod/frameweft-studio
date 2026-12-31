# 按改动选择验证

先用直接受影响的用例定位问题。涉及画面质量时，保留一段之前没用过的实拍作为首次结果，受控画面用来解释误差。全流程复查与日常改动分开。

在仓库根目录使用 PowerShell 7。下文 `$app` 指向[已构建的程序](../docs/Build.md)，`$fw` 为同目录的 `fw.exe`。不要覆盖原工程或另一轮测试的数据。

```powershell
$app = '.ai-work/dev/target/release' # 与 -BuildDir .ai-work/dev 对应
$fw = (Resolve-Path "$app/fw.exe").Path
$env:FRAMEWEFT_STUDIO_WORK = (New-Item -ItemType Directory -Force -Path ".ai-work/check-$([guid]::NewGuid())").FullName
```

## 环境与入口

- 文档与随库工程可先在仓库根运行 `python tools/check_repo.py`。需要 Python 3.11+，只读本地文件。可在命令后追加解压后的目录，核对实际分发的相对链接、素材路径和已有的媒体指纹。
- 桌面自动化用 Node.js 和 `playwright-core`。可以运行 `npm install --prefix .ai-work/ui-tools playwright-core`，再在 PowerShell 设 `$env:PLAYWRIGHT_CORE = (Resolve-Path .ai-work/ui-tools/node_modules/playwright-core).Path`。脚本通过 WebView2 连接当前测试进程。
- 需要 FFmpeg 的开发脚本优先使用测试应用的 `bin` 或 `FRAMEWEFT_FFMPEG_DIR`，也可以把匹配的 `ffmpeg.exe` 与 `ffprobe.exe` 放在 PATH。需要额外输入的历史实验见[自备素材](#需要自备的素材)。

## 从哪一条开始

| 改动 | 最短验证 | 看什么 |
| --- | --- | --- |
| 时间、区间和变速 | `cargo test --locked -p frameweft-core` | 无需视频或 Windows。复查区间末帧、回放与定格 |
| 工作流与权限 | `python -B tests/studio_workflow.py $fw` · [局部授权](studio_scope.py) | [双标题任务](../examples/studio/headlines-task.json)漏一处时如何纠正，如何保住未选目标和未授权内容 |
| 人工交接与提案 | [逐目标检查](studio_task.py) · [混合修改](../docs/Mixed.md) · [收集工程](collection.py) | 保存、重开、局部采纳、补查，以及离线交接 |
| 同一对象与时段 | [关联](object_workflow.py) · [往返和定格](studio_span.py) · [换版](studio_versions.py) | 明确选中的位置、分段和另一稿是否相符 |
| 可直接运行的实拍 | `python -B tests/edit_controls.py $fw` · [机车号](../sample/机车号/README.md) | 错字、漏改、保护区误改和未读出的帧分开记录 |
| 画面还原 | [实拍](../docs/Field.md) · [车辆和木纹](../docs/RestorationQuality.md) · [修复检查](../docs/RepairReview.md) | 按对应页面取片和复现。检查原速、最差帧、上一稿保留区 |
| 桌面操作 | [桌面脚本](studio_ui.ps1) · [运行方法](../docs/Build.md#核对离线工作流与画面) | 使用独立数据目录，按所改路径检查预览、取消、应用和重开 |
| 播放和导出 | [性能条件](../docs/Playback.md) · [中断后继续](../docs/Editions.md#中断后继续交付) | 首次定位、附近回看和导出回读分别核对 |

## 源码包里的工程与媒体

便携版提供「机车号」「海岸手记」「流光」。源码包另带以下测试输入，解压后保持 `sample` 的相对目录即可。Studio 脚本默认在 `.ai-work/studio-tests` 下工作。用上方命令另设目录时，在同一个终端先跑 `studio_span.py`，再用桌面脚本打开生成的 `repeat.fw`。

| 需要覆盖的行为 | 工程与入口 |
| --- | --- |
| 工程重开、图层、时间轴和配音 | [向海而行](../sample/向海而行.fw)与[灯塔归港](../sample/灯塔归港.fw)引用同一目录的源片和[潮声](../sample/潮声.wav)。[多语言测试](../src/multilingual/review.rs)用这段声音模拟已录好的配音 |
| 跟踪、图层移位与模板 | 在[平移前](../sample/分层与模板/平移前.fw)和[平移后](../sample/分层与模板/平移后.fw)比较选区。在[提取前](../sample/分层与模板/提取前.fw)和[提取后](../sample/分层与模板/提取后.fw)核对三个文字层。见[视觉检查](vision.py) |
| 运动文字和透视 | [潮汐图志](../sample/潮汐图志/潮汐图志.fw)供[运动文字](moving_text.rs)与[平面](plane.rs)测试使用 |
| 分组审阅 | 用[逐浪](../sample/逐浪/逐浪.fw)检查运动主体。将[审阅起点](../sample/逐浪/审阅起点.fw)与[寻潮提案](../sample/逐浪/寻潮.fwp)配对，按[审阅指南](../docs/Review.md)核对部分采纳 |

## 需要自备的素材

历史脚本沿用各自的工作目录。这里只列仍用于生成测试输入的文件。先读脚本头部和输出位置，避免覆盖本机已有工程。仓库不自动获取外部实拍。

- [主体跟踪](vos_bench.py)从 `.ai-work/deep/vos/` 读取三个无声视频流。将 NOAA 的[深海鱼](https://commons.wikimedia.org/wiki/File:Ex1402-dive11_fish.webm)、Truem 的[帝王蝶](https://commons.wikimedia.org/wiki/File:Monarch_butterfly_1.webm)和 Роман Рябенко 的[熊蜂](https://commons.wikimedia.org/wiki/File:Bumblebee_on_flowers.webm)分别放为 `noaa.webm`、`monarch.webm` 和 `bee.webm`。生成的 `wing.mp4` 与 `nectar.mp4` 也是分镜用例的输入。
- [生成运动样片](make_motion.py)从 `.ai-work/motion/noaa.webm` 生成 `camera.mp4`。[平面实验](planar_scene.py)和[分镜定位](scene_source.py)会读取这段片。分镜实验还用到 Quahadi 的[列车进站](https://commons.wikimedia.org/wiki/File:ICE_arrival_at_N%C3%BCrnberg_Hauptbahnhof_105125.webm)，路径为 `.ai-work/deep/plane/ice.webm`。
- [分割笔画](vos_paint.py)、[补底](lift_scene.py)和[本机分镜复查](scene_quality.py)需要各自的已准备输入。权重装配见[可选本机模型](../docs/Build.md#可选本机模型)。记录哪些输入是手工给定的，哪些是系统自行定位的。

报告注明实际构建、输入、重现步骤、第一处失败、核对范围与未测部分。同机换目录、异机交接和独立审片分别记结果。
