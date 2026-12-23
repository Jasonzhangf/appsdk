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

function encodeSpecPayload(val) {
  if (val === undefined || val === null) {
    return new Uint8Array(0);
  }
  const text = typeof val === "string" ? val : JSON.stringify(val);
  return encoder.encode(text);
}

function assertOutputMatches(label, gotText, expectedText, expectedJson) {
  if (expectedJson !== undefined) {
    assert.deepEqual(JSON.parse(gotText), expectedJson, `${label}: JSON output mismatch`);
  } else {
    assert.equal(gotText, expectedText, `${label}: output mismatch`);
  }
}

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

function runOnce(tableBytes, inputBytes, outCap = 16384) {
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
  const t = encodeSpecPayload(c.table);
  const inp = encodeSpecPayload(c.input);
  const cap = c.out_cap ?? 16384;
  const r1 = runOnce(t, inp, cap);
  const r2 = runOnce(t, inp, cap);
  assert.ok(r1.code >= 0, `${c.name}: expected >=0, got ${r1.code}`);
  assertOutputMatches(c.name, r1.output, c.expected, c.expected_json);
  assert.equal(r2.code, r1.code, `${c.name}: non-deterministic length`);
  assert.equal(r2.output, r1.output, `${c.name}: non-deterministic output`);
}

// Gate 3: Table Control & Cross-Domain Generalizability (with resident cold table reuse)
assert.ok(
  Array.isArray(spec.table_control_cases) && spec.table_control_cases.length > 0,
  "table_control_cases required"
);
for (const tc of spec.table_control_cases) {
  const inp = encodeSpecPayload(tc.input);
  const cap = tc.out_cap ?? 16384;
  const ra = runOnce(encodeSpecPayload(tc.table_a), inp, cap);
  const rb = runOnce(encodeSpecPayload(tc.table_b), inp, cap);
  assert.ok(ra.code >= 0, `${tc.name} table_a failed with ${ra.code}`);
  assert.ok(rb.code >= 0, `${tc.name} table_b failed with ${rb.code}`);
  assertOutputMatches(`${tc.name} table_a`, ra.output, tc.expected_a, tc.expected_a_json);
  assertOutputMatches(`${tc.name} table_b`, rb.output, tc.expected_b, tc.expected_b_json);
  assert.notEqual(ra.output, rb.output, `${tc.name}: swapping table must change behavior`);
}

assert.ok(
  Array.isArray(spec.generalizability_cases) && spec.generalizability_cases.length >= 2,
  "At least 2 distinct domains required in generalizability_cases"
);
const distinctDomains = new Set(spec.generalizability_cases.map((g) => g.domain));
assert.ok(distinctDomains.size >= 2, "generalizability_cases must cover >=2 distinct domains");

for (const g of spec.generalizability_cases) {
  const t = allocWrite(encodeSpecPayload(g.table));
  const out = allocFilled(g.out_cap ?? 16384, 0x55);
  try {
    for (const chk of g.checks) {
      const inp = allocWrite(encodeSpecPayload(chk.input));
      try {
        const n = Number(ex.chip_eval(t.ptr, t.len, inp.ptr, inp.len, out.ptr, out.len));
        assert.ok(n >= 0, `${g.domain}/${JSON.stringify(chk.input)}: failed with ${n}`);
        const got = decoder.decode(new Uint8Array(ex.memory.buffer, out.ptr, n));
        assertOutputMatches(`${g.domain}`, got, chk.expected, chk.expected_json);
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
  const tBytes = encodeSpecPayload(fc.table);
  const iBytes = encodeSpecPayload(fc.input);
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

// Gate 4b: Overlapping pointer aliasing rejection
{
  const tBytes = encodeSpecPayload(spec.legal_cases[0].table);
  const iBytes = encodeSpecPayload(spec.legal_cases[0].input);
  const t = allocWrite(tBytes);
  const inp = allocWrite(iBytes);
  try {
    const tSnapshot = new Uint8Array(ex.memory.buffer, t.ptr, t.len).slice();
    const iSnapshot = new Uint8Array(ex.memory.buffer, inp.ptr, inp.len).slice();
    const codeTableOverlap = Number(ex.chip_eval(t.ptr, t.len, inp.ptr, inp.len, t.ptr, t.len));
    assert.equal(codeTableOverlap, -1, `overlapping out/table must return -1, got ${codeTableOverlap}`);
    assert.deepEqual(
      new Uint8Array(ex.memory.buffer, t.ptr, t.len),
      tSnapshot,
      "table buffer mutated on overlapping out/table call"
    );
    const codeInputOverlap = Number(ex.chip_eval(t.ptr, t.len, inp.ptr, inp.len, inp.ptr, inp.len));
    assert.equal(codeInputOverlap, -1, `overlapping out/input must return -1, got ${codeInputOverlap}`);
    assert.deepEqual(
      new Uint8Array(ex.memory.buffer, inp.ptr, inp.len),
      iSnapshot,
      "input buffer mutated on overlapping out/input call"
    );
  } finally {
    freeBuf(inp);
    freeBuf(t);
  }
}

// Gate 5: Hot-Path Performance & Zero Linear-Memory Page Growth
const perf = spec.perf_budget;
assert.ok(perf && perf.iterations > 0, "perf_budget required");
const perfTable = allocWrite(encodeSpecPayload(perf.table));
const perfInput = allocWrite(encodeSpecPayload(perf.input));
const perfOut = allocFilled(perf.out_cap ?? 16384, 0);
const latenciesUs = new Float64Array(perf.iterations);
try {
  // Warmup before capturing baseline linear-memory size (allows steady-state allocator reuse).
  for (let i = 0; i < 200; i++) {
    const n = Number(
      ex.chip_eval(perfTable.ptr, perfTable.len, perfInput.ptr, perfInput.len, perfOut.ptr, perfOut.len)
    );
    assert.ok(n >= 0, `perf warmup ${i} failed with ${n}`);
  }
  const memBefore = ex.memory.buffer.byteLength;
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
  const memAfter = ex.memory.buffer.byteLength;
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
  assertOutputMatches("perf_budget", checkOut, perf.expected, perf.expected_json);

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
