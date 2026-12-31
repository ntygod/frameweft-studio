<h1 align="center">
  <img src="art/mark.png" width="44" height="44" alt=""> Frameweft
</h1>

<p align="center"><strong>Turn text and graphics in a finished video into layers you can edit again.</strong></p>
<p align="center">
  <a href="README.md">简体中文</a> ·
  <a href="#build-from-source">Build</a> ·
  <a href="#try-studio">Try Studio</a> ·
  <a href="CONTRIBUTING.md#contributing-in-english">Contribute</a>
</p>

<p align="center">
  <a href="https://github.com/ntygod/frameweft-studio/actions/workflows/ci.yml"><img alt="Build, sample projects and video checks" src="https://github.com/ntygod/frameweft-studio/actions/workflows/ci.yml/badge.svg?branch=main"></a>
  &nbsp; Windows x64 · Rust · <a href="LICENSE">GPLv3+</a>
</p>

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/images/locomotive-45.png">
  <img src="docs/images/locomotive.webp" width="100%" alt="Real footage of a locomotive. Synchronized crops show the original 31042, the first edit 31842 and the second edit 31852.">
</picture>

**The project is gone. You have the MP4 and a second revision to make.** The number on this train was filmed in the scene. Change the `0` to an `8`, then change the next digit from `4` to `5`. The second edit reuses the track and keeps the `8` from the first pass.

[Frame 45](docs/images/locomotive-45.png) · [Projects](sample/机车号/) · [Reproduce the edit](#verify-the-second-edit) · [Credits](THIRD_PARTY.md#仓库中的样片)

## Build from source

**0.1.0 is in development. This repository currently ships source and sample projects only.** The desktop UI and most of the documentation are in Chinese. Basic editing, preview and export run locally without a model or API key.

On Windows 10/11 x64, install [PowerShell 7](https://github.com/PowerShell/PowerShell/releases), [Rust via rustup](https://rustup.rs/), [w64devkit 2.12.1](https://github.com/skeeto/w64devkit/releases/tag/v2.12.1) and the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/). Add w64devkit's `bin` to your session PATH so `gcc` and `windres` are available. In PowerShell, select the GNU host toolchain and build both executables.

```powershell
git clone https://github.com/ntygod/frameweft-studio.git
cd frameweft-studio
$env:RUSTUP_TOOLCHAIN = '1.101.0-x86_64-pc-windows-gnu'
rustup toolchain install $env:RUSTUP_TOOLCHAIN --profile minimal
./tools/build.ps1 -DownloadMedia -BuildDir .ai-work/dev
$app = (Resolve-Path .ai-work/dev/target/release).Path
& "$app/Frameweft.exe"
```

The first build fetches locked Cargo dependencies. `-DownloadMedia` downloads a pinned ~60 MiB FFmpeg archive from Gyan and checks its hash, C structure layout and runtime files. To use an existing distribution, replace the switch with `-FFmpegDir PATH_TO_MATCHING_BIN`. See the [build guide](docs/Build.md) and [FFmpeg source build](tools/open/README.md).

For just the [portable Rust core](crates/frameweft-core/), run `cargo test --locked -p frameweft-core` from the repository root. It also runs on Linux, without the desktop or media libraries.

## Try Studio

1. On the start screen choose **示例工程** (sample projects) and **晚风码头**. The playhead lands on frame 48.
2. Double-click the sign, replace **晚风码头** with **星河渡口** and press <kbd>Ctrl</kbd> + <kbd>Enter</kbd>.
3. Check frames 16, 48 and 80. Only the middle sign should change. Use <kbd>O</kbd> to compare with the source and <kbd>Ctrl</kbd> + <kbd>Z</kbd> to undo.

The sample has an editable layer ready. For a new shot, [pick a line on a clear frame](sample/流光/README.md#晚风码头) and check the track and any foreground occlusion before applying.

![Studio showing the original angled BIENVENIDOS sign on a boat and a front view of the proposed lettering 欢迎登船.](docs/images/boat.png)

Edit in a [front view](docs/Surface.md) and check perspective in the original shot. Frame from *El Fuente*, © Netflix, Inc., [CC BY 4.0](THIRD_PARTY.md#仓库中的样片). [48-frame check](docs/Field.md#桌面编辑后用命令行重开).

| Goal | Guide |
| --- | --- |
| Replace artwork or a video on a moving screen | [Surfaces](docs/Surface.md) · [Screens](docs/Screens.md) |
| Keep foreground objects in front of a replacement | [Occlusion](docs/Foreground.md) · [Transparency](sample/流光/README.md) |
| Hand off a project or update a new cut | [Collect media](docs/Collection.md) · [Recuts](docs/Editions.md) |
| Propose changes for a person to review | [Python and TypeScript](docs/Workflow.md) · [MCP](docs/Agent.md) · [Review](docs/Review.md) |

## Verify the second edit

Studio and `fw` share one Rust engine. From the repository root, use Python 3.11+ and the `$app` variable above. This check uses the standard library and the included client.

```powershell
python -B tests/field_prints.py "$app/fw.exe"
```

The [script](tests/field_prints.py) starts with `train.mp4`. A person supplied the [four corners at frame 45, original text and time span](tests/field_prints.json). It checks frames 15–69 individually. Only digit three may change in the first pass and only digit four in the second. It also compares the other 35 frames to the source. Open `train/measurements.json` under the printed output directory or reopen the resulting projects.

**Watch the shot at normal speed, too.** Pixel checks can verify where a change occurred. Font fit, fast motion, reflections and backgrounds never visible in the source may still need correction. [Field results](docs/Field.md) · [Quality limits](docs/RestorationQuality.md) · [Performance](docs/Playback.md)

## Get involved

[Report a problem](https://github.com/ntygod/frameweft-studio/issues/new/choose) with a shareable example, frame number and expected result. Keep client footage, credentials and private projects out of public reports. [Report vulnerabilities privately](SECURITY.md).

[Contributing](CONTRIBUTING.md#contributing-in-english) · [Architecture](docs/Architecture.md) · [Development plan](docs/DevelopmentPlan.md#任务表) · [Code of conduct](CODE_OF_CONDUCT.md) · [GPL-3.0-or-later](LICENSE) · [Third-party notices](THIRD_PARTY.md)
