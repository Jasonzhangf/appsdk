# identity · 规范身份键、大小写折叠匹配与别名解析

用于应用身份、会话/目标 ID 的规范化和匹配，避免各端手写 trim/大小写/别名回退分支。别名表走共享 `table_engine::find_rule`，重复别名 Fail-Closed。

导入路径与别名行定义：

```rust
use pipeline_runtime::identity::{canonical_key, find_key_index, key_eq, AliasRow};

pub struct AliasRow { pub alias: &'static str, pub canonical: &'static str }
```

静态别名行把旧称或展示名映射到规范应用键，`alias` 比较为去空白后 ASCII 大小写不敏感。

```rust
const ALIASES: &[identity::AliasRow] = &[
    identity::AliasRow { alias: "ZTerm Desktop", canonical: "zterm" },
];
assert_eq!(identity::canonical_key("  ZTERM DESKTOP ", ALIASES).unwrap(), "zterm");
```

## canonical_key

```rust
pub fn canonical_key(input: &str, aliases: &[AliasRow]) -> Result<String, &'static str>
```

去除首尾空白，先按 `aliases` 唯一匹配转成 `canonical`，未命中保留输入，再统一转 ASCII 小写返回。别名歧义返回 `table_engine` 错误。

```rust
assert_eq!(identity::canonical_key("  MyApp ", &[]).unwrap(), "myapp");
assert_eq!(identity::canonical_key("  ZTerm Desktop ", ALIASES).unwrap(), "zterm");
```

## key_eq

```rust
pub fn key_eq(left: &str, right: &str) -> bool
```

两侧先去首尾空白再作 ASCII 大小写不敏感比较，用于身份键等值判断。

```rust
assert!(identity::key_eq(" Foo ", "foo"));
assert!(!identity::key_eq("foo", "bar"));
```

## find_key_index

```rust
pub fn find_key_index(items: &[&str], wanted: &str) -> Option<usize>
```

返回 `items` 中第一个与 `wanted` 满足 `key_eq` 的下标；无匹配返回 `None`。

```rust
assert_eq!(identity::find_key_index(&["alpha", "Beta"], "  beta "), Some(1));
assert_eq!(identity::find_key_index(&["alpha"], "gamma"), None);
```

## validate_non_empty_trimmed

```rust
pub fn validate_non_empty_trimmed<'a>(
    raw: &'a str,
    err: &'static str,
) -> Result<&'a str, &'static str>
```

去除首尾空白后若为空则 Fail-Closed 返回 `Err(err)`，否则返回去空白切片。

## check_external_suffix_boundary

```rust
pub fn check_external_suffix_boundary(
    actor: &str,
    forbidden_suffix: &str,
    is_external: bool,
    err: &'static str,
) -> Result<(), &'static str>
```

当 `is_external == true` 且 `forbidden_suffix` 非空且 `actor.trim()` 以 `forbidden_suffix` 结尾时，Fail-Closed 返回 `Err(err)`。

## split_scoped_key

```rust
pub fn split_scoped_key<'a>(
    raw: &'a str,
    sep: char,
) -> Result<(&'a str, &'a str), &'static str>
```

在首个 `sep` 处确定性拆分 `<scope><sep><name>`，对两侧去空白并拒绝缺失分隔符或任一侧为空（返回 `Err("IDENTITY_SCOPED_KEY_INVALID")`）。
