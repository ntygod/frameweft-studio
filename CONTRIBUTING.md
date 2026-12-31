# 参与 Frameweft

欢迎用中文或英文提交问题、测试、文档与代码。Issues and pull requests are welcome in Chinese or English.

使用开发助手时，从[项目级 AGENTS.md](AGENTS.md)按改动目录查找代码入口、编辑约定和验证方法。

## 先把问题缩小

到 [Issues](https://github.com/ntygod/frameweft-studio/issues) 搜索相同现象。缺陷报告请写出版本或提交号、使用的入口、重现步骤、预期和实际结果。涉及安全或隐私时，先看[安全报告](SECURITY.md)。

画面问题可以用[海岸手记](sample/海岸手记/README.md)复现。例如，在 `headlines.fw` 中修改第 14 帧的标题，再检查第 44 帧是否被误改。说明帧号、缩放比例、预览和导出是否一致。脚本问题请给出最小命令、退出码和删去隐私信息的输出。

提功能建议时，说明你正在剪什么、目前卡在哪一步，以及怎样判断改进有效。涉及文件格式、MCP 权限或大范围重构时，建议先对照[路线图](docs/Roadmap.md)讨论兼容性。

## 第一次参与

- **剪辑师**　挑一段[练习工程](sample/AGENTS.md#选用例)回放。指出第一个看出问题的帧、该保留的内容和你实际做过的纠正。仅用文字描述也可以。
- **文档与翻译**　在一台未配置开发环境的机器上跟着[构建说明](docs/Build.md)走，补全遗漏的前置条件或中英文术语。运行 `python tools/check_repo.py` 核对链接与素材。
- **开发者**　从[一次改稿的代码路径](docs/Architecture.md)找到入口。时间、选区和变速可以先在纯 Rust 模块里加一个最小反例。涉及命令或协议时，附上能重放的调用。

确认其他人尚未处理相同问题。小修可以直接提 PR。增加依赖、模型、跨入口命令或大量素材前，先开 Issue 写明要解决的操作、复现输入和成功条件。

## 在本地验证

Fork [公开仓库](https://github.com/ntygod/frameweft-studio)，从 `main` 建立主题分支。使用仓库的 `Cargo.lock`，把本地素材和临时输出留在 `.ai-work/` 下。

| 修改范围 | 建议检查 |
| --- | --- |
| 时间线、帧率、选区、镜头匹配 | `cargo test --locked -p frameweft-core`，用最小输入覆盖边界条件 |
| Windows 桌面、CLI、MCP 或合成 | `cargo check --locked --workspace --all-targets`，再按 [Windows 构建说明](docs/Build.md) 配好媒体运行库，用 `tools/build.ps1` 的 `-Test` 跑相关测试 |
| 界面和编辑行为 | 对照改动前后同一帧，验证应用、撤销和重新打开工程。报告 DPI、预览尺寸和测试范围 |
| 自动化客户端 | 参照[交接示例](docs/Workflow.md)和[对应测试](tests/README.md)检查任务范围、保护帧和失败返回值。示例使用本地数据，无需 API 密钥 |
| 文档和样片 | 从干净的检出目录复核命令、相对链接及素材引用 |

Windows GNU 配合 w64devkit 时，直接运行 Cargo 前可在当前 PowerShell 会话设置 `$env:RUSTFLAGS='-Clink-self-contained=yes'`。构建脚本已包含该选项。没有匹配的媒体运行库时可以先做编译检查。需要专用素材或服务的忽略测试按需运行。

## 提交拉取请求

1. 让一次改动解决一个问题。共享编辑规则优先放在 Rust 内核，避免桌面和命令行产生不同的结果。
2. 写明变化、验证命令、结果和未测范围。涉及工程格式时，说明旧文件的读取、另存和回退方式。避免夹带无关格式修改。
3. 提交前用 `git diff --cached` 检查路径、原片、字幕、服务地址和令牌。只提交可公开再分发的材料，为新增依赖或素材更新[第三方说明](THIRD_PARTY.md)。

项目自有代码采用 [GPL-3.0-or-later](LICENSE)。请确认你有权按该许可贡献代码。参与讨论与评审时请遵守[行为准则](CODE_OF_CONDUCT.md)。

## Contributing in English

Reports and pull requests are welcome in English or Chinese. Search [existing issues](https://github.com/ntygod/frameweft-studio/issues) first. For a defect, include the build, entry point, shortest steps, expected result and first failing frame. Use a public sample or a description that can be shared safely. Follow [SECURITY.md](SECURITY.md) for sensitive reports.

1. Fork the project, branch from `main` and keep your change focused. For a new model, media dependency or change to a shared format, start with a short issue describing the editing task. See the [architecture overview](docs/Architecture.md#english-overview).
2. Run the smallest relevant check. Use Python 3.11+ and `python tools/check_repo.py` for internal links and sample references. Use `cargo test --locked -p frameweft-core` for portable logic. For filmed text, [build on Windows](README.en.md#build-from-source) and run `python -B tests/field_prints.py "$app/fw.exe"`.
3. Explain what changed for the editor, how you verified it and what remains untested. For a visual change, include a frame that must change and a frame that must stay intact. Provide the source and redistribution terms for any new media or dependency.

Keep credentials, absolute personal paths and private footage out of patches and attachments. You must have the right to contribute your code under [GPL-3.0-or-later](LICENSE). Please follow the [code of conduct](CODE_OF_CONDUCT.md).
