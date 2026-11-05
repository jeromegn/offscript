# Dynamic tier-zero execution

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
