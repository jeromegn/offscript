# Interpreter block scopes

Base `98287ce1`, branch `agent/interp-scopes`, 2026-11-13. Sizing was performed
before implementing frame-backed block bindings. Baseline binary is retained as
`target/interp-scopes/ferroscript-base`; the diagnostic binary as
`ferroscript-probe`. Both are `test262` profile builds through the agent wrapper.

## Initial sizing

Warm default-tiered page: **567 EnterScope executions**, all uncaptured and
nondynamic, all statically free of possible TDZ uses in the conservative proof.
They allocate **1,134 objects / 38,112 bytes**, **0.9528%** of the page's
4,000,000 allocated bytes. The page does not support the inference that block
scopes dominate page-load allocation.

Interpreter-only workload totals (N, including setup; not N minus 0):

| Workload | EnterScope | Removable | Static TDZ proof | Removable bytes | Share of GC allocation |
| --- | ---: | ---: | ---: | ---: | ---: |
| app-objects | 0 | 0 | 0 | 0 | 0.0000% |
| app-classes | 27 | 0 | 0 | 0 | 0.0000% |
| app-functional | 3,264,040 | 3,264,040 | 3,264,040 | 225,346,560 | 14.2512% |
| app-json | 0 | 0 | 0 | 0 | 0.0000% |
| app-text | 0 | 0 | 0 | 0 | 0.0000% |
| app-vdom | 0 | 0 | 0 | 0 | 0.0000% |
| app-mapset | 2 | 0 | 0 | 0 | 0.0000% |
| tooling-acorn | 0 | 0 | 0 | 0 | 0.0000% |
| tooling-prettier | 2,651,678 | 2,405,580 | 2,405,580 | 162,688,352 | 12.0786% |
| zoo-richards | 0 | 0 | 0 | 0 | 0.0000% |
| zoo-raytrace | 0 | 0 | 0 | 0 | 0.0000% |
| zoo-deltablue | 0 | 0 | 0 | 0 | 0.0000% |
| zoo-navier-stokes | 0 | 0 | 0 | 0 | 0.0000% |

The two large cases justify continuing: app-functional and Prettier execute
millions of removable scopes, unlike the other eleven workloads and the page.

Sizing eligibility conservatively excludes captured bindings, any direct eval
or with in the function/subtree, parameter initialization, and suspended bodies.
The source-order TDZ proof requires every resolved use to follow the complete
declarator initializer; switch and pattern layouts remain unproved. This is a
sound sufficient test, not a claim of a complete control-flow proof. Ordinary
block declarations execute sequentially; case dispatch is explicitly excluded.
All reported removable scopes in these inputs pass this stronger sufficient
proof. Scope counts are execution counters, not source-code keyword counts.

Bytes use actual 32-bit GC reference layouts: 32-byte Scope plus an EntriesArray
of 16 + 8×(bindings + 1) bytes, hence 56 + 8×bindings bytes per entry. Allocation
traffic is collector reclaimed occupancy plus exact final occupied bytes. It
includes startup and per-call GC allocations, and differs from resident memory.
It does not count Rust allocator traffic; bounded host records, reference-table
storage, suspension storage and generated code are accounted separately below.
Counts instrument the enter/leave and lookup helpers only in a diagnostic
build/configuration; their instructions are excluded from performance comparisons.

Today, lexical blocks are Scope/EntriesArray pairs. Own function variables use
ReadVarSlot/WriteVarSlot and the function_scope pointer directly where possible;
block bindings use ReadSlot/WriteSlot with fixed hops/entry slots, and const
writes/initialization or uncertain sites use cached/by-name helpers. A block
therefore does not add a hop to every own-var access: function_scope bypasses it.
Captures and other cached lookups can pay for the extra chain level. Scope-free
leaf parameters/vars already use the bounded reference-table register window;
functions containing lexical declarations generally allocate a function Scope
as well. The proposed block representation reuses that existing frame window.

## Method

