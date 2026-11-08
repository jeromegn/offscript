# PLB TypeScript and JavaScript comparisons

The current addition is [spectral-norm](#spectral-norm-2026-11-08), inputs
**2000, 4000 and conditionally 8000**. The binarytrees **15/18** and numeric hint
control sections below record the previous session. Sources remain [PLB ad18b203](https://github.com/hanabi1224/Programming-Language-Benchmarks/tree/ad18b203dd1769724f4eea94fc3ac1e99f6593e0).
[Published rows](https://programming-language-benchmarks.vercel.app/typescript-vs-javascript)
are dated 2025-08-01, AMD EPYC 7763 / four cores. The checksummed snapshot in
`scripts/plb-published.json` and the pinned upstream sources remain unchanged.
The prior session fixed linked hint propagation; spectral-norm changes tooling
and documentation only. Neither harness installs host APIs.

## Reproduce

```sh
scripts/agent-cargo.sh build --bin ferroscript
python3 scripts/plb-compare.py tools && python3 scripts/plb-compare.py run --problems binarytrees --ferro "$PWD/target/test262/ferroscript" --cpu 14 --repetitions 5 --timeout 300 --output target/plb/binarytrees-linked-final.json && python3 scripts/plb-compare.py report target/plb/binarytrees-linked-final.json --output target/plb/binarytrees-linked-final-report.md
```

Without `--ferro`, the newest executable `ferroscript-main-*` by mtime is used.
For a quiet Raptor Lake box, pin an idle P-core and idle its SMT sibling; replace
`--cpu 14` and add `--lock-file target/plb/quiet.lock --spawnrss /path/to/spawnrss
--ferro /path/to/ferroscript`. Requirements: Linux x86-64, Python 3.11+, zstd,
uptime, a shell and spawnrss. Tools, scratch and all runtime caches stay in target/.

## Method

Pinned engines: **Deno 2.4.3, Node 24.4.1, Bun 1.2.19**; Zoo **20260303**'s
exact QuickJS-NG, Hermes V1 and V8-jitless binaries. Zoo downloads reuse
`scripts/zoo-compare.py`. The manifest records executable hashes and metadata.
Node-jitless is the pinned Node with `--jitless`; V8-jitless is Zoo's shell.
Deno uses `run --no-check`; the published site uses compiled Deno executables.

All dynamic paths use sequential upstream **1.ts / 1.js**. Only TS line 2's
`Deno.args[0]` and JS line 10's `process.argv[2]` become an embedded input string.
Zoo shells additionally get `var console = {log: function(s) { print(s); }};`.
No Node/Deno/process/require/fs/worker implementations are added. The native
candidate is a separate file; upstream remains available under explicit labels.
Adapted hashes, exact line edits and full failure diagnostics are in the JSON.

Five fresh processes per engine/input, rotating engine order, run on locked
CPU 14 through **both** `/data/ferro-agents/{,tools/}.measure-cpu-14.lock` aliases.
Wall time includes the shell/exec wrapper. spawnrss/wait4 supplies each child's
peak RSS, minor faults and user+sys; the tables take each metric's median.
The fixed runtime cache is primed outside timing; compiled script/native-unit
entries are cleared each invocation, including non-runtime files in runtimes/.
Inherited FERROSCRIPT_* settings are removed. Compilation/checking are timed.
Each sample records load and uptime; timeouts and wrong answers receive no score.

Deno and Node pass upstream fixtures 6 and 10, then must agree on 15 and 18
before any engine receives a score. Output normalization changes only CRLF and
whole-output trailing whitespace. All **100 dynamic executions passed**; all
**30 native attempts failed compilation**, with no native execution score.
The independent formula `nodes(d) = 2^(d+1)-1` also checks the native candidate's
Deno output at 6, 10, 15 and 18.

## Results

Measured 2026-11-08, Ryzen 9 7950X. **Host load 15.39–38.08; 9/10 sample sets
exceeded 16.** Candidate CLI SHA-256 `ee2c4b8809cc27ee5cafafe575c446421173291b7a108c319a3d3dc67d536f7e`.
It uses the required agent **test262 profile**; the baseline is the **release**
probe `ferroscript-main-30743a65` (`52c4fc783200…`). Compare hints on/off within
one build; cross-build RSS, CPU and preparation differences confound profiles.
Raw samples/reports: `target/plb/binarytrees-linked-final{.json,-report.md}`;
baseline: `target/plb/binarytrees-main-30743a65.json`.

| Engine | 15 wall s | RSS MiB | CPU s | 18 wall s | RSS MiB | CPU s |
|---|---:|---:|---:|---:|---:|---:|
| ferro-ts-hints | 0.577 | 84.0 | 0.572 | 5.736 | 262.6 | 5.711 |
| ferro-ts-no-hints | 0.590 | 93.4 | 0.585 | 5.910 | 282.9 | 5.880 |
| ferro-js | 0.574 | 85.1 | 0.569 | 5.815 | 273.9 | 5.790 |
| deno | 0.138 | 94.7 | 0.119 | 0.788 | 262.4 | 0.756 |
| node | 0.114 | 81.2 | 0.111 | 1.339 | 258.1 | 1.329 |
| bun | 0.094 | 80.7 | 0.091 | 0.774 | 206.9 | 0.768 |
| quickjs-ng | 0.756 | 31.3 | 0.751 | 12.020 | 259.2 | 11.977 |
| hermes-v1 | 0.510 | 39.9 | 0.505 | 6.124 | 227.8 | 6.098 |
| node-jitless | 0.357 | 88.3 | 0.353 | 3.825 | 362.6 | 3.804 |
| v8-jitless | 0.310 | 33.9 | 0.306 | 3.422 | 174.9 | 3.405 |

The release baseline's hints/no-hints wall medians were 0.553/0.563 s at 15
and 5.626/5.693 s at 18. Its JS medians were 0.541 s / 73.4 MiB and
5.691 s / 264.3 MiB. Those builds previously compiled hints identically;
apparent timing differences do not establish a hint effect.
At 18 candidate JS is 7.38× Deno, 4.34× Node, 0.48× QuickJS-NG,
0.95× Hermes, 1.52× Node-jitless and 1.70× V8-jitless. The large JIT/interpreter
losses remain. Within the candidate, hints lower median wall by 2.93%, RSS by
**20.25 MiB (7.16%)**, faults **61,066 → 56,342 (7.74%)**, and user instructions
by **2.79%** at 18. At 15 RSS falls **93.4 → 84.0 MiB**, with all five hinted
samples 83.8–84.1 MiB versus unhinted 93.1–93.7 MiB. This is actual peak RSS
evidence; allocation traffic and allocator capacity were not separately attributed.

## Hint fix, cost and validation

The linked CLI path now attaches the collected table before oxc lowering;
linked compile and layout-record compile receive it too. This fixes the existing
script/bundle path; the separate native ES-module-graph path does not collect this
side table and remains outside this change. The cached unit key
includes **every hint field**, streamed into a build-scoped digest without a
second table-sized debug string. Disabled/empty hints retain the old JS key.
The side table/attachment map expire after compilation; cache entries share the
existing FileStore budget. Hinted TS uses eager lowering to keep all hints local.
Existing runtime guards, generic fallback and specialization limits are unchanged.
Linked units use inline guards. Separate typed entries and typed-call rewriting
are restricted to whole-module compilation, which installs their parallel dispatch
table. Enabling them in linked units sent every call through boxing fallback;
the repeated-call control exposed **2.16×** cold wall time before this restriction.
This recurring cost is fixed, rather than accepted as a consequence of hints.

With `FERROSCRIPT_LOAD_CPU=1`, binarytrees reports `hinted_functions=1`,
`hinted_instructions=95`, `typed_functions=0`, `typed_calls=0`; its linked unit
is **12,298 bytes with hints / 11,974 without** (+324 bytes). Median cold-process
user instructions (three runs, perf stat, locked CPU 14):

| Build / binarytrees 18 | Hints | No hints | Change |
|---|---:|---:|---:|
| release main | 112.133780G | 112.133724G | +0.00005% |
| candidate | 117.369042G | 120.732895G | −2.79% |

The separate small control [`bench/plb/numeric-hints.ts`](../bench/plb/numeric-hints.ts)
passes Number arguments through a tiny arithmetic function ten million times.
It reports **two hinted functions, zero typed-call rewrites**, and produces
`5000002` with either setting. Five cold-process timing/RSS samples and three
instruction samples per setting, on locked CPU 14:

| Build / numeric control | Hints wall ms / CPU ms / RSS MiB | No hints wall ms / CPU ms / RSS MiB | Hints / no hints instructions |
|---|---:|---:|---:|
| release main | 134.97 / 132.03 / 58.0 | 134.86 / 131.98 / 58.2 | 2.789290G / 2.789273G |
| candidate | 151.19 / 148.35 / 58.2 | 153.00 / 150.16 / 58.2 | 2.909196G / 2.910282G |

The **0.04%** instruction reduction is not a meaningful gain for this call-heavy
control. Prepared hinted/unhinted units run by the *same release main CLI*, with
native code primed outside timing, take **115.02 / 112.24 ms** (CPU
111.91 / 109.30 ms; RSS 23.6 / 23.5 MiB): no runtime improvement demonstrated.
Ordinary call optimization already handles this tiny body efficiently; linked
hints retain inline guards but cannot remove the call boundary through the
whole-module typed ABI. A linked dispatch extension would need table placement,
linking and lifetime support; simply enabling call rewriting is demonstrably worse.
The final hinted control unit is 7,915 bytes versus 7,561 without (+354 bytes).
Raw control samples: `target/plb/hint-control-final/results.json`; prepared-unit
samples: `target/plb/numeric-prepared/results.json`. For a direct diagnostic:

```sh
FERROSCRIPT_LOAD_CPU=1 target/test262/ferroscript run bench/plb/numeric-hints.ts --mode js
# Repeat with --no-type-hints; use perf stat -e instructions:u for counts.
```

The CLI regression verifies a positive specialization counter in plain
`run --mode js`, string fallback despite a false number annotation, both cache
population orders, warm hits, and different hint contents for identical emitted
JS. Existing JS native-cache, false-hint semantics and whole-module typed-dispatch
tests pass.
Test262 `language/expressions/addition`: **95/95 pass**, unoptimized and optimized.
Minimal JS, binarytrees JS and Zoo Richards linked Wasm are **byte-identical to
main**, at 3,774 / 11,975 / 61,043 bytes: measured output-size change **0%**.
That supports an expectation of unchanged JS execution. Full Zoo scores and
perf-gate compile/runtime effects are **not measured here**: checkpoint gates
are reserved for the integrator, especially with matching release profiles.
Object creation, recursive dynamic dispatch and GC remain binarytrees' costs;
68,332,206 objects are allocated at 18. The prior profile is recorded in cd125dc2.

## Native-subset candidate: blocked, no score

[`bench/plb/binarytrees-native.ts`](../bench/plb/binarytrees-native.ts) preserves
full binary tree shapes, one object allocation per node, recursion, checksums
and output. It changes types/syntax only: a typed node class, explicit returns,
null comparisons, conditional maximum, concatenated output and separate decrement.
The runner calls this **ferro-native**; untouched upstream and the previous
`: void`-only attempt are **ferro-native-original / ferro-native-annotated**.
Selected source diff (the linked file contains the complete constructor/checks):

```diff
-function main() {
-    const maxDepth = Math.max(6, +Deno.args[0] || 0);
+class TreeNode {
+    left: TreeNode | null;
+    right: TreeNode | null;
+    constructor(left: TreeNode | null, right: TreeNode | null) {
+        this.left = left;
+        this.right = right;
+    }
+}
+function main(): void {
+    const input = +Deno.args[0];
+    const maxDepth = input > 6 ? input : 6;
-    console.log(`stretch tree of depth ${stretchDepth}\t check: ${checksum(stretchTree)}`)
+    console.log("stretch tree of depth " + stretchDepth + "\t check: " + checksum(stretchTree));
-function checksum(node: any): number {
-    if (!node.left) {
+function checksum(node: TreeNode): number {
+    const left = node.left;
+    const right = node.right;
+    if (left === null) {
-function createTree(depth: number): any {
-    return depth-- > 0
-        ? { left: createTree(depth), right: createTree(depth) }
-        : { left: null, right: null };
+function createTree(depth: number): TreeNode {
+    if (depth > 0) {
+        depth = depth - 1;
+        return new TreeNode(createTree(depth), createTree(depth));
+    }
+    return new TreeNode(null, null);
```

The candidate fails `unknown type alias` while resolving TreeNode. Isolated
minimal probes identify the underlying independent missing features:

| Feature | Exact native error | Rough implementation size, not a quote |
|---|---|---|
| class declaration | `unsupported statement ClassDeclaration at byte 0` | several hundred lines across IR, constructors and tests |
| recursive record alias | `recursive record types unsupported` | roughly 500–1,500 lines across schemas, representation, analysis, emission and tests |
| nullable field | `unsupported type annotation UnionType; assertions and any are not escape hatches` | a few hundred lines plus nullable operations/tests; overlaps recursive work |

Upstream still fails `function requires an explicit return type`; adding only
`: void` still fails `unsupported type annotation AnyKeyword; assertions and any
are not escape hatches`. Recursive schemas currently expand as acyclic owned
shapes (`src/shapes.rs`); a sentinel cannot remove the recursive node type.
These are broad native-subset changes, likely several sessions together.
Per the time-box, no engine extension or typed-array/object-workload rewrite
was attempted. The user should decide whether to extend the strict subset.

## Published normalization limits

Report uses site Deno × local Ferro / local Deno for TS, site Node × local
Ferro / local Node for JS. At 18 these illustrative estimates are **7.57 s TS**
and **4.59 s JS**. The source-number check excludes Bun/18's published parallel
`1-m.js` row. Held-out same-file wall calibration median/worst errors are:
Node←Deno **42.4/67.3%**, Deno←Node **30.8/40.2%**, Bun←Deno **12.3%**,
Bun←Node **6.4%**, Node←Bun **6.0%**, Deno←Bun **14.0%**.
Normalization is not validated to useful accuracy; startup, Deno compile-vs-run,
GC policy, host load and core count prevent a universal scaling factor.

## Spectral-norm (2026-11-08)

This addition changes tooling and documentation only. The required newest release
probe was **`ferroscript-main-aca8f7c0`**, SHA-256
`a0603f2a669da2333fe9c3c904d97439e7393dcba0cae3fc9dfcb84d4f2aca9f`.
It **predates `583d4064` / `f1184e8a`**, the linked-hint propagation fix recorded
above. The default-path results therefore cannot measure that fix's benefit.

### Sources, APIs and correctness

Pinned PLB **7.ts** is sequential. Requested **6.js** imports `worker_threads`
and `os`; it is reported unsupported by this argument/output harness. Every JS
engine instead runs explicitly labelled **7-erased.js**, derived from 7.ts by
erasing the parameter annotations on lines **14, 36, 41, 51, 61**. This preserves
the same sequential algorithm, SharedArrayBuffer and three offset Float64Array
views. It is not an execution of 6.js. Published Node results use **6-m.js**,
so those parallel rows cannot calibrate this sequential JS variant.

Line **66** embeds the input argument for all runtimes. Checked TS additionally
adds six non-null assertions to bounded reads on lines **28, 29, 45, 55** because
tsrs enables `noUncheckedIndexedAccess`; the unadapted checked source rejects
with six `Object is possibly 'undefined'.` diagnostics. Assertions erase from
emitted JS. Native TS receives only the argument edit. Zoo shells receive the
same console-to-print prelude described above. No host API or buffer substitution
is installed. JSON records every edited line, source hash and generated path.

A separate capability probe writes through an offset Float64Array and reads an
aliased view. The three dynamic Ferroscript paths, Deno, Node, Bun, QuickJS-NG,
Node-jitless and V8-jitless all pass. **Hermes V1 is unsupported**: `Uncaught ReferenceError: Property
'SharedArrayBuffer' doesn't exist`. Native TS is attempted exactly once and rejects:

```text
error: native TypeScript compilation (use --mode js explicitly for the broader checked mode): function requires an explicit return type
```

Deno and Node both pass official **100_out**, then agree on expected output for
each measured input. The pinned source has no `2000_out`, `4000_out` or `8000_out`;
large inputs use the same fixture-validated reference agreement as binarytrees.
Wrong output has no score. Inputs 2000 and 4000 run five rotating, interleaved
repetitions. Input 8000 runs only when that engine's output-checked **4000 median
is below 30 seconds**; other eligible rows are **skipped**, never failed.

### Default CLI comparison

Five cold-process medians on locked **CPU 14** (both lock aliases), Ryzen 9 7950X;
load at set starts **34.63–62.71**, 15/15 sets above 16. These are busy-host results,
not quiet-machine absolute speeds. All **115 scored executions** pass output checking.
Each cell is **wall seconds / peak RSS MiB / user+sys seconds**.

| Engine | 2000 | 4000 | 8000 |
|---|---:|---:|---:|
| ferro-native | unsupported | unsupported | unsupported |
| ferro-ts-hints | 13.024 / 57.78 / 12.959 | 53.631 / 57.57 / 53.342 | skipped |
| ferro-ts-no-hints | 13.311 / 58.03 / 13.249 | 51.676 / 57.34 / 51.429 | skipped |
| ferro-js | 13.406 / 49.30 / 13.339 | 52.631 / 49.28 / 52.365 | skipped |
| deno | 0.248 / 71.20 / 0.216 | 0.805 / 71.61 / 0.764 | 3.479 / 66.12 / 2.994 |
| node | 0.215 / 58.02 / 0.211 | 0.809 / 58.97 / 0.802 | 3.018 / 58.08 / 2.948 |
| bun | 0.207 / 43.78 / 0.203 | 0.695 / 43.91 / 0.689 | 3.030 / 39.95 / 2.845 |
| quickjs-ng | 11.025 / 4.03 / 10.964 | 44.959 / 3.99 / 44.724 | skipped |
| hermes-v1 | unsupported | unsupported | unsupported |
| node-jitless | 6.564 / 50.20 / 6.531 | 27.045 / 54.20 / 26.870 | 118.975 / 61.87 / 114.772 |
| v8-jitless | 5.498 / 16.16 / 5.466 | 22.732 / 17.54 / 22.559 | 94.215 / 22.44 / 93.622 |

Default hinted TS / Deno, Node, QuickJS-NG wall ratios:

| Input | / Deno | / Node | / QuickJS-NG |
|---|---:|---:|---:|
| 2000 | 52.46× | 60.56× | 1.18× |
| 4000 | 66.66× | 66.29× | 1.19× |

Largest observed wall spread: **deno / 8000**, 2.867–6.275 s. All samples, including outliers, remain in the medians.

Illustrative Deno-anchored hinted-TS site estimates: **15.06 / 69.13 s** at 2000/4000. These lack a comparable held-out calibration pair; no JS site estimate is made.

The shared numeric payload is just **48 / 96 / 192 kB**. Process peak RSS also
includes the fixed runtime, checking/compilation, boxed temporaries and retained
capacity; these measurements do not split those components.

### Hint delivery and instruction counts

For the default linked path, `FERROSCRIPT_LOAD_CPU=1` emits **no hint counter**
on this release: attachment is missing before oxc lowering. Hinted and unhinted
linked units are byte-identical, **14,408 bytes**, SHA-256
`ceedd5af75ef936297ed124dcc6f0b122693f29bb2e7874528f1d0a4bec1b4eb`.
Both contain **zero separate typed entries and zero typed-call rewrites**.
The small wall difference is not evidence of a hint benefit for identical code.

A separate **`--link whole` diagnostic** proves the facts reach all three hot
functions in the same release. Float64Array parameters already carry
`NumberElements` facts in this probe. Decoded compiler artifacts contain:

| Function | Separate typed entries | Inline guarded entries | Typed call sites |
|---|---:|---:|---:|
| a | 1 | 0 | 0 |
| au | 0 | 1 (two array-parameter guards) | 0 |
| atu | 0 | 1 (two array-parameter guards) | 0 |

The unhinted whole artifact contains none of those entries/guards. Hinted whole
Wasm is **983,793 bytes**, versus **983,017** without (+776 bytes). This is an
artifact audit, not a positive linked-path counter. The existing diagnostic
recipe below should report counters once the linked fix reaches a release probe.

Three alternating `perf stat -e instructions:u` pairs at input 2000, locked CPU 15;
counters include compilation. Wall medians use five separate runs (default CPU 14,
whole CPU 15); whole runs clear native-code caches each time.

| Configuration | Hints G instructions | No hints G instructions | Change | Hints / no hints wall s |
|---|---:|---:|---:|---:|
| default linked | 280.339427 | 280.339387 | +0.000014% | 13.024 / 13.311 |
| --link whole control | 237.311938 | 265.395117 | -10.581649% | 12.383 / 13.692 |

Whole-module hints reduce instructions **10.58%** and wall **9.56%**; this is
a diagnostic control, not the default-path score. Whole cold compile+run RSS is
183.3 MiB hinted / 182.5 MiB unhinted.

### Profile and follow-up

A 499 Hz `cycles:u` profile of a warmed, already output-checked linked unit on
locked CPU 15 resolves Wasmtime's cached ELF symbols directly; no `/tmp` perf map
is created. `a` is **not inlined**. WAT for each inner-loop call boxes `i` and `j`,
loads `a` from the enclosing EntriesArray, calls **fs_call_scalar2**, then consumes
its boxed return. There are **160M / 640M / 2.56G** calls at 2000 / 4000 / 8000.

| Sample category (exclusive leaf samples) | Share |
|---|---:|
| Shared-buffer helpers | 26.39% |
| Typed-array, index and record helpers | 27.11% |
| Number boxing | 9.40% |
| Generic fs_call_scalar2 dispatch | 4.56% |
| a body | 6.77% |
| au + atu bodies | 10.20% |

The whole-module diagnostic still boxes those calls: callee tracking recognizes
named/local reads but not this enclosing-scope `array.get`, so `a`'s separate
entry is unused. Its `au`/`atu` guards do select numeric element operations and
unboxed accumulation, explaining their instruction gain. Shared-buffer reads
still take the generic shared-record/length/address/decode path; the direct
Float64Array storage fast path requires an ordinary ArrayBuffer record.

Follow-up order: **publish a release containing the existing linked-hint fix and
remeasure**, then investigate guarded callee identity through closure slots and
linked typed dispatch, plus a shared Float64Array access path that preserves
aliasing, bounds and growable-buffer semantics. The profile supports those
specific costs; no runtime fix or unmeasured speedup is claimed here. Whole-module
peak RSS includes full runtime compilation and is not a runtime-only memory win.

### Reproduce and limits

```sh
python3 scripts/plb-compare.py tools && python3 scripts/plb-compare.py run --problems spectral-norm --cpu 14 --repetitions 5 --timeout 300 --output target/plb/spectral.json && python3 scripts/plb-compare.py report target/plb/spectral.json --output target/plb/spectral-report.md
```

The quiet-machine/P-core recipe above applies; the runner chooses the newest
release probe by mtime unless `--ferro` is supplied. To reproduce hint delivery
using an emitted `7.ts` path from the results JSON, give it a fresh private cache:

```sh
mkdir -p target/plb/hint-audit/wat
FERROSCRIPT_CACHE_DIR="$PWD/target/plb/hint-audit/cache" FERROSCRIPT_LOAD_CPU=1 FERROSCRIPT_UNITS_DUMP="$PWD/target/plb/hint-audit/wat" /path/to/ferroscript compile /path/to/generated/7.ts --mode js --link runtime -o target/plb/hint-audit/unit.wasm
# Repeat without hints; count instructions separately with perf stat -e instructions:u.
# Use --link whole and wasm-tools print to inspect a-1_typed and au/atu guards.
```

Raw data: `target/plb/spectral-main{.json,-report.md}`, instruction counts and
cold linked dumps in `target/plb/spectral-diagnostics/`, whole-module controls in
`target/plb/spectral-whole-control/`, decoded artifacts/profile in
`target/plb/spectral-audit/`. The exact measured harness source is archived in
`target/plb/spectral-main/harness-source.py`; subsequent changes only extend
reporting and source archiving. Diagnostics/controls use locked CPU 15, three
interleaved instruction pairs and five separate whole-module wall pairs.
Published TS estimates use Deno's 7.ts row; there is **no comparable published
Node/Bun pair** for 7-erased.js, so a spectral-norm calibration error is unavailable.
Prior binarytrees calibration errors above remain the evidence against treating
site normalization as a reliable prediction.

Validation: Python syntax, simulated threshold cases at 29/30 seconds and a
wrong-output case (including suppression of 8000), real fixture/oracle agreement,
and all scored repetitions. No engine code/build or Test262 gate was changed.
