# Frameweft 架构 · Architecture

[文档](README.md) · [English overview](#english-overview) · [构建](Build.md) · [选测试](../tests/README.md)

## 从第二次改稿追到一帧画面

打开[机车号](../sample/机车号/README.md)的 `31842.fw`，把第四位改成 5。调试这次操作时，先问两个问题。哪份数据决定新数字跟着车往哪里走？哪份数据保证上一稿的 8 没有被重新绘制？

| 经过的步骤 | 可直接打开的实现 | 调试时看什么 |
| --- | --- | --- |
| 选定一处文字 | [Studio 状态](../ui/studio.js) · [文字编辑](../ui/editor.js) · [桌面宿主](../src/desktop/edit.rs) | 当前工程、图层、时间和文字选区在预览与提交间是否一致 |
| 应用同一条命令 | [编辑命令](../src/action.rs) · [执行入口](../src/api.rs) · [工程状态](../src/model.rs) | 一次修改涉及哪些字段和帧段，是否保留上一稿，能否一次撤销 |
| 找到字在这一帧的位置 | [时间映射](../src/retime.rs) · [坐标变换](../src/coords.rs) · [平面跟踪](../src/plane.rs) | 区分时间线帧、素材位置和局部字位。倒放时一次源位置可以对应多次经过 |
| 只改指定笔画 | [字位排版](../src/compose/digits.rs) · [原字与底图](../src/retouch/ink.rs) · [合成](../src/render.rs) | 保留字位与可见前景，区分原片、推算的背景和重绘的字 |
| 对照两稿 | [移动区域核对](../src/audit/follow.rs) · [实拍脚本](../tests/field_prints.py) · [预先标定的字窗](../tests/field_prints.json) | 用第二稿对第一稿查第四位，用最终稿对原片查时段外。前一稿的改动不应归给本次操作 |

工程 `.fw` 引用媒体，保存后仍能改字。提案 `.fwp` 等待采纳。导出的视频用于播放。跨机器移动时用[收集工程](Collection.md)检查媒体引用和字体。

## 从哪里开始改

- **时间、变速与区间**　[frameweft-core](../crates/frameweft-core/README.md) 只处理显式输入，使用从 0 开始的工程帧和左闭右开区间。画面解码、图层写入和权限在宿主中处理。
- **画面与性能**　[FFmpeg 接口](../src/av.rs)读取媒体。[Rust 合成](../src/render.rs)、[GPU](../src/gpu.rs)和[显示缩放](../src/preview.rs)分别影响输出与显示。用同一帧同一尺寸比较，拖动预览和松手后的精确画面分开测量。
- **桌面交互**　[桌面入口](../src/desktop.rs)把 [WebView2 界面](../ui/)编进应用。新增 JS 或 CSS 时核对文件加载顺序，重建后再验证。取消草稿应保留上次已采纳的结果。
- **任务与自动化**　[CLI](../src/cli.rs)、[MCP](../src/mcp.rs)、[助手](../src/assistant/tools.rs)共用编辑能力，暴露的命令和权限各有范围。外部调用要经过授权检查。原始要求、候选、[检查报告](../src/review/workflow.rs)和人工采纳分开保存。可从[受限会话示例](Workflow.md#受限客户端)入手。

## English overview

Studio is a Windows desktop application. The Rust host embeds the WebView2 UI. The CLI and desktop share an engine for project state, editing, compositing and verification. Only the [core crate](../crates/frameweft-core/) is independently portable. It handles frame math, retiming, object membership and matching without media I/O.

Trace the second edit in the [filmed-number test](../tests/field_prints.py). A human supplies the reference quadrilateral and time span. The [plane tracker](../src/plane.rs) places the label, [typesetting](../src/compose/digits.rs) changes one digit, and the [moving-region audit](../src/audit/follow.rs) compares each pair of revisions. The allowed windows are measured separately. This tests the scope of a change before video encoding.

- For editor work, start with [Studio state](../ui/studio.js) and [native commits](../src/desktop/edit.rs). Rebuild the host after changing embedded assets.
- For engine work, follow [typed edits](../src/action.rs) into [execution](../src/api.rs) and [rendering](../src/render.rs).
- For integrations, start with the [Python example](../examples/studio/workflow.py) or the [TypeScript example](../examples/studio/workflow.ts). Keep the original request separate from each candidate. A passed check still leaves adoption to the editor.
- A `.fw` project references media. A `.fwp` file proposes changes. To hand work to another editor, collect the referenced media and check font availability.
