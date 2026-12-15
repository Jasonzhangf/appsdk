#!/usr/bin/env node
import fs from "node:fs";
import assert from "node:assert/strict";

const [, , wasmPath, specPath] = process.argv;
if (!wasmPath || !specPath) {
  console.error("Usage: wasm-chip-conformance.mjs <wasm-path> <conformance.json>");
  process.exit(2);
}

const wasmBytes = fs.readFileSync(wasmPath);
const spec = JSON.parse(fs.readFileSync(specPath, "utf8"));
const encoder = new TextEncoder();
const decoder = new TextDecoder();

// Gate 1: Sandbox Purity & ABI
const mod = new WebAssembly.Module(wasmBytes);
const imports = WebAssembly.Module.imports(mod);
if (spec.pure_no_imports) {
  assert.equal(
    imports.length,
    0,
    `Expected zero host imports for pure chip, got ${JSON.stringify(imports)}`
  );
}
const instance = new WebAssembly.Instance(mod, {});
const ex = instance.exports;
for (const name of ["memory", "chip_abi_version", "chip_alloc", "chip_dealloc", "chip_eval"]) {
  assert.ok(ex[name], `Missing required export: ${name}`);
}
const abiVersion = Number(ex.chip_abi_version());
assert.equal(abiVersion, spec.abi_version ?? 1, `ABI version mismatch: ${abiVersion}`);

function allocWrite(bytes) {
  if (bytes.length === 0) return { ptr: 0, len: 0 };
  const ptr = Number(ex.chip_alloc(bytes.length));
  assert.ok(ptr > 0, `chip_alloc(${bytes.length}) returned null`);
  new Uint8Array(ex.memory.buffer, ptr, bytes.length).set(bytes);
  return { ptr, len: bytes.length };
}

function allocFilled(len, fillByte) {
  if (len === 0) return { ptr: 0, len: 0 };
  const ptr = Number(ex.chip_alloc(len));
  assert.ok(ptr > 0, `chip_alloc(${len}) returned null`);
  new Uint8Array(ex.memory.buffer, ptr, len).fill(fillByte);
  return { ptr, len };
}

function freeBuf(buf) {
  if (buf.ptr !== 0 && buf.len !== 0) {
    ex.chip_dealloc(buf.ptr, buf.len);
  }
}

function runOnce(tableBytes, inputBytes, outCap = 4096) {
  const t = allocWrite(tableBytes);
  const inp = allocWrite(inputBytes);
  const out = allocFilled(outCap, 0xaa);
  try {
    const code = Number(ex.chip_eval(t.ptr, t.len, inp.ptr, inp.len, out.ptr, out.len));
    const slice = new Uint8Array(ex.memory.buffer, out.ptr, out.len);
    return {
      code,
      output: code >= 0 ? decoder.decode(slice.subarray(0, code)) : null,
      untouchedSentinel: slice.every((b) => b === 0xaa),
    };
  } finally {
    freeBuf(out);
    freeBuf(inp);
    freeBuf(t);
  }
}

// Gate 2: Contract & Determinism
assert.ok(Array.isArray(spec.legal_cases) && spec.legal_cases.length > 0, "legal_cases required");
for (const c of spec.legal_cases) {
  const t = encoder.encode(c.table);
  const inp = encoder.encode(c.input);
  const r1 = runOnce(t, inp);
  const r2 = runOnce(t, inp);
  assert.ok(r1.code >= 0, `${c.name}: expected >=0, got ${r1.code}`);
  assert.equal(r1.output, c.expected, `${c.name}: output mismatch`);
  assert.equal(r2.code, r1.code, `${c.name}: non-deterministic length`);
  assert.equal(r2.output, r1.output, `${c.name}: non-deterministic output`);
}

// Gate 3: Table Control & Cross-Domain Generalizability (with resident cold table reuse)
assert.ok(
  Array.isArray(spec.table_control_cases) && spec.table_control_cases.length > 0,
  "table_control_cases required"
);
for (const tc of spec.table_control_cases) {
  const inp = encoder.encode(tc.input);
  const ra = runOnce(encoder.encode(tc.table_a), inp);
  const rb = runOnce(encoder.encode(tc.table_b), inp);
  assert.equal(ra.output, tc.expected_a, `${tc.name} table_a mismatch`);
  assert.equal(rb.output, tc.expected_b, `${tc.name} table_b mismatch`);
  assert.notEqual(ra.output, rb.output, `${tc.name}: swapping table must change behavior`);
}

assert.ok(
  Array.isArray(spec.generalizability_cases) && spec.generalizability_cases.length >= 2,
  "At least 2 distinct domains required in generalizability_cases"
);
const distinctDomains = new Set(spec.generalizability_cases.map((g) => g.domain));
assert.ok(distinctDomains.size >= 2, "generalizability_cases must cover >=2 distinct domains");

