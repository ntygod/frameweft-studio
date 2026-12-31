# 纯 Rust 编辑计算

[模块说明与调用示例](README.md)列出内核和宿主的分工。保留 [lib.rs](src/lib.rs) 的 `#![forbid(unsafe_code)]`。内核接收显式输入，返回可复算的结果。工程读写、媒体解码、Windows 接口、网络、权限与采纳留在[宿主](../../src/AGENTS.md)。

## 改算法时先核对输入

- [时钟](src/clock.rs)用有理帧率从绝对位置换算时间和 48 kHz 采样，避免逐帧累加取整误差。[变速](src/retime.rs)要区分倒放、定格和多次经过同一源位置。
- [区间](src/ranges.rs)统一使用半开区间。对无序或重叠输入先用 `union` 归并，再做 `intersect` 或 `subtract`。检查相邻区间的公共端点只归属一次。
- [帧计划](src/frames.rs)可以合并重复解码，但须保留每个请求的返回下标。抽查预算有限时，明确哪些经过没有取样。
- [对象计划](src/objects.rs)以同一修订的完整成员和有效保护状态为依据。[镜头匹配](src/migration.rs)保留相互竞争的候选交给 `resolve`。有歧义时返回复核，避免按列表次序猜一个目标。

## 验证

在仓库根运行 `cargo test --locked -p frameweft-core`。优先将最小反例放在对应模块。格式检查可用 `cargo fmt -p frameweft-core -- --check`。改公开签名或序列化字段时，再检查宿主调用和上面的示例。
