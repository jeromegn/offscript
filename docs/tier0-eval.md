# Dynamic tier-zero execution

Latest: the fourth-session checkpoint below integrates native-frontier
preparation and early setup with the existing supported eval roots, ordinary
direct-eval callers and Function-constructor bodies. Botguard's first
eval performs no native compilation at either threshold. General root/caller
fallbacks and cached-call overhead remain; the measured boundary is below.

Work starts from main/integration `520005ee` on `agent/tier0-eval`. Tiering
remains opt-in. This first checkpoint introduces guarded, data-only **indirect
eval expressions**. It does not yet remove the botguard wait, interpret eval
declarations or closures, change direct eval, or interpret Function constructors.
Those forms retain the synchronous general compiler. The next checkpoint must
extend preparation and function metadata, rather than treating these fallbacks
as completion of the lane.

## Evidence and implementation boundary

The read-only Bowser report identifies three Eval requests: two literal `1`
probes and one generated-body native compilation, 329,650 Wasm bytes / 214.25 ms.
The source fetch succeeded: 63,662 bytes, SHA-256
`985e1c9492c52ee708bcbf5c6de4ae916e7b2c462e4147ea72e56467ec29820e`.
Its URL is
`https://www.google.com/js/th/mF4clJLFLucIvL9cbeSukW57LEYuQUfqcuVkZ-wpgg4.js`.
The source and derived body remain under `target/tier0-eval/`, not in git.

Before designing loading, this lane inspected `agent/tier0-no-native` at
`712164ac`, and rechecked its checkpoint at `b43750a8`. That branch encodes class/creation setup as interpreted programs,
but explicitly does not yet provide a data-only unit API. This checkpoint
uses the existing dynamic arena, canonical-name validation/registration and
precompiled bytecode interpreter. It introduces no Wasm module, native code,
element segment or lazy-function namespace for supported expressions. A future
general data-only loader should subsume this narrow placement helper.

The oxc parser and semantic pass validate a single expression statement (with
optional empty statements). The existing function emitter emits its operations;
guarding rejects Scope creation, lexical layouts, closures, native islands,
patterns and private contexts. Completion uses an ordinary interpreter return,
never the lazy-function tail-transfer ABI. Unsupported syntax and diagnostics
fall back to the existing compiler and its early errors. In particular, eval
code is not silently wrapped in a function: declarations and caller contexts
need their own semantics before selection can include them.

The common no-argument entry consumes a pending record address **before**
execution, so nested eval cannot overwrite its parent's record. It supplies
global Scope and global this, clears strictness for indirect eval, and restores
the caller's strictness on normal return and JavaScript throw. The interpreter
already unwinds/clears its register window. Literal eval retains its existing
fast path. `allow_dynamic` still runs before cache lookup or reading source;
the existing eval/Trusted Types entry remains the only guest entry.

## Cost and ownership

Each previously unseen eligible expression parses/emits once and resolves its
names against the runtime and realm's existing canonical names. It borrows the
runtime's name table rather than cloning a compiler view of all runtime functions,
types and globals. Placement patches addresses once, transfers the bytecode
buffer into the final payload, appends names/strings and copies the payload into
the existing dynamic arena. Buffer growth can reallocate/copy existing bytes;
there is no separately retained flattened bytecode copy. Source AST, semantic
tables, emitter vectors and the temporary data-only module die after preparation.
There is no Wasmtime compilation or instantiation on this path. Cache hits still
stage/decode/hash source and cross the existing host callback once, then execute
the bytecode again. They never cache an object or an expression result.

The separate interpreted-form cache retains at most 128 digests/record offsets
and 1 MiB of code, strings, names, header and site-cell data per Store. Source
inputs over 4,096 UTF-8 bytes use the general path. The cache allocates only
after the first successful preparation. It never evicts/recycles executing
bytecode: reentrant expressions can keep an older record live, and returned
StaticString values can retain its immutable text after the call. On reaching a
bound, new sources use the existing native cache; earlier interpreted hits
remain valid. Canonical-name table/index growth, dynamic-arena page rounding,
interpreter register high-water capacity and runtime code are additional costs,
not included in the 1 MiB payload limit. All die with the Store. Literal strings
are raw immutable UTF-16 data and need no canonical property key.

An allocation-free first-non-whitespace check also avoids materializing the
complete UTF-16 source just to reject the regexp-literal fast path. Only a source
beginning with `/` needs that existing temporary vector. This preserves regexp
matching, comments, whitespace and lone-surrogate behavior.

## Measured checkpoint (2026-11-05)

Production commits are `a0e8c98f` and `214d0028`. The latter removes a formatted
export-name allocation on every interpreted cache hit. Both integration and trunk
merges report already up to date at `520005ee`. No source or default policy is
changed outside this worktree; no branch is pushed and no Bowser source is edited.

CPU 10, one compiler/Rayon thread, three serial fresh processes per engine and
case, after own builds/tests finish. The eval CLI and embedding probes use the
**test262 build profile**, not release latency. Runtime creation and initial
source preparation occur before the clocks. CLI samples use an identical eager
caller, validated results and three batches of 100,000 cached calls, timed with
millisecond `Date.now`; the table is the median per-process median. The caller
contains an unreachable direct eval so tier selection cannot interpret its loop.
QuickJS-NG 0.16.2 uses the differential lane's outcome tooling, with the vendored
native reference, not a Bowser build or a Wasm QuickJS measurement.

| Cached operation | Frozen baseline off, µs/call | Candidate threshold 2 | QuickJS-NG |
| --- | ---: | ---: | ---: |
| Indirect `eval("1")` | 2.36 | 2.33 | 0.74 |
| Indirect short expression | 0.46 | 0.71 | 0.99 |
| Indirect JSON-like object | 0.65 | 0.96 | 2.84 |
| Direct short expression, native fallback | 0.42 | 0.42 | 1.23 |
| `new Function` construction + call, native fallback | 1.02 | 1.03 | 2.16 |

The threshold-2 frozen baseline controls are 2.33 / 0.46 / 0.68 / 0.42 / 1.02 µs.
Cached expression interpretation is **slower** than the cached native unit. This
checkpoint trades first-use latency/native retention for interpreter dispatch;
it does not claim a warm-call improvement. There is no promotion of an eval
entry yet. Profile this remaining cost before extending the policy to frequently
repeated dynamic units; the requested background promotion and dynamic function
descriptors remain the next architectural work.

The embedding probe uses `Instant` around the complete first guest turn and
records actual `Host::compile_native` callbacks separately. Its root caller stays
eager in both policies; the compiler runtime is already initialized.

| First eval unit | Native path, ms | Interpreted path, ms | Native callbacks before → after |
| --- | ---: | ---: | ---: |
| Short expression | 2.701 | 0.085 | 1 → 0 |
| JSON-like object | 3.242 | 0.129 | 1 → 0 |

The prior native inputs are 1,174 and 2,451 Wasm bytes. Literal `1` keeps zero
native callbacks; direct eval and Function construction retain one native
callback, as before. Small-case linear memory after the runs is **589,824 bytes
under both policies**: eliminating native modules does not reduce this page-rounded
guest allocation. No process-RSS or allocator-traffic improvement is inferred.

