// Execute the tsrs-emitted module with the same protocol as Wasmtime and Deno.
// The Rust parent adds only a benchmark export, checks stdout, and records qjs's
// version. Source loading, compilation, and top-level execution are not timed.
import * as std from "std";
import * as os from "os";

const [
  sourcePath,
  functionName,
  argumentText,
  expectedBits,
  warmupsText,
  samplesText,
  batchText,
] = scriptArgs.slice(1);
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
const module = await import(sourcePath);
const fn = module.__ferroscript_benchmark;
console.log = () => {
  throw new Error("Benchmark function must not print");
};
const validate = (result) => {
  if (typeof result !== "number" || !Object.is(result, expected)) {
    throw new Error(
      `QuickJS result differs: expected ${expected}, got ${result}`,
    );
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
  const start = os.now();
  for (let j = 0; j < batch; j++) {
    results[j] = fn(argument);
  }
  const elapsed = os.now() - start;
  for (const value of results) validate(value);
  result = results[batch - 1];
  samplesMs.push(elapsed / batch);
}
bits.setFloat64(0, result);
std.err.puts(JSON.stringify({
  engine: "", // Filled from this executable's --help by the Rust parent.
  executable: "",
  result_bits: bits.getBigUint64(0).toString(16).padStart(16, "0"),
  warmup_runs: warmups,
  calls_per_sample: batch,
  samples_ms: samplesMs,
}));