`bench/interp-scopes/measure.py` runs warm N/0 inputs with one private mode-0700
cache per binary/configuration/workload, always discarding the first run. All
benchmark invocations are in 8 GiB memory scopes with timeouts. Retired user
instructions are primary. It records faults and sampled peak RssAnon at 5 ms
intervals (not a kernel-maintained anonymous high-water mark), exact child peak
RSS, and load average. No wall-time or cycle-based performance claims are made.
Builds and tests use foreground 24 GiB scopes and the required agent wrapper.

## Implementation

Uncaptured block declarations use the existing invocation register window,
including plain blocks, loop bodies/heads, switches and catch parameters.
Entry fills their contiguous cell range with private i31 marker 4. Initialization
stores the value; reads and ordinary writes use the existing lexical TDZ helpers;
const writes use the existing const-assignment error helper. No JS value is
converted earlier. Each entry resets the range, so skipped switch declarations
and later loop iterations preserve TDZ. The first implementation keeps all TDZ
checks rather than relying on the diagnostic source-order proof.

The emitter keeps a lexical layout for analysis and cleanup but emits no
EnterScope, no runtime Scope descriptor, and no heap-chain level for a frame
layout. Normal exits, labelled exits and finally unwinding clear its exact range.
The existing exception handler already clears every register above its saved
handler window, which includes intervening block slots. Completed calls pop and
clear the complete window. No per-iteration object, map, wrapper or pool is added.
Cells are reused across disjoint blocks; slot allocation stops at register 384
(to preserve temporary headroom below the existing 512-register function limit),
then retains the heap path.

The entire block keeps a heap Scope if any binding is closure-captured,
native-helper-visible, dynamic, synthetic/unknown, or the function/subtree has
direct eval/with. Legacy native islands and parameter-initializer environments
also stay general. A captured `for (let...)` head keeps CloneScope and fresh
per-iteration cells. An uncaptured head needs no observable copy: the same frame
cell carries its value through update/test, while each loop body resets its own
lexicals. Ordinary catch parameters can use a slot, including the sloppy catch
`var` alias; captured catch parameters keep a heap Scope.

Generators, async functions and async generators already save and restore the
**entire** register window in their invocation-owned AnyrefArray. Frame cells
and their TDZ marker therefore survive yield/await without a new suspension
representation. The first diagnostic eligibility count conservatively excluded
suspended bodies; the implementation supports them and tests pure suspended
bodies separately from eval/with bodies that intentionally keep heap scopes.

Native compilation already promotes unobservable renamed block bindings to
Wasm locals (`lexical_locals.rs`), with the same TDZ marker/checks. Promotion
happens at function entries, not by replacing a running interpreter activation.
Both entries and backedges contribute heat toward the default threshold 1000;
a backedge cannot promote the currently running invocation.
A live interpreter frame continues its own bytecode; future calls use the new
native entry. Native closures created by an interpreted parent receive only the
actual heap environment list. Frame layouts are filtered from creation/island
owner metadata and static/cached hop counts; no child can name a frame binding
because capture/native visibility disqualifies the whole block.

`FERROSCRIPT_TIER0_BLOCK_SLOTS=0` retains the old heap path for A/B comparison;
default/1 enables slots. The tiered lazy identity includes a new layout revision
and the switch value. Stored deferred bodies change magic from `fsbody1` to
`fsbody3` (2 was the intermediate diagnostic schema), rejecting old records.
Diagnostic emission also gets a distinct identity and runtime cache tag, and
turns off deferred-body persistence. Ordinary runs have no diagnostic counter
increments or layout-header masks.

## Early validation and dispatch refinement

The Node-produced regression covers captures/mixed blocks, all block kinds'
TDZ and repeated entry, labelled control/finally/throws, catch aliases, eval/with,
class declarations/fields, nested shadowing and deep nesting. Pure generator
and async cases exercise slots across suspension; separate dynamic suspended
cases exercise the heap fallback. It passes in native, default tiered and
interpreter-only modes.

