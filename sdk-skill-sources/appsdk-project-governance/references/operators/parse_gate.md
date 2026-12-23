# parse_gate · 零拷贝边界帧门控、CIDR 与零正则词元检测

用于二进制/线协议帧头校验、零拷贝安全切分、前缀唯一路由、IPv4 CIDR 归属判定、无正则边界词元检测、KV 切分与有界整数解析。全部零 IO；除 `truncate_chars` 返回拥有所有权的 `String` 外全部零堆分配。

导入路径：

```rust
use pipeline_runtime::parse_gate::{
    bounds_slice_gate, contains_any, extract_url_host, first_non_empty, first_non_empty_or,
    has_delimited_token, ipv4_in_cidr, magic_header_check, normalize_rel_path, parse_bounded_u64,
    parse_duration_ms, parse_ipv4_octets, parse_semver_core, path_within_prefixes,
    prefix_route_lut, reassemble_chunks, split_chunks, split_host_port, split_kv_pair,
    strip_prefix_gate, truncate_chars, PrefixRouteRow,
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

## first_non_empty

```rust
pub fn first_non_empty<'a>(candidates: &[Option<&'a str>]) -> Option<&'a str>
```

按顺序从可选字符串回落链中选取首个 `trim()` 后非空的切片（零堆分配）。全为 `None` 或仅含空白字符时返回 `None`。

```rust
assert_eq!(
    parse_gate::first_non_empty(&[None, Some("   "), Some(" alpha "), Some("beta")]),
    Some("alpha")
);
```

## first_non_empty_or

```rust
pub fn first_non_empty_or<'a>(candidates: &[Option<&'a str>], fallback: &'a str) -> &'a str
```

从 `candidates` 选取首个 `trim()` 后非空的切片；若全部为空则返回 `fallback`。

```rust
assert_eq!(parse_gate::first_non_empty_or(&[None, Some("  ")], "default"), "default");
```

## truncate_chars

```rust
pub fn truncate_chars(text: &str, max_chars: usize, suffix: &str) -> (String, bool)
```

单遍 UTF-8 Unicode 标量值安全截断（绝不在多字节 CJK 或 Emoji 中间切分）。仅当字符数严格大于 `max_chars` 时截断至前 `max_chars` 个字符并追加 `suffix`，返回 `(output, true)`；否则原样克隆并返回 `(text.to_string(), false)`。

```rust
assert_eq!(
    parse_gate::truncate_chars("设计🚀评审🧪通过", 5, "…"),
    (String::from("设计🚀评审…"), true)
);
```

## contains_any

```rust
pub fn contains_any(haystack: &str, needles: &[&str]) -> bool
```

多关键词子串包含门控。自动忽略空串 `""` needle（避免空串在 `str::contains` 下恒为真），当存在至少一个非空 `needle` 出现在 `haystack` 中时返回 `true`。

```rust
assert!(!parse_gate::contains_any("circuit-pure", &[""]));
assert!(parse_gate::contains_any("circuit-pure", &["pure", "branch"]));
```

## strip_prefix_gate

```rust
pub fn strip_prefix_gate<'a>(text: &'a str, prefix: &str) -> Result<&'a str, &'static str>
```

Fail-Closed 字符串前缀剥离门控：匹配成功返回剩余切片 `Ok(rest)`，未匹配返回 `Err("PARSE_PREFIX_MISMATCH")`。

```rust
assert_eq!(parse_gate::strip_prefix_gate("Bearer tok", "Bearer "), Ok("tok"));
assert_eq!(parse_gate::strip_prefix_gate("Basic tok", "Bearer "), Err("PARSE_PREFIX_MISMATCH"));
```

## split_kv_pair

```rust
pub fn split_kv_pair<'a>(line: &'a str, sep: char) -> Result<(&'a str, &'a str), &'static str>
```

按首个 `sep` 切分键值行并对两端执行 `trim()`。缺少 `sep` 或键为空时返回 `Err("PARSE_KV_INVALID")`；允许空值 `""`。

```rust
assert_eq!(parse_gate::split_kv_pair(" host = a:b ", '='), Ok(("host", "a:b")));
assert_eq!(parse_gate::split_kv_pair("=val", '='), Err("PARSE_KV_INVALID"));
```

## parse_bounded_u64

```rust
pub fn parse_bounded_u64(raw: &str, lo: u64, hi: u64) -> Result<u64, &'static str>
```

将 `trim()` 后的纯 ASCII 十进制数字文本（不接受 `+`/`-` 符号）解析为 `u64` 并校验闭区间 `[lo..=hi]`。格式非法或溢出返回 `Err("PARSE_INT_INVALID")`，越界返回 `Err("PARSE_RANGE_EXCEEDED")`。

```rust
assert_eq!(parse_gate::parse_bounded_u64(" 42 ", 1, 100), Ok(42));
assert_eq!(parse_gate::parse_bounded_u64("200", 1, 100), Err("PARSE_RANGE_EXCEEDED"));
```

## parse_ipv4_octets

```rust
pub fn parse_ipv4_octets(raw: &str) -> Option<[u8; 4]>
```

严格零堆分配点分十进制 IPv4 解析器。拒绝空串、任何 ASCII 空白、非 4 段、空段、超过 3 位或超过 `255` 的段。可与 `ipv4_in_cidr` 直接串联。

```rust
assert_eq!(parse_gate::parse_ipv4_octets("192.168.0.1"), Some([192, 168, 0, 1]));
assert_eq!(parse_gate::parse_ipv4_octets("256.0.0.1"), None);
```

## extract_url_host

```rust
pub fn extract_url_host(raw: &str) -> Option<String>
```

从 URL 或裸 authority 提取规范化小写主机名。先 `trim()`，仅当前缀符合 `[A-Za-z][A-Za-z0-9+.-]*://` 时按可选 scheme 处理（拒绝空 scheme `://host`，路径或查询中出现的 `http://` 不会被误当作 scheme）、`userinfo@`、path/query/fragment、`[IPv6]`（去方括号，拒绝空 `[]`）与单冒号可选 `:port`。端口必须是纯 ASCII 数字且在 `1..=65535` 范围内，非法端口（空端口、`:abc`、`:0`、`:70000` 等）整体返回 `None`，不会回退为部分主机名。结果为空、含空白或残留方括号时返回 `None`。

