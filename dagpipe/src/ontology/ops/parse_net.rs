// @chip:circuit-pure
//! Network endpoint, IPv4, duration, normalized path, and SemVer core parsers.

use super::{logic, mux};

/// Strict zero-heap dotted-quad IPv4 parser: exactly 4 segments, each 1..=3 ASCII digits in `0..=255`.
#[inline(always)]
pub fn parse_ipv4_octets(raw: &str) -> Option<[u8; 4]> {
    let valid_raw = logic::and(
        logic::not(raw.is_empty()),
        logic::not(raw.bytes().any(|b| b.is_ascii_whitespace())),
    );
    valid_raw.then(|| {
        let mut out = [0u8; 4];
        let mut parts = raw.split('.');
        let filled = out.iter_mut().try_for_each(|slot| {
            let part = parts.next()?;
            let ok = logic::and3(
                logic::not(part.is_empty()),
                part.len() <= 3,
                part.bytes().all(|b| b.is_ascii_digit()),
            );
            let val = ok.then(|| part.parse::<u16>().ok()).flatten()?;
            (val <= 255).then(|| *slot = val as u8)
        });
        filled.and_then(|()| parts.next().is_none().then_some(out))
    })?
}

/// Validate a decimal TCP/UDP port string as pure ASCII digits in `1..=65535`.
#[inline(always)]
fn parse_endpoint_port(digits: &str) -> Option<u16> {
    let ok = logic::and(
        logic::not(digits.is_empty()),
        digits.bytes().all(|b| b.is_ascii_digit()),
    );
    ok.then(|| digits.parse::<u16>().ok())
        .flatten()
        .filter(|&port| port >= 1)
}

fn valid_url_scheme(scheme: &str) -> bool {
    let mut bytes = scheme.bytes();
    bytes.next().is_some_and(|first| {
        first.is_ascii_alphabetic()
            && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-' || b == b'.')
    })
}

fn extract_bracketed_host(userless: &str) -> Option<&str> {
    let rest = userless.strip_prefix('[')?;
    let (inside, tail) = rest.split_once(']')?;
    let tail_ok = tail.is_empty()
        || tail
            .strip_prefix(':')
            .and_then(parse_endpoint_port)
            .is_some();
    logic::and(logic::not(inside.is_empty()), tail_ok).then_some(inside)
}

fn extract_plain_host(userless: &str) -> Option<&str> {
    let colon_count = userless.bytes().filter(|&b| b == b':').count();
    (colon_count <= 1).then(|| {
        userless
            .split_once(':')
            .map_or(Some(userless), |(host, port)| {
                parse_endpoint_port(port).map(|_| host)
            })
    })?
}

/// Extract normalized lowercase host from a URL or bare authority.
/// Supports `scheme://`, `userinfo@`, path/query/fragment, `[IPv6]`, and optional valid `:port`.
pub fn extract_url_host(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let after_scheme = trimmed
        .split_once("://")
        .filter(|(scheme, _)| valid_url_scheme(scheme))
        .map_or(trimmed, |(_, rest)| rest);
    let authority = after_scheme
        .split(|c| c == '/' || c == '?' || c == '#')
        .next()
        .unwrap_or("");
    let userless = authority.rsplit('@').next().unwrap_or(authority);
    let host = mux::mux_opt_lazy(
        userless.starts_with('[').then_some(()),
        |()| extract_bracketed_host(userless),
        || extract_plain_host(userless),
    )?;
    let valid_host = logic::and4(
        logic::not(host.is_empty()),
        logic::not(host.contains(char::is_whitespace)),
        logic::not(host.contains('[')),
        logic::not(host.contains(']')),
    );
    valid_host.then(|| host.to_ascii_lowercase())
}

fn split_bracketed_endpoint(trimmed: &str) -> Option<(&str, Option<u16>)> {
    let rest = trimmed.strip_prefix('[')?;
    let end = rest.find(']')?;
    let inside = &rest[..end];
    let ok = logic::and(
        logic::not(inside.is_empty()),
        logic::not(inside.contains('[')),
    );
    ok.then(|| {
        let host = &trimmed[..end + 2];
        let tail = &rest[end + 1..];
        tail.is_empty().then_some((host, None)).or_else(|| {
            tail.strip_prefix(':')
                .and_then(parse_endpoint_port)
                .map(|port| (host, Some(port)))
        })
    })?
}

/// Zero-copy split of a bare endpoint (`host`, `host:port`, `[IPv6]`, `[IPv6]:port`, or bare IPv6).
/// Bracketed IPv6 keeps its brackets in the returned host slice. Ports must be pure ASCII digits in `1..=65535`.
pub fn split_host_port(raw: &str) -> Option<(&str, Option<u16>)> {
    let trimmed = raw.trim();
    let usable = logic::and(
        logic::not(trimmed.is_empty()),
        logic::not(trimmed.contains(char::is_whitespace)),
    );
    usable.then(|| {
        mux::mux_opt_lazy(
            trimmed.starts_with('[').then_some(()),
            |()| split_bracketed_endpoint(trimmed),
            || {
                let no_brackets = logic::and(
                    logic::not(trimmed.contains('[')),
                    logic::not(trimmed.contains(']')),
                );
                let colon_count = trimmed.bytes().filter(|&b| b == b':').count();
                no_brackets.then(|| {
                    mux::mux_opt_lazy(
                        (colon_count == 1).then_some(()),
                        |()| {
                            let (host, port_str) = trimmed.rsplit_once(':')?;
                            logic::not(host.is_empty())
                                .then(|| parse_endpoint_port(port_str).map(|p| (host, Some(p))))?
                        },
                        || Some((trimmed, None)),
                    )
                })?
            },
        )
    })?
}

