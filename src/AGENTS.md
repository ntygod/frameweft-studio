# Engine 与 Windows 宿主

从[模块表](lib.rs)找入口。先沿一个操作从输入追到工程变化和最终画面，确认问题出在选取、时间映射、求解、合成还是显示。

## 修改工程

- 工程状态看 [model.rs](model.rs)，属性看 [properties.rs](properties.rs)，共用编辑命令与影响范围看 [action.rs](action.rs) 的 `Edit` 和 `Effect`。新增操作先确定它读写哪些目标、字段和帧段，再让需要的入口调用同一实现。
- [api.rs](api.rs) 在工程副本执行一组操作。自动化走 `run` 或 `run_checked`，由 `allow_automation` 核对最终依赖。手动编辑可以触及受保护内容，勿把直接编辑通道开放给脚本、助手或提案。
- Studio 的提交看 [desktop/edit.rs](desktop/edit.rs)。核对工程、修订、编辑轮次和目标，确保提交的内容与用户看到的草稿一致。取消或过期的预览不写入历史。一次手势的连续更新应可一次撤销。

## 画面与时间

- 区分工程帧、源位置和一次经过，先查 [retime.rs](retime.rs) 与[纯计算内核](../crates/frameweft-core/AGENTS.md)。在 [coords.rs](coords.rs) 区分画布像素、原片归一化坐标和图层局部值。
- 选区、手修、跟踪、表面和底图的代码入口见[从一笔选区到可复用图层](../docs/ImplementationPlan.md#从一笔选区到可复用图层)。分析结果按[实际输入和手动约束](dependency.rs)复用。切换选区或编辑无关样式时避免重算。写回时仍需核对当前工程与目标。
- 对比[显示缩放](preview.rs)、[合成](render.rs)和 [GPU 路径](gpu.rs) 时固定原片、帧和输出尺寸。拖动近似帧、松手精确帧和导出分别核对。
- 定位局部误改时先检查同一解码路径下合成前后的像素，另测压缩导出的观感。改 FFmpeg 布局或运行库前读[构建指引](../tools/AGENTS.md)。

## 脚本与审阅

按需对照 [CLI](cli.rs)、[MCP 作用域](mcp/scope.rs) 与[内置助手](assistant/tools.rs)。受限会话的读取、搜索、报错和写入都要遵循范围。改[任务清单](review/workflow.rs)时一并核对 [schema](review/workflow.schema.json)、[任务绑定](review/task.rs)和[客户端](../clients/AGENTS.md)。保留原始要求，逐目标核对候选结果，明确未检查的部分，采纳由人决定。

Windows 上不依赖媒体库的编辑与对话用例见[持续集成配置](../.github/workflows/ci.yml)中的 `cargo test --locked --test dialogue --test edit_core`。媒体或合成改动按[测试索引](../tests/README.md)选能到达改动路径的检查。涉及 Studio 时同步查看 [UI 指引](../ui/AGENTS.md)。
