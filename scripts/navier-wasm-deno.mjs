// Execute the existing Ferroscript binary in V8; no JS/TS workload recompilation.
// This host is specific to the synchronous, non-printing Navier benchmark.
const [
  wasmPath,
  snapshotsPath,
  warmupsText = "200",
  samplesText = "9",
  batchText = "25",
] = Deno.args;
const warmups = Number(warmupsText),
  samples = Number(samplesText),
  batch = Number(batchText);
if (
  !wasmPath || !snapshotsPath || Deno.args.length > 5 ||
  ![warmups, samples, batch].every(Number.isSafeInteger) || warmups < 0 ||
  samples < 1 || batch < 1
) {
  throw new Error(
    "usage: navier-wasm-deno.mjs module.wasm snapshots.json [warmups samples batch]",
  );
}
const bytes = await Deno.readFile(wasmPath);
const digest = await crypto.subtle.digest("SHA-256", bytes);
const sha256 = Array.from(
  new Uint8Array(digest),
  (x) => x.toString(16).padStart(2, "0"),
).join("");
const startCompile = performance.now();
const module = await WebAssembly.compile(bytes);
const compileMs = performance.now() - startCompile;
const unsupported = (name) => () => {
  throw new Error(`Unexpected host call: ${name}`);
};
const imports = {
  wasi_snapshot_preview1: {
    fd_write: unsupported("fd_write: workload must not print"),
    proc_exit: unsupported("proc_exit"),
  },
  "wasi:io/poll@0.2.1": {
    poll(_ptr, length, _out) {
      if (length !== 0) throw new Error("Asynchronous polling unsupported");
    },
  },
  "wasi:clocks/monotonic-clock@0.2.1": {
    "subscribe-duration": unsupported("timers"),
  },
};
function initialize() {
  const start = performance.now();
  const instance = new WebAssembly.Instance(module, imports);
  const exports = instance.exports;
  if (exports["wasi:cli/run@0.2.1#run"]() !== 0) {
    throw new Error("Startup failed");
  }
  const startSetup = performance.now();
  exports["ferroscript.setup"]();
  const setupMs = performance.now() - startSetup;
  return { exports, setupMs, startupMs: performance.now() - start };
}
function valid(result) {
  if (result !== 0) throw new Error(`Checksum failed: ${result}`);
}
async function validate() {
  const snapshots = JSON.parse(await Deno.readTextFile(snapshotsPath));
  if (
    JSON.stringify(snapshots.map((s) => s.frame)) !== "[1,15,30]" ||
    snapshots.some((s) => s.values.length !== 101404)
  ) throw new Error("Incomplete snapshots");
  const { exports } = initialize();
  const step = exports["ferroscript.benchmark"],
    inspect = exports["ferroscript.inspect"];
  const bits = new DataView(new ArrayBuffer(8));
  let frame = 0, cells = 0;
  for (const snapshot of snapshots) {
    while (frame < snapshot.frame) {
      valid(step(0));
      frame++;
    }
    for (let i = 0; i < snapshot.values.length; i++) {
      bits.setFloat64(0, inspect(i));
      const actual = bits.getBigUint64(0).toString(16).padStart(16, "0");
      if (actual !== snapshot.values[i]) {
        throw new Error(`State mismatch: frame ${frame}, cell ${i}`);
      }
      cells++;
    }
  }
  return { frames: [1, 15, 30], cells, exact_bits: true, checksum: 77 };
}
const validation = await validate();
const { exports, setupMs, startupMs } = initialize();
const step = exports["ferroscript.benchmark"];
for (let i = 0; i < warmups; i++) valid(step(0));
const times = [], results = new Array(batch).fill(0);
for (let sample = 0; sample < samples; sample++) {
  const start = performance.now();
  for (let i = 0; i < batch; i++) results[i] = step(0);
  times.push((performance.now() - start) / batch);
  results.forEach(valid);
}
console.log(JSON.stringify(
  {
    workload: "Existing Ferroscript Navier Wasm binary executed by V8",
    deno: Deno.version.deno,
    v8: Deno.version.v8,
    module_sha256: sha256,
    wasm_bytes: bytes.length,
    warmup_runs: warmups,
    calls_per_sample: batch,
    compile_ms: compileMs,
    startup_ms: startupMs,
    setup_ms: setupMs,
    samples_ms: times,
    median_ms: [...times].sort((a, b) => a - b)[Math.floor(samples / 2)],
    validation,
  },
  null,
  2,
));