**Botguard is not fixed.** Capture the outer eval's generated text with a
temporary replacement of global eval and deterministic `Math.random = () => 0`.
The captured body is 62,727 bytes including the capture's trailing newline,
SHA-256 `a5be03c9e3db0e854f572ff97e6dfc98c1044500b4772a1daba57e40f574971a`.
Run it through an indirect alias with `window`/`self` pointing at globalThis.
It loads successfully on both engines. This is a stable local body reproduction,
not a live navigation or a Trusted Types policy test.

The frozen baseline threshold-2 CLI measures **594 ms** for the first eval; the
candidate measures **602 ms**, and QuickJS-NG **7 ms**. The unchanged native path
is still required. In the separate embedding configuration, native/off and
threshold 2 take **721.142 / 723.227 ms**, including **508.678 / 508.435 ms** in
one native callback for the same **327,792-byte** Wasm size. Namespace/configuration
and the deterministic newline prefix differ from Bowser's reported 329,650-byte
input. Single-CPU/debug-profile timings must not replace Bowser's 214 ms live
callback measurement. Warm native replay is about 0.2 ms in the precise probe;
the CLI's one-call `Date.now` samples round to zero and are not a zero-cost claim.

**Fixed and retained memory.** The test-build DynamicState is **720 bytes**, up
from 712; WatModule / LazyScriptUnit / Program stay 832 / 256 / 184. The shared
script runtime Wasm grows **199 bytes**, 1,486,581 → 1,486,780. In the same CLI
engine configuration, serialized runtime-native size grows 224 bytes while its
page-rounded ELF `.text` stays **8,544,256 bytes**. Serialized files, mapped code
and guest data overlap conceptually and are not independent RSS allocations.
The new record global, entry metadata and bounded expression-cache allocation
are additional fixed/on-demand costs. Source staging, UTF-8 decoding, hashing,
one host callback, interpreter dispatch and result allocation remain per call.
No cached hit formats an export name or creates a new arguments array.

## Validation and next work

The linked corpus passes **698/698** cases across both compiler configurations
at infinity and 2, with empty register windows after every script. Infinity has
**4,808,720 interpreter entries / zero compilations**; threshold 2 has **7,137 /
3,221**. The new three-script selection also passes threshold 0, six cases with
zero interpreter entries or compilations. Two host tests check actual data-only
selection at infinity/2/0 and bounded-cache overflow with an active reentrant
parent. The independent-unit/native-reuse test passes in both configurations.

The four requested Test262 directories pass **1,526/1,538** variants in shipping
off, shipping 2 and unoptimized 2, with identical passing sets. The 12 shared
failures reproduce with identical statuses and outcomes in the frozen baseline:
four foreign-realm derived-constructor variants, four direct-eval arrow context
variants (`new.target`, `super()`), and four sloppy tail-call/eval variants.
They are retained as failures, not counted as passes. The passing-set hash of
sorted compact JSON `[path, mode, engine]` triples is
`363c834cce710cf78d5bff86a40416d90477517338ba775990853cf1844c9752`.
Shipping selections are recorded with `test262-progress.py record`.

All three fixtures match QuickJS-NG at off/0/infinity/2 (12 comparisons). Ordinary
whole-module regressions pass six cases across both compiler configurations;
their dynamic sections are guarded because whole modules lack eval support.
Direct-eval syntax is kept inside Function source text so that runner can compile
the fixture. The linked corpus and host tests execute the dynamic sections.

All seven default-off minimal/Zoo Wasm artifacts are **byte-identical** to the
frozen baseline; the minimal module stays 969,127 bytes. The release perf gate
is skipped under the user's byte-identity waiver. The separate release Zoo
instruction gate passes after three warmups, three samples and setup subtraction,
with zero timed interpreter entries and compilations: RayTrace -0.1446%, Richards
**+4.4081%**, Navier-Stokes +0.0370%, DeltaBlue +2.4629%, Splay +1.0863%, Crypto
+0.0269%. Every row is within 5%. The full off/0/infinity/2 Test262 matrix remains
the later integration gate, as requested.

The [machine-readable receipt](benchmarks/tier0-eval-2026-11-05.json) retains
all eval/Zoo samples, exact binary hashes, code/data footprints, inherited error
outcomes, corpus counters and artifact hashes. The
[compressed passing set](benchmarks/tier0-eval-2026-11-05-passing.json.gz) makes
the identical Test262 sets independently inspectable. Scratch,
logs, fetched source, frozen baseline and measurement caches stay in
`target/tier0-eval/`. The regression fixture is
`tests/js/tier0-eval-expressions.js` with exact stdout. It checks expression
effects, fresh aggregate values, receivers, global lexicals, nested calls and
exceptions, strictness restoration, plus unchanged general fallbacks for
declarations, direct eval and Function construction.

Reproduction, after preparing the matching baseline binary and the captured body
described above (all paths relative to this worktree):

```sh
mkdir -p target/tier0-eval/scratch
export TMPDIR="$PWD/target/tier0-eval/scratch"
export FERROSCRIPT_CACHE_DIR="$PWD/target/tier0-eval/check-cache"
scripts/agent-cargo.sh build --bin ferroscript --example tier0_eval
scripts/build-quickjs-ng.sh
# The differential lane's existing tool is not yet on main.
git show c4952cd5:scripts/differential.py > target/tier0-eval/differential.py
python3 bench/tier0/eval.py --cli target/test262/ferroscript \
  --baseline target/tier0-eval/baseline-ferroscript \
  --probe target/test262/examples/tier0_eval --qjs target/tools/quickjs-ng/qjs \
  --differential target/tier0-eval/differential.py \
  --botguard-body target/tier0-eval/botguard-body.js \
  --work target/tier0-eval/perf --cpu 10 --repetitions 3 --iterations 100000
FERROSCRIPT_TIER_THRESHOLD=inf scripts/agent-cargo.sh test --lib -- tier0_js_corpus --ignored --nocapture
FERROSCRIPT_TIER_THRESHOLD=2 scripts/agent-cargo.sh test --lib -- tier0_js_corpus --ignored --nocapture
scripts/agent-cargo.sh test --lib -- dynamic::tests::eval_expression --nocapture
FERROSCRIPT_TIER_THRESHOLD=2 FERROSCRIPT_AGENT_TEST_OPTIMIZED=1 \
  scripts/agent-test262.sh --path language/eval-code --path built-ins/eval \
  --path built-ins/Function --path language/expressions/call
# Repeat that selection without FERROSCRIPT_TIER_THRESHOLD for off comparison.
# Build the release Zoo example under the shared slot and resource limits:
CARGO_BUILD_JOBS=4 flock /data/ferro-agents/slots/build.0 \
  systemd-run --user --scope --quiet -p MemoryMax=4G -p MemorySwapMax=0 \
  taskset -c 0,1,4-17,20-31 scripts/agent-cargo.sh rustc --release --example tier0_steady
TIER0_STEADY_WARMUPS=3 FERROSCRIPT_COMPILER_THREADS=1 RAYON_NUM_THREADS=1 \
  python3 bench/tier0/steady.py --probe target/release/examples/tier0_steady \
  --cpu 10 --repetitions 3 --output target/tier0-eval/zoo/results.json
```

The compiler-thread rendezvous, fixed compiler-runtime initialization on a miss,
and source staging/decoding/hashing remain in preparation. The cold tables above
explicitly use an initialized compiler runtime; they do not establish a cold
Bowser frontend cost. The full botguard path still uses Boa, lowering/passes and
native compilation. No parsing outside dynamic code was changed.

