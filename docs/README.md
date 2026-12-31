# Frameweft 文档

[项目首页](../README.md) · [快速入门](../快速入门.md) · [Windows 构建](Build.md) · [贡献指南](../CONTRIBUTING.md)

## 先做一次修改

从 [Studio 操作指南](Studio.md) 开始。带自己的视频时，先在最清晰的一帧选中目标，核对修改时段和前景，保存后再打开改一次。

| 想做的事 | 练习和说明 |
| --- | --- |
| 看一次真实改稿 | [机车号](../sample/机车号/README.md) · 改中间一位，再改旁边一位，检查前一稿是否保留 |
| 换字、换图或移动图形 | [晚风码头与流光](../sample/流光/README.md) · [正视编辑](Surface.md) · [屏幕换源](Screens.md) · [保护前景](Foreground.md) |
| 把修改带到另一条片或另一台机器 | [海岸手记](../sample/海岸手记/README.md) · [重剪与多版本](Editions.md) · [收集工程与素材](Collection.md) |
| 让脚本起草，人来决定 | [任务清单与客户端](Workflow.md) · [图文混合任务](Mixed.md) · [审阅与采纳](Review.md) |

## 接入和开发

- [从一次改稿读懂架构](Architecture.md) · [Architecture in English](Architecture.md#english-overview) · [首次从源码启动](Build.md#从-github-检出后首次运行)
- 维护代码仓库时，从[项目级 AGENTS.md](../AGENTS.md)按目录查找开发约定。更新文档参见[文档维护](AGENTS.md)。
- [命令行建层与检查](Restore.md)和 [Agent 与 MCP 接口](Agent.md)说明工程、命令和权限。[Python](../clients/python/frameweft.py) 与 [TypeScript](../clients/typescript/frameweft.ts) 使用相同的任务清单。
- [构建应用](Build.md) · [从源码重建媒体库](../tools/open/README.md) · [纯 Rust 内核](../crates/frameweft-core/README.md) · [按改动选测试](../tests/README.md)

**开发顺序只看[任务表](DevelopmentPlan.md#任务表)**。每一项都链接到[通用视频编辑技术方案](ImplementationPlan.md)中的实现与验证方法。需要追溯取舍时再查[产品范围](Roadmap.md)与[技术研究和实验](TechnicalPlan.md)。

## 查实测结果

| 问题 | 数据与复现方法 |
| --- | --- |
| 第一次拿到实拍，改完能不能再改 | [实拍与受控样片](Field.md) |
| 车窗、木纹和小字在哪些帧容易出错 | [还原质量](RestorationQuality.md) · [局部修复和复核顺序](RepairReview.md) |
| 透明图形换背景后是否留边 | [图形分离](OverlaySeparation.md) |
| 长片跳转、回看和动图层分别有多快 | [预览与播放](Playback.md) |

实测结果只适用于记录中的构建、输入和操作。表格里的早期内部构建编号用于复现实验。产品版本以 [Cargo.toml](../Cargo.toml) 为准。