The first full threshold-2 interpreter corpus (with encode checks) passes:
**1,518 cases, 128,499 interpreter entries, 8,186 native compilations, zero
failures**. A common-handler register-allocation effect was then found in
performance controls: even with slots disabled, a scope-free loop rose from
726 to 741 instructions/iteration. Exact machine-byte-verified traces show
extra moves in ordinary opcode handlers, mostly the bytecode pc moving from r9
to rcx. This is structural register allocation from adding dispatch blocks,
not a frame-binding semantic cost. The dispatch refinement below is retained; the initial implementation/evidence
remains committed.

The sizing instruction model is backed by exact helper traces: on the encoder's
three-binding block, Scope allocation/initialization executes **351 instructions**
and normal exit/clearing executes **101**, before bytecode dispatch and binding
accesses. A one-binding entry executes 231; the observed small-layout model is
171 + 60×bindings for entry and 41 + 20×bindings for exit. It excludes collector
slow paths and large-name metadata fallback. This gives approximate pair-helper
costs of 1.118 billion instructions for functional's 3.26 million entries,
0.790 billion for Prettier's 2.41 million eligible entries, and 0.184 million for
the page's 567 entries. Lookup hops and declaration/read/write handlers are
additional; cached/static-helper hop counters drop 31.27 → 13.26 million in functional and
3,457 → 501 on the page after slot lowering. These include common outer hops,
so their difference, rather than their total, estimates removable hop work.
Cold-fill and generic dynamic name walks are not instrumented by this counter.
The baseline ELF static-owner walk has eight instructions per additional hop
(test/branch, null check/branch, reference decode/load, decrement/backedge).
Using eight as a rough hot-walk model adds 144 million instructions for
functional, 67.7 million for Prettier and 23,648 for the page. Cached sites can
have different surrounding work, so these are estimates, not a disjoint
profile partition. Scope-free own-function slot accesses bypass this walk.

The 13-workload sizing is thus evidence for two interpreter workloads, not for
a general page-load allocation crisis. The page's 38 KB opportunity is small
relative to its roughly 18 MB anonymous process peak; RSS must be repeated and
reported separately from the deterministic collector occupancy reduction.

The retained dispatch refinement outlines only checked frame writes, keeping
range fills and reads inline. The helper cannot change the assigned value, so
its return is dropped rather than creating another accumulator merge. This
reduces the ordinary control's regression from 15 to **one instruction per JS
iteration** (726 → 727, 0.14%), while ASCII improves to about 4,341/unit. Outlining
all frame operations restored the control exactly but cost about 128 more
instructions per encoded unit; that variant was rejected. Reordering dispatch
blocks alone did not help. No try region or helper capturing a JS scope was
added.

Creation environment vectors keep exact capacity; frame-only environments are
filtered without retaining unused heap-chain slots. Host layout flags use a
byte so a LexicalLayout keeps its original 32-byte size, rather than growing to
40 bytes. A LexicalBinding is 16 bytes instead of 12 because it carries the
symbol needed during emission. These are bounded compiler/cache records, not
per-iteration GC objects. Their cache accounting uses actual Rust sizes.

Diagnostic TDZ proof also rejects references to a for-in/of head in its RHS:
the declarator's textual end precedes that RHS, but the binding is still TDZ.
The source-order proof is diagnostic only; emitted frame reads/writes always
check TDZ, so the implementation does not rely on it.

## Integration and final verification

The requested merge is `b333725c`, including origin/main `9921b89b` (built-in
TextEncoder/TextDecoder). Main's runtime addition is separate from this change.
The original `98287ce1` baseline remains available, and same-binary A/B controls
use `FERROSCRIPT_TIER0_BLOCK_SLOTS=0`. Deterministic promotion is used for the
13-workload tiered comparison to avoid background compilation timing changing
instruction counts. The encoder and warm page also retain default scheduling
and threshold 1000 measurements.

Both full interpreter corpus settings pass on the integrated implementation,
with `FERROSCRIPT_CHECK_ENCODE=1`: threshold 2 and threshold inf, each **1,526
cases, zero failures**. The ordinary regression and library checks are
recorded below. Later source edits only tighten diagnostic proof
and compact host metadata; runtime frame operations are unchanged.

The helper model, separated into entry and exit work, is:

