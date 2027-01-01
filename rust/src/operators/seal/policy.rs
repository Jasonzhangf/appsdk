// @chip:circuit-pure
//! Pure policy circuit for WASM chip conformance (`seal verify` / `seal build`).

use serde_json::{json, Value};

pub(crate) const DEFAULT_OUT_CAP: usize = 16_384;
pub(crate) const DEFAULT_FAULT_OUT_CAP: usize = 256;
pub(crate) const WARMUP_ITERS: usize = 200;
pub(crate) const DEFAULT_ABI_VERSION: i32 = 1;

// @table:config id=seal.required_exports hit=all
pub(crate) const REQUIRED_EXPORTS: &[&str] = &[
    "memory",
    "chip_abi_version",
    "chip_alloc",
    "chip_dealloc",
    "chip_eval",
];

// @table:config id=seal.sentinel_bytes hit=unique
pub(crate) const SENTINEL_FAULT: u8 = 0xaa;
pub(crate) const SENTINEL_GEN: u8 = 0x55;

pub(crate) fn encode_spec_payload(val: Option<&Value>) -> Vec<u8> {
    val.map(|v| {
        v.is_null().then(Vec::new).unwrap_or_else(|| {
            v.as_str()
                .map(|s| s.as_bytes().to_vec())
                .unwrap_or_else(|| serde_json::to_vec(v).unwrap_or_default())
        })
    })
    .unwrap_or_default()
}

pub(crate) fn check_output_match(
    label: &str,
    got_text: &str,
    expected_text: Option<&str>,
    expected_json: Option<&Value>,
) -> Result<(), String> {
    expected_json
        .map(|exp| {
            let parsed: Value = serde_json::from_str(got_text)
                .map_err(|e| format!("{label}: invalid JSON output ({e}): {got_text}"))?;
            (parsed == *exp).then_some(()).ok_or_else(|| {
                format!("{label}: JSON output mismatch: got {parsed}, expected {exp}")
            })
        })
        .unwrap_or_else(|| {
            expected_text
                .map(|exp| {
                    (got_text == exp).then_some(()).ok_or_else(|| {
                        format!("{label}: output mismatch: got {got_text:?}, expected {exp:?}")
                    })
                })
                .unwrap_or(Ok(()))
        })
}

pub(crate) fn percentile_us(sorted: &[f64], p: f64) -> f64 {
    let n = sorted.len();
    let max_idx = n.saturating_sub(1);
    let idx = ((max_idx as f64) * p).floor() as usize;
    let clamped = idx.min(max_idx);
    sorted.get(clamped).copied().unwrap_or(0.0)
}

pub(crate) fn round_3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

pub(crate) fn build_manifest_json(report: &Value) -> Value {
    let chip_id = report["chip_id"].as_str().unwrap_or("");
    let host_imports = report["host_imports"].as_u64().unwrap_or(0);
    json!({
        "chip_id": chip_id,
        "version": report["version"],
        "archetype": report["archetype"],
        "abi_version": report["abi_version"],
        "pure_no_imports": host_imports == 0,
        "wasm_file": format!("{chip_id}.wasm"),
        "wasm_bytes": report["wasm_bytes"],
        "conformance_status": report["status"],
        "perf_summary": report["perf"],
    })
}

pub(crate) fn check_purity(pure_no_imports: bool, import_count: usize) -> Result<(), String> {
    (!pure_no_imports || import_count == 0)
        .then_some(())
        .ok_or_else(|| format!("Expected zero host imports for pure chip, got {import_count}"))
}

pub(crate) fn check_abi_version(got: i32, expected: i32) -> Result<(), String> {
    (got == expected)
        .then_some(())
        .ok_or_else(|| format!("ABI version mismatch: got {got}, expected {expected}"))
}

pub(crate) fn check_zero_mem_growth(
    required: bool,
    before: usize,
    after: usize,
) -> Result<(), String> {
    (!required || before == after)
        .then_some(())
        .ok_or_else(|| format!("Linear memory grew during hot loop: {before} -> {after}"))
}

pub(crate) fn is_sealed_manifest_match(spec_version: &str, manifest_version: &str) -> bool {
    !spec_version.is_empty() && spec_version == manifest_version
}

pub(crate) fn validate_chip_meta(chip_id: &str, version: &str) -> Result<(), String> {
    let ok = !chip_id.trim().is_empty() && !version.trim().is_empty();
    ok.then_some(())
        .ok_or_else(|| "chip_id/version missing in conformance.json".into())
}
