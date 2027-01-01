//! 5-gate WASM chip conformance runner using `ChipHost`.

use super::host::ChipHost;
use super::policy::{
    check_abi_version, check_output_match, check_purity, check_zero_mem_growth,
    encode_spec_payload, percentile_us, round_3, DEFAULT_ABI_VERSION, DEFAULT_FAULT_OUT_CAP,
    DEFAULT_OUT_CAP, SENTINEL_FAULT, SENTINEL_GEN, WARMUP_ITERS,
};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::time::Instant;

fn run_legal_cases<'a>(host: &mut ChipHost, spec: &'a Value) -> Result<&'a [Value], String> {
    let legal = spec["legal_cases"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| "legal_cases required".to_string())?;
    for c in legal {
        let name = c["name"].as_str().unwrap_or("case");
        let t = encode_spec_payload(c.get("table"));
        let inp = encode_spec_payload(c.get("input"));
        let cap = c["out_cap"].as_u64().unwrap_or(DEFAULT_OUT_CAP as u64) as usize;
        let (c1, o1, _) = host.run_once(&t, &inp, cap)?;
        let (c2, o2, _) = host.run_once(&t, &inp, cap)?;
        if c1 < 0 {
            return Err(format!("{name}: expected >=0, got {c1}"));
        }
        check_output_match(
            name,
            o1.as_deref().unwrap_or(""),
            c["expected"].as_str(),
            c.get("expected_json"),
        )?;
        if c2 != c1 || o2 != o1 {
            return Err(format!("{name}: non-deterministic output"));
        }
    }
    Ok(legal)
}

fn run_table_control_cases(host: &mut ChipHost, spec: &Value) -> Result<(), String> {
    let controls = spec["table_control_cases"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| "table_control_cases required".to_string())?;
    for tc in controls {
        let name = tc["name"].as_str().unwrap_or("table_control");
        let inp = encode_spec_payload(tc.get("input"));
        let cap = tc["out_cap"].as_u64().unwrap_or(DEFAULT_OUT_CAP as u64) as usize;
        let (ca, oa, _) = host.run_once(&encode_spec_payload(tc.get("table_a")), &inp, cap)?;
        let (cb, ob, _) = host.run_once(&encode_spec_payload(tc.get("table_b")), &inp, cap)?;
        if ca < 0 || cb < 0 {
            return Err(format!("{name}: failed with ({ca}, {cb})"));
        }
        let ga = oa.as_deref().unwrap_or("");
        let gb = ob.as_deref().unwrap_or("");
        check_output_match(
            &format!("{name} table_a"),
            ga,
            tc["expected_a"].as_str(),
            tc.get("expected_a_json"),
        )?;
        check_output_match(
            &format!("{name} table_b"),
            gb,
            tc["expected_b"].as_str(),
            tc.get("expected_b_json"),
        )?;
        if ga == gb {
            return Err(format!("{name}: swapping table must change behavior"));
        }
    }
    Ok(())
}

fn run_generalizability_case(host: &mut ChipHost, g: &Value) -> Result<String, String> {
    let domain = g["domain"].as_str().unwrap_or("").to_string();
    let t = host.alloc_write(&encode_spec_payload(g.get("table")))?;
    let cap = g["out_cap"].as_u64().unwrap_or(DEFAULT_OUT_CAP as u64) as usize;
    let out = host.alloc_filled(cap, SENTINEL_GEN)?;
    for chk in g["checks"].as_array().into_iter().flatten() {
        let inp = host.alloc_write(&encode_spec_payload(chk.get("input")))?;
        let n = host
            .call_eval((t.0, t.1, inp.0, inp.1, out.0, out.1))
            .map_err(|e| format!("{domain}: chip_eval trap: {e}"))?;
        if n < 0 {
            host.free_buf(inp);
            host.free_buf(out);
            host.free_buf(t);
            return Err(format!("{domain}: failed with {n}"));
        }
        let got = String::from_utf8(host.read_slice(out.0, n as usize))
            .map_err(|e| format!("{domain}: invalid UTF-8: {e}"))?;
        host.free_buf(inp);
        check_output_match(
            &domain,
            &got,
            chk["expected"].as_str(),
            chk.get("expected_json"),
        )?;
    }
    host.free_buf(out);
    host.free_buf(t);
    Ok(domain)
}

