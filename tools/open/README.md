# Frameweft 0.1.0 · OpenBuild

GitHub 的 **Download ZIP** 是项目源码快照。下文提到的配套源码包由 `package.ps1 -ArchiveSource` 单独生成，额外包含构建输入。首次从 GitHub 试用时，可走[开发版快速构建](../../docs/Build.md#从-github-检出后首次运行)。希望自己编译媒体库时继续阅读本页。

这条 Windows x64 构建路径保留相同的 Rust 编辑器、WebView2 界面、CLI 和 MCP。FFmpeg 七个共享库、ffmpeg 和 ffprobe 由同一组源码生成，不需要原便携版或 Gyan 二进制。0.1.0 的设置与恢复副本位于 `%LOCALAPPDATA%\Frameweft-0.1`。请与旧版分开解压。

## 从源码启动

PowerShell 7.4+，Windows x64。先安装或解压 Rust 1.101.0 的 x86_64-pc-windows-gnu 工具链与 [w64devkit 2.12.1](https://github.com/skeeto/w64devkit/releases/tag/v2.12.1)（GCC 16.2、CMake 4.5.1、Ninja 1.13.2），让 cargo、rustc、gcc、windres 在 PATH 可用。需有系统 WebView2 Runtime。命令从应用源码根目录运行。

如果有配套的解压程序，直接执行以下命令即可重建 Rust 应用。脚本按 `tools/open/runtime.sha256` 校验九个媒体文件，并复制「海岸手记」「流光」和「机车号」到程序目录。其余[测试工程](../../tests/README.md#源码包里的工程与媒体)保留在源码包中。把下例路径换成实际程序目录。

```powershell
./tools/build.ps1 -Portable ../Frameweft-Open
& ./.ai-work/deep/windows-open/target/release/Frameweft.exe
```

**核对重建结果。** 在同一份源码、锁文件和工具链下，分别比较两个未签名程序。构建脚本固定链接时间戳，并将 crates.io 和随包注册表的缓存路径映射到同一个目录，避免编译时把不同的目录编号写进错误定位信息。

```powershell
$rebuilt = '.ai-work/deep/windows-open/target/release'
foreach ($file in 'Frameweft.exe', 'fw.exe') {
    $expected = (Get-FileHash "../Frameweft-Open/$file").Hash
    $actual = (Get-FileHash "$rebuilt/$file").Hash
    if ($actual -ne $expected) { throw "$file differs ($actual vs $expected)" }
    Write-Output "$file $actual"
}
```

这项比较只覆盖应用程序。媒体库按各自清单核验。上面的 `-Portable` 命令复用已有媒体库，完整重建方法见下文。

**从上游源码重建所有媒体组件**还需 Git for Windows（本次为 2.56.1.windows.2，提供 Bash 与 GNU 用户工具）、64 位 CPython 3.13（本次为 3.13.18，仅运行 Meson 构建 dav1d）、支持 xz 和 zstd 的 Windows tar。无需 pip。下面假定 w64devkit 已解压到相邻目录，Python 在 PATH，Git 来自标准的 cmd 目录。也可显式传入 `-GitRoot` 和 `-Python`。请选择空的、路径短且无空格的 ASCII 编译目录。这个限制只涉及上游编译工具。

```powershell
$work = '.ai-work/deep/openbuild'
$cache = 'sources/media'
pwsh -NoProfile -File ./tools/open/build-media.ps1 -Cache $cache -W64 ../w64devkit -Work $work -Jobs 12 -Fetch
if ($LASTEXITCODE) { throw 'Media build failed' }
./tools/build.ps1 -BuiltMedia "$work/runtime"
& ./.ai-work/deep/windows-open/target/release/fw.exe engines
```

`-Fetch` 仅下载锁文件列出且缺少的构建输入。源码 ZIP 已含九份未修改的源码归档，首次通常只需获取 [GNU Make](https://packages.msys2.org/package/make) 4.4.1-3 与 [NASM](https://packages.msys2.org/package/mingw-w64-x86_64-nasm) 3.02-1 两个 MSYS2 工具包。先按 `tools/open/sources.json` 中的文件名将这两个包放进缓存即可省略 `-Fetch`，离线重建。纯 Git 工作树没有 `sources/`，可传入独立缓存目录，按 Cargo.lock 准备 Rust 依赖。脚本不安装工具或修改系统配置。

源码 ZIP 的 `sources/cargo` 按 Cargo.lock 提供 [Cargo 本地注册表](https://doc.rust-lang.org/cargo/reference/source-replacement.html#local-registry-sources)。只含本次 Windows 目标实际需要的 146 个原始 crate 包及跨平台解析所需的锁定版本索引记录。构建脚本检测到该目录后自动使用离线模式。随附 `sources/Rust.tsv` 和 WebView2 声明。开发工具链、Windows SDK/系统组件、其它目标平台的依赖和硬件驱动需自行准备。Rust 依赖中的 WebView2 加载器仍为微软提供的 SDK 文件。

## 构建边界

- 媒体输入由 `sources.json` 固定下载地址和 SHA-256。FFmpeg 9.1 来自 [74e4393595](https://github.com/FFmpeg/FFmpeg/commit/74e4393595cf2b5857f0da925c4e0dd74ea306e5)，保留内建本地解复用与解码、音频重采样、代理及应用用到的滤镜、复用器和编码器。完整开关见 `ffmpeg.sh`，生成的配置头见 `sources/reference`。桌面与命令行共用相同 DLL。进程内 ABI 对照 `tools/av-layout.c` 和 `tools/av-layout.txt`。
- 外部库从源码静态链接到 FFmpeg 的 DLL。x264 0.165.3223（0480cb0）仅构建 8 位，x265 4.2 仅构建 10 位，符合当前 H.264 与 10 位 HEVC 输出选择，保留 10 位 4:4:4 无损编码选项。无损针对送入编码器的像素，前面的颜色转换仍会取整。保留 AAC、PCM、AV1 软件解码、D3D11VA、NVDEC、NVENC。使用 [nv-codec-headers n13.0.19.0](https://github.com/FFmpeg/nv-codec-headers/releases/tag/n13.0.19.0)，上游标注 Windows 驱动最低 570.0，是否能硬编还取决于设备、分辨率与格式。
- zimg 3.0.6 的 x86 优化分文件编译，保留运行时指令集选择。Rubber Band 4.0.0 使用上游单编译单元、内置 FFT 和 BQ 重采样。zlib 1.4 同时为 NASM 在构建期提供临时 DLL，应用只用静态库。dav1d 1.6.0 使用 Meson 1.9.2。没有修改第三方源码。自有 CMake、pkg-config 描述、编译参数与 Windows 临时文件名适配都在 `tools/open`。日志只保存在工作目录，重建后用该次的 `runtime/runtime.sha256` 校验。不同工具链和编译目录可能使二进制散列不同。
- 删去网络协议、外部采集设备和大量额外滤镜，保留硬件能力检测需要的 lavfi 输入。没有 libass、libplacebo、独立 Opus 编码器、外部字幕烧录器、AV1 软件编码器或 Whisper 滤镜。编辑器的字幕排版、API 语音服务和本地混音不依赖这些选项。其它软件直接调用随包 FFmpeg、特殊格式和异常文件的表现可能有差异。
- 二进制附上原许可、编译信息及 PE 导入表。自有代码为 GPL-3.0-or-later。FFmpeg 开启 GPL 和 version3，禁用 nonfree。具体组件与再分发边界见 THIRD_PARTY.md。没有随包分发显卡驱动或提供专利许可。

## 重新组装

要生成本地程序 ZIP，在完成上述源码构建后使用下列命令。配套源码 ZIP 已包含 Microsoft 加载器的原版声明，脚本校验声明与锁定 crate 里的加载器后即可离线组装。纯 Git 工作树可传 `-WebViewNotices ../Frameweft-Open/licenses/WebView2` 复用已校验的同版本声明，或传 `-WebViewPackage`，对应的 NuGet 文件见 [Microsoft.Web.WebView2 1.0.3650.58](https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3650.58)。两种方式都需要 Rust 文档中的许可与标准库版权页。直接运行已编译程序无需重新组装。若构建时传入 `-BuildDir`，打包时也传同一路径。使用外部 Cargo 本地注册表时，可将 `-Registry` 指向包含 `index` 和 crate 归档的目录。

```powershell
$argsOpen = @{
    Out = '.ai-work/deep/open-package'
    OpenWork = $work
    # 仅在没有配套 sources/WebView2 时启用下一行
    # WebViewPackage = '../Microsoft.Web.WebView2.1.0.3650.58.nupkg'
    RustDoc = "$(rustc --print sysroot)/share/doc/rust"
    MinGWLicense = '../w64devkit/COPYING.MinGW-w64-runtime.txt'
}
./tools/package.ps1 @argsOpen
```

在干净的 Git 工作树生成源码归档时，另加 `-ArchiveSource -SourceCache $cache -CargoHome $env:CARGO_HOME`，其中 CargoHome 指向备妥本次锁定依赖和 crates.io 稀疏索引的 Cargo 目录。只写入通过校验的公开归档和索引行。
