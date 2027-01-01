# compat · 严格 SemVer、能力位掩码与兼容性 PLA 协商

提供 `u32` 语义版本值对象（`SemVer`）、复用 `parse_gate::parse_semver_core` 的严格解析器（`parse_semver_strict`）、`u64` 能力位掩码工具以及基于 `flag_lut::FlagRow` + `lut::pla_unique` 的 Fail-Closed 协议/内核/能力兼容性协商（`negotiate_compat`）。

导入路径：

```rust
use pipeline_runtime::compat::{
    encode_capability_mask, missing_capabilities_mask, negotiate_compat, parse_semver_strict,
    CompatPolicy, CompatRequest, CompatVerdict, SemVer,
};
```

分类样本：

```rust
use pipeline_runtime::compat::{
    negotiate_compat, CompatPolicy, CompatRequest, CompatVerdict, SemVer,
};

let policy = CompatPolicy {
    protocol_major: 2,
    min_protocol_minor: 1,
    max_protocol_minor: 3,
    min_kernel: SemVer::new(1, 0, 0),
    max_kernel: SemVer::new(1, 9, 0),
    required_capabilities: 0b011,
};
let req = CompatRequest {
    protocol_major: 2,
    protocol_minor: 2,
    kernel: SemVer::new(1, 2, 0),
    provided_capabilities: 0b111,
};
assert_eq!(negotiate_compat(&policy, &req), Ok(CompatVerdict::Compatible));
```

## SemVer

```rust
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}
impl SemVer {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self;
}
```

可按字典序比较的 `(major, minor, patch)` 语义版本值。

## parse_semver_strict

```rust
pub fn parse_semver_strict(raw: &str) -> Result<SemVer, &'static str>
```

复用 `parse_gate::parse_semver_core` 解析语义版本，并对超出 `u32::MAX` 的分量 Fail-Closed 返回 `Err("COMPAT_SEMVER_OVERFLOW")`。

## encode_capability_mask

```rust
pub fn encode_capability_mask(caps: &[String], catalog: &[&str]) -> u64
```

按 `catalog` 下标将 `caps` 中命中的能力名编码进 `u64` 位掩码（最多取前 64 项，避免移位溢出）。

## missing_capabilities_mask

```rust
pub const fn missing_capabilities_mask(required_mask: u64, provided_mask: u64) -> u64
```

返回 `required_mask & !provided_mask`，即 `provided_mask` 中缺失的必需能力位。

## CompatPolicy

```rust
pub struct CompatPolicy {
    pub protocol_major: u32,
    pub min_protocol_minor: u32,
    pub max_protocol_minor: u32,
    pub min_kernel: SemVer,
    pub max_kernel: SemVer,
    pub required_capabilities: u64,
}
```

兼容性协商冷策略，限定协议主版本、允许的次版本闭区间、内核版本闭区间及必需能力位掩码。

## CompatRequest

```rust
pub struct CompatRequest {
    pub protocol_major: u32,
    pub protocol_minor: u32,
    pub kernel: SemVer,
    pub provided_capabilities: u64,
}
```

待协商对端提交的协议版本、内核版本与已提供能力位掩码。

## CompatVerdict

```rust
pub enum CompatVerdict {
    Compatible,
    ProtocolMajorMismatch,
    ProtocolMinorUnsupported,
    KernelOutOfRange,
    MissingCapabilities,
}
```

兼容性 PLA 协商产生的确定性裁决枚举。

## negotiate_compat

```rust
pub fn negotiate_compat(
    policy: &CompatPolicy,
    req: &CompatRequest,
) -> Result<CompatVerdict, &'static str>
```

先 Fail-Closed 校验区间是否倒置（返回 `"COMPAT_PROTOCOL_BOUNDS_INVERTED"` 或 `"COMPAT_KERNEL_BOUNDS_INVERTED"`），再通过互斥完备的 `FlagRow<CompatVerdict, 4>` 真值表与 `lut::pla_unique` 依次裁决主版本、次版本范围、内核版本范围与必需能力位掩码。