Next: emit eval declaration instantiation and completion records, load function
descriptors into the existing shared lazy namespace, preserve source/toString,
and promote functions through the existing background queue. Coordinate with
the no-native loader before generalizing placement. Then support caller Scope,
arguments/this/new.target, var hoisting and inherited strictness for direct eval,
and parameter parsing/source metadata for Function and its other constructors.
Integrate dynamic Program/source pins with unit-release bookkeeping; permanently
adding every generated source to `lazy_scripts` would be unbounded. Any eventual
data recycling must also account for escaped strings and source descriptors,
as well as active frames and background requests.
All require the requested targeted Test262 directories, interpreted/compiled
caller fixtures, default-off byte identity and Zoo instruction checks.

## Second session: eval function namespaces (2026-11-05, partial checkpoint)

This session fast-forwards `ef60380c` to integration `f3935df4` before measuring.
`test262/trunk` remains its ancestor at `520005ee`. The no-native branch is
rechecked at `f9028554`: its shared precompiled entry template/data-only unit
loader is still a next-checkpoint design, not an available API. This checkpoint
therefore reuses `compile_dynamic_tracked`, classic-script lazy selection,
bytecode placement, shared closure factories and the existing background queue.
It adds no second entry-template implementation. Eval's root/declaration and
completion code still uses the native dynamic shell; eliminating that shell is
unfinished. Direct eval and Function constructors retain their general path.

Positive-tier indirect eval in the shipping indexed-function configuration now
selects interpreted functions, including declarations, factories and escaped
closures. The backend's blanket `eval code` lazy guard previously rejected all
284 botguard candidates. Eval selection now treats free names as environment
lookups, including eval-local lexical bindings, rather than classifying the
script's top-level lexical names as global. Descriptors get IDs in the same
monotonic realm namespace as independently linked scripts. Source ranges and
Function.prototype.toString keep the exact supplied eval source. A realm policy
global propagates the actual embedder threshold, including explicit API policies
that do not come from environment variables. Hot bodies take the existing
synchronous CLI path or the existing bounded background request/install queue.
There is no OSR or special dynamic-code worker queue.

The new fixture also exposes an inherited native bug: sloppy eval's hoisted
functions capture its variable environment before its lexical environment
exists. The frozen integration baseline throws on an eval function that reads an
eval-local `let`. Hoisting now creates those functions after lexical cells are
predeclared while writing their bindings to the saved variable environment.
Variables still hoist before execution, global declarations stay configurable,
strict eval keeps its private environment, and completion records retain the
existing compiler's semantics. The same correction applies to native direct eval;
this does not add interpreted direct eval support.

Dynamic namespaces are attached to the existing unit-release groups, not pinned
permanently as classic page scripts. Root and promoted modules are reclaimed as
one group. GC census checks both code indices and reflected source identities:
interpreted closures share runtime code, so a code-only census would wrongly
free their source and Program. Active modules and outstanding worker Program
pins block release. If Wasmtime keeps one module for an opaque reference, source
and namespace ownership moves to that survivor. Removing a namespace never
reuses its old IDs. Source holds release on unit collection and Store teardown.
A grouped survivor index and one namespace-retirement pass avoid repeated
linear searches/removals during collection. They are temporary GC-pass buffers;
no per-call scan or allocation is added.

The existing native-cache link record does not carry the code-index extent a
promoted eval module needs for reclamation. Eval promotions therefore bypass
that disk cache for this checkpoint; ordinary lazy/independent-script native
cache behavior is unchanged. Promoted eval modules are tracked by their actual
Wasm element count or their relocatable worker unit. Supporting native-only
cache restoration here needs an authenticated code extent in that record.
Unoptimized/non-indexed-function configurations retain the general native eval
path and its pre-existing release limitations; they do not accumulate new lazy
eval namespaces.

Cached expression audit: the original path resolves two runtime exports for
every cache hit, while a cached native unit returns a stored Func handle. The
expression cache now resolves/stores its record Global and entry Func once.
Its existing 128-entry / 1-MiB payload bounds and reentrant-record rules remain.
The handles live in the on-demand cache box and die with the Store. Source
staging, UTF-8 decoding, hashing, the host crossing and interpreter dispatch
remain on each call. Repeated expression entries still have no native promotion.
Whether the handle change reaches the requested cached-native cost is measured
below; removing lookups alone is not a claim that it does.

The root shell, four unsupported botguard functions, eager frontend work,
per-Store canonical names, linear arena/data high-water capacity and monotonic
namespace/directory capacity remain costs. Freeing Program/source/native unit
pins does not recycle escaped static strings or shrink Wasm memory. The new
release checks bound dead host ownership, not total realm resident memory.

The immutable Program/source estimate is now charged to release-trigger weight,
using the existing retained-capacity accounting. The linker reuses the Program's
already computed reflected identity instead of hashing the source again. The initial corpus
runs precede these compiler/bookkeeping audit follow-ups; the focused release,
eval and background tests cover the final path, followed by corpus repeats.
Test262 uses `64afaaef`; the guarded ordinary-tier-up audit in `118c24ad` changes
no emitted Wasm and is covered by the final corpus/background checks. Measured
binaries use `118c24ad`. The full off/0/infinity/2 Test262 matrix remains the
integrator's single pre-main gate under the updated working rules.

### Handoff to the no-native root loader

The reuse point is the existing `CompiledLazyUnit` result: place its data,
patch `lazy_sites` with the monotonic namespace base, call
`lazy_script::register_tier0_data`, and attach Program/source ownership to the
root's `Releasable` group. A shared entry-template instance can replace the
native root instance in that group. It must keep a non-tail-called instance
frame while executing its root, or supply an equivalent active-unit root:
source-less interpreted root execution cannot rely on Function census to keep
its metadata alive during a reentrant eval/release pass. Escaped function
sources and pending background requests already have their separate checks.

Keep EvalDeclarationInstantiation distinct from ScriptEvaluation: sloppy eval
vars/functions target the global variable environment with configurable
properties; its lexical declarations live in a fresh private environment on
every replay. Strict eval owns both environments. Ordinary function wrapping
would change var hoisting, arguments lookup and completion records. The native
shell currently enforces these rules. The no-native loader and a data-only eval
root emitter should replace that shell together, preserving this unit ownership
and the existing descriptor/worker mechanism rather than creating another one.

### Second-session measurements and limits

The final frozen production binaries use `118c24ad`; the first table is freshly
remeasured after fast-forwarding to `f3935df4`. CPU 10, one compiler/Rayon thread,
three serial fresh processes per case/policy, test262 profile, initialized
compiler runtime and fixed engines. As before, an unreachable direct eval keeps
the shared caller/loop eager. QuickJS-NG is the same native vendored 0.16.2
reference. The host remains shared: paired native controls and repetitions are
retained, and wall differences are not attributed to one optimization without
instruction evidence. These are body replays, not live Bowser navigation.

| Cached call, µs/call | Initial post-FF tier 2 | Paired frozen post-FF tier 2 | Final tier 2 | Final native/off control | QuickJS-NG, final |
| --- | ---: | ---: | ---: | ---: | ---: |
| Indirect literal `1` | 2.39 | 3.54 | 3.64 | 3.49 | 1.24 |
| Indirect short expression | 0.81 | 0.91 | **0.63** | **0.53** | 1.66 |
| Indirect JSON-like object | 1.19 | 1.58 | **0.81** | 0.67 | 4.79 |
| Direct short expression, native | 0.79 | 0.46 | 0.59 | 0.72 | 2.07 |
| Function construction + call, native | 1.70 | 1.45 | 1.66 | 1.69 | 3.53 |

