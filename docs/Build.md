# Windows x64 重建 Frameweft 0.1.0

## 选择媒体构建

使用 OpenBuild 或希望自行编译 FFmpeg 时，从 [OpenBuild 重建说明](../tools/open/README.md) 开始。该目标使用 `.ai-work/deep/windows-open`，有配套源码包时支持离线构建 Rust 依赖。以下说明也包含原 Gyan 目标的复建步骤。构建和打包可以同时传入 `-BuildDir .ai-work/local-release`，将编译产物、元数据和源码包临时文件与其他版本隔离。

## 构建桌面与命令行

`tools/build.ps1` 还会把「海岸手记」「流光」和[实拍机车号](../sample/机车号/README.md)放到程序旁的 `sample` 目录。前两组包含合成素材和项目图形。实拍通过「打开工程」进入 `sample/机车号/31042.fw`。基础编辑不依赖示例。要自行测试，请将改动另存到构建目录之外。

使用 PowerShell 7，Windows 10/11 x64。这个版本采用 Rust/Cargo 1.101.0（rustc 4fe83d837），主机为 `x86_64-pc-windows-gnu`，配合 [w64devkit 2.12.1](https://github.com/skeeto/w64devkit/releases/tag/v2.12.1) 的 GCC 与 windres。将 Rust GNU 工具链和 w64devkit 的 bin 放入 PATH，用 `rustc -vV` 检查 host。桌面运行需要 WebView2 Runtime。build.rs 在 Windows 用 D3DCompiler 编译六个 HLSL 内核并嵌入图标和版本。无需前端编译器、Python、模型或服务密钥。

### 从 GitHub 检出后首次运行

仓库公开的是源码和练习工程。首次使用可让脚本准备匹配的媒体库。从仓库根目录执行。若已经配置好对应的 GNU 工具链，可省略安装步骤。以下变量只影响当前终端。

```powershell
$env:RUSTUP_TOOLCHAIN = '1.101.0-x86_64-pc-windows-gnu'
rustup toolchain install $env:RUSTUP_TOOLCHAIN --profile minimal
rustc -vV
Get-Command gcc, windres
./tools/build.ps1 -DownloadMedia -BuildDir .ai-work/dev
$release = (Resolve-Path .ai-work/dev/target/release).Path
& "$release/fw.exe" --version
& "$release/fw.exe" engines
& "$release/Frameweft.exe"
```

`-DownloadMedia` 明确允许从 [Gyan](https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-full_build-shared.7z) 获取约 60 MiB 的开发用 FFmpeg 9.1 压缩包，存入本次构建目录的 `media` 子目录。[准备脚本](../tools/prepare-media.ps1)先检查[锁定的 SHA-256](../THIRD_PARTY.md)，再用 Windows 自带的 tar 解包，编译 C 探针并对照 SDK 布局。构建脚本还会逐一核对应用所用的九个媒体文件。重复构建会使用已验证的归档。应用启动后可断网试用。

若已单独取得该压缩包，在有 GCC 和 windres 的终端执行下面的命令。把归档路径换成本地文件。

```powershell
$bin = ./tools/prepare-media.ps1 -Archive ../ffmpeg-9.1-full_build-shared.7z -Destination .ai-work/dev/media
./tools/build.ps1 -FFmpegDir $bin -BuildDir .ai-work/dev
```

### 使用已有媒体库

在源码根目录运行。以下假定同级目录中已有解压后的兼容便携版 `Frameweft`。

```powershell
./tools/build.ps1 -Portable ../Frameweft
$release = '.ai-work/deep/windows/target/release'
& "$release/fw.exe" --version
& "$release/fw.exe" engines
& "$release/Frameweft.exe"
```

若未取得便携版，将 [固定的 Gyan 归档](https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-full_build-shared.7z) 校验后解压，用 `./tools/build.ps1 -FFmpegDir ../ffmpeg-9.1-full_build-shared/bin` 替代首行。第三方输入见 [依赖与来源](../THIRD_PARTY.md)。如使用自备工具链目录，可加 `-Toolchain` 指向包含 `rustup`、`cargo`、`w64devkit` 三个子目录的根。首次构建需取得 Cargo.lock 中的依赖。预先用 `cargo fetch --locked --target x86_64-pc-windows-gnu` 填好缓存后可设置 `$env:CARGO_NET_OFFLINE='true'` 离线构建。

脚本执行 `cargo build --release --locked --bin Frameweft --bin fw`，从锁定的 webview2-com-sys 复制 x64 加载器。`tools/restore-runtime.ps1` 仅恢复 `tools/runtime.sha256` 指定的两个工具和七个 DLL。不指定媒体来源时只编译程序。切换 Gyan 和 OpenBuild 时使用不同的 `-BuildDir`。更换 ABI 前需同步更新版本检查、`src/av.rs`、`src/av/scale.rs` 和 `src/pcm.rs` 的布局，不能仅改 DLL 名称。用以下命令对照上游公开头文件，正常时 Compare-Object 无差异。

```powershell
$ff = '../ffmpeg-9.1-full_build-shared'
gcc -I "$ff/include" tools/av-layout.c -o .ai-work/deep/windows/av-layout.exe
Compare-Object (Get-Content tools/av-layout.txt) (& ./.ai-work/deep/windows/av-layout.exe) -SyncWindow 0
```

### 排查启动问题

| 现象 | 先检查 |
| --- | --- |
| 提示 Rust host 不符 | 用 `rustc -vV` 检查 host。只给 MSVC 安装 GNU target 不会切换 host |
| 找不到 `windres`、`gcc` | 将解压的 w64devkit 的 `bin` 放入本次会话的 PATH，重新执行 `Get-Command` |
| 下载或解包失败 | 使用上面的 `-Archive`，或用 7-Zip 解压已核对的文件后传 `-FFmpegDir`。校验失败时核对文件来源和版本 |
| 找不到媒体库、声音或画面 | 在同一目录运行 `fw.exe engines`，核对 `bin` 与运行库清单。检查是否遗留指向另一套库的 `FRAMEWEFT_FFMPEG_DIR` |
| CLI 正常但窗口未出现 | 确认系统有 WebView2 Runtime，且 `WebView2Loader.dll` 与桌面程序在一起 |

## 核对离线工作流与画面

[从成片建层和换版](Studio.md)与[重剪演示](../sample/海岸手记/README.md)只需随包素材。[脚本交接示例](Workflow.md#在脚本桌面和-agent-间交接)连接本机桌面、CLI 和受限 MCP 会话。使用自备素材检查重剪定位时，通过[重剪示例](../examples/compare_sources.rs)对照两个工程各自的第一条视频或图片。有多条素材时按[换版协议](Workflow.md#本机换版协议)明确指定原片。

在源码目录里[按改动选择验证](../tests/README.md)。客户端示例只使用标准库。下列 Studio 用例默认把输出写到 `.ai-work/studio-tests`，也可通过 `FRAMEWEFT_STUDIO_WORK` 指定本次目录。生成往返工程和打开它时用同一个目录。`direct_text.py` 与 `reference_views.py` 另外需要 NumPy 和 OpenCV，桌面检查需要 Node.js 和 `playwright-core`，可通过 `PLAYWRIGHT_CORE` 指定模块路径。

```powershell
$app = '.ai-work/dev/target/release' # 换成当前构建的实际输出目录
$fw = (Resolve-Path "$app/fw.exe").Path
$env:FRAMEWEFT_STUDIO_WORK = (New-Item -ItemType Directory -Path ".ai-work/check-$([guid]::NewGuid())").FullName
python -B -X utf8 tests/object_workflow.py $fw
python -B -X utf8 tests/studio_workflow.py $fw
python -B -X utf8 tests/studio_scope.py $fw
python -B -X utf8 tests/studio_task.py $fw
python -B -X utf8 tests/studio_span.py $fw
python -B -X utf8 tests/studio_versions.py $fw
python -B -X utf8 tests/reference_views.py $fw
python -B -X utf8 tests/direct_text.py $fw
./tests/studio_ui.ps1 -App $app -Case moving -Sample moving
./tests/studio_ui.ps1 -App $app -Case objects -Sample headlines
./tests/studio_ui.ps1 -App $app -Case preserve -Sample scene
```

## 最小测试和资源

构建时加 `-Test` 可跑工作区的 Rust 库和 `client`、`dialogue`、`edit_core`、`retime`、`objects`、`frame_set`。用例读取本地生成的数据、「海岸手记」和 `sample/潮声.wav`。源码包另含[工程和媒体用例](../tests/README.md#源码包里的工程与媒体)。标有 ignore 的媒体或服务回放依赖特定开发素材，不随源码分发。retime 的 `temporal_error` 需用 `FW_MOTION_INPUT` 指定有运动的授权视频，`sample_blocks_are_seek_invariant` 需用 `FW_PCM_INPUT` 指定含变速与音轨的工程。日常检查可将 `FRAMEWEFT_DATA` 指向空的临时目录，用自己的视频手动框选改字、保存，再用 `fw export` 导出。浏览器配置、机器缓存和 Cargo 元数据无需分发。

跨镜头替换与镜头锐度的可重复实验见[画面编辑与接口](Restore.md)。实验脚本只使用生成的测试图案和仓库图标，Python 与 OpenCV 仅用于这些实验。

## 可选本机模型

基础编辑不用下载权重。测试分割、文字识读与补绘时，给开发构建留一份独立副本。以下示例使用已构建的 Windows 程序和含 NumPy、ONNX 1.19.1 的 Python。首次装配会下载脚本中指定的依赖。已有完整缓存时给各脚本加 `-Offline`。

```powershell
$app = '.ai-work/dev/target/release' # 换成当前构建的实际输出目录
$py = (Get-Command python).Source
./tools/dev-vos.ps1 -App $app -Python $py
# 只装本次实验需要的功能
./tools/dev-ocr.ps1 -App $app -Python $py
./tools/dev-lama.ps1 -App $app -Python $py
& "$app/fw.exe" engines
```

[视频分割](../tools/dev-vos.ps1)先放置 ONNX Runtime 与 DirectML 所需文件。[文字识读](../tools/dev-ocr.ps1)和[局部补绘](../tools/dev-lama.ps1)共用该运行库，彼此独立。推理使用装配好的文件，转换步骤才用到 Python。保留工具生成的许可说明。分发脚本不收录这些可选模型。评测时记录实际后端、耗时和无权重对照，见[测试选取](../tests/README.md)。

## 组装本地便携包

可直接运行上面的 release。若要重新组装，使用新建的输出路径和与本次归档一致的第三方输入。FFmpeg 主项目源码可取自便携版 `licenses/FFmpeg`。[WebView2 NuGet 1.0.3650.58](https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3650.58) 使用原始 nupkg。下列命令假定已按文件名放到源码相邻位置。安装的 Rust 文档目录应含标准库版权页和 licenses。

```powershell
$inputs = @{
    Out = '.ai-work/deep/local-package'
    FFmpeg = '../ffmpeg-9.1-full_build-shared'
    FFmpegSource = '../Frameweft/licenses/FFmpeg/ffmpeg-74e4393595.tar.gz'
    WebViewPackage = '../Microsoft.Web.WebView2.1.0.3650.58.nupkg'
    RustDoc = "$(rustc --print sysroot)/share/doc/rust"
    MinGWLicense = '../w64devkit/COPYING.MinGW-w64-runtime.txt'
}
./tools/package.ps1 @inputs
```

如从干净的 Git 工作树组装，加 `-ArchiveSource` 同时生成带提交号的应用源码 ZIP。脚本记录输入校验值、实际构建信息与第三方声明。两个包都按[示例清单](../tools/stage-example.ps1)收录「海岸手记」「流光」「机车号」，不含本机工程、用户素材和测试会话。便携包附操作指南、客户端与示例。开发计划、测试和构建材料放在源码包。内嵌的脚本、样式、着色器和工作流模式固定为 LF 换行，Windows GNU 构建关闭了链接时写入的 PE 时间戳。工具链、依赖或其它构建参数变化仍可能影响文件散列。对外分发前还需按第三方清单核对对应源码。