| Input | Entry: allocation and initialization | Exit and clearing | Removable hot-walk estimate |
| --- | ---: | ---: | ---: |
| functional | 877,353,240 | 240,226,440 | 144,128,904 |
| Prettier (initial conservative eligible set) | 621,173,220 | 168,568,460 | 67,717,616 |
| page | 144,657 | 39,147 | 23,648 |
| encoder, per ASCII unit | 351 | 101 | 0 (own-function variables bypass it) |

These model small-layout helpers without collector slow paths; the hot-walk
column applies the example eight-instruction walk to the measured counter
difference. Actual whole-program instruction savings include declaration,
read/write dispatch and collector work as well. The estimates are not a
complete or disjoint attribution of every instruction.

The retained pre-integration dispatch/runtime change grows the common runtime
from **1,706,643 to 1,707,084 Wasm bytes (+441)**. Its cached ELF text grows
8,282,112 → 8,286,208 bytes, one 4 KiB page. With the unrelated upstream codec
merge, the runtime is 1,720,315 Wasm bytes / 8,347,648 ELF text bytes. Its SHA-256
is `976ba9ad456a0858033ba30f153f46806e5be4dd074745ce6f4da6e7f2412b50` both
before and after compacting the host lexical records; generated runtime code
is unchanged by that final metadata refinement.

Final full checks: `js_regressions` passes **1,526 variants** (default and
unoptimized); `--lib` passes **510 tests**, with 24 intentionally ignored.
After expanding the fixture's direct-eval harness and loop-entry TDZ cases,
the filtered interpreter corpus passes again at threshold 2 (80 interpreter
entries, 50 promotions) and inf (10,668 entries, no promotions), two variants
each. The full corpus numbers above are 128,591 entries / 8,228 promotions at
threshold 2 and 14,882,179 entries / no promotions at inf.

The CLI fixture passes in native, default tiered and interpreter-only modes,
with slots both disabled and enabled. Its diagnostic run confirms four frame
layouts each in the pure generator and async bodies, zero heap layouts there,
and physical compiler record sizes of 16 bytes/binding and 32 bytes/layout.
Whole-module regressions have no dynamic compiler: like the existing direct
eval fixture, this fixture keeps direct-eval source behind a global indirect
`eval` availability check. Node and linked CLI/corpus runs execute those dynamic
checks; whole-module runs still exercise the direct `with` case. An initial
full regression attempt exposed that harness limitation; the corrected full
run passes without changing engine eligibility or skipping the fixture.

The manual cache test alternates the A/B switch in one deliberately shared
compatibility-test cache, confirms distinct deferred-body names, substitutes
an original `fsbody1` record into the new name, then verifies identical output
and a rewritten `fsbody3` record. Performance caches remain private per binary,
configuration and input. No old-layout record is decoded as the new schema.

Memory accounting also includes the existing non-GC invocation storage. Wasmtime
stores each reference-table cell as `Option<VMGcRef>` (a nonzero u32 plus its
null niche), four bytes. The encoder's peak frame grows from 8 to 11 cells,
12 bytes per simultaneously active invocation, while removing its per-iteration
80-byte GC pair. The table still grows geometrically from 64 to at most 65,536
cells (256 KiB of reference cells). The existing frame-header side area reserves
17 linear-memory pages on first use; this change does not enlarge that area.
Suspended functions save the larger window in their existing AnyrefArray.
These are fixed/bounded capacities and per-live-frame storage, unlike the
eliminated allocation traffic. Completed blocks and activations clear their
cells; no new cache, queue, pool or unbounded root collection was introduced.

Allocation object counts are specifically bytecode `EnterScope` pairs. Native
Scope allocations are not counted by that opcode counter; total GC byte
counters in the native control still cover all GC object kinds.

## Final measurements

All instruction results below are warm-cache N minus 0, except the full warm
page. The original baseline is `98287ce1`; final measured binary source is
`268560e5` (runtime implementation `7ae6ac76`, plus origin/main `9921b89b`).
Binary hashes and artifact sizes are retained with the evidence. Subsequent owned edits
expand tests, analysis scripts and documentation; the final main merge adds
the separate native-operation changes described in the integration note.