Each cell is the median of per-process three-batch medians, 100,000 calls/batch,
using Date.now. The paired baseline's short native/off control is 0.76 µs, while
the final control is 0.53; that variation prevents attributing all wall-time
movement to the handle cache. Unchanged fallback rows are reported without an
improvement claim. The first session's 0.46-µs native target is **not met**; the
final interpreted expression is also slower than its contemporaneous native
control. No expression promotion has been added.

A separate CPU-2 user-only cycle sample runs 10 million identical cached calls,
with the shared runtime cache seeded. Wasmtime `_get_export` falls from
**8.12% to 1.86%** of self samples (native control 1.98%). UTF-16 decoding, SHA-256,
Scope access, `fs_tier0_run` and dispatch remain visible. Initial sampling with
kernel callchains is denied by perf permissions; `--user-callchains` succeeds
without changing host settings. These are sampled CPU shares, not wall savings.

Setup-subtracted instructions use one million cached calls, three processes per
run/setup, CPU 2. Both setup and run first execute one eval to warm that source.
The matched native controls stay **7,643.933 → 7,643.964 instructions/call**;
interpreted calls fall **10,520.594 → 7,888.535 (-25.02%)**. The remaining
**244.571 instructions/call, or 3.20% over native**, are measured. This establishes
a real saving despite wall noise; it does not satisfy native-cost parity or
identify a complete optimization of the residual path. The native controls
include the identical eager caller/validation loop.

| Botguard first eval, ms (median of three) | Frozen post-FF | Final synchronous | Final background policy | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: |
| Threshold 10,000 | 1,169.822 | 194.982 | **143.484** | **11** |
| Threshold 2 | 1,179.922 | 289.934 | **175.519** | **11** |

QuickJS first samples are 11/8/11 ms. The previous session's 594-ms/7-ms CLI
comparison remains historical; these loaded-host results use a fresh paired
frozen integration binary and precise embedding clocks. The captured body still
has SHA-256 `a5be03c9e3db0e854f572ff97e6dfc98c1044500b4772a1daba57e40f574971a`.
At 10,000 neither policy queues work, so the synchronous/background wall
difference is noise, not a background-compilation saving. Both compile one
**66,062-byte** root module, versus **327,792 bytes** before. At 2 the synchronous
turn makes five callbacks / 113,981 Wasm bytes; background makes one / 66,058
bytes, then coalesces five functions into one worker request. Its median worker
cost is 75.578 ms and installation 0.286 ms outside the first-turn clock. Queue
work is drained/installed between the timed turns, never during a guest turn.
The still-native root callback alone has background-policy medians
84.332 / 121.716 ms at 10,000 / 2. **Botguard is faster, but not close to QuickJS.**

The diagnostic eval census is **288 source functions, 284 interpreted, four
native**, with **22 defined Wasm functions / 29,982 code bytes** in the dynamic
root module at 10,000. It elides 129 Boa leaf bodies / 34,553 source bytes;
summary capacity is 108,342 temporary bytes. Three emitter-supported functions
remain native by selection context: spans 246..62713, 30044..38358 and
33325..33479. They enclose the direct-eval thunk at 33430..33457, the fourth
fallback (`special binding`). Thus the recursive eager-binding guard propagates
one direct eval through its ancestors. Relaxing it requires preserving every
ancestor binding reachable from that native child's dynamic eval, including
bindings current capture analysis would otherwise clear; removing the guard
alone is incorrect. This is a concrete next-session scope task alongside the
shared root loader, not a new claim of full eval coverage.

**Memory/code audit.** Dynamic State remains 720 host bytes. A releasable record
is 120 (previously 88), a linked namespace 80 (48), and the on-demand expression
cache box 96 (56); Program stays 184. The added policy global contributes one
16-byte VMGlobalDefinition slot plus unmeasured manifest/import metadata. The
matching probe-engine fixed runtime grows **1,492,139 → 1,492,208 Wasm bytes**;
serialized native grows **9,656,512 → 9,656,552**. Native function count (4,002),
body bytes (4,868,133) and page-rounded native text (6,131,712) are unchanged.
These probe-engine sizes are not the earlier CLI engine's differently inlined
runtime footprint.

After all four replay turns, native-before linear memory is **1,114,112 bytes**;
final threshold-10,000 policies use **1,245,184**, and threshold-2 background with
between-turn installs uses **1,376,256**. Avoiding native bodies therefore does
not imply lower guest capacity. Bytecode, immutable source data, canonical names,
site cells, table/directory high-water capacity and code images overlap in
ownership and must not be summed as independent RSS. No process-RSS improvement
is established. Source/descriptor estimates contribute to release-trigger
weight; dead Program/source pins are tested separately from retained arena data.
Release passes add a second Function-field census for source identities when
eval namespaces exist, plus temporary grouping/retirement maps. These costs are
amortized by the existing byte-weight trigger, not paid per cached call. Ordinary
promotions skip eval-only code-extent scans and use a binary namespace lookup.

### Second-session validation and checkpoint boundary

The final corpus repeats pass **708/708 at infinity and 708/708 at 2**, both
compiler configurations, exact stdout and empty register windows. Infinity has
**4,809,437 interpreter entries / zero compilations**; 2 has **7,388 / 3,362**.
The six eval host tests, all three threaded/background tests and 12 ordinary
whole-module eval fixture cases pass. The new fixtures match QuickJS-NG. Forced
release checks reclaim more than 80 units, retain fewer than 12 namespaces and
preserve escaped captures/source across promotion. Store teardown releases the
Program and transient reflected source. A focused test-only follow-up links a
new classic-script namespace after eval reclamation and calls a surviving eval
closure, checking monotonic IDs and the shared directory.

Shipping off/2 and unoptimized 2 each preserve **1,526/1,538 Test262 variants**,
with **zero passing-set losses, zero gains and zero outcome differences**. The
12 inherited failures and passing-set SHA-256 remain exactly the first-session
values. Shipping reports are recorded through `test262-progress.py record` at
`64afaaef`; subsequent `118c24ad` changes only guarded host audit work, with final
corpus/background coverage. No runner, adapter, gate or aggregate ledger changes.
The full final threshold matrix remains deferred as requested.

All seven default-off minimal/Zoo portable outputs are **byte-identical**, so
no ordinary release perf gate is run under the waiver. The separate release Zoo
instruction gate passes, three warmups/three samples and setup subtraction:
RayTrace -0.2686%, Richards **+4.4086%**, Navier-Stokes +0.0371%, DeltaBlue +2.2625%,
Splay +1.0853%, Crypto +0.0357%. Every timed sample has zero interpreter entries
and zero compilations.

Stop at this partial checkpoint. Next, coordinate the data-only eval root with
the no-native loader and fix direct-eval ancestor storage/retention so botguard's
three supported ancestors can interpret. Native callback time remains large;
removing only Wasmtime would still leave frontend/placement/execution work, so
measure that residual before promising QuickJS parity. For repeated expressions,
the measured remaining cost is small by instructions but still exceeds native;
use the existing worker queue to prepare/install a cached native eval entry if
further dispatch work cannot meet parity. Then implement interpreted direct eval
(caller Scope, arguments/this/new.target, hoisting and inherited strictness),
followed by Function constructor parameter parsing and source metadata. None of
those unfinished steps is counted as implemented here.

