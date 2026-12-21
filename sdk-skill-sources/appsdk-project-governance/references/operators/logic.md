# logic · 组合逻辑门与固定宽度布尔线束

提供 18 个纯布尔组合逻辑门/切片归约函数和固定宽度位总线 `SignalBus<const N: usize>`。全部无 IO、无堆分配，除切片归约函数和 `SignalBus` 写操作外均为 `const fn`。

导入路径：

```rust
use pipeline_runtime::logic::{
    all, and, and3, and4, any, enable, implies, nand, nand3, none, nor, nor3, not, or, or3, or4,
    xnor, xor, SignalBus,
};
```

完整类型定义：

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignalBus<const N: usize> {
    wires: [bool; N], // 私有字段，通过方法读写
}

impl<const N: usize> SignalBus<N> {
    pub const fn new() -> Self;
    pub const fn from_wires(wires: [bool; N]) -> Self;
    pub fn set(&mut self, index: usize, value: bool);
    pub const fn get(&self, index: usize) -> bool;
    pub fn and_mask(&self, mask: u64) -> bool;
    pub fn or_mask(&self, mask: u64) -> bool;
    pub fn to_u64(&self) -> u64;
}
// 同时实现 Default（等价于 new()）
```

分类样本：

```rust
use pipeline_runtime::logic::{and, enable, SignalBus};

let mut bus = SignalBus::<4>::new();
bus.set(0, true);
bus.set(2, true);
assert!(bus.and_mask(0b0101));
assert!(enable(and(bus.get(0), bus.get(2)), true));
```

## not

```rust
pub const fn not(a: bool) -> bool
```

逻辑非门，返回 `!a`。无错误返回。

```rust
assert_eq!(logic::not(true), false);
assert_eq!(logic::not(false), true);
```

## and

```rust
pub const fn and(a: bool, b: bool) -> bool
```

二输入与门，返回 `a && b`。

```rust
assert!(logic::and(true, true));
assert!(!logic::and(true, false));
```

## and3

```rust
pub const fn and3(a: bool, b: bool, c: bool) -> bool
```

三输入与门，返回 `a && b && c`。

```rust
assert!(logic::and3(true, true, true));
assert!(!logic::and3(true, false, true));
```

## and4

```rust
pub const fn and4(a: bool, b: bool, c: bool, d: bool) -> bool
```

四输入与门，返回 `a && b && c && d`。

```rust
assert!(logic::and4(true, true, true, true));
assert!(!logic::and4(true, true, true, false));
```

## or

```rust
pub const fn or(a: bool, b: bool) -> bool
```

二输入或门，返回 `a || b`。

```rust
assert!(logic::or(false, true));
assert!(!logic::or(false, false));
```

## or3

```rust
pub const fn or3(a: bool, b: bool, c: bool) -> bool
```

三输入或门，返回 `a || b || c`。

```rust
assert!(logic::or3(false, true, false));
assert!(!logic::or3(false, false, false));
```

## or4

```rust
pub const fn or4(a: bool, b: bool, c: bool, d: bool) -> bool
```

四输入或门，返回 `a || b || c || d`。

```rust
assert!(logic::or4(false, false, false, true));
assert!(!logic::or4(false, false, false, false));
```

## nand

```rust
pub const fn nand(a: bool, b: bool) -> bool
```

二输入与非门，返回 `!(a && b)`。

```rust
assert!(!logic::nand(true, true));
assert!(logic::nand(true, false));
```

## nand3

```rust
pub const fn nand3(a: bool, b: bool, c: bool) -> bool
```

三输入与非门，返回 `!(a && b && c)`。

```rust
assert!(!logic::nand3(true, true, true));
assert!(logic::nand3(true, false, true));
```

## nor

```rust
pub const fn nor(a: bool, b: bool) -> bool
```

二输入或非门，返回 `!(a || b)`。

```rust
assert!(logic::nor(false, false));
assert!(!logic::nor(false, true));
```

## nor3

```rust
pub const fn nor3(a: bool, b: bool, c: bool) -> bool
```

三输入或非门，返回 `!(a || b || c)`。

```rust
assert!(logic::nor3(false, false, false));
assert!(!logic::nor3(false, true, false));
```

## xor

```rust
pub const fn xor(a: bool, b: bool) -> bool
```

二输入异或门，返回 `a ^ b`（两输入不同时为 `true`）。

```rust
assert!(logic::xor(true, false));
assert!(!logic::xor(true, true));
```

## xnor

```rust
pub const fn xnor(a: bool, b: bool) -> bool
```

二输入同或门，返回 `!(a ^ b)`（两输入相同时为 `true`）。

```rust
assert!(logic::xnor(true, true));
assert!(!logic::xnor(true, false));
```

## implies

```rust
pub const fn implies(a: bool, b: bool) -> bool
```

逻辑蕴含门，返回 `!a || b`。前提 `a` 为 `false` 时恒为 `true`。

```rust
assert!(logic::implies(false, false));
assert!(!logic::implies(true, false));
```

## enable

```rust
pub const fn enable(en: bool, sig: bool) -> bool
```

使能门，返回 `en && sig`。参数顺序固定为先使能信号 `en`，后数据信号 `sig`。

```rust
assert!(logic::enable(true, true));
assert!(!logic::enable(false, true));
```

## all

```rust
pub fn all(wires: &[bool]) -> bool
```

宽与归约：切片全部为 `true` 时返回 `true`。空切片按数学空真返回 `true`。

```rust
assert!(logic::all(&[true, true]));
assert!(logic::all(&[]));
assert!(!logic::all(&[true, false]));
```

## any

```rust
pub fn any(wires: &[bool]) -> bool
```

宽或归约：切片至少有一个 `true` 时返回 `true`。空切片返回 `false`。

```rust
assert!(logic::any(&[false, true]));
assert!(!logic::any(&[]));
```

## none

```rust
pub fn none(wires: &[bool]) -> bool
```

宽或非归约：返回 `!any(wires)`。空切片返回 `true`。

```rust
assert!(logic::none(&[false, false]));
assert!(logic::none(&[]));
assert!(!logic::none(&[false, true]));
```

## SignalBus

```rust
pub struct SignalBus<const N: usize> { /* private wires: [bool; N] */ }
```

固定宽度布尔信号总线。`new()` 全置 `false`；`from_wires(wires)` 由 `[bool; N]` 构造；`set(index, value)` / `get(index)` 读写单根线（越界遵循 Rust 数组边界 panic）；`to_u64()` 将前 `min(N, 64)` 位打包为小端位掩码（`wires[0]` 对应 bit 0，超出 64 位部分忽略）；`and_mask(mask)` 返回 `(to_u64() & mask) == mask`；`or_mask(mask)` 返回 `(to_u64() & mask) != 0`。

```rust
let bus = logic::SignalBus::from_wires([true, false, true, false]);
assert_eq!(bus.to_u64(), 0b0101);
assert!(bus.and_mask(0b0101));
assert!(bus.or_mask(0b0100));
```
