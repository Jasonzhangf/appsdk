// @chip:circuit-pure
//! Strict SemVer parsing, capability bitmask encoding, and fail-closed
//! protocol/kernel compatibility negotiation via `flag_lut` and `table_engine`.

use super::operators::{cmp, flag_lut, logic, lut, mux, parse_gate};
use flag_lut::{FlagRow, ANY, IS, NOT};

/// Parsed `(major, minor, patch)` semantic version with lexicographic ordering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemVer {
    pub major: u32,
    pub minor: u32,
    pub patch: u32,
}

impl SemVer {
    #[inline(always)]
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }
}

/// Parse a strict semantic version string into `u32` components via [`parse_gate::parse_semver_core`].
/// Fails closed on invalid syntax or components exceeding `u32::MAX`.
pub fn parse_semver_strict(raw: &str) -> Result<SemVer, &'static str> {
    let (major, minor, patch) = parse_gate::parse_semver_core(raw)?;
    Ok(SemVer::new(
        u32::try_from(major).map_err(|_| "COMPAT_SEMVER_OVERFLOW")?,
        u32::try_from(minor).map_err(|_| "COMPAT_SEMVER_OVERFLOW")?,
        u32::try_from(patch).map_err(|_| "COMPAT_SEMVER_OVERFLOW")?,
    ))
}

/// Encode declared capability names into a `u64` bitmask ordered by `catalog` index (up to 64 bits).
pub fn encode_capability_mask(caps: &[String], catalog: &[&str]) -> u64 {
    catalog
        .iter()
        .take(64)
        .enumerate()
        .fold(0u64, |mask, (idx, name)| {
            let present = caps.iter().fold(false, |found, cap| {
                logic::or(found, cmp::eq(cap.as_str(), *name))
            });
            mux::mux2(present, mask | (1u64 << idx), mask)
        })
}

/// Return the bitmask of required capabilities absent from `provided_mask`.
#[inline(always)]
pub const fn missing_capabilities_mask(required_mask: u64, provided_mask: u64) -> u64 {
    required_mask & !provided_mask
}

/// Cold compatibility policy bounding protocol major/minor, kernel range, and required capabilities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompatPolicy {
    pub protocol_major: u32,
    pub min_protocol_minor: u32,
    pub max_protocol_minor: u32,
    pub min_kernel: SemVer,
    pub max_kernel: SemVer,
    pub required_capabilities: u64,
}

/// Incoming client/peer compatibility request facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompatRequest {
    pub protocol_major: u32,
    pub protocol_minor: u32,
    pub kernel: SemVer,
    pub provided_capabilities: u64,
}

/// Deterministic compatibility negotiation verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompatVerdict {
    Compatible,
    ProtocolMajorMismatch,
    ProtocolMinorUnsupported,
    KernelOutOfRange,
    MissingCapabilities,
}

// Disjoint and exhaustive PLA truth table over `[major_ok, minor_ok, kernel_ok, caps_ok]`.
const COMPAT_PLA_ROWS: &[FlagRow<CompatVerdict, 4>] = &[
    FlagRow {
        when: [NOT, ANY, ANY, ANY],
        out: CompatVerdict::ProtocolMajorMismatch,
    },
    FlagRow {
        when: [IS, NOT, ANY, ANY],
        out: CompatVerdict::ProtocolMinorUnsupported,
    },
    FlagRow {
        when: [IS, IS, NOT, ANY],
        out: CompatVerdict::KernelOutOfRange,
    },
    FlagRow {
        when: [IS, IS, IS, NOT],
        out: CompatVerdict::MissingCapabilities,
    },
    FlagRow {
        when: [IS, IS, IS, IS],
        out: CompatVerdict::Compatible,
    },
];

/// Evaluate compatibility fail-closed against `policy` and `req`.
/// Rejects inverted minor or kernel bounds with `Err`.
pub fn negotiate_compat(
    policy: &CompatPolicy,
    req: &CompatRequest,
) -> Result<CompatVerdict, &'static str> {
    mux::require(
        cmp::le(policy.min_protocol_minor, policy.max_protocol_minor),
        "COMPAT_PROTOCOL_BOUNDS_INVERTED",
    )?;
    mux::require(
        cmp::le(policy.min_kernel, policy.max_kernel),
        "COMPAT_KERNEL_BOUNDS_INVERTED",
    )?;
    let facts = [
        cmp::eq(req.protocol_major, policy.protocol_major),
        cmp::in_range_incl(
            req.protocol_minor,
            policy.min_protocol_minor,
            policy.max_protocol_minor,
        ),
        cmp::in_range_incl(req.kernel, policy.min_kernel, policy.max_kernel),
        cmp::eq(
            missing_capabilities_mask(policy.required_capabilities, req.provided_capabilities),
            0,
        ),
    ];
    lut::pla_unique(
        COMPAT_PLA_ROWS,
        |row| {
            row.when
                .iter()
                .zip(facts.iter())
                .all(|(expected, actual)| lut::cell_eq(*expected, *actual))
        },
        |row| Ok(row.out),
    )
}