The [second-session receipt](benchmarks/tier0-eval-session2-2026-11-05.json) holds
all samples, source/binary hashes, exact failure outcomes, census, footprint,
profiles and instruction counts. The [passing set](benchmarks/tier0-eval-session2-2026-11-05-passing.json.gz)
is independently comparable. Scratch/frozen binaries remain under
`target/tier0-eval/session2-*`; body/source captures remain untracked. Reproduce
with `bench/tier0/eval.py` (now optionally `--case`), the probe's optional final
`background` argument, and the scripts/commands retained in that worktree. The
sampling command needs `perf record --user-callchains -e cycles:u --call-graph fp`;
profiling and instruction-count runs use CPU 2, latency tables CPU 10.

The final test-only follow-up is `2972473e`: the namespace-linking check passes at
infinity and 2, the changed release fixture passes both compiler configurations
at both thresholds (two cases each), and QuickJS-NG stdout still matches. The
pre-existing unreferenced-unit and on-stack-unit release tests also pass.
Production measurements remain those of `118c24ad`.

A final read-only coordination check finds no-native advanced to `8c2a5a72`
(`e0c38468` moves script/setup recipes before later native passes and adds cached
creation-site support; `8c2a5a72` keeps shared default constructors in the runtime
table). Its current source still has no shared precompiled entry-template/data-
only loader API, and its docs have not yet recorded that second checkpoint.
Those in-progress changes are not merged into this measured eval checkpoint.
The merge needs to preserve both lanes' `compile_dynamic_unit` changes: early
source/recipe placement, private namespace-ID sites, eval selection/Scope facts,
policy initialization, and the releasable namespace ownership described above.

## Third session: eval roots and dynamic callers (2026-11-05)

This continuation first fast-forwards `8f7f0d57` to integration `232f6e2f`,
including the raw-WAT separator correction. The integrated no-native lane still
has no data-only entry loader. Dynamic roots therefore reuse the existing
namespace/data-placement/name-filter path and the shared setup interpreter.

The compiler translates the already-lowered `$init` into a guarded setup
program. This keeps EvalDeclarationInstantiation, configurable sloppy vars and
functions, per-replay lexical environments, inherited strictness and completion
records in the existing backend. It does not wrap eval source in a function.
Recognized blocks/conditionals, calls, numeric values and declarations execute
as data; unfamiliar instructions and loop/EH envelopes retain the native general
fallback. Pooled root strings use immutable data records and materialize on
demand, without adding Store-lifetime string roots. A hybrid unit can interpret its root while
keeping unsupported child helpers native. A fully supported unit places its
existing descriptor/bytecode/setup data and uses a common precompiled runtime
entry, with no source-dependent Wasmtime compile or instance.

Data-only roots are virtual members of the existing releasable groups. A linked
cache entry carries its record address; two runtime handles are resolved once
per Store on demand. The entry consumes that address before running guest code.
Each active root reserves two slots in the existing bounded register stack:
previous active-root slot and current record, both immediate i31 values. Release
passes walk this linked stack and preserve active groups even before their first
closure exists. Normal and JS-exception returns restore context and clear the
slots. No per-call root object, separate queue, template instance or native module
is allocated. Wasmtime conservatively refuses to release sibling instances of
one module, so a per-root shared-template instance was rejected during the
forced-release experiment; that design is not shipped.

Ordinary simple-parameter functions can call direct eval through the existing
`fs_direct_eval` helper. Callee identity, argument order, caller lexical and
variable Scopes, this, new.target and strictness use the normal protocol.
Eval-visible bindings in every enclosing interpreted body stay in Scope storage,
and lexical/argument cells remain live when a string can capture them. Native
children/promotions may not skip a Scope into which eval can introduce names;
known own var entries also use the existing growable-environment fallback.
This is required for a closure created before `eval('var name')` to observe that
new binding after promotion. Arrows, methods/class contexts, non-simple-parameter
callers and spread direct calls retain their native caller fallback. Their eval
bodies may still use the guarded root path. `with` and private/super eval contexts
keep their established general-path constraints.

Direct eval and the Function/Generator/AsyncFunction/AsyncGenerator constructors
now select tiered dynamic functions using the existing parameter/body parsing
and syntax checks. Function constructors keep the anonymous display insertion,
arity and exact toString metadata. Parsed source used by promotion and displayed
source have different identities; both are transient unit-owned holds, and the
release census recognizes both. Functionless dynamic roots no longer create a
Program or register unused parsed source. Script units still create their
required empty Program. Duplicate and otherwise unsupported parameter/body forms
retain the existing native fallback.

Seven remaining botguard RegExp islands now use setup data too. The handler
creates a fresh RegExp via the existing runtime helpers and does not put a dead
eval's private literal record in a Store-lifetime GC table. It may rebuild that
private record on subsequent interpreted executions; this is a remaining runtime
cost. Native promoted bodies keep their ordinary literal cache. Independent-unit
relocations preserve pattern/flag addresses and hidden name-use evidence.

Development regressions cover roots/declarations/completions, strict and sloppy
caller environments, arguments aliasing, this/new.target, dynamic shadowing,
ancestor captures, constructor source before/after promotion and forced release.
An active-root fixture creates its first closure only after 120 reentrant evals,
so its source/namespace cannot survive merely through a pre-existing Function.
The cached-call driver now uses an unreachable `with` to keep its caller eager:
an unreachable direct eval no longer excludes that caller from tier zero.

Final measurements, gates and remaining costs are recorded below at checkpoint.

The first checkpoint Test262 comparison exposes one previously unselected
interpreter bug: `typeof (missing)` evaluated the parenthesized identifier as
an ordinary read and threw. The emitter now unwraps parentheses for the typeof
reference rule; the new direct-eval regression covers a strict eval's private
function declaration followed by `typeof ((name))`. The final selection also
includes the typeof directory. The rejected comparison is retained in scratch.
The allocation audit removes two temporary native-instance/index pair vectors
from each release pass and releases rejected compilation attempts' transient
source holds before retrying a larger dynamic arena reservation. These host
bookkeeping changes do not alter emitted Wasm. Policy identity advances to v43.

A final host-only release audit transfers the active-root record together with
namespace/source ownership when Wasmtime keeps an opaque native survivor. A
later replay through the shared root must still protect that group before its
first closure is created. The forced-release/namespace test passes after this
follow-up; emitted Wasm is unchanged.

The final retention fixture also exercises promotion of a body containing a
loop and a direct eval. Its first native replay originally read local `values`
and `i` as globals: the preparation summary had hidden the eval call, and the
native reparse converted an unavailable nested-name set into an empty set.
Dynamic bodies now keep their original Boa AST, and native reparsing preserves
`None` as the general environment fallback. Policy v44 invalidates the earlier
prepared artifacts. This is a correctness fix, not a relaxation of the gate.

Once a shared root has copied its direct-eval context, it clears the four raw
handoff globals. Completed data-root callers no longer stay rooted through that
handoff. After full GC, a caller allocating one versus 65,536 array entries has
identical live guest bytes: **320,608 / 320,608 at infinity** and
**320,744 / 320,744 at 2**. This measures live guest allocation after collection,
not RSS or committed heap capacity. Native general-root fallback retains its
existing handoff behavior. Escaped eval closures still keep their complete
caller Scope. The final corpus/selection and quiet measurements follow these
fixes; precursor timing files are retained separately under `pre-retention`.

