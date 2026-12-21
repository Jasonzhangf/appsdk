# parse_gate · 零拷贝边界帧门控、CIDR 与零正则词元检测

用于二进制/线协议帧头校验、零拷贝安全切分、前缀唯一路由、IPv4 CIDR 归属判定和无正则边界词元检测。全部零 IO、零堆分配。

导入路径：

```rust
use pipeline_runtime::parse_gate::{
    bounds_slice_gate, has_delimited_token, ipv4_in_cidr, magic_header_check, prefix_route_lut,
    PrefixRouteRow,
};
```

完整类型定义：

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrefixRouteRow<A: Copy> {
    pub prefix: &'static [u8],
    pub action: A,
}
```

分类样本：

```rust
use pipeline_runtime::parse_gate::{
    bounds_slice_gate, ipv4_in_cidr, magic_header_check, prefix_route_lut, PrefixRouteRow,
};

let routes = [
    PrefixRouteRow { prefix: b"WS:", action: "ws" },
    PrefixRouteRow { prefix: b"MX:", action: "mux" },
];
assert_eq!(prefix_route_lut(&routes, b"MX:hello"), Ok("mux"));
assert_eq!(magic_header_check(b"ZTRM\x01", b"ZTRM"), Ok(()));
assert_eq!(bounds_slice_gate(b"abcdef", 2, 3), Ok(&b"cde"[..]));
assert!(ipv4_in_cidr([10, 0, 1, 5], [10, 0, 0, 0], 16));
```

## prefix_route_lut

```rust
pub fn prefix_route_lut<A: Copy>(
    rows: &[PrefixRouteRow<A>],
    frame: &[u8],
) -> Result<A, &'static str>
```

通过 `table_engine::find_rule` 按字节前缀唯一路由帧数据。恰有一行满足 `frame.starts_with(r.prefix)` 时返回 `Ok(row.action)`；多行同时匹配返回 `Err("TABLE_RULE_AMBIGUOUS")`；零行匹配返回 `Err("PARSE_PREFIX_NO_MATCH")`。

```rust
let routes = [PrefixRouteRow { prefix: b"WS:", action: "ws" }];
assert_eq!(parse_gate::prefix_route_lut(&routes, b"WS:hi"), Ok("ws"));
assert_eq!(parse_gate::prefix_route_lut(&routes, b"??"), Err("PARSE_PREFIX_NO_MATCH"));
```

## bounds_slice_gate

```rust
pub fn bounds_slice_gate(buf: &[u8], offset: usize, len: usize) -> Result<&[u8], &'static str>
```

防溢出零拷贝切片门控。使用 `offset.checked_add(len)` 与 `buf.get(offset..end)`；加法溢出或超出缓冲长度一律返回 `Err("PARSE_BOUNDS_EXCEEDED")`，绝不 panic。

```rust
assert_eq!(parse_gate::bounds_slice_gate(b"abcdef", 2, 3), Ok(&b"cde"[..]));
assert_eq!(parse_gate::bounds_slice_gate(b"abc", usize::MAX, 1), Err("PARSE_BOUNDS_EXCEEDED"));
```

## magic_header_check

```rust
pub fn magic_header_check(buf: &[u8], magic: &[u8]) -> Result<(), &'static str>
```

精确魔数帧头校验：`buf.starts_with(magic)` 返回 `Ok(())`，否则返回 `Err("PARSE_MAGIC_MISMATCH")`。

```rust
assert_eq!(parse_gate::magic_header_check(b"ZTRM\x01", b"ZTRM"), Ok(()));
assert_eq!(parse_gate::magic_header_check(b"BAD!\x01", b"ZTRM"), Err("PARSE_MAGIC_MISMATCH"));
```

## ipv4_in_cidr

```rust
pub const fn ipv4_in_cidr(ip: [u8; 4], network: [u8; 4], prefix_len: u8) -> bool
```

纯位运算 IPv4 CIDR 归属判定。边界规则：
- `prefix_len == 0`：匹配所有 IP，恒返回 `true`。
- `prefix_len >= 32`：要求与 `network` 逐字节完全相等。
- `1..=31`：按大端 `u32` 左移构造子网掩码 `u32::MAX << (32 - prefix_len)` 并比较掩码结果。

```rust
assert!(parse_gate::ipv4_in_cidr([192, 168, 1, 9], [192, 168, 1, 0], 24));
assert!(parse_gate::ipv4_in_cidr([1, 2, 3, 4], [0, 0, 0, 0], 0));
assert!(!parse_gate::ipv4_in_cidr([192, 168, 1, 9], [192, 168, 1, 8], 32));
```

## has_delimited_token

```rust
pub fn has_delimited_token(haystack: &str, token: &str, is_delim: fn(u8) -> bool) -> bool
```

零正则、零堆分配的字节边界词元检测。`token` 为空或长于 `haystack` 时返回 `false`；匹配位置左侧须为字符串开头或满足 `is_delim(prev_byte)`，右侧须为字符串结尾或满足 `is_delim(next_byte)`。

```rust
fn is_sep(b: u8) -> bool { b == b' ' || b == b',' }
assert!(parse_gate::has_delimited_token("a,lan,b", "lan", is_sep));
assert!(!parse_gate::has_delimited_token("planet", "lan", is_sep));
```