Encoder instruction counts per UTF-16 input unit (mixed surrogate pairs count
as two units); long = one call on 262,144 units, short = 4,096 calls on 64 units.

| Mode | ASCII long before → after | ASCII short | Mixed long | Mixed short |
| --- | ---: | ---: | ---: | ---: |
| interp | 5,005.7 → 4,341.4 | 5,169.6 → 4,492.4 | 6,113.1 → 5,502.1 | 6,315.0 → 5,691.3 |
| tiered | 5,033.8 → 4,365.5 | 995.4 → 898.9 | 6,143.9 → 5,525.7 | 1,200.5 → 1,102.8 |
| native | 724.0 → 724.0 | 861.7 → 861.6 | 898.9 → 898.9 | 1,072.4 → 1,072.4 |

The default-tiered short-call comparison includes background-publication
timing, which varies across runs. The deterministic control below isolates
the scope change using the same threshold and synchronous publication. Heat
comes from entries and backedges; native promotion occurs only on entry.
One long invocation therefore stays interpreted even after accumulating heat.

| Deterministic tiered | Original baseline | Final slots off | Final slots on | A/B change |
| --- | ---: | ---: | ---: | ---: |
| ascii-long | 5,033.80 | 5,034.87 | 4,365.44 | -13.296% |
| ascii-short | 871.16 | 871.17 | 855.34 | -1.817% |
| mixed-long | 6,143.98 | 6,144.78 | 5,525.70 | -10.075% |
| mixed-short | 1,090.03 | 1,090.04 | 1,074.10 | -1.462% |

The controlled short-call benefits are 1.82% ASCII and 1.46% mixed. The larger
default-policy differences must not all be attributed to scope removal.
Interpreter-only long calls improve 13.27% ASCII and 10.00% mixed.

### Thirteen workloads

| Workload | Interpreter before (G) | After (G) | Change | A/B change | Tiered change | Tiered A/B | Native change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-objects | 20.12972 | 20.13867 | +0.044% | -0.000% | -0.050% | +0.000% | -0.018% |
| app-classes | 23.57677 | 23.58617 | +0.040% | -0.000% | -0.075% | +0.000% | -0.080% |
| app-functional | 40.38775 | 38.56257 | -4.519% | -4.587% | +0.015% | +0.000% | +0.031% |
| app-json | 28.60430 | 28.64208 | +0.132% | +0.000% | +0.150% | +0.001% | +0.260% |
| app-text | 14.92244 | 14.94564 | +0.155% | -0.000% | +0.026% | -0.002% | +0.006% |
| app-vdom | 30.37811 | 30.41097 | +0.108% | -0.000% | +0.138% | -0.000% | +0.124% |
| app-mapset | 22.63695 | 22.66771 | +0.136% | +0.000% | -0.018% | -0.001% | +0.003% |
| tooling-acorn | 31.64435 | 31.68886 | +0.141% | -0.002% | +0.039% | -0.000% | +0.110% |
| tooling-prettier | 39.44597 | 38.06829 | -3.493% | -3.589% | -0.387% | -0.360% | -0.187% |
| zoo-richards | 26.75027 | 26.79001 | +0.149% | -0.000% | +0.000% | -0.000% | +0.000% |
| zoo-raytrace | 25.90374 | 25.92517 | +0.083% | -0.000% | -0.000% | -0.000% | +0.032% |
| zoo-deltablue | 32.69378 | 32.73830 | +0.136% | -0.000% | -0.010% | +0.000% | -0.064% |
| zoo-navier-stokes | 41.81853 | 41.85095 | +0.078% | -0.000% | +0.003% | +0.000% | +0.000% |

A/B compares the same binary with `FERROSCRIPT_TIER0_BLOCK_SLOTS=0`/`1`.
Original-base columns also include the shared-dispatch register-allocation
effect and the upstream codec merge. Deterministic promotion is used for the
principal tiered comparison; default background results remain in the JSON.
Geometric mean changes across all thirteen are:

- interp: -0.535% versus original; -0.641% A/B.
- tiered: -0.013% versus original; -0.028% A/B.
- native: +0.017% versus original; -0.000% A/B.

Full before/after/off instruction counts for every mode are in
[results.csv](interp-block-scopes/results.csv); all default and deterministic
comparisons are in [results.json](interp-block-scopes/results.json).

### Allocation, storage and emission

The all-workload allocation and emitted-bytecode table is in
[allocations.md](interp-block-scopes/allocations.md). These are N totals,
including setup, and count GC bytes rather than Rust malloc traffic. Native
and tiered controls, resident GC pages and capacity are retained in
[allocation-results.json.gz](interp-block-scopes/allocation-results.json.gz).
Native A/B allocation totals are equal in eleven of fourteen inputs; the
other three differ by only 8–16 bytes.

| Encoder (N minus 0) | EnterScope objects off → on | Scope-pair bytes off → on | Total GC bytes off → on |
| --- | ---: | ---: | ---: |
| ascii-long | 524,290 → 0 | 20,971,584 → 0 | 20,972,008 → 424 |
| ascii-short | 532,480 → 0 | 21,233,664 → 0 | 21,954,808 → 721,144 |
| mixed-long | 524,290 → 0 | 20,447,296 → 0 | 20,447,720 → 424 |
| mixed-short | 532,480 → 0 | 20,709,376 → 0 | 21,430,520 → 721,144 |

The ASCII loop loses two objects / 80 bytes per iteration. Mixed input loses
78 Scope-pair bytes per UTF-16 unit, including the nested surrogate block.
The small driver adds 64 bytes per invocation on the old path. Afterward the
loop allocates nothing: remaining GC traffic fits **176 bytes/invocation plus
248 fixed bytes**, covering existing function-environment and return-record
work. Lower allocation traffic does not imply proportionally lower RSS or
final occupied bytes: collection cadence and fixed capacities also matter.

| Deferred input | Emitted bytecode bytes off → on | Runtime layout bytes | Parse/scopes/emission wall ms |
| --- | ---: | ---: | ---: |
| app-functional.n.js | 16,297 → 16,260 | 32 → 0 | 9.0 → 8.9 |
| encode-ascii-long.n.js | 1,994 → 1,912 | 40 → 0 | 0.3 → 0.3 |
| page.js | 38,128 → 37,884 | 252 → 0 | 15.2 → 15.2 |
| tooling-prettier.n.js | 423,614 → 420,203 | 4,124 → 84 | 82.3 → 82.1 |

Emission values are medians of three diagnostic runs. They sum per-body
phase reports rounded to 0.1 ms, include the diagnostic proof scan, and do
not justify a precise compile-time percentage claim. Emitted volume can vary
slightly with context/cache re-emission; persisted cache sizes below count
unique stored bodies. One-minute loads were 1.25–1.63; five-minute 1.58–1.72.

| Input | Unique stored bodies | Stored body bytes off → on | Root Wasm bytes off → on |
| --- | ---: | ---: | ---: |
| app-functional.n.js | 88 | 27,374 → 27,330 | 2,925 → 2,925 |
| tooling-prettier.n.js | 813 | 639,955 → 635,788 | 80,093 → 77,960 |
| page.js | 151 | 65,060 → 64,757 | 296,687 → 294,434 |

Host layouts stay 32 bytes; bindings grow from 12 to 16 bytes, within the
existing 4 MiB/256-entry in-process body-cache budget. Stored per-program
records retain their existing 32 MiB/16,384-fresh-body limits. Environment
vectors reserve only actual heap-chain entries.

### Warm page

`original` compares against `98287ce1` (30 alternating pairs per mode); `A/B`
uses the final binary (500 alternating default-tiered pairs). Values are
medians except the explicitly paired mean.