```rust
assert_eq!(parse_gate::extract_url_host("wss://u:p@Example.COM:8443/ws?a=1"), Some("example.com".into()));
assert_eq!(parse_gate::extract_url_host("http://[::1]:8080/health"), Some("::1".into()));
```

## split_host_port

```rust
pub fn split_host_port(raw: &str) -> Option<(&str, Option<u16>)>
```

零拷贝拆分裸 endpoint（`host`、`host:port`、`[IPv6]`、`[IPv6]:port` 或无端口裸 IPv6）。`[IPv6]` 返回值保留方括号；端口必须是纯 ASCII 数字且在 `1..=65535` 范围内，否则 Fail-Closed 返回 `None`。输入为空、含空白、包含残缺方括号或方括号内嵌套 `[` 时返回 `None`。

```rust
assert_eq!(parse_gate::split_host_port("[::1]:3333"), Some(("[::1]", Some(3333))));
assert_eq!(parse_gate::split_host_port("example.com:0"), None);
```

## parse_duration_ms

```rust
pub fn parse_duration_ms(raw: &str, default_unit_ms: u64) -> Result<u64, &'static str>
```

解析 `<digits><ms|s|m|h|d>` 或裸数字（按 `default_unit_ms` 换算）为毫秒，忽略前后空白与单位大小写。错误码：空串 `PARSE_DURATION_EMPTY`、裸数字且 `default_unit_ms == 0` 返回 `PARSE_DURATION_INVALID_UNIT`、非法格式 `PARSE_DURATION_INVALID`、超出 `u64` 或乘法溢出 `PARSE_DURATION_OVERFLOW`。`"0"`/`"none"`/`"never"` 等业务语义留在调用方。

```rust
assert_eq!(parse_gate::parse_duration_ms(" 250MS ", 1_000), Ok(250));
assert_eq!(parse_gate::parse_duration_ms("15", 1_000), Ok(15_000));
assert_eq!(parse_gate::parse_duration_ms("15", 0), Err("PARSE_DURATION_INVALID_UNIT"));
```

## normalize_rel_path

```rust
pub fn normalize_rel_path(path: &str) -> String
```