## Third-session checkpoint results — 2026-11-05

Production source is `2e99a2a5` (policy v44), following integration `232f6e2f`
and the `test262/trunk` merge `34d53538`. No common data-only loader was available
on the integration branch when this work started; this checkpoint reuses the
namespace and arena path. The [machine receipt](benchmarks/tier0-eval-session3-2026-11-05.json)
contains binary/source hashes, every timing sample, census, layout, output hashes
and gate results. The [passing variant set](benchmarks/tier0-eval-session3-2026-11-05-passing.json.gz)
is retained independently of scratch logs.

Cold botguard results below are medians of five fresh processes per binary and
threshold, alternating the frozen second-session binary with this checkpoint.
Measurements run serially on reserved CPU 2 with one compiler/Rayon thread.
The first guest eval turn excludes outer-script/runtime setup and subsequent
background worker drains. QuickJS-NG is the same native 0.16.2 reference.
The derived body is 62,727 bytes, SHA-256
`a5be03c9e3db0e854f572ff97e6dfc98c1044500b4772a1daba57e40f574971a`.

| First eval, ms | Before | After | QuickJS-NG |
|---|---:|---:|---:|
| Threshold 10,000 | 131.62 | **34.78** | 11 |
| Threshold 2 | 131.04 | **33.18** | 8 |

Both candidate configurations record **zero native callbacks and zero native
Wasm bytes in the first turn**, in every sample. The preceding binary makes
one native callback, producing 66,062/66,058 bytes at 10,000/2. The historical
second-session figures were 143 ms versus QuickJS-NG's 11 ms, following the
earlier 1,170 ms native-function baseline; the table uses a fresh matched baseline
instead of combining those sessions. First-turn reduction here is 73.6%/74.7%.
It remains slower than QuickJS-NG.

An earlier CPU-10 run had a 335 ms candidate outlier; its repeat became heavily
contended, with the unchanged baseline rising to 253–393 ms. All six CPU-10
samples remain in the receipt. The primary CPU-2 run retains every sample too:
candidate ranges are 31.05–47.60 ms and 32.59–41.96 ms. No outlier was removed
from either set.

At threshold 10,000 no functions promote over four turns. At threshold 2 the
candidate drains five functions after the first turn and thirteen after the
second, then zero. Worker compilation/install time is outside first-turn
latency and remains in the receipt. Page-rounded guest linear memory after four
turns is unchanged from the paired baseline: 1,245,184 bytes at 10,000 and
1,376,256 at 2. This is not a process-memory measurement.

Cached costs use three fresh processes, three 100,000-call batches per process,
and the median of per-process medians, serially on CPU 2. Identical eager callers
are maintained by an unreachable `with`. Units below are microseconds per call;
off columns are native controls. The direct expression still selects the native
root fallback, so that row does not demonstrate a data-root speedup.

| Cached workload | Before off | Before 2 | After off | After 2 | QuickJS-NG |
|---|---:|---:|---:|---:|---:|
| Literal `1` | 2.42 | 2.46 | 2.41 | 2.45 | 0.77 |
| Short indirect expression | 0.46 | 0.53 | 0.48 | 0.54 | 1.02 |
| JSON object | 0.66 | 0.78 | 0.69 | 0.77 | 3.01 |
| Short direct expression | 0.41 | 0.41 | 0.43 | 0.46 | 1.27 |
| Function construction + call | 1.09 | 1.07 | 1.08 | 1.24 | 2.25 |

There is no cached-cost improvement to claim. Function construction at threshold
2 costs about 16% more than before; direct expression costs about 12% more.
These small-call paths need context/setup profiling before additional fast paths.
Short indirect expressions remain about 13% above this checkpoint's native
control. Historical 0.63/1.66 microsecond numbers used a different session's
conditions; the matched rows above supersede them for this change.

The botguard census is **288 functions, 288 interpreted, zero eager**; Oxc
records 609 scopes, 1,368 symbols and 7,171 references. Boa leaf elision covers
129 bodies / 34,553 source bytes, retaining 108,342 bytes of summary capacity.
The unused transport shell is 3,810 Wasm bytes with three defined functions and
123 code bytes; it is emitted for existing metadata extraction but never passed
to native compilation or instantiation. Placement stores 223,164 data bytes.
An independently instrumented run reports 51.0 ms dynamic preparation / 50.8 ms
CPU: Oxc parse/scopes/emission 1.7/1.2/3.6 ms, Boa parsing 10.5 ms, lowering
4.1 ms and binding 1.9 ms. Nested timings overlap and instrumentation changes
latency; these are not additive explanations of the uninstrumented 35 ms median.
Residual creator/placement/preparation work still needs a profile. Eager Boa
alone is comparable to the reference's complete first turn.

Fixed tiered runtime Wasm grows 1,492,208 → 1,494,973 bytes (+2,765). Matched
native census grows 4,002 → 4,005 functions, native bodies 4,868,133 → 4,879,279
bytes (+11,146), text 6,131,712 → 6,144,000 (+12,288), serialized image
9,656,552 → 9,673,864 (+17,312). These representations overlap and must not be
summed as resident memory. Host State is 720 → 728 bytes, Releasable 120 → 128;
namespace 80, expression cache 96 and Program 184 are unchanged. Seven additional
16-byte VMGlobals add 112 bytes in this build, plus unmeasured import/export
metadata. Root-entry host handles allocate together on first use. Each active
root uses two slots in the existing bounded 65,536-reference register table,
without a per-call root object. Table/arena/name/directory high-water capacity,
and native promoted-code Store/group lifetimes, remain costs. Escaped closures
intentionally retain their caller Scope. No resident-memory reduction is claimed.

Final checks on production source `2e99a2a5`:

- JS corpus, both compiler configurations: **718/718 at infinity**, with
  `FERROSCRIPT_CHECK_ENCODE=1`, 4,810,064 entries / zero compiles; **718/718 at 2**,
  7,527 entries / 3,479 compiles. Raw instruction additions use `flat_body`.
- Targeted Test262 directories: eval-code, eval, Function, GeneratorFunction,
  AsyncFunction, AsyncGeneratorFunction, call expressions and typeof. Shipping
  off/2 and unoptimized 2 all have **1,686 pass / 1,698 variants**; twelve failures
  are inherited. **Zero lost, gained or changed outcomes**. Optimized threshold-2
  selection was rerun through the required agent wrapper.
- Four eval host tests, three background tests, ten independent-unit tests,
  caller retention at infinity/2, active/native release and repeated large-eval
  audits pass. Six dynamic JS fixtures match exact expected stdout on QuickJS-NG.
- Seven default-off outputs have identical hashes. Per the checkpoint rule,
  the ordinary release perf gate is skipped; the merge queue owns that gate.
- Zoo instructions, threshold 2 versus eager, three warmups/three samples and
  setup subtraction on CPU 2: raytrace −0.269%, Richards +4.409%, Navier–Stokes
  +0.037%, DeltaBlue +2.263%, Splay +1.086%, Crypto +0.047%. All remain within the
  fixed tier-zero 5% budget. Every hot window has zero interpreter entries and
  zero compiles. Wall scores remain noisy; this is the instruction gate.