| Comparison | Mode | Instructions before → after | Peak RssAnon KiB | Minor faults | Major faults |
| --- | --- | ---: | ---: | ---: | ---: |
| original | interp | 155,024,228 → 154,654,008 (-0.239%) | 18,114 → 18,182 | 4,345.0 → 4,382.5 | 0 → 0 |
| original | native | 292,068,178 → 292,328,772 (+0.089%) | 20,808 → 20,872 | 5,606.5 → 5,690.5 | 0 → 0 |
| original | tiered | 157,332,754 → 156,934,240 (-0.253%) | 18,186 → 18,150 | 4,295.0 → 4,298.0 | 0 → 0 |
| A/B | tiered | 157,544,725 → 156,939,400 (-0.384%) | 18,204 → 18,172 | 4,416.0 → 4,357.0 | 0 → 0 |

Same-binary paired mean peak RssAnon changes **-31.2 KiB**; a simple
normal 95% interval is **-46.7 to -15.7 KiB**. Median peak decreases 32 KiB.
This is sampled anonymous RSS at 0.5 ms, not a kernel-maintained anonymous
high-water mark. Exact child total peak RSS is retained separately. Original
30-pair anonymous-RSS differences have intervals containing zero; the A/B
comparison resolves the feature separately from upstream runtime additions.
The default-tiered original comparison also has lower median RssAnon (36 KiB).
GC resident pages decrease by nine (36 KiB) in the initial page probe; GC
capacity remains 16 MiB.

All three original-page instruction comparisons remain within 0.3%. Minor
fault medians fluctuate: they fall in the final A/B sample but rose in the
earlier 500-pair sample. All final tiered A/B major-fault counts are zero;
some original interpreter visits have up to four. Lower allocation does not
guarantee fewer faults.

### Reproduction and remaining work

Use the required wrapper and memory scopes. For example:

```sh
systemd-run --user --scope -q -p MemoryMax=24G -p MemorySwapMax=0 -- timeout 3000 scripts/agent-cargo.sh build --bin ferroscript
systemd-run --user --scope -q -p MemoryMax=8G -p MemorySwapMax=0 -- timeout 3600 python3 bench/interp-scopes/sweep.py --binary target/interp-scopes/ferroscript-current --baseline target/interp-scopes/ferroscript-base
systemd-run --user --scope -q -p MemoryMax=8G -p MemorySwapMax=0 -- timeout 1800 python3 bench/interp-scopes/promotion.py --binary target/interp-scopes/ferroscript-current --baseline target/interp-scopes/ferroscript-base
python3 bench/interp-scopes/report.py --prefix current --source 268560e5
```

The generator is `bench/generic-loop/generate.py`; its own drivers are in
`target/interp-scopes/drivers`, and `workloads.txt` lists the supplied N/0 files.
Measurement output appends: use new output paths/cache labels for a new sweep.
Raw logs are gzip chunks below 30 KiB in `docs/interp-block-scopes/`; concatenate
decompressed numbered parts before parsing JSONL. Large caches, binaries,
uncompressed traces and disassembly remain under the ignored target directory.

The contained scope-allocation change is complete. Remaining costs include
existing checked lexical accesses, generic bytecode operations and conservative
function-level scopes. The scope-free control still costs one extra retired
instruction per iteration; this is documented rather than hidden. A separate
1–2 day sizing/prototype round could examine function-level storage and TDZ
check elimination using existing analysis; a broader dispatch redesign needs
its own cost model and is not implied by these measurements. No native
typed-array/string intrinsic changes are part of this branch.

The expanded final regression run passes **1,526 variants**, with zero failures.
The latest filtered encode-check corpus passes at threshold 2 (**80 entries,
50 promotions**) and inf (**10,668 entries, no promotions**), two variants each.
It includes recursive live frames, suspended instances across later promoted
calls, outer-name shadowing in TDZ cases and both iteration-head families.
All CLI configurations, including deterministic threshold-2 promotion, match
the Node-produced output. Full-suite, cache and per-mode evidence is indexed
in [evidence.json](interp-block-scopes/evidence.json). Benchmark timing fields
are excluded from digest comparisons; they can also cause tiny variations in
output-related allocation and emission volume.

Final integration of origin/main `d6f9ef9e` is recorded in
[integration.md](interp-block-scopes/integration.md), including all four
required checks repeated on the merged head, combined encoder/page results,
and the distinction between upstream native improvements and scope savings.
