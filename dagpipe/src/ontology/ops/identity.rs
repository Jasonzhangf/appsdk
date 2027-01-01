// @chip:circuit-pure
//! Canonical identity keys, case-folded matching, and ordered alias resolution.

use super::{logic, mux};

/// Static alias row normalizing a legacy/display alias to a canonical app key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AliasRow {
    pub alias: &'static str,
    pub canonical: &'static str,
}

/// Trim, ASCII case-fold, and resolve optional alias rows (duplicates fail closed).
#[inline(always)]
pub fn canonical_key(input: &str, aliases: &[AliasRow]) -> Result<String, &'static str> {
    let trimmed = input.trim();
    let key = table_engine::find_rule(aliases, |row| row.alias.eq_ignore_ascii_case(trimmed))?
        .map(|row| row.canonical)
        .unwrap_or(trimmed);
    Ok(key.to_ascii_lowercase())
}

/// Case-insensitive trimmed identity key equality.
#[inline(always)]
pub fn key_eq(left: &str, right: &str) -> bool {
    left.trim().eq_ignore_ascii_case(right.trim())
}

/// First index whose trimmed key matches `wanted` case-insensitively.
#[inline(always)]
pub fn find_key_index(items: &[&str], wanted: &str) -> Option<usize> {
    table_engine::position(items, |item| key_eq(item, wanted))
}

/// Trim `raw` and reject empty or whitespace-only values with `err`.
#[inline(always)]
pub fn validate_non_empty_trimmed<'a>(
    raw: &'a str,
    err: &'static str,
) -> Result<&'a str, &'static str> {
    let trimmed = raw.trim();
    mux::select_result(logic::not(trimmed.is_empty()), trimmed, err)
}

/// Reject external actors whose trimmed identifier ends with a non-empty `forbidden_suffix`.
#[inline(always)]
pub fn check_external_suffix_boundary(
    actor: &str,
    forbidden_suffix: &str,
    is_external: bool,
    err: &'static str,
) -> Result<(), &'static str> {
    let has_forbidden = logic::and(
        logic::not(forbidden_suffix.is_empty()),
        actor.trim().ends_with(forbidden_suffix),
    );
    let blocked = logic::and(is_external, has_forbidden);
    mux::require(logic::not(blocked), err)
}

/// Deterministically split `<scope><sep><name>` on the first `sep`, trimming both sides
/// and rejecting missing separators or empty/whitespace-only parts.
#[inline(always)]
pub fn split_scoped_key<'a>(raw: &'a str, sep: char) -> Result<(&'a str, &'a str), &'static str> {
    let (scope_raw, name_raw) = raw.split_once(sep).ok_or("IDENTITY_SCOPED_KEY_INVALID")?;
    let scope = validate_non_empty_trimmed(scope_raw, "IDENTITY_SCOPED_KEY_INVALID")?;
    let name = validate_non_empty_trimmed(name_raw, "IDENTITY_SCOPED_KEY_INVALID")?;
    Ok((scope, name))
}
