# PLB binarytrees: linked hints and native-subset attempt

Scope is **binarytrees only**, inputs **15 and 18**, plus the requested numeric
hint control. Sources remain [PLB ad18b203](https://github.com/hanabi1224/Programming-Language-Benchmarks/tree/ad18b203dd1769724f4eea94fc3ac1e99f6593e0).
[Published rows](https://programming-language-benchmarks.vercel.app/typescript-vs-javascript)
are dated 2025-08-01, AMD EPYC 7763 / four cores. The checksummed snapshot in
`scripts/plb-published.json` and the pinned upstream sources remain unchanged.
This session fixes the explicitly requested engine bug; it adds no host APIs.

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
