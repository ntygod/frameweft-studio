# Frameweft 0.1.0 第三方组件

Frameweft 自有代码按 [GPL-3.0-or-later](https://www.gnu.org/licenses/gpl-3.0.html) 提供，见 `LICENSE`。Windows x64 便携目录的 `VERSION.txt` 记录源码提交，`SHA256SUMS.txt` 覆盖除清单自身以外的文件。独立源码包提供应用的 Rust 源码、内嵌界面与资源、锁文件、构建和组装脚本。第三方组件各自保留原许可和声明。

## 仓库中的样片

- [机车号](sample/机车号/README.md)取自 Projjalm 的 [A WAG-9 changing track at Dum Dum Junction](https://commons.wikimedia.org/wiki/File:A_WAG-9_changing_track_at_Dum_Dum_Junction.webm)，源视频标注为 [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/)。练习片截取三秒，裁切画幅并转成无声 H.264。数字修改只存在于另外两份工程中。
  首页动图与第 45 帧对照来自三份练习工程的实际渲染。主画面展示第二稿，下面同步放大原片、第一稿和第二稿。帧号、跟踪框与数字标签供阅读使用，不写入工程。动图隔帧展示修改区间，首尾短暂停留。逐帧测量使用编码前的画面。

- [流光](sample/流光/README.md)包含招牌改字与透明图形的合成示例。启动页的示例预览图来自随程序提供的工程。
- [正视编辑截图](docs/images/boat.png)中船头画面来自 *El Fuente*（2013），© Netflix, Inc.，由 [Netflix Open Content](https://opencontent.netflix.com/) 按 [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) 提供。[原始船头镜头](https://s3.amazonaws.com/download.opencontent.netflix.com/ElFuente/Netflix_Boat_4096x2160_60fps_10bit_420.y4m)缩放并转换为练习片，Frameweft 在截图中标注了四角，另排中文和两条笔画。原画沿用该署名许可。使用此画面不表示原作者为项目背书。
- [海岸手记](sample/海岸手记/README.md)是随桌面构建复制的合成样片，包含原片、重剪版、图形和示例工程。可以用它复现问题，无需上传个人视频。
- 早期示例中的海岸、列车和港湾图稿由项目使用生成式图像工具制作。仓库中的 `tools/make_sample.py` 合成了画面运动、文字和环境音。
- `sample/逐浪` 中的游鱼与水面由 `tests/make_motion.py`、`tests/demo_motion.py` 等脚本制作。部分纹理取自 NOAA Okeanos Explorer 的 [Ex1402-dive11 fish.webm](https://commons.wikimedia.org/wiki/File:Ex1402-dive11_fish.webm)，经缩放、灰度处理后用于鱼鳞。原始素材标注为 [CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/)，原始 WebM 的 SHA-256 为 `e25df6d8186b8f332c134e981ae00a08746964f31edf9b422318a654625c4cbe`。
- `sample/潮汐图志` 的海图由 `tests/make_type.py` 绘制，坐标和航线为虚构示意。

## 应用内字体

三份字体依照 SIL Open Font License 1.1 提供，随包声明位于 `licenses/Fonts/`。应用不会向 Windows 安装字体。

- 界面使用 Inter 与 IBM Plex Mono，分别由 The Inter Project Authors 和 IBM Corp. 提供。源码声明在 `ui/fonts/Inter-OFL.txt` 和 `ui/fonts/Mono-OFL.txt`。
- 画面文字可选 Cinzel，由 The Cinzel Project Authors 提供。源码声明在 `src/compose/fonts/cinzel-OFL.txt`。仅在排版指定 Cinzel 且系统缺少该字体时使用内嵌文件，不加入自动匹配列表。

## OpenBuild 的媒体运行库

通过程序旁的 `VERSION.txt` 区分两种构建。标有 Frameweft-Open 的版本从 [FFmpeg 9.1 源码](https://github.com/FFmpeg/FFmpeg/commit/74e4393595cf2b5857f0da925c4e0dd74ea306e5) 和下表的源码构建，启用 GPL 和 version3，关闭 nonfree。未混入 Gyan 发行版文件。应用采用 GPL-3.0-or-later，第三方代码仍按各自条款使用。

| 编入的组件 | 来源与版本 | 随附声明 |
| --- | --- | --- |
| FFmpeg | 74e4393595，Windows x64，共享库与命令行程序 | 上游 LICENSE.md、GPL 与 LGPL 文本，构建报告为 GPL v3 or later |
| x264 | [Debian 原始上游归档](https://deb.debian.org/debian/pool/main/x/x264/) 0.165.3223，0480cb0 | GPL-2.0-or-later |
| x265 | [VideoLAN 4.2](https://download.videolan.org/pub/videolan/x265/) 归档 2b4402f3，包内 x265Version.txt 显示 4.2+1-e444744 | GPL-2.0-or-later |
| Rubber Band | [4.0.0](https://breakfastquay.com/rubberband/license.html) | GPL-2.0-or-later |
| zimg | [release-3.0.6](https://github.com/sekrit-twc/zimg/releases/tag/release-3.0.6) f819b14e | WTFPL v2 |
| zlib | [1.4](https://zlib.net/) | zlib |
| dav1d | [VideoLAN 1.6.0](https://download.videolan.org/pub/videolan/dav1d/1.6.0/) | BSD-2-Clause |
| nv-codec-headers | [n13.0.19.0](https://github.com/FFmpeg/nv-codec-headers/releases/tag/n13.0.19.0) e844e5b2 | 随各头文件保留 MIT 等原声明，仅用于驱动接口 |

便携包的 `licenses/FFmpeg` 收录原许可、头文件声明、build.txt、imports.txt 和校验值。配套源码 ZIP 的 `sources/media` 内含上述八个原始源码归档和 Meson 构建源码。固定输入、参数与编译步骤见 `tools/open`。GNU Make、NASM、编译工具链和系统运行时另备。MinGW-w64 及 winpthreads 声明和 [GCC 运行库例外](https://gcc.gnu.org/onlinedocs/libstdc++/manual/license.html) 见 `licenses/Rust/COPYING.MinGW-w64-runtime.txt` 与 `licenses/Rust/std/licenses/GCC-exception-3.1.txt`。未附显卡驱动。再分发前需核对[对应源码义务](https://ffmpeg.org/legal.html)、具体组件、目标市场及编解码专利等条件，未作法律许可认定。

## 完整版的 Gyan 运行库

以下只适用于使用 Gyan 归档构建的版本。

采用 [Gyan Windows 发行版](https://www.gyan.dev/ffmpeg/builds/) 的 [9.1 full shared](https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-full_build-shared.7z)，GPL v3，未修改上游二进制。[上游 SHA-256](https://www.gyan.dev/ffmpeg/builds/packages/ffmpeg-9.1-full_build-shared.7z.sha256) 为 `6bc6f09cd4379ed914489728044c1e0115861a9d47f7a1c07d71b8bec02708d7`。包内仅取 `bin` 下 ffmpeg、ffprobe 与七个 DLL。原生解码器直接加载 avutil 61.19.100、avcodec 63.24.100、avformat 63.16.100、swscale 10.5.100。媒体进程共用这些库及 avdevice 63.5.100、avfilter 12.8.100、swresample 7.6.100。

`licenses/FFmpeg/` 内有原始 LICENSE、README.txt（包括外部库版本）、build.txt（本次运行的配置和版本）、runtime.sha256 及 FFmpeg 主项目的 [对应提交 74e4393595](https://github.com/FFmpeg/FFmpeg/commit/74e4393595) 源码归档。源码包 SHA-256 为 `5afdabf98fc1d7cbd7ce04ce4daa682aab837c51634b545eafc656af49039b7b`。构建开启 shared、GPL 和 version3，未打开 nonfree。

具体使用涉及 [x264](https://code.videolan.org/videolan/x264) 0.165.3223、[x265](https://bitbucket.org/multicoreware/x265_git/src/master/) 4.3-107-g0aa41217、[Rubber Band](https://github.com/breakfastquay/rubberband) v4.0.0-2-ge4296ac（[许可](https://breakfastquay.com/rubberband/license.html)）、[zimg](https://github.com/sekrit-twc/zimg) release-3.0.6-253-g67e0603 和 [nv-codec-headers](https://github.com/FFmpeg/nv-codec-headers) n13.1.15.0-4-gf205307 等。硬件编码需要兼容设备与驱动，未附带驱动。发行库编译了 whisper 滤镜，但应用不调用该滤镜，未附带或下载权重。README 提到的外部资产没有随包提供。

**Gyan 版的再分发边界**　本次仅供本机使用和继续开发。附带的主项目归档未覆盖 Gyan 全部外部库、发行补丁与构建脚本。对外提供二进制之前，需依据 [FFmpeg 许可说明](https://ffmpeg.org/legal.html) 和各组件条款核齐完整对应源码、构建材料、声明及适用的编解码专利要求。未作公开发布或许可完备性认定。

## 桌面与 Rust

- `WebView2Loader.dll` 与 [Microsoft.Web.WebView2 1.0.3650.58](https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3650.58) 的 `build/native/x64` 文件逐字节一致。保留 Microsoft LICENSE 和 NOTICE 于 `licenses/WebView2/`。Windows 自带或另装的 [WebView2 Runtime](https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution) 及系统字体、DirectWrite、D3D11、语音等系统组件不随包再分发。
- Cargo.lock 固定 Rust 依赖与校验值。`licenses/Rust/INDEX.tsv` 列出 Windows GNU x64 解析的 146 个第三方 crate（含构建依赖）、版本、许可表达式及获取源码的入口。各版本子目录保留 crate 随附的许可与声明。`webview2-com` 系列补入 [webview2-rs MIT 文本](https://github.com/wravery/webview2-rs/blob/main/LICENSE)。`std` 含 Rust 标准库版权与许可，另有 MinGW-w64 运行库声明。
- 界面使用 tao 0.34.8、wry 0.53.5、webview2-com 0.38.2。旧扩展接口所用 ort / ort-sys 2.0.0-rc.10 仅保留动态加载兼容性。基础包不含 ONNX Runtime、模型工作进程、权重、语音模型或本机推理服务，不自动安装这些组件。在线服务由使用者另行选择并遵守其条款。