for (const g of spec.generalizability_cases) {
  const t = allocWrite(encoder.encode(g.table));
  const out = allocFilled(4096, 0x55);
  try {
    for (const chk of g.checks) {
      const inp = allocWrite(encoder.encode(chk.input));
      try {
        const n = Number(ex.chip_eval(t.ptr, t.len, inp.ptr, inp.len, out.ptr, out.len));
        assert.ok(n >= 0, `${g.domain}/${chk.input}: failed with ${n}`);
        const got = decoder.decode(new Uint8Array(ex.memory.buffer, out.ptr, n));
        assert.equal(got, chk.expected, `${g.domain}/${chk.input}: mismatch`);
      } finally {
        freeBuf(inp);
      }
    }
  } finally {
    freeBuf(out);
    freeBuf(t);
  }
}

// Gate 4: Fault / Bounds / Fail-Closed Injection
assert.ok(Array.isArray(spec.fault_cases) && spec.fault_cases.length > 0, "fault_cases required");
for (const fc of spec.fault_cases) {
  const tBytes = encoder.encode(fc.table ?? "");
  const iBytes = encoder.encode(fc.input ?? "");
  const t = fc.null_table_ptr ? { ptr: 0, len: tBytes.length || 4 } : allocWrite(tBytes);
  const inp = fc.null_input_ptr ? { ptr: 0, len: iBytes.length || 4 } : allocWrite(iBytes);
  const outCap = fc.out_cap ?? 256;
  const out = allocFilled(outCap, 0xaa);
  try {
    const code = Number(ex.chip_eval(t.ptr, t.len, inp.ptr, inp.len, out.ptr, out.len));
    assert.equal(code, fc.expected_code, `${fc.name}: expected code ${fc.expected_code}, got ${code}`);
    if (out.len > 0) {
      const untouched = new Uint8Array(ex.memory.buffer, out.ptr, out.len).every((b) => b === 0xaa);
      assert.ok(untouched, `${fc.name}: output buffer mutated on error/refusal`);
    }
  } finally {
    freeBuf(out);
    if (!fc.null_input_ptr) freeBuf(inp);
    if (!fc.null_table_ptr) freeBuf(t);
  }
}

// Gate 5: Hot-Path Performance & Zero Linear-Memory Page Growth
const perf = spec.perf_budget;
assert.ok(perf && perf.iterations > 0, "perf_budget required");
const perfTable = allocWrite(encoder.encode(perf.table));
const perfInput = allocWrite(encoder.encode(perf.input));
const perfOut = allocFilled(4096, 0);
const latenciesUs = new Float64Array(perf.iterations);
const memBefore = ex.memory.buffer.byteLength;
let memAfter = memBefore;
try {
  // Warmup
  for (let i = 0; i < 200; i++) {
    const n = Number(
      ex.chip_eval(perfTable.ptr, perfTable.len, perfInput.ptr, perfInput.len, perfOut.ptr, perfOut.len)
    );
    assert.ok(n >= 0);
  }
  const tStart = process.hrtime.bigint();
  for (let i = 0; i < perf.iterations; i++) {
    const s = process.hrtime.bigint();
    const n = Number(
      ex.chip_eval(perfTable.ptr, perfTable.len, perfInput.ptr, perfInput.len, perfOut.ptr, perfOut.len)
    );
    const e = process.hrtime.bigint();
    if (n < 0) {
      throw new Error(`perf iteration ${i} failed with ${n}`);
    }
    latenciesUs[i] = Number(e - s) / 1000.0;
  }
  const totalNs = Number(process.hrtime.bigint() - tStart);
  memAfter = ex.memory.buffer.byteLength;
  if (perf.require_zero_memory_growth) {
    assert.equal(
      memAfter,
      memBefore,
      `Linear memory grew during hot loop: ${memBefore} -> ${memAfter}`
    );
  }
  const checkLen = Number(
    ex.chip_eval(perfTable.ptr, perfTable.len, perfInput.ptr, perfInput.len, perfOut.ptr, perfOut.len)
  );
  const checkOut = decoder.decode(new Uint8Array(ex.memory.buffer, perfOut.ptr, checkLen));
  assert.equal(checkOut, perf.expected, "perf output mismatch");

  const sorted = Array.from(latenciesUs).sort((a, b) => a - b);
  const pct = (p) => sorted[Math.min(sorted.length - 1, Math.floor((sorted.length - 1) * p))];
  const summary = {
    chip_id: spec.chip_id,
    version: spec.version,
    archetype: spec.archetype,
    abi_version: abiVersion,
    wasm_bytes: wasmBytes.length,
    host_imports: imports.length,
    legal_cases: spec.legal_cases.length,
    generalizability_domains: Array.from(distinctDomains),
    fault_cases: spec.fault_cases.length,
    perf: {
      iterations: perf.iterations,
      ops_per_sec: Math.round((perf.iterations * 1e9) / Math.max(1, totalNs)),
      p50_us: Number(pct(0.5).toFixed(3)),
      p95_us: Number(pct(0.95).toFixed(3)),
      p99_us: Number(pct(0.99).toFixed(3)),
      memory_bytes_before: memBefore,
      memory_bytes_after: memAfter,
      zero_page_growth: memBefore === memAfter,
    },
    status: "PASS",
  };
  console.log(JSON.stringify(summary, null, 2));
} finally {
  freeBuf(perfOut);
  freeBuf(perfInput);
  freeBuf(perfTable);
}
