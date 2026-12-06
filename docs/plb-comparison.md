# PLB TypeScript and JavaScript comparisons

The current rerun is [spectral-norm](#spectral-norm-2026-11-08), inputs
**2000 and 4000**, on a release containing the linked-hint fix. The binarytrees
**15/18** and numeric hint control sections below record the previous session.
Sources remain [PLB ad18b203](https://github.com/hanabi1224/Programming-Language-Benchmarks/tree/ad18b203dd1769724f4eea94fc3ac1e99f6593e0).
[Published rows](https://programming-language-benchmarks.vercel.app/typescript-vs-javascript)
are dated 2025-08-01, AMD EPYC 7763 / four cores. The checksummed snapshot in
`scripts/plb-published.json` and the pinned upstream sources remain unchanged.
The prior session fixed linked hint propagation; this spectral-norm rerun
changes documentation only. Neither harness installs host APIs.

## Reproduce

```sh
scripts/agent-cargo.sh build --bin offscript
python3 scripts/plb-compare.py tools && python3 scripts/plb-compare.py run --problems binarytrees --offscript "$PWD/target/test262/offscript" --cpu 14 --repetitions 5 --timeout 300 --output target/plb/binarytrees-linked-final.json && python3 scripts/plb-compare.py report target/plb/binarytrees-linked-final.json --output target/plb/binarytrees-linked-final-report.md
```

Without `--offscript`, the newest executable `offscript-main-*` by mtime is used.
For a quiet Raptor Lake box, pin an idle P-core and idle its SMT sibling; replace
`--cpu 14` and add `--lock-file target/plb/quiet.lock --spawnrss /path/to/spawnrss
--offscript /path/to/offscript`. Requirements: Linux x86-64, Python 3.11+, zstd,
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
Inherited OFFSCRIPT_* settings are removed. Compilation/checking are timed.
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
probe `offscript-main-30743a65` (`52c4fc783200…`). Compare hints on/off within
one build; cross-build RSS, CPU and preparation differences confound profiles.
Raw samples/reports: `target/plb/binarytrees-linked-final{.json,-report.md}`;
baseline: `target/plb/binarytrees-main-30743a65.json`.

| Engine | 15 wall s | RSS MiB | CPU s | 18 wall s | RSS MiB | CPU s |
|---|---:|---:|---:|---:|---:|---:|
| offscript-ts-hints | 0.577 | 84.0 | 0.572 | 5.736 | 262.6 | 5.711 |
| offscript-ts-no-hints | 0.590 | 93.4 | 0.585 | 5.910 | 282.9 | 5.880 |
| offscript-js | 0.574 | 85.1 | 0.569 | 5.815 | 273.9 | 5.790 |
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

With `OFFSCRIPT_LOAD_CPU=1`, binarytrees reports `hinted_functions=1`,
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
OFFSCRIPT_LOAD_CPU=1 target/test262/offscript run bench/plb/numeric-hints.ts --mode js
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
The runner calls this **offscript-native**; untouched upstream and the previous
`: void`-only attempt are **offscript-native-original / offscript-native-annotated**.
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

Report uses site Deno × local Offscript / local Deno for TS, site Node × local
Offscript / local Node for JS. At 18 these illustrative estimates are **7.57 s TS**
and **4.59 s JS**. The source-number check excludes Bun/18's published parallel
`1-m.js` row. Held-out same-file wall calibration median/worst errors are:
Node←Deno **42.4/67.3%**, Deno←Node **30.8/40.2%**, Bun←Deno **12.3%**,
Bun←Node **6.4%**, Node←Bun **6.0%**, Deno←Bun **14.0%**.
Normalization is not validated to useful accuracy; startup, Deno compile-vs-run,
GC policy, host load and core count prevent a universal scaling factor.

## Spectral-norm (2026-11-08)

The linked-hint rerun uses **`offscript-main-8b7618cf`**, SHA-256
`1737cb97815d34f3a04bcc8335557fbf1abbadc3f0291f25f13b2fc216ed204f`.
This probe includes the linked-hint fix landed in **937395bf**. Only
**offscript-ts-hints, offscript-ts-no-hints, offscript-js and quickjs-ng**, at **2000/4000**,
are rescored here. No engine code or native-TS path changes are included.

### Sources, APIs and correctness

Pinned PLB **7.ts** is sequential. Requested **6.js** imports `worker_threads`
and `os`; it remains unsupported by this argument/output harness. Every JS
engine runs explicitly labelled **7-erased.js**, derived from 7.ts by erasing
the parameter annotations on lines **14, 36, 41, 51, 61**. This preserves the
same algorithm, SharedArrayBuffer and three offset Float64Array views. Published
Node results use parallel **6-m.js**, so they cannot calibrate this JS variant.

Line **66** embeds the input for all runtimes. Checked TS additionally adds six
non-null assertions to bounded reads on lines **28, 29, 45, 55** because tsrs
uses `noUncheckedIndexedAccess`; unadapted checked TS rejects six possibly
undefined reads. Assertions erase from emitted JS. Zoo shells receive the
console-to-print prelude described above. No host API or buffer substitution is
installed. JSON records every edit, source hash and generated path.

All four measured paths pass the shared-buffer/offset-view aliasing probe.
Deno and Node pass official **100_out**, then agree on the output for each
measured input. There are no upstream 2000/4000 fixtures; wrong output receives
no score. All **40 timed executions and 24 instruction-count executions** pass
output checking. Deno/Node run only as correctness references in this rerun.

The prior broader capability check found Hermes V1 lacks SharedArrayBuffer.
Original native 7.ts received only the argument edit and failed once with
`function requires an explicit return type`; native mode is not retried here.

### Default linked CLI comparison

Five cold-process repetitions, rotating engine order, locked **CPU 14** (both
lock aliases), Ryzen 9 7950X. Runtime artifacts are retained; benchmark-unit and
native-unit caches are cleared before **every** Offscript invocation.
Load at timed-set starts is **21.89–47.14**, with
**10/10** sets above 16. The dedicated CPU lock
prevents cooperating measurements from overlapping; host-wide load remains a
limit on absolute timing. Each cell is **wall s / peak RSS MiB / user+sys s**,
with each metric reported as its own median, not the best run.

| Engine | 2000 | 4000 |
|---|---:|---:|
| offscript-ts-hints | 11.775 / 51.88 / 11.680 | 45.484 / 51.92 / 45.252 |
| offscript-ts-no-hints | 13.613 / 51.15 / 13.499 | 52.583 / 50.83 / 52.350 |
| offscript-js | 13.538 / 43.85 / 13.453 | 52.812 / 43.64 / 52.547 |
| quickjs-ng | 11.035 / 3.96 / 10.988 | 43.094 / 3.83 / 42.921 |

Hints lower wall medians by **13.50% / 13.50%**
at 2000/4000, comparing the same probe with hints disabled. Hinted TS is
**1.067× / 1.055×**
QuickJS-NG wall time; plain JS is
**1.227× / 1.225×**.
These are within-rerun comparisons, not before/after engine speedups.
The largest relative wall spread is **offscript-ts-hints / 4000**,
**43.044–51.312 s**;
every sample remains in the medians.

Three separate rotating, interleaved `perf stat -e instructions:u` runs per
engine/input, also locked CPU 14, include checking/compilation. Load at counter
round starts is **33.55–42.76**. Every counter
must run at least 99% of the interval. The table gives median **G user
instructions / process minor faults**; fault medians come from the five timed
runs via spawnrss, not from perf's own process.

| Engine | 2000 | 4000 |
|---|---:|---:|
| offscript-ts-hints | 232.754607 / 4,825 | 929.802329 / 5,037 |
| offscript-ts-no-hints | 280.339346 / 4,743 | 1120.199933 / 4,914 |
| offscript-js | 280.253994 / 3,746 | 1120.114525 / 3,896 |
| quickjs-ng | 173.021846 / 406 | 691.963401 / 418 |

Hints reduce user instructions by **16.97% / 17.00%**.
The largest min-to-max counter spread within an engine/input is **0.0015%**.
The shared numeric payload is just **48 / 96 kB**. Process peak RSS includes
fixed runtime, checking/compilation, boxed temporaries and retained capacity;
these runs do not separate those costs. Small RSS changes under about 3 MiB
are within observed host noise and are not claimed as a memory optimization.

### Linked hint delivery and remaining calls

Fresh private-cache `--link runtime` compilations of the same adapted 7.ts at
input 2000 now differ: **15,702 bytes hinted / 14,408 unhinted**,
**+1,294 bytes (+8.98%)**.
Hinted SHA-256: `c10f1f81e1486912c8f8f1dca1a27cf94385d48e2eb582723ec578b35903d0c9`.
Unhinted SHA-256: `ceedd5af75ef936297ed124dcc6f0b122693f29bb2e7874528f1d0a4bec1b4eb`.
The unhinted artifact remains byte-identical to the earlier release's unhinted
unit. This is linked-unit size, not total binary or runtime RSS.

`OFFSCRIPT_LOAD_CPU=1` now reports **hinted_functions=3,
hinted_instructions=199, typed_functions=0, typed_calls=0**. Decoded linked Wasm:

| Function | Inline guarded path | Separate typed entry | Typed call rewrites |
|---|---|---:|---:|
| a | Two Number parameter checks, numeric arithmetic | 0 | 0 |
| au | Two `fs_hint_number_elements` checks, numeric array loop | 0 | 0 |
| atu | Two `fs_hint_number_elements` checks, numeric array loop | 0 | 0 |

Unhinted Wasm lacks those inline hint guards. **a still receives no typed calls**.
The hinted a entry has the general `JSFunc`/`JSArgs` signature; unhinted a is
`fs_scalar_body_a-1` with the scalar signature. Hints therefore retain a dynamic
argument boundary even while simplifying its arithmetic. Both guarded inner
loops load a from the enclosing `EntriesArray`, box both
indices, call **fs_call_scalar2**, and consume its boxed return. There are
**160M / 640M** such calls at 2000/4000. The measured hint gain includes these
guarded paths; their individual contributions were not profiled. The call
boundary and general fallback remain.

The previous release (**aca8f7c0**, SHA `a0603f2a669d…`) predated linked hint
attachment: its hinted/unhinted units were identical **14,408 bytes**, with
**280.339427 / 280.339387 G** instructions at 2000. Its small wall difference was
not a hint benefit. Its separate `--link whole` diagnostic showed a typed entry
for a but **zero typed-call rewrites**, **10.58%** fewer instructions and
**9.56%** lower wall with hints. Those historical whole-module results are not
part of this default linked rerun and should not be mixed with its scores.

### Earlier controls and routing

The broader **aca8f7c0** comparison recorded the following controls on CPU 14,
five interleaved runs, busy-host load 34.63–62.71. These engines and input 8000
were **not rerun** in the current restricted measurement. Cells remain
**wall s / RSS MiB / user+sys s**.

| Engine | 2000 | 4000 | 8000 |
|---|---:|---:|---:|
| deno | 0.248 / 71.20 / 0.216 | 0.805 / 71.61 / 0.764 | 3.479 / 66.12 / 2.994 |
| node | 0.215 / 58.02 / 0.211 | 0.809 / 58.97 / 0.802 | 3.018 / 58.08 / 2.948 |
| bun | 0.207 / 43.78 / 0.203 | 0.695 / 43.91 / 0.689 | 3.030 / 39.95 / 2.845 |
| node-jitless | 6.564 / 50.20 / 6.531 | 27.045 / 54.20 / 26.870 | 118.975 / 61.87 / 114.772 |
| v8-jitless | 5.498 / 16.16 / 5.466 | 22.732 / 17.54 / 22.559 | 94.215 / 22.44 / 93.622 |

The earlier 499 Hz `cycles:u` profile of a warmed linked unit attributed
**26.39%** of exclusive leaf samples to shared-buffer helpers, **27.11%** to
typed-array/index/record helpers, **9.40%** to number boxing and **4.56%** to
generic scalar dispatch. That profile was not repeated on 8b7618cf; its shares
are historical evidence, not a current attribution. The current linked WAT
still demonstrates closure-slot loading and boxing around a.

The **typed-arrays lane owns shared-array and boxing costs**; **native-ts owns
native mode**. A future closure-callee/typed-dispatch change needs separate
correctness and performance validation. No runtime optimization, new profile,
or broader architecture speedup is claimed here.

### Reproduce and limits

The existing runner has no input filter. This restricted invocation changes
only the in-memory spectral input list; source adaptation and measurement use
the checked-in harness unchanged:

```sh
python3 - <<'PY_REPRO'
import importlib.util, sys
s = importlib.util.spec_from_file_location("plb", "scripts/plb-compare.py")
p = importlib.util.module_from_spec(s); s.loader.exec_module(p)
original = p.problem_configs
def configs(cache):
    result = original(cache)
    result["spectral-norm"]["inputs"] = ["2000", "4000"]
    return result
p.problem_configs = configs
sys.argv = ["plb-compare.py", "run", "--problems", "spectral-norm",
    "--engines", "offscript-ts-hints,offscript-ts-no-hints,offscript-js,quickjs-ng",
    "--offscript", "/data/ferro-agents/probes/ferroscript-main-8b7618cf",
    "--cpu", "14", "--repetitions", "5", "--output", "target/plb/spectral-fixed/results.json"]
p.main()
PY_REPRO
```

Use the quiet-machine/P-core recipe above. For linked audits, compile the
recorded generated `7.ts` twice with fresh private `OFFSCRIPT_CACHE_DIR`
directories, `OFFSCRIPT_LOAD_CPU=1`, `--mode js --link runtime`, adding
`--no-type-hints` to the second. Decode with `wasm-tools print`. For instructions,
use `perf stat -x, -e instructions:u -o counts.csv --` before each recorded
runtime command, three rotating rounds, under the same CPU locks and fresh-unit
cache policy, checking each output against the fixture-validated oracle.

Raw timed results/report and exact measurement driver:
`target/plb/spectral-fixed/{results.json,report.md,measure.py}`; counters and
linked audit: `target/plb/spectral-fixed/{instructions.json,perf/,audit/}`.
The archived harness is `target/plb/spectral-fixed/results/harness-source.py`.
Earlier broad results/profile/whole controls remain in
`target/plb/{spectral-main*,spectral-diagnostics/,spectral-audit/,spectral-whole-control/}`.
There is no comparable published Node/Bun pair for 7-erased.js, and the earlier
binarytrees calibration errors remain evidence against reliable site-time
prediction. No new Deno/Node-normalized estimates mix the two probe releases.

Validation: all fixture/oracle checks, 40 timed and 24 counter outputs, distinct
linked artifacts and decoded guards/calls. This documentation-only rerun needs
no Test262 directories; no engine build or checkpoint gate was run.
