# budget · 像素预算缩放与唯一指标档位选择

用于媒体发送/渲染前的分辨率预算收敛与码率、质量、并发等有序档位裁决。策略零 IO；`select_tier` 通过共享 `table_engine::find_rule` Fail-Closed。

导入路径与档位行定义：

```rust
use pipeline_runtime::budget::{fit_pixel_budget, select_tier, TierRow};

pub struct TierRow<T: Copy> {
    pub min_metric: u64,
    pub max_metric: Option<u64>,
    pub tier: T,
}
```

闭区间指标档位行：`metric` 落在 `[min_metric, max_metric]`（`None` 表示无上界）时命中该档位并透传 `tier` 载荷。

```rust
let tiers = [
    budget::TierRow { min_metric: 0, max_metric: Some(10), tier: "low" },
    budget::TierRow { min_metric: 11, max_metric: None, tier: "high" },
];
assert_eq!(budget::select_tier(&tiers, 0).unwrap(), "low");
```

## fit_pixel_budget

```rust
pub fn fit_pixel_budget(
    width: u32,
    height: u32,
    max_pixels: u64,
    max_dimension: u32,
) -> (u32, u32)
```

在不超过 `max_pixels` 总像素（使用精确 `u64` 整数比较）和 `max_dimension` 最长边的约束下等比缩小 `(width, height)`，返回整数尺寸；零尺寸原样返回，不需要缩小时原样返回。`max_pixels == 0` 或 `max_dimension == 0` 分别表示不启用对应约束（仅另一项为 0 时仍按另一项缩放）；缩放后非零边长向下取整，最低为 `1`；若 `1px` 下限仍使总像素超过 `max_pixels`，会继续收缩较长边直到总像素严格满足预算。用于客户端/服务端共享发送预算。

```rust
assert_eq!(budget::fit_pixel_budget(1920, 1080, 0, 1280), (1280, 720));
assert_eq!(budget::fit_pixel_budget(100, 50, 0, 0), (100, 50));
```

## select_tier

```rust
pub fn select_tier<T: Copy>(rows: &[TierRow<T>], metric: u64) -> Result<T, &'static str>
```

在档位表中查找唯一包含 `metric` 的行并返回 `tier`。零匹配返回 `Err("BUDGET_TIER_NO_MATCH")`；区间重叠导致多行命中时 Fail-Closed 返回歧义错误。

```rust
let tiers = [
    budget::TierRow { min_metric: 0, max_metric: Some(10), tier: "low" },
    budget::TierRow { min_metric: 11, max_metric: Some(50), tier: "mid" },
    budget::TierRow { min_metric: 51, max_metric: None, tier: "high" },
];
assert_eq!(budget::select_tier(&tiers, 50).unwrap(), "mid");
assert_eq!(budget::select_tier(&tiers, 51).unwrap(), "high");
```
