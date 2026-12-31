# 文档维护

先看[文档导航](README.md)。用户学习操作时需要能打开的工程、明确的动作、预期画面和纠正方法。给开发助手的仓库约定从[根指引](../AGENTS.md)进入。[Agent.md](Agent.md) 说明如何通过助手与 MCP 操作视频。

## 把变化写到对应位置

| 问题 | 维护位置 |
| --- | --- |
| 下一步做什么、做到哪一步算完成 | [DevelopmentPlan.md 的任务表](DevelopmentPlan.md#任务表)是唯一的开发顺序。用链接指向技术细节 |
| 怎样实现与验证通用能力 | [ImplementationPlan.md](ImplementationPlan.md) 说明现有入口、缺口、技术选择和跨素材验证 |
| Studio 与 Engine 各自负责什么、为什么这样取舍 | [Roadmap.md](Roadmap.md) 记录产品方向，[TechnicalPlan.md](TechnicalPlan.md) 保留研究依据与实验 |
| 一次实拍或性能结果能支持什么判断 | 选用[实拍](Field.md)、[还原质量](RestorationQuality.md)、[修复复核](RepairReview.md)或[播放](Playback.md)等专题。具体工作路径和中间报告留在任务目录 |

## 更新和核对

- 区分已有能力、待验证方案和实际测量。写清输入、人工介入、样本范围、最差情况和限制。用多个题材检验通用操作。单个样例的表现只支持对应范围的结论。
- 修改操作、命令或接口时，以实际入口、参数、返回值和现用样例核对文档。标清命令从仓库根还是便携包目录执行。产品版本取自 [Cargo.toml](../Cargo.toml)。需要更新项目首页时核对中英文两份说明。
- 移动或删除内容前先查引用。使用可移植的相对链接，核对大小写、标题锚点和图片。更新[导航](README.md)和[打包清单](../tools/package.ps1)时分别检查源码包和便携包能否找到所需文件。纯文档改动只做相关检查。