fn run_generalizability_cases(host: &mut ChipHost, spec: &Value) -> Result<Vec<String>, String> {
    let gens = spec["generalizability_cases"]
        .as_array()
        .filter(|a| a.len() >= 2)
        .ok_or_else(|| {
            "At least 2 distinct domains required in generalizability_cases".to_string()
        })?;
    let mut domains = BTreeSet::new();
    for g in gens {
        domains.insert(run_generalizability_case(host, g)?);
    }
    if domains.len() < 2 {
        return Err("generalizability_cases must cover >=2 distinct domains".into());
    }
    Ok(domains.into_iter().collect())
}

fn alloc_maybe_null(
    host: &mut ChipHost,
    bytes: &[u8],
    is_null: bool,
) -> Result<(i32, i32), String> {
    if is_null {
        Ok((0, bytes.len().max(4) as i32))
    } else {
        host.alloc_write(bytes)
    }
}

fn free_if_allocated(host: &mut ChipHost, buf: (i32, i32), is_null: bool) {
    if !is_null {
        host.free_buf(buf);
    }
}

fn run_fault_case(host: &mut ChipHost, fc: &Value) -> Result<(), String> {
    let name = fc["name"].as_str().unwrap_or("fault");
    let null_t = fc["null_table_ptr"].as_bool().unwrap_or(false);
    let null_i = fc["null_input_ptr"].as_bool().unwrap_or(false);
    let t = alloc_maybe_null(host, &encode_spec_payload(fc.get("table")), null_t)?;
    let inp = alloc_maybe_null(host, &encode_spec_payload(fc.get("input")), null_i)?;
    let cap = fc["out_cap"]
        .as_u64()
        .unwrap_or(DEFAULT_FAULT_OUT_CAP as u64) as usize;
    let out = host.alloc_filled(cap, SENTINEL_FAULT)?;
    let code = host
        .call_eval((t.0, t.1, inp.0, inp.1, out.0, out.1))
        .map_err(|e| format!("{name}: trap: {e}"))?;
    let untouched = host
        .read_slice(out.0, out.1 as usize)
        .iter()
        .all(|b| *b == SENTINEL_FAULT);
    host.free_buf(out);
    free_if_allocated(host, inp, null_i);
    free_if_allocated(host, t, null_t);
    let exp = fc["expected_code"].as_i64().unwrap_or(-1);
    if code != exp {
        return Err(format!("{name}: expected code {exp}, got {code}"));
    }
    if cap > 0 && !untouched {
        return Err(format!("{name}: output buffer mutated on error/refusal"));
    }
    Ok(())
}

fn run_fault_cases(host: &mut ChipHost, spec: &Value) -> Result<usize, String> {
    let faults = spec["fault_cases"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| "fault_cases required".to_string())?;
    for fc in faults {
        run_fault_case(host, fc)?;
    }
    Ok(faults.len())
}

fn run_overlap_check(host: &mut ChipHost, first_legal: &Value) -> Result<(), String> {
    let t = host.alloc_write(&encode_spec_payload(first_legal.get("table")))?;
    let inp = host.alloc_write(&encode_spec_payload(first_legal.get("input")))?;
    let t_snap = host.read_slice(t.0, t.1 as usize);
    let i_snap = host.read_slice(inp.0, inp.1 as usize);
    let ct = host
        .call_eval((t.0, t.1, inp.0, inp.1, t.0, t.1))
        .map_err(|e| format!("overlap table trap: {e}"))?;
    let t_after = host.read_slice(t.0, t.1 as usize);
    let ci = host
        .call_eval((t.0, t.1, inp.0, inp.1, inp.0, inp.1))
        .map_err(|e| format!("overlap input trap: {e}"))?;
    let i_after = host.read_slice(inp.0, inp.1 as usize);
    host.free_buf(inp);
    host.free_buf(t);
    if ct != -1 || t_after != t_snap {
        return Err(format!(
            "overlapping out/table must return -1 without mutation (got {ct})"
        ));
    }
    if ci != -1 || i_after != i_snap {
        return Err(format!(
            "overlapping out/input must return -1 without mutation (got {ci})"
        ));
    }
    Ok(())
}

fn run_perf_loop(
    host: &mut ChipHost,
    args: (i32, i32, i32, i32, i32, i32),
    iterations: usize,
    label: &str,
    record: Option<&mut Vec<f64>>,
) -> Result<(), String> {
    let mut rec = record;
    for i in 0..iterations {
        let s = Instant::now();
        let n = host
            .call_eval(args)
            .map_err(|e| format!("{label} {i} trap: {e}"))?;
        if n < 0 {
            return Err(format!("{label} {i} failed with {n}"));
        }
        if let Some(latencies) = rec.as_mut() {
            latencies.push(s.elapsed().as_nanos() as f64 / 1000.0);
        }
    }
    Ok(())
}

