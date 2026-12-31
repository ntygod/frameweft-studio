<h1 align="center">
  <img src="art/mark.png" width="44" height="44" alt=""> Frameweft
</h1>

<p align="center"><strong>把成片里的文字和图形变回可编辑图层。</strong></p>
<p align="center">
  <a href="README.en.md">English</a> ·
  <a href="#从源码运行">从源码运行</a> ·
  <a href="docs/Studio.md">Studio</a> ·
  <a href="docs/README.md">文档</a> ·
  <a href="CONTRIBUTING.md">贡献</a>
</p>

<p align="center">
  <a href="https://github.com/ntygod/frameweft-studio/actions/workflows/ci.yml"><img alt="构建、工程与实拍检查" src="https://github.com/ntygod/frameweft-studio/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  &nbsp; Windows x64 · Rust · <a href="LICENSE">GPLv3+</a>
</p>

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/images/locomotive-45.png">
  <img src="docs/images/locomotive.webp" width="100%" alt="实拍机车经过车站。下方同步放大原片 31042、第一稿 31842 和第二稿 31852。第二次只动第四位。">
</picture>

**只剩一条 MP4，客户又要改一次。** 车头的号码已经印在画面里。第一稿把 `0` 换成 `8`，第二稿把旁边的 `4` 换成 `5`。第二次复用同一条运动轨迹，前一稿的 `8` 留在原位。

[放大第 45 帧](docs/images/locomotive-45.png) · [对照工程](sample/机车号/README.md) · [复现实测](#验证第二稿) · [素材署名](THIRD_PARTY.md#仓库中的样片)

## 从源码运行

**0.1.0 开发中，目前公开源码与练习工程。** GitHub 的 Download ZIP 是源码。基础编辑、预览和导出在本机运行，无须模型或 API 密钥。

在 Windows 10/11 x64 安装 [Rust GNU 与 w64devkit](docs/Build.md#构建桌面与命令行)、PowerShell 7 和 [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)。在 PowerShell 运行以下命令。`-DownloadMedia` 会从 Gyan 下载约 60 MiB 的固定版 FFmpeg，核对归档、头文件布局与运行库。首次构建还要获取 Rust 依赖。

```powershell
git clone https://github.com/ntygod/frameweft-studio.git
cd frameweft-studio
./tools/build.ps1 -DownloadMedia -BuildDir .ai-work/dev
$app = (Resolve-Path .ai-work/dev/target/release).Path
& "$app/Frameweft.exe"
```

已有媒体库可[指定本地目录](docs/Build.md#使用已有媒体库)，也可[从源码重建 FFmpeg](tools/open/README.md)。只试时间线、变速和对象计算时，在仓库根运行 `cargo test --locked -p frameweft-core`，可以单独在 Linux 上运行[纯 Rust 内核](crates/frameweft-core/README.md)。

## 在 Studio 里试一次

1. 在启动页选择「示例工程」中的「晚风码头」，播放头停在第 48 帧。
2. 双击招牌，把「晚风码头」改成「星河渡口」，按 <kbd>Ctrl</kbd> + <kbd>Enter</kbd> 应用。
3. 回看第 16、48、80 帧，只有中间那次出现应改变。按 <kbd>O</kbd> 对照原片，按 <kbd>Ctrl</kbd> + <kbd>Z</kbd> 撤销。

练习已准备好文字层。带自己的片子时，从[原片上选一行字](sample/流光/README.md#晚风码头)，在清晰的一帧确认范围，再检查跟踪、笔画边缘和前景。

![Studio 正视编辑实机截图。上方定位船头倾斜的 BIENVENIDOS，下方在正视图排版「欢迎登船」。](docs/images/boat.png)

在[正视图](docs/Surface.md)里排版，回到镜头检查透视。上图来自 *El Fuente*，© Netflix, Inc.，[CC BY 4.0](THIRD_PARTY.md#仓库中的样片)。[查看这次 48 帧检查](docs/Field.md#桌面编辑后用命令行重开)。

| 接下来想做什么 | 从这里开始 |
| --- | --- |
| 换招牌、贴图或屏幕里的视频 | [表面编辑](docs/Surface.md) · [屏幕换源](docs/Screens.md) |
| 让前景仍然挡在新图层前面 | [保护经过的人或车](docs/Foreground.md) · [分离透明图案](sample/流光/README.md) |
| 把改动交给同事或带到重剪版 | [收集工程与素材](docs/Collection.md) · [重剪与多版本](docs/Editions.md) |
| 用程序起草，让剪辑师决定采纳 | [Python、TypeScript](docs/Workflow.md) · [MCP](docs/Agent.md) · [审阅提案](docs/Review.md) |

## 验证第二稿

Studio 和命令行 `fw` 共用 [Rust 编辑引擎](src/AGENTS.md)。用 Python 3.11+ 从随仓库提供的实拍片重新建层并改两次。脚本只用标准库和随附客户端，沿用上面的 `$app`。

```powershell
python -B tests/field_prints.py "$app/fw.exe"
```

[这段检查](tests/field_prints.py)从 `train.mp4` 开始，使用[人工给定的第 45 帧四角、原号和时段](tests/field_prints.json)。第 15 至 69 帧逐帧核对，第一稿只允许第三位变化，第二稿只允许第四位变化。最后比较时段外的 35 帧。查看脚本输出目录里的 `train/measurements.json`，或打开生成的工程继续改。

**看结果时仍要回放。** 改对范围并不能证明字形自然。快速运动、细小文字、遮挡和从未露出的背景可能需要手修。抽查只覆盖取样帧。[实拍结果与失败案例](docs/Field.md) · [画质边界](docs/RestorationQuality.md) · [性能条件](docs/Playback.md)

## 参与项目

[报告问题](https://github.com/ntygod/frameweft-studio/issues/new/choose)时，优先用公开样片，写明帧号、操作和预期。请勿公开上传客户工程、凭据或未授权的素材。涉及安全或隐私的缺陷请[私下报告](SECURITY.md)。

[贡献指南](CONTRIBUTING.md) · [架构](docs/Architecture.md) · [开发任务表](docs/DevelopmentPlan.md#任务表) · [行为准则](CODE_OF_CONDUCT.md) · [GPL-3.0-or-later](LICENSE) · [第三方组件与素材](THIRD_PARTY.md)