- `scripts/agents.py check --path .` and `git diff --check` pass. The complete
  Test262 off/0/infinity/2 matrix remains assigned to final integration.

This checkpoint completes the botguard no-native-first-eval target and adds the
guarded direct-eval/constructor paths described above. It does not cover every
eval root or caller: loop/EH/unrecognized initializer instructions, contextual
callers, unsupported parameter forms and unoptimized dynamic units keep native
fallbacks. There is no root OSR/promotion. Remaining work is cached context/setup
cost, broader root/caller coverage, and measured preparation/placement costs;
profiling those is the next step before changing architecture.

## Fourth session: integration of native frontiers and early setup

This session merges `agent/tier0-phase1` at `2e676e61` in `f19f34c2`, then
`test262/trunk` at `df09efaf` in `46631ba5`. The ABI-union correction is
`e07c58be`; final production source `f71a0321` also preserves dynamic root/cache
lifetimes. No new eval syntax or caller support is added. The native-frontier
preparation and early setup/site-data changes now coexist with the third
session's releasable data roots and eval environment handling. Positive-tier
cache identity is `tier0-oxc-native-frontiers-setup-eval-roots-v46`, distinct from
both incoming v44 identities and the rejected intermediate v45. Off-mode
identity is unchanged.

The setup instruction map keeps integration's operations 0–21, including cached
string/site reads and writes (12–14), immediate numbers (15), equality/array
operations (16–18), pooled numbers (19), global lexical filtering (20), and
strict-mode writes (21). Eval's runtime-global store, fresh RegExp construction
and private root string operations move to 22, 23 and 24. A single operand-width
function drives emission and dispatch advancement. Calls begin at 32; type,
global and field operations follow the complete deduplicated ABI lists, ending
at 184. The compiler checks that the complete space fits one byte and that the
three eval handlers occupy their assigned slots. The independent ABI audit
checks the union against both parent sources, including `$global_object` and
`$global_this`.

Script completion continues using borrowed-frame local 3. Eval completion and
its lexical/variable Scopes, receiver and new.target map to the saved runtime
globals. Early setup removes eligible helper bodies before later native passes;
eval roots retain their existing late translation, private literals and common
precompiled entry, rather than first wrapping a script recipe. Bodies with
dynamic bindings retain their actual Boa syntax so native binding analysis still
sees direct eval through the new frontier preparation. Exact source descriptors,
namespace IDs, captures, strictness and native fallback behavior remain covered
by their existing tests. `tier0-merged-recipes.js` adds an exact-output mixed
script/eval regression with class fields, RegExp freshness, signed zero/fractional
numbers, direct caller Scopes/this/new.target, nested completion and promotion.

Cost model and audit: the merge adds no new per-call host crossing, Function or
Scope wrapper, queue, runtime layout field or process cache. The encoder's new
root-policy flag and fixup vectors are compiler-local; empty vectors allocate
nothing. Setup pooling remains once per unit; immutable ABI lookup uses exact
function lookup, preserving integration's avoidance of repeated whole-module
scans. Root strings and numbers materialize on replay without adding permanent
root-literal table entries. Helper caches, bytecode/site data, directory/table
capacity and compiled native bodies retain their existing Store/group lifetimes.
The RegExp recipe still rebuilds its private literal record on each occurrence.
Escaped closures intentionally retain their environments. These remaining costs
are not claimed as eliminated, and portable/native/image sizes do not sum to RSS.

The initial audit found `$global_object` had been silently replaced by
`$global_this` during Git's automatic merge. Focused tests passed through the
general fallback, but that was not the complete ABI union. The correction above
restores it; the interrupted precursor corpus/Test262 work is excluded from the
final receipt. All checkpoint results below use the corrected production source.

The expanded release regression also exposes a semantic lifetime collision:
setup's shared cache table keeps NewSite objects, whose constructor/metadata
references pin eval namespaces, whereas the existing release pass clears
NewSite caches in native unit globals. The rejected combined path retains
**131 namespaces** where the host assertion permits fewer than 12. Releasable
eval/Function helpers now reject cached-site conversion and keep their native
unit globals, preserving the existing release mechanism. Ordinary script units
retain cached-site recipes; eval's immutable number pooling remains supported.
The same mixed helper regression now passes at infinity and 2, including forced
release, escaped closures and later linked namespaces. No table ownership or
broader loader architecture is introduced.

Early script-root selection now receives the actual unit kind. Function,
GeneratorFunction, AsyncFunction and AsyncGeneratorFunction construction units
are not marked eval_code, but must still use the releasable late root entry.
Inferring that policy from eval_code made their roots native; the existing
shared-data-entry host assertion rejected that precursor. The explicit policy
restores constructor data roots. The final cache identity is v46 so earlier v45
artifacts with these policies cannot be reused. These are merge corrections,
not new eval features. Final gates are rerun after both corrections.

### Final merged correctness gates

Production source `f71a0321` passes the complete linked JS corpus in both
compiler configurations: **724/724 at infinity**, with
`FERROSCRIPT_CHECK_ENCODE=1`, **4,810,684 entries / zero compilations**;
**724/724 at 2**, **7,696 entries / 3,523 compilations**. Every case leaves an
empty interpreter register window. The expanded eval-release fixture and new
mixed-recipe fixture also match QuickJS-NG's exact stdout.

The four eval host tests, three background tests, thirteen embedding tests
(including all ten non-ignored independent/script-unit tests), active/native
release tests and five preparation proofs pass. The caller-retention test passes
at infinity and 2; small versus 65,536-entry discarded callers still retain
exactly **320,608 / 320,608** and **320,744 / 320,744 live guest bytes** after GC.
DynamicState, Releasable, namespace, expression cache and Program remain
**728 / 128 / 80 / 96 / 184 bytes**. These are host layouts and collected live
guest allocations, not process RSS or committed-capacity measurements.

All seven default-off minimal/Zoo Wasm artifacts remain byte-identical to the
archived control. The ordinary release perf gate is skipped under the user's
byte-identity waiver. The separate requested Zoo instruction gate and paired
latency/cached-call measurements follow below. The full Test262 off/0/infinity/2
matrix remains the final integration gate; this checkpoint selects threshold 2
against off for its eval and class directories.

Shipping off/2 and unoptimized off/2 each run **9,438 files / 18,343 variants**:
**18,303 pass, 36 runtime failures, four unsupported**. All four passing sets
have SHA-256 `9a7914140efd31568ea93f1e66a2602608fa1927697642d1dd0aab0f8893f56c`.
There are **zero lost passes, zero gains and zero changed execution outcomes**
against off in the same compiler configuration. The selected directories are
eval-code, eval, Function, GeneratorFunction, AsyncFunction,
AsyncGeneratorFunction, call, typeof, class statements and class expressions.
Only the shipping reports are recorded with `test262-progress.py record`.
Fourteen individual executions in each report have structured execution JSON
without a top-level outcome field; unoptimized 2 has another 128 such cases.
The comparison recovers their existing protocol JSON from execute stdout rather
than treating absent report fields as semantic differences. No runner or adapter
is changed. The receipt retains counts, hashes and all inherited failures.

### Merged latency, cached calls and instruction gate