fn format_perf_report(
    iterations: usize,
    total_ns: f64,
    mut latencies: Vec<f64>,
    mem_before: usize,
    mem_after: usize,
) -> Value {
    latencies.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    json!({
        "iterations": iterations,
        "ops_per_sec": ((iterations as f64 * 1e9) / total_ns).round() as u64,
        "p50_us": round_3(percentile_us(&latencies, 0.5)),
        "p95_us": round_3(percentile_us(&latencies, 0.95)),
        "p99_us": round_3(percentile_us(&latencies, 0.99)),
        "memory_bytes_before": mem_before,
        "memory_bytes_after": mem_after,
        "zero_page_growth": mem_before == mem_after,
    })
}

fn run_perf_budget(host: &mut ChipHost, spec: &Value) -> Result<Value, String> {
    let perf = &spec["perf_budget"];
    let iterations = perf["iterations"]
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or_else(|| "perf_budget required".to_string())? as usize;
    let pt = host.alloc_write(&encode_spec_payload(perf.get("table")))?;
    let pi = host.alloc_write(&encode_spec_payload(perf.get("input")))?;
    let cap = perf["out_cap"].as_u64().unwrap_or(DEFAULT_OUT_CAP as u64) as usize;
    let po = host.alloc_filled(cap, 0)?;
    let args = (pt.0, pt.1, pi.0, pi.1, po.0, po.1);
    run_perf_loop(host, args, WARMUP_ITERS, "perf warmup", None)?;
    let mem_before = host.mem_bytes();
    let mut latencies = Vec::with_capacity(iterations);
    let t_start = Instant::now();
    run_perf_loop(host, args, iterations, "perf iter", Some(&mut latencies))?;
    let total_ns = t_start.elapsed().as_nanos().max(1) as f64;
    let mem_after = host.mem_bytes();
    let req_zero = perf["require_zero_memory_growth"]
        .as_bool()
        .unwrap_or(false);
    check_zero_mem_growth(req_zero, mem_before, mem_after)?;
    let chk_len = host
        .call_eval(args)
        .map_err(|e| format!("perf check trap: {e}"))?;
    let chk_out = String::from_utf8(host.read_slice(po.0, chk_len.max(0) as usize))
        .map_err(|e| format!("perf check invalid UTF-8: {e}"))?;
    check_output_match(
        "perf_budget",
        &chk_out,
        perf["expected"].as_str(),
        perf.get("expected_json"),
    )?;
    host.free_buf(po);
    host.free_buf(pi);
    host.free_buf(pt);
    Ok(format_perf_report(
        iterations, total_ns, latencies, mem_before, mem_after,
    ))
}

pub(crate) fn run_conformance(wasm_path: &Path, spec_path: &Path) -> Result<Value, String> {
    let wasm_bytes =
        fs::read(wasm_path).map_err(|e| format!("failed to read {}: {e}", wasm_path.display()))?;
    let spec_raw = fs::read_to_string(spec_path)
        .map_err(|e| format!("failed to read {}: {e}", spec_path.display()))?;
    let spec: Value = serde_json::from_str(&spec_raw)
        .map_err(|e| format!("invalid conformance spec {}: {e}", spec_path.display()))?;
    let mut host = ChipHost::load(&wasm_bytes)?;
    check_purity(
        spec["pure_no_imports"].as_bool().unwrap_or(false),
        host.import_count(),
    )?;
    let expected_abi = spec["abi_version"]
        .as_i64()
        .map(|v| v as i32)
        .unwrap_or(DEFAULT_ABI_VERSION);
    check_abi_version(host.abi_version(), expected_abi)?;
    let legal = run_legal_cases(&mut host, &spec)?;
    run_table_control_cases(&mut host, &spec)?;
    let domains = run_generalizability_cases(&mut host, &spec)?;
    let fault_count = run_fault_cases(&mut host, &spec)?;
    run_overlap_check(&mut host, &legal[0])?;
    let perf = run_perf_budget(&mut host, &spec)?;
    Ok(json!({
        "chip_id": spec["chip_id"],
        "version": spec["version"],
        "archetype": spec["archetype"],
        "abi_version": host.abi_version(),
        "wasm_bytes": wasm_bytes.len(),
        "host_imports": host.import_count(),
        "legal_cases": legal.len(),
        "generalizability_domains": domains,
        "fault_cases": fault_count,
        "perf": perf,
        "status": "PASS",
    }))
}
