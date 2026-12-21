# mux · 多路选择器、分路器、守卫门与优先级选择

替代手写 `if/else` 三元取值、条件 `Option`/`Result` 转换、守卫早退与优先级阶梯选择。包含 `Copy` 零开销版本、非 `Copy` 所有权版本（`*_owned`）、惰性求值版本（`*_lazy`）与 Fail-Closed 来源优先级选择器（`priority_some*`）。

导入路径：

```rust
use pipeline_runtime::mux::{
    demux2, gate_opt, mux2, mux2_lazy, mux2_owned, mux4, mux_opt, mux_opt_lazy, mux_result_lazy,
    priority_mux, priority_mux_lazy, priority_mux_owned, priority_some, priority_some_owned,
    require, require_some, select_result,
};
```

分类样本：

```rust
use pipeline_runtime::mux::{priority_some_owned, require};

fn pick_host(primary: Option<String>, fallback: Option<String>) -> Result<(&'static str, String), &'static str> {
    let (src, host) = priority_some_owned([("primary", primary), ("fallback", fallback)])?;
    require(!host.is_empty(), "EMPTY_HOST")?;
    Ok((src, host))
}
```

## mux2

```rust
pub fn mux2<T: Copy>(sel: bool, when_true: T, when_false: T) -> T
```

`Copy` 类型的 2:1 选择器。注意参数顺序：`sel == true` 返回第二参数 `when_true`，`sel == false` 返回第三参数 `when_false`。两侧实参均在调用前求值；有副作用或昂贵计算时改用 `mux2_lazy`。

```rust
assert_eq!(mux::mux2(true, 10, 20), 10);
assert_eq!(mux::mux2(false, 10, 20), 20);
```

## mux2_owned

```rust
pub fn mux2_owned<T>(sel: bool, when_true: T, when_false: T) -> T
```

非 `Copy` 所有权类型（如 `String`、自定义结构体）的 2:1 选择器。`sel == true` 返回 `when_true`，否则返回 `when_false`，另一侧值被丢弃。

```rust
assert_eq!(mux::mux2_owned(true, String::from("a"), String::from("b")), "a");
```

## mux2_lazy

```rust
pub fn mux2_lazy<I, O>(
    sel: bool,
    input: I,
    yes: impl FnOnce(I) -> O,
    no: impl FnOnce(I) -> O,
) -> O
```

惰性 2:1 选择器，底层委托 `gate::select`。只把 `input` 移动进被选中的闭包；未选中闭包绝不执行。

```rust
let out = mux::mux2_lazy(true, 5, |x| x * 2, |_| panic!("must not run"));
assert_eq!(out, 10);
```

## mux4

```rust
pub fn mux4<T: Copy>(s1: bool, s0: bool, v00: T, v01: T, v10: T, v11: T) -> T
```

4:1 选择器，高位选择线 `s1` 在前，低位选择线 `s0` 在后：`(false, false) -> v00`、`(false, true) -> v01`、`(true, false) -> v10`、`(true, true) -> v11`。

```rust
assert_eq!(mux::mux4(true, false, "00", "01", "10", "11"), "10");
```

## mux_opt

```rust
pub fn mux_opt<T>(opt: Option<T>, fallback: T) -> T
```

`Option<T>` 缺省回落选择器（无需 `Copy`，支持 `String`/结构体），等价于 `opt.unwrap_or(fallback)`。

```rust
assert_eq!(mux::mux_opt(Some(7), 99), 7);
assert_eq!(mux::mux_opt(None::<String>, String::from("d")), "d");
```

## gate_opt

```rust
pub fn gate_opt<T>(enable: bool, value: T) -> Option<T>
```

使能门控 `Option` 输出（无需 `Copy`）：`enable == true` 返回 `Some(value)`，否则返回 `None`。

```rust
assert_eq!(mux::gate_opt(true, String::from("ok")), Some(String::from("ok")));
assert_eq!(mux::gate_opt(false, 42), None);
```

## demux2

```rust
pub fn demux2<T>(sel: bool, val: T) -> (Option<T>, Option<T>)
```

1:2 分路器（无需 `Copy`）。返回元组顺序固定为 `(false_slot, true_slot)`：`sel == false` 返回 `(Some(val), None)`，`sel == true` 返回 `(None, Some(val))`。

```rust
assert_eq!(mux::demux2(false, 7u8), (Some(7), None));
assert_eq!(mux::demux2(true, String::from("x")), (None, Some(String::from("x"))));
```

## require

```rust
pub fn require(cond: bool, err: &'static str) -> Result<(), &'static str>
```

Fail-Closed 守卫门，底层委托 `gate::require`。`cond == true` 返回 `Ok(())`；`cond == false` 原样返回 `Err(err)`。

```rust
assert_eq!(mux::require(true, "E"), Ok(()));
assert_eq!(mux::require(false, "E"), Err("E"));
```

## select_result

