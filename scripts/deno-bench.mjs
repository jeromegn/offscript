// Execute tsrs-emitted JavaScript, so Deno's bundled TS checker is not involved.
// This uses explicit warmup/sample counts to match the Wasmtime harness rather
// than Deno.bench's adaptive sampling. Startup is outside every timed sample.
const [
  sourcePath,
  functionName,
  argumentText,
  expectedBits,
  warmupsText,
  samplesText,
  batchText,
] = Deno.args;
if (!/^[$\p{ID_Start}][$\u200c\u200d\p{ID_Continue}]*$/u.test(functionName)) {
  throw new Error("Invalid benchmark function identifier");
}
const argument = Number(argumentText);
const warmups = Number(warmupsText);
const samples = Number(samplesText);
const batch = Number(batchText);
if (
  !Number.isFinite(argument) || !Number.isSafeInteger(warmups) || warmups < 0 ||
  !Number.isSafeInteger(samples) || samples < 1 ||
  !Number.isSafeInteger(batch) || batch < 1 ||
  !/^[0-9a-f]{16}$/.test(expectedBits)
) {
  throw new Error("Invalid benchmark arguments");
}
const bits = new DataView(new ArrayBuffer(8));
bits.setBigUint64(0, BigInt(`0x${expectedBits}`));
const expected = bits.getFloat64(0);
const source = await Deno.readTextFile(sourcePath);
const module = await import(
  `data:text/javascript;charset=utf-8,${
    encodeURIComponent(
      source + `\nexport { ${functionName} as __ferroscript_benchmark };\n`,
    )
  }`
);
const fn = module.__ferroscript_benchmark;
// Top-level console output above is captured and compared by the Rust parent.
// Benchmark functions must not print, just like their Wasmtime counterparts.
console.log = () => {
  throw new Error("Benchmark function must not print");
};
const validate = (result) => {
  if (typeof result !== "number" || !Object.is(result, expected)) {
    throw new Error(`Deno result differs: expected ${expected}, got ${result}`);
  }
};
let result;
for (let i = 0; i < warmups; i++) {
  result = fn(argument);
  validate(result);
}
const samplesMs = [];
const results = new Array(batch).fill(Number.NaN);
for (let i = 0; i < samples; i++) {
  const start = performance.now();
  for (let j = 0; j < batch; j++) {
    results[j] = fn(argument);
  }
  const elapsed = performance.now() - start;
  // Use and validate every result, outside the timed interval.
  for (const value of results) validate(value);
  result = results[batch - 1];
  samplesMs.push(elapsed / batch);
}
bits.setFloat64(0, result);
const report = {
  deno: Deno.version.deno,
  v8: Deno.version.v8,
  bundled_typescript: Deno.version.typescript,
  result_bits: bits.getBigUint64(0).toString(16).padStart(16, "0"),
  warmup_runs: warmups,
  calls_per_sample: batch,
  samples_ms: samplesMs,
};
// Keep machine-readable results separate from the source program's stdout.
Deno.stderr.writeSync(new TextEncoder().encode(JSON.stringify(report)));