Five alternating fresh processes per binary/threshold on CPU 2 are followed by
a complete five-process repeat because the first threshold-10,000 pair has
303.7/288.9 ms outliers. The table uses **all ten samples**, with no outlier
removed. The repeat alone measures 30.70 → 25.53 ms at 10,000 and
30.69 → 25.41 ms at 2. One compiler/Rayon thread, initialized shared runtime
and fixed engines, the same 62,727-byte botguard body and QuickJS-NG binary as
session three. The first guest eval turn excludes outer-script/runtime setup and
later background worker drains. Shared-host times and Date.now's millisecond
reference resolution still limit latency claims.

| First eval, milliseconds | Session three, repeated control | Merged | QuickJS-NG |
|---|---:|---:|---:|
| Threshold 10,000 | 31.78 | **26.32** | 10 |
| Threshold 2 | 30.75 | **26.19** | 7 |

Every merged sample has **zero first-turn native callbacks and zero native Wasm
bytes**. Median first-turn reductions are 17.2% and 14.8% in these paired runs.
The merged botguard census remains **288/288 functions interpreted**, zero eager,
609 scopes, 1,368 symbols and 7,171 references. Native-frontier preparation
elides **170 bodies / 47,959 bytes** from Boa, with **214,832 bytes** of summary
capacity, versus session three's 129 / 34,553 / 108,342. The unused transport
shell remains 3,810 Wasm bytes, three bodies and 123 code bytes; it is not sent
to native compilation. These are frontend/transport measurements, not a complete
preparation profile or evidence of RSS savings.

Cached costs use three fresh processes per case/engine and three 100,000-call
batches per process, median of per-process medians, CPU 2 and identical eager
callers. Values are **microseconds per call**; off is the native control.

| Cached workload | Before off | Before 2 | Merged off | Merged 2 | QuickJS-NG |
|---|---:|---:|---:|---:|---:|
| Literal `1` | 2.26 | 2.32 | 2.27 | 2.26 | 0.71 |
| Short indirect expression | 0.43 | 0.49 | 0.43 | 0.50 | 0.97 |
| JSON object | 0.60 | 0.72 | 0.61 | 0.73 | 2.77 |
| Short direct expression | 0.40 | 0.40 | 0.41 | **0.56** | 1.21 |
| Function construction + call | 0.99 | 1.09 | 1.00 | 1.13 | 2.12 |

There is no general cached-cost improvement. The ABI union now permits the short
direct-expression root to use the shared data entry (zero cold native callbacks
in all three probes), whereas its previous root used native fallback. Its cached
cost increases **40%** over the matched before-2 control and 37% over merged off.
The other small differences are retained without attributing them to a particular
change. Context/setup profiling and cached-native parity remain next-session
work; no new optimization or eval feature is started here.

The release-settings Zoo instruction gate passes, three warmups/three samples,
setup subtraction and **zero timed interpreter entries or compilations**:
RayTrace −0.241%, Richards **+4.409%**, Navier–Stokes +0.037%, DeltaBlue +2.373%,
Splay +1.087%, Crypto +0.033%. All remain within the unchanged 5% budget.

### Fixed code and checkpoint boundary

Relative to the frozen session-three probe, the fixed tiered runtime grows
**1,494,973 → 1,498,210 Wasm bytes (+3,237)**. Matching quick-engine native census:
**4,005 → 4,011 functions**, **4,879,279 → 4,892,988 body bytes (+13,709)**,
**6,144,000 → 6,152,192 text bytes (+8,192)** and
**9,673,864 → 9,683,440 serialized bytes (+9,576)**. These include the incoming
no-native helpers and combined recipe vocabulary, not solely the lifetime guard.
They are overlapping representations and must not be added as independent RSS.
After four botguard turns, page-rounded linear memory remains **1,245,184 bytes
at 10,000** and **1,376,256 at 2**, unchanged from the paired control. No process
RSS or steady-memory reduction is claimed.

The [machine receipt](benchmarks/tier0-eval-session4-2026-11-05.json) contains all
ten botguard samples, the repeated-batch provenance, cached-call and Zoo samples,
fixed-code counts, rejected precursors, host/corpus checks and Test262 hashes.
The [passing set](benchmarks/tier0-eval-session4-2026-11-05-passing.json.gz) is
independently comparable. Scratch and frozen binaries stay in
`target/tier0-eval/session4/`; reproduce with its gate/measurement scripts and
`bench/tier0/{eval,steady}.py`. `agents.py check --path .` and `git diff --check`
pass. No protected runner, gate, agent script or aggregate ledger is modified;
nothing is pushed or changed in Bowser or another worktree. Stop at this merged
checkpoint. Broader eval coverage, the remaining native-fallback contexts,
root OSR/promotion and cached-call overhead remain outside this session.

## Fifth session: ordinary whole-module regression compatibility

The queue rejected `f5e523bc` because six new fixtures assumed the linked
runtime's dynamic compiler was available to ordinary `js_regressions` modules.
This follow-up changes only those six fixtures and this report. Eval availability
is detected through `globalThis.eval`; Function construction is probed in a small
try/catch before running constructor assertions. Assertion failures in the actual
test bodies remain uncaught. Direct-eval caller source is passed to guarded
indirect eval, preserving its global declarations and every original assertion
without requiring ordinary whole-module lowering to support direct eval syntax.
The mixed-recipes fixture still tests its class/RegExp/numeric setup unconditionally.
All six exact `.stdout` files remain unchanged.

Per-fixture linked corpus checks (each combines shipping and unoptimized cases)
confirm interpretation remains exercised after guarding:

| Fixture | Entries at infinity | Entries at 2 | Compilations at 2 |
| --- | ---: | ---: | ---: |
| direct-eval-retention | 3 | 1 | 1 |
| direct-eval | 122 | 11 | 9 |
| merged-recipes | 159 | 8 | 6 |
| eval-active-root | 5 | 3 | 1 |
| eval-roots | 44 | 11 | 4 |
| function-constructors | 65 | 12 | 5 |

All infinity cases compile zero functions. The existing dynamic-root host test
passes at infinity and 2, including its live dynamic namespace and data-root
assertions. The existing caller-retention test also passes: discarded 1-entry
and 65,536-entry arrays leave equal live guest bytes after GC, **320,712 / 320,712**
at infinity and **320,848 / 320,848** at 2. This is collected guest data, not RSS.
The guards run once per fixture; source construction adds one dynamic preparation
for each direct-eval fixture only when supported. No runtime hot path, cache,
queue, production allocation or retention policy changes. Default-off production
Wasm remains byte-identical by unchanged compiler/runtime source; the ordinary
release perf gate is skipped under the user's waiver. This repair adds no syntax
support and does not rerun the prior Test262/Zoo performance checkpoint.

Raw logs are under `target/tier0-eval/session5/`; builds and tests use the agent
wrapper and scratch stays within this worktree. No runner, gate, script or other
worktree changes are part of the repair.

The full ordinary suite passes **724/724** variants with
`FERROSCRIPT_JS_VARIANTS=default,unoptimized`. The complete linked corpus at
infinity passes **724/724**, with `FERROSCRIPT_CHECK_ENCODE=1`, **4,810,566
interpreter entries / zero compilations**. All per-case register windows are
empty. `scripts/agents.py check --path .` and `git diff --check` pass.
The full linked corpus at threshold 2 also passes **724/724**, with **7,687
interpreter entries / 3,506 compilations**, zero failures and empty per-case
register windows. This completes the requested merge-queue repair validation.
