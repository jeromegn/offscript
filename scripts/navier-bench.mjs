// Derived-workload comparison, not the Octane scoring protocol. The original
// kernel is evaluated as a classic script; only its automatic runner is removed.
import * as std from "std";
import * as os from "os";

const [
  portPath,
  originalPath,
  snapshotsPath,
  warmupsText,
  samplesText,
  batchText,
] = scriptArgs.slice(1);
const warmups = Number(warmupsText),
  samples = Number(samplesText),
  batch = Number(batchText);
if (
  ![warmups, samples, batch].every(Number.isSafeInteger) || warmups < 0 ||
  samples < 1 || batch < 1
) {
  throw new Error("Invalid measurement counts");
}
const port = await import(portPath);
const source = std.loadFile(originalPath);
const invocation =
  /BenchmarkSuite\.RunSuites\(\{ NotifyResult: PrintResult,\s+NotifyError: PrintError,\s+NotifyScore: PrintScore \}\);/g;
if ([...source.matchAll(invocation)].length !== 1) {
  throw new Error("Unexpected upstream runner");
}
const original = std.evalScript(
  source.replace(invocation, "") + `
({
  setup() {
    nsFrameCounter = 0; framesTillAddingPoints = 0; framesBetweenAddingPoints = 5;
    setupNavierStokes();
  },
  step() { runNavierStokes(); return 0; },
  density(i) { return solver.getDens()[i]; },
  controls() { return [nsFrameCounter, framesTillAddingPoints, framesBetweenAddingPoints]; },
  teardown() { tearDownNavierStokes(); }
});`,
);
console.log = () => {
  throw new Error("Workload must not print");
};
const view = new DataView(new ArrayBuffer(8));
function bits(value) {
  view.setFloat64(0, value);
  return view.getBigUint64(0).toString(16).padStart(16, "0");
}
function valid(result) {
  if (result !== 0) throw new Error(`Checksum failure: ${result}`);
}
function validateState() {
  const snapshots = JSON.parse(std.loadFile(snapshotsPath));
  const state = port.setup();
  original.setup();
  let frame = 0, nativeCells = 0, originalDensityCells = 0;
  for (const snapshot of snapshots) {
    while (frame < snapshot.frame) {
      valid(original.step());
      valid(port.step(state));
      frame++;
    }
    if (snapshot.values.length !== 101404) {
      throw new Error("Incomplete native state");
    }
    for (let i = 0; i < snapshot.values.length; i++) {
      const actual = bits(port.inspect(state, i));
      if (actual !== snapshot.values[i]) {
        throw new Error(
          `Native/port mismatch at frame ${frame}, cell ${i}: ${
            snapshot.values[i]
          } vs ${actual}`,
        );
      }
      nativeCells++;
      if (i < 16900) {
        if (actual !== bits(original.density(i))) {
          throw new Error(
            `Original/port density mismatch at frame ${frame}, cell ${i}: ${
              bits(original.density(i))
            } vs ${actual}`,
          );
        }
        originalDensityCells++;
      }
    }
    original.controls().forEach((value, i) => {
      if (value !== port.inspect(state, 101400 + i)) {
        throw new Error("Control-state mismatch");
      }
    });
  }
  original.teardown();
  return {
    frames: snapshots.map((s) => s.frame),
    native_cells: nativeCells,
    original_density_cells: originalDensityCells,
    checksum_frame: 15,
    checksum: 77,
    exact_bits: true,
  };
}

function time(setup, step, teardown) {
  const startSetup = os.now();
  const state = setup();
  const setupMs = os.now() - startSetup;
  for (let i = 0; i < warmups; i++) valid(step(state));
  const times = [], results = new Array(batch).fill(0);
  for (let sample = 0; sample < samples; sample++) {
    const start = os.now();
    for (let i = 0; i < batch; i++) results[i] = step(state);
    times.push((os.now() - start) / batch);
    results.forEach(valid);
  }
  teardown(state);
  return {
    setup_ms: setupMs,
    samples_ms: times,
    median_ms: [...times].sort((a, b) => a - b)[Math.floor(samples / 2)],
  };
}
const validation = validateState();
const originalJs = time(original.setup, original.step, original.teardown);
const typedJs = time(port.setup, port.step, () => {});
std.err.puts(JSON.stringify({
  validation,
  original_js: originalJs,
  typed_js: typedJs,
}));