/// Parse `<digits><ms|s|m|h|d>` (or bare digits multiplied by `default_unit_ms`) into milliseconds.
/// ASCII case-insensitive after `trim()`. Business tokens like `"0"`/`"none"`/`"never"` stay in callers.
pub fn parse_duration_ms(raw: &str, default_unit_ms: u64) -> Result<u64, &'static str> {
    const UNITS: &[(&str, u64)] = &[
        ("ms", 1),
        ("s", 1_000),
        ("m", 60_000),
        ("h", 3_600_000),
        ("d", 86_400_000),
    ];
    let trimmed = raw.trim();
    mux::require(logic::not(trimmed.is_empty()), "PARSE_DURATION_EMPTY")?;
    let lower = trimmed.to_ascii_lowercase();
    let (digits, unit_ms) = UNITS
        .iter()
        .find_map(|&(suffix, ms)| lower.strip_suffix(suffix).map(|prefix| (prefix, ms)))
        .ok_or("PARSE_DURATION_INVALID_UNIT")
        .or_else(|err| {
            mux::select_result(default_unit_ms != 0, (lower.as_str(), default_unit_ms), err)
        })?;
    let valid_digits = logic::and(
        logic::not(digits.is_empty()),
        digits.bytes().all(|b| b.is_ascii_digit()),
    );
    mux::require(valid_digits, "PARSE_DURATION_INVALID")?;
    let amount = digits
        .parse::<u64>()
        .map_err(|_| "PARSE_DURATION_OVERFLOW")?;
    amount.checked_mul(unit_ms).ok_or("PARSE_DURATION_OVERFLOW")
}

/// Normalize a relative slash-style path: trim, convert `\` to `/`, collapse repeated `/`,
/// strip leading `./` segments, and drop trailing `/` (except for bare root `"/"`).
pub fn normalize_rel_path(path: &str) -> String {
    let trimmed = path.trim();
    let (collapsed, _) = trimmed.chars().fold(
        (String::with_capacity(trimmed.len()), false),
        |(mut out, prev_slash), ch| {
            let mapped = mux::mux2(ch == '\\', '/', ch);
            let is_slash = mapped == '/';
            let emit = logic::or(logic::not(is_slash), logic::not(prev_slash));
            emit.then(|| out.push(mapped));
            (out, is_slash)
        },
    );
    let stripped = (0..collapsed.len() / 2).fold(collapsed.as_str(), |cur, _| {
        cur.strip_prefix("./").unwrap_or(cur)
    });
    let trimmed_end = mux::mux2(stripped == "/", stripped, stripped.trim_end_matches('/'));
    mux::mux2_owned(trimmed_end == ".", String::new(), trimmed_end.to_string())
}

/// Check whether normalized `path` equals or sits beneath any normalized prefix in `prefixes`.
/// Empty prefix list behavior is explicitly controlled by `empty_matches_all`.
pub fn path_within_prefixes<P: AsRef<str>>(
    path: &str,
    prefixes: &[P],
    empty_matches_all: bool,
) -> bool {
    let norm = normalize_rel_path(path);
    mux::mux2(
        prefixes.is_empty(),
        empty_matches_all,
        table_engine::ordered(prefixes, |raw| {
            let p = normalize_rel_path(raw.as_ref());
            let non_empty = logic::not(p.is_empty());
            let is_root = p == "/";
            let exact_or_sub =
                norm == p || (norm.starts_with(&p) && norm.as_bytes().get(p.len()) == Some(&b'/'));
            logic::and(
                non_empty,
                mux::mux2(is_root, norm.starts_with('/'), exact_or_sub),
            )
        })
        .is_some(),
    )
}

fn parse_semver_part(part: Option<&str>) -> Result<u64, &'static str> {
    let s = part.ok_or("PARSE_SEMVER_INVALID")?;
    let leading_zero = s.len() > 1 && s.starts_with('0');
    let ok = logic::and3(
        logic::not(s.is_empty()),
        s.bytes().all(|b| b.is_ascii_digit()),
        logic::not(leading_zero),
    );
    mux::require(ok, "PARSE_SEMVER_INVALID")?;
    s.parse::<u64>().map_err(|_| "PARSE_SEMVER_OVERFLOW")
}

/// Strict SemVer core `(major, minor, patch)` parser.
/// Accepts optional leading `v`/`V`, strips optional non-empty `+build` then `-prerelease`.
/// Rejects missing segments, empty suffixes, extra `+` in build, non-digit components, or
/// numeric components with leading zeroes with `Err("PARSE_SEMVER_INVALID")`, and integer
/// overflow with `Err("PARSE_SEMVER_OVERFLOW")`.
pub fn parse_semver_core(raw: &str) -> Result<(u64, u64, u64), &'static str> {
    let trimmed = raw.trim();
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let without_build = without_v
        .split_once('+')
        .map_or(Ok(without_v), |(core, build)| {
            let valid = logic::and(
                logic::not(build.is_empty()),
                logic::not(build.contains('+')),
            );
            mux::select_result(valid, core, "PARSE_SEMVER_INVALID")
        })?;
    let core = without_build
        .split_once('-')
        .map_or(Ok(without_build), |(core, pre)| {
            mux::select_result(logic::not(pre.is_empty()), core, "PARSE_SEMVER_INVALID")
        })?;
    let mut parts = core.split('.');
    let major = parse_semver_part(parts.next())?;
    let minor = parse_semver_part(parts.next())?;
    let patch = parse_semver_part(parts.next())?;
    mux::require(parts.next().is_none(), "PARSE_SEMVER_INVALID")?;
    Ok((major, minor, patch))
}
