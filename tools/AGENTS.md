# 构建、媒体库和打包

使用 PowerShell 7，从仓库根执行。当前工具链与运行条件见 [Windows 构建](../docs/Build.md)和 [OpenBuild](open/README.md)。先核对 `rustc -vV` 的主机为 `x86_64-pc-windows-gnu`，以及 w64devkit、WebView2 和实际使用的媒体库。

## 用独立目录构建

[build.ps1](build.ps1) 构建 `Frameweft.exe` 与 `fw.exe`。例如已有兼容便携包时，将 `$portable` 设为解压后含 `bin` 的目录，在本次任务目录中构建

```powershell
$build = '.ai-work/local-check/windows'
./tools/build.ps1 -Portable $portable -BuildDir $build
$app = (Resolve-Path "$build/target/release").Path
$fw = Join-Path $app 'fw.exe'
```

根据输入选择 `-Portable`、`-FFmpegDir`、`-BuiltMedia` 中的一种。需联网获取固定开发依赖时单独选 `-DownloadMedia`，脚本会先校验压缩包和 C 布局。省略时只构建应用，测试媒体路径前确认运行库实际来源。`-Test` 运行脚本列出的 Rust 测试，桌面和实拍用例按[测试索引](../tests/README.md)另选。比较两次构建时保留旧输出。

## 涉及媒体或分发时

- [媒体接口](../src/av.rs)依赖特定共享库布局。更新 FFmpeg 要用匹配头文件重新核对 [av-layout.c](av-layout.c) 与[布局记录](av-layout.txt)，检查解码、色彩转换、音频和导出。核对 [restore-runtime.ps1](restore-runtime.ps1) 使用的[运行库清单](runtime.sha256)或 [OpenBuild 清单](open/runtime.sha256)，不要混装。
- [package.ps1](package.ps1) 的 `$workflowFiles` 决定随应用提供的指南和辅助文件，`$inputs` 选取源码包内容。[stage-example.ps1](stage-example.ps1) 的练习清单供两者共用。增删文件要检查包内链接、素材、许可与校验清单，避免带入本机数据。
- 在 Git 仓库中正式打包要求干净工作区，`-ArchiveSource` 只归档指定修订中的文件。工作区有改动时可在任务目录单独验证清单与包内路径，说明验证范围。不要为了通过打包检查擅自提交、隐藏或丢弃已有改动。