规范化相对路径：执行 `trim()`、将 `\` 转为 `/`、折叠连续 `/`、反复剥离前导 `./`、去除尾随 `/`（根路径 `"/"` 除外，纯 `"."` 归为空串）。

```rust
assert_eq!(parse_gate::normalize_rel_path(" .\\./src//ops///mod.rs/ "), "src/ops/mod.rs");
assert_eq!(parse_gate::normalize_rel_path("/"), "/");
```

## path_within_prefixes

```rust
pub fn path_within_prefixes<P: AsRef<str>>(
    path: &str,
    prefixes: &[P],
    empty_matches_all: bool,
) -> bool
```

按规范化路径段边界校验 `path` 是否等于或位于 `prefixes` 任一前缀下（`src` 不会误匹配 `src2/a.rs`）。空前缀列表行为由 `empty_matches_all` 显式控制。

```rust
assert!(parse_gate::path_within_prefixes(".\\src\\a.rs", &["src"], false));
assert!(!parse_gate::path_within_prefixes("src2/a.rs", &["src"], false));
```

## parse_semver_core

```rust
pub fn parse_semver_core(raw: &str) -> Result<(u64, u64, u64), &'static str>
```

严格解析 SemVer 核心三元组 `(major, minor, patch)`：支持可选前导 `v`/`V`，先剥离可选的非空 `+build`（build 内不得再含 `+`）再剥离可选的非空 `-prerelease`。缺段、空后缀、非数字段或带前导零的核心数字段返回 `Err("PARSE_SEMVER_INVALID")`，整数溢出返回 `Err("PARSE_SEMVER_OVERFLOW")`。

```rust
assert_eq!(parse_gate::parse_semver_core("v1.2.3-rc1+build"), Ok((1, 2, 3)));
assert_eq!(parse_gate::parse_semver_core("1.2"), Err("PARSE_SEMVER_INVALID"));
```

## split_chunks

```rust
pub fn split_chunks(data: &[u8], chunk_size: usize) -> Result<Vec<&[u8]>, &'static str>
```

将字节切片零拷贝切分为最多 `chunk_size` 字节的连续分块；`chunk_size == 0` 返回 `Err("PARSE_CHUNK_SIZE_INVALID")`，空输入返回 `Ok(vec![])`。

```rust
assert_eq!(parse_gate::split_chunks(b"abcdefg", 3), Ok(vec![&b"abc"[..], &b"def"[..], &b"g"[..]]));
assert_eq!(parse_gate::split_chunks(b"abc", 0), Err("PARSE_CHUNK_SIZE_INVALID"));
```

## reassemble_chunks

```rust
pub fn reassemble_chunks<T: AsRef<[u8]>>(chunks: &[Option<T>]) -> Result<Vec<u8>, &'static str>
```

Fail-Closed 重组字节分块：任一槽位为 `None` 时返回 `Err("PARSE_CHUNK_MISSING")`，全部齐备时按序预分配并拼接返回 `Ok(Vec<u8>)`。

```rust
assert_eq!(parse_gate::reassemble_chunks(&[Some(&b"ab"[..]), Some(&b"cd"[..])]), Ok(b"abcd".to_vec()));
assert_eq!(parse_gate::reassemble_chunks(&[Some(&b"ab"[..]), None]), Err("PARSE_CHUNK_MISSING"));
```

## ImageMimeRule

```rust
pub struct ImageMimeRule {
    pub ext: &'static str,
    pub mime: &'static str,
}
```

常见栅格图片扩展名到 MIME 类型的映射行结构；由 `image_mime_for_ext` 的规则表使用，要求 `ext` 唯一。

```rust
let row = parse_gate::ImageMimeRule { ext: "png", mime: "image/png" };
assert_eq!(row.ext, "png");
assert_eq!(row.mime, "image/png");
```

## image_mime_for_ext

```rust
pub fn image_mime_for_ext(raw: &str) -> Option<&'static str>
```

去除首尾空白、仅剥离一个前导 `.` 并转 ASCII 小写后，经 `table_engine` 查询常见栅格图片扩展名的 MIME 类型（`png`/`jpg`/`jpeg`/`webp`/`gif`）。未命中或规则重复返回 `None`。

```rust
assert_eq!(parse_gate::image_mime_for_ext(".PNG"), Some("image/png"));
assert_eq!(parse_gate::image_mime_for_ext("jpg"), Some("image/jpeg"));
assert_eq!(parse_gate::image_mime_for_ext("bmp"), None);
```

## render_template

```rust
pub fn render_template(
    template: &str,
    placeholders: &[(&str, &str)],
) -> Result<String, &'static str>
```

单遍扫描模板中的 `{name}` 占位符并按 `placeholders` 替换：替换值原样插入且不会被再次扫描，未知占位符与孤立花括号保持字面量；重复占位符键返回 `Err("PARSE_TEMPLATE_DUPLICATE_KEY")`。

```rust
assert_eq!(
    parse_gate::render_template("hello {name}: {body}", &[("name", "a"), ("body", "{x}")]),
    Ok("hello a: {x}".to_string())
);
assert_eq!(
    parse_gate::render_template("{a}", &[("a", "1"), ("a", "2")]),
    Err("PARSE_TEMPLATE_DUPLICATE_KEY")
);
```
