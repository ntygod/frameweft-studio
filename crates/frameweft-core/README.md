# frameweft-core

Frameweft Studio、无界面渲染和外部工具共用的纯 Rust 编辑计算。只依赖 anyhow、serde 和 serde_json。独立构建这个包无需 FFmpeg、WebView、Windows SDK、模型或 API Key。

```sh
cargo test --locked -p frameweft-core
```

在外部工具的 Cargo.toml 中，可以把这个目录设为路径依赖。所有时间线位置使用整数工程帧，区间包含开始帧，不含结束帧。

```rust
use frameweft_core::{clock::Rate, frames, retime::{Curve, Sampling}};

fn main() -> anyhow::Result<()> {
    let rate: Rate = "30000/1001".parse()?;
    assert_eq!(rate.samples(30_000), 48_000 * 1001);
    let curve = Curve::fit(&[(0, 0.), (24, 24.), (48, 0.)], false, Sampling::Nearest)?;
    assert_eq!(curve.sample(36.).0, 12.);
    for job in frames::plan(48, &[36, 8, 36])? {
        println!("frame {} → slots {:?}", job.frame, job.slots);
    }
    Ok(())
}
```

| 模块 | 输入与用途 |
| --- | --- |
| `clock` | 整数或标准分数帧率，帧、时间刻度与 48 kHz 音频采样之间的换算 |
| `retime` | 正放、倒放、定格与变速曲线，裁切和多次经过同一源位置时的关联 |
| `geometry` | 关键帧插值和原片归一化矩形到像素边界的转换 |
| `ranges` | 求并集，以及有序、不重叠帧段之间的交集与差集 |
| `objects` | 核对版本、已有对象的完整成员、类别与保护状态，返回待修改的行和内容 |
| `frames` | 将乱序请求按时间排序，保留所有请求下标。用 `sample_visits` 在给定预算内安排各次经过的核对帧 |
| `migration` | 用 `resolve` 核对双向唯一性，用 `timing` 检查实测帧对覆盖的时段，用 `project_rect` 投影原片归一化矩形 |

`migration::resolve` 的每一行对应一个旧镜头。候选的 `target` 是新镜头下标，`score` 是独立测得的画面相似度，`supported` 表示空间、时间都有足够依据。保留竞争候选，即使两处的画面相同也不要提前择一。只有 `Matched` 可用于建议对应关系。`Review` 需要核实，`Added` 和 `Deleted` 表示候选中缺少可信对应。宿主应用自行决定是否采纳，并重新验证新版画面。

宿主负责工程验证、授权、解码与事务。调用 `objects::plan` 时传入同一修订的完整成员，`protected` 应包含轨道和图层的有效保护。作用域受限的宿主须另行核对每个目标的访问权限。对于需要展示或保存成片画面的工具，请使用上级包的 `frameweft::frames::Batch`。