```rust
pub fn select_result<T, E>(sel: bool, ok_val: T, err_val: E) -> Result<T, E>
```

结果选择器（无需 `Copy`）：`sel == true` 返回 `Ok(ok_val)`，`sel == false` 返回 `Err(err_val)`。

```rust
assert_eq!(mux::select_result(true, String::from("ok"), "E"), Ok(String::from("ok")));
assert_eq!(mux::select_result(false, 1u8, "E"), Err("E"));
```

## priority_mux

```rust
pub fn priority_mux<T: Copy, const N: usize>(entries: [(bool, T); N], default: T) -> T
```

固定宽度优先级编码多路选择器（`Copy` 版）。索引 `0` 优先级最高，从前到后返回首个 `sel == true` 的值；全为 `false` 时返回 `default`。

```rust
assert_eq!(mux::priority_mux([(false, 1), (true, 2), (true, 3)], 9), 2);
assert_eq!(mux::priority_mux([(false, 1)], 9), 9);
```

## priority_mux_owned

```rust
pub fn priority_mux_owned<T, const N: usize>(entries: [(bool, T); N], default: T) -> T
```

非 `Copy` 所有权版本的优先级编码选择器。索引 `0` 优先级最高；全为 `false` 时返回 `default`。

```rust
let v = mux::priority_mux_owned([(false, "a".to_string()), (true, "b".to_string())], "d".to_string());
assert_eq!(v, "b");
```

## priority_mux_lazy

```rust
pub fn priority_mux_lazy<I, O, const N: usize>(
    input: I,
    entries: [(bool, fn(I) -> O); N],
    default: fn(I) -> O,
) -> O
```

惰性优先级分发器。按索引升序检查 `sel`，只调用首个命中项的函数指针 `fn(I) -> O`；全未命中时调用 `default(input)`。

```rust
fn inc(x: u32) -> u32 { x + 1 }
fn dbl(x: u32) -> u32 { x * 2 }
assert_eq!(mux::priority_mux_lazy(5, [(false, inc), (true, dbl)], inc), 10);
```

## priority_some

```rust
pub fn priority_some<K: Copy, T: Copy, const N: usize>(
    entries: [(K, Option<T>); N],
) -> Result<(K, T), &'static str>
```

Fail-Closed 的带来源键 `Option` 优先级选择器（`Copy` 版）。按数组顺序返回首个 `(key, val)`；全部为 `None` 时返回 `Err("PRIORITY_NONE_MATCH")`。

```rust
assert_eq!(mux::priority_some([("a", None::<u32>), ("b", Some(7))]), Ok(("b", 7)));
assert_eq!(mux::priority_some([("a", None::<u32>)]), Err("PRIORITY_NONE_MATCH"));
```

## priority_some_owned

```rust
pub fn priority_some_owned<K: Copy, T, const N: usize>(
    entries: [(K, Option<T>); N],
) -> Result<(K, T), &'static str>
```

`priority_some` 的非 `Copy` 所有权版本（`T` 无需实现 `Copy`，如 `String`）。按数组顺序返回首个 `Some` 的 `(key, val)`；全部为 `None` 时返回 `Err("PRIORITY_NONE_MATCH")`。

```rust
assert_eq!(
    mux::priority_some_owned([("a", None::<String>), ("b", Some(String::from("ok")))]),
    Ok(("b", String::from("ok"))),
);
```

## require_some

```rust
pub fn require_some<T>(opt: Option<T>, err: &'static str) -> Result<T, &'static str>
```

Fail-Closed `Option` 守卫门：等价于 `opt.ok_or(err)`。存在值时返回 `Ok(val)`，缺失时返回 `Err(err)`。

```rust
assert_eq!(mux::require_some(Some(7u32), "MISSING"), Ok(7));
assert_eq!(mux::require_some(None::<u32>, "MISSING"), Err("MISSING"));
```

## mux_opt_lazy

```rust
pub fn mux_opt_lazy<T, O>(
    opt: Option<T>,
    on_some: impl FnOnce(T) -> O,
    on_none: impl FnOnce() -> O,
) -> O
```

惰性零分支 `Option` 折叠算子（供 `// @chip:circuit-pure` 电路消除手写 `match opt`）：仅执行命中分支闭包。

```rust
let out = mux::mux_opt_lazy(Some(5u32), |v| v * 2, || panic!("must not run"));
assert_eq!(out, 10);
```

## mux_result_lazy

```rust
pub fn mux_result_lazy<T, E, O>(
    res: Result<T, E>,
    on_ok: impl FnOnce(T) -> O,
    on_err: impl FnOnce(E) -> O,
) -> O
```

惰性零分支 `Result` 折叠算子（供 `// @chip:circuit-pure` 电路消除手写 `match res`）：仅执行命中分支闭包。

```rust
let out = mux::mux_result_lazy(Ok::<u32, &str>(3), |v| v + 1, |_| 0);
assert_eq!(out, 4);
```
