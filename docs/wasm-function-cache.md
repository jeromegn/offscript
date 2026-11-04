# A function-cache hit before Wasm translation

Branch `agent/wasm-function-cache`, based on `7ef9b3a1`. This lane changes only
the vendored Wasmtime compilation/cache pipeline, its probe and library tests.
It does not change the parser, lowering, JavaScript passes or Bowser.

## Implementation and cost

A warm CLIF cache previously still translated every Wasm body, allocated its
IR and computed its CLIF hash. The new first-level key can retrieve the compiled
stencil before translation. The existing host `CacheStore` owns both levels;
there is no engine-owned persistent native-code map. An index contains the
CLIF key, relocation names, source-base delta, relocation target dictionary and
`needs_gc_heap`. Native code, relocations, stack maps, call/exception tables,
traps, source locations and frame/unwind inputs stay in the original compiled
stencil. Wasmtime recreates its ordinary `CompiledFunction` and object sections
from that stencil. A miss or incomplete pair of records takes the existing
compiler path.

This is frequent work: the recorded `11a45ffb` input has 22,341 defined Wasm
functions after compile-calls' shared adapters, rather than the earlier
approximately 36,000. One small record per function adds about 2 MB. A hit
avoids CLIF construction, safepoint analysis and CLIF-key hashing, and still
validates the current body. Native records are not duplicated. Hit materialization
moves the decoded machine buffer and name vector instead of cloning them.
Signatures and immutable entity fingerprints are shared within one module
translation. Common small relocation dictionaries use a linear lookup rather
than allocating another hash table. Verification state is boxed only on demand.

Validator allocations now return to the existing compiler-context pool for
bodies at most 64 KiB with at most 4,096 locals including parameters. Larger
requests and validation errors release that scratch. Per-request relocation
vectors are released before a context returns to the pool. Existing codegen
context capacity and its engine lifetime remain; less allocation traffic is not
a claim that all engine-retained capacity decreases.

## Key and soundness boundary

For standalone core modules without inlining, a module-lifetime `OnceLock`
builds fingerprints of the metadata read by `FuncEnvironment`, GC lowering,
alias-region selection and validation-informed cast lowering. The key includes:

- the body and local declarations, with only relocatable **defined direct-call**
  indices normalized by first occurrence; opcode, alias pattern and encoded
  byte width remain exact;
- its signature and bounded non-collecting flag; each called function's signature,
  reference-kind/finality/supertype context, effect flag and imported-call offset;
- referenced globals' type, mutability, constant initializer, actual vmctx offset
  and export/alias visibility; referenced tables, memories and tags with their
  descriptors, imported/defined classification, defined/owned indices, offsets
  and type context. Equal physical offsets alone do not describe an import's
  indirection or the indices passed to builtins;
- explicit type operands and local reference types, with transitive type/layout
  fingerprints, nominal interned indices and supertypes; data/element segment
  mappings, lengths and relevant runtime offsets;
- all tunables, collector, target triple, ISA and Cranelift flags, debug-check
  configuration, assertion and GC-zeal modes. A build-time fingerprint hashes
  actual source files and manifests of all four vendored crates, Rust compiler
  version, Cargo features, cfgs and build flags. This covers object layout,
  frontend safepoints, non-collecting implementation and native ABI changes,
  including development edits made before provenance regeneration.

Signatures and global reference loads do not inspect the layouts of every
object reachable through a reference field. Their fingerprints include the
reference's kind, nominal identity, finality and supertype chain; actual GC
operators retain full layout fingerprints. The initial key incorrectly included
funcref placement in direct-call metadata. Removing that unused dependency
prevents unrelated trailing globals from invalidating every escaping function.

On a hit, the saved relocation dictionary maps bijectively to current callees.
The preserved alias pattern prevents one old `UserExternalNameRef` from becoming
two different targets. Equal ULEB widths keep all body-relative source positions
valid. The saved source-base delta handles the locals prefix: Cranelift's first
located instruction need not start at the body's first byte. Both traps and
address maps are reconstructed with the current body offset. A `ref.func` can
share a name with a call; such bodies currently bypass this level completely.

Every operator payload is explicitly classified. Unknown immediate forms fail
closed. Components use the existing pipeline, so component-wide known imports,
intrinsics and alias information cannot accidentally be omitted. Branch hints,
native/guest debugging, wmemcheck and CLIF emission also bypass the shortcut.
Type fingerprint construction is limited to 4,096 interned types and one million
transitive-reference/supertype visits; exceeding either leaves ordinary
translation available. Metadata and borrowed source have module-compilation
lifetime and are not retained by the engine's cache index.

The no-inlining key is deliberately conservative for explicit GC layout
operands. Equal CLIF can still arise from different Wasm encodings or changed
layout facts that optimization later removes. Those cases miss this level and
can hit the original CLIF cache. It is not sound to simply equate the bodies or
ignore their module context.

Full-tier inlining additionally depends on callee bodies, call-graph strata and
heuristics. Its initial shortcut uses the exact Wasm plus the prepared module, segment
maps and canonical type table, and requires every Wasm/intrinsic body to hit.
Preparation settings outside Tunables (such as the guaranteed dense memory-image
size) can change that context for identical Wasm. If any misses, cached bodies are retranslated before
the original call graph and inlining decisions are computed. Cold and partial
paths preserve the previous early-finish/drop policy, rather than retaining all
large IR simultaneously. An experiment persisting small final CLIF added about
50 MB for this bundle and was removed. Changed-release full-tier reuse before
translation remains future work; this implementation does not guess an incomplete
inlining dependency key.

## Build invalidation and provenance

The source fingerprint is computed once when Rust builds the Cranelift
integration, not on each Wasm compile. It walks the four vendored source trees
and hashes sorted relative paths and contents, manifests/build scripts, Rust
version, features, cfgs and profile/flags. The executable embeds only its 32-byte
result. An isolated build-script smoke test checks determinism, a frontend source
edit, restoration and changed flags. GC-zeal is also explicit in the runtime
engine key. Hosts must keep these four vendored crates together.

Every changed vendored crate has a reproducible aggregate patch and SHA-256
provenance. This lane also records the existing Cranelift frontend fork, whose
source was previously documented only in `FERROSCRIPT.md`, and restores its
unchanged upstream VCS packaging metadata. No frontend source changes are made.
All four patched trees are reconstructed from their pinned crates.io archives
and compared with the vendored files. The final whole-tree replay also found
and restored an unchanged upstream `wasmtime-environ/.gitignore` omitted before
this lane; this packaging repair changes no compiler source or build key.

## Validation

`WASMTIME_PRETRANSLATION_VERIFY=1` computes the ordinary translation, inlining
where applicable and compilation result even on an index hit. It compares the
entire `CompiledCode`, remapped external names and GC-heap requirement. This
caught and fixed the locals-prefix source-base issue during development.

Thirteen library regressions cover changed callee signatures, globals, table and
memory limits, tags, transitive GC layouts, type renumbering, collector, opt level
and epochs; constants, corruption and native-record eviction; fresh-instance
execution, source rebasing, traps, stack maps and caught exceptions; concurrent
module compilation; full-tier byte-identical serialized output after complete
hits and partial eviction; relocation changes, alias splitting and instruction
width changes; the `ref.func` fallback; imported/defined transitions and tag index changes; and sparse/dense prepared
memory contexts for identical Wasm.
They share the existing library test
binary, rather than adding an integration target.

## Measurements

Measurements and gate results are populated below from the final release runs.
The sources are the six real YouTube releases documented in
`docs/compile-reuse.md`. Each pair starts with a fresh record for OLD and compiles
NEW following that layout. No synthetic JavaScript edits are used. Identical
means recompiling the recorded `11a45ffb` unit.

The probe uses an in-memory `CacheStore`, drops each `Module` between compiles,
and retains the cache for the two inputs. Quick means Bowser's page tier:
`OptLevel::None`, backtracking, no inlining, no fuel, epochs. Full means the
CLI's optimized tier with inlining. The matrix is serial and pinned to CPUs
16,17; concurrency is exercised separately by verification and tests. Only the
selected `Module::new`/quick compile is instruction-counted, using perf's FIFO
control: process startup, reading Wasm and populating the cache are excluded.
Instructions are user-mode instructions on all process threads. CPU is process
CPU. Wall time is not a primary result on this shared host.

Phase runs use the candidate with the pre-cache enabled or disabled, so the
same instrumentation can distinguish translation, key hashing, store calls,
decoding, materialization, inlining and object linking. Clocks use worker thread
CPU on this 64-bit Linux host. Main instruction runs leave those clocks off.
Serialized cache MB includes keys and values; it is not RSS or SQLite file size.
Bowser's SQLite transactions, checksums, pager and quota overhead are not
represented by the memory-store timing. Both levels share its existing quota;
extra miss lookups and LRU transactions remain a host cost.

Instructions and CPU below are for NEW after compiling OLD. Before is a
release of `7ef9b3a1`; after is the final cache implementation (core
`e5ef36c7`, probe `a0a100b2`, source-identical to the originally measured
`9b872a25` tree). CPU values are noisy, non-paired samples on the shared host;
instruction counts are the primary comparison. Repeated identical samples
agreed within about 0.2% in instructions despite much larger CPU-time movement.

`Pre skips` counts successful bypasses of translation. CLIF's after percentage
is conditional on reaching the fallback, so identical recompiles still show
100% hits for the roughly 95 trampolines/startup helpers that reach it. Do not
interpret the reduced conditional rate as lost native reuse. All percentages
are by function/lookup count, not body bytes or saved CPU.


### Quick tier
| Pair | Instructions G before → after | Δ | CPU s before → after | Pre skips | CLIF hit% before → fallback | Store MB before → after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| identical | 33.533 → 6.216 | -81.5% | 4.103 → 0.878 | 100.0% | 100.0 → 100.0 | 79.6 → 81.6 |
| 57bae81f-0229cd64 | 107.551 → 108.134 | +0.5% | 14.515 → 14.279 | 11.7% | 27.5 → 18.0 | 155.4 → 159.4 |
| 0229cd64-cbcfbf2f | 103.820 → 103.252 | -0.5% | 13.625 → 11.082 | 24.6% | 40.2 → 20.7 | 151.8 → 155.4 |
| cbcfbf2f-11a45ffb | 101.802 → 102.375 | +0.6% | 13.132 → 12.771 | 10.9% | 42.9 → 35.9 | 149.8 → 153.8 |
| 11a45ffb-ef321720 | 99.703 → 100.263 | +0.6% | 13.033 → 13.987 | 11.6% | 50.3 → 43.8 | 148.6 → 152.6 |
| ef321720-4a1e575f | 94.888 → 89.082 | -6.1% | 11.601 → 8.565 | 62.2% | 62.3 → 1.1 | 143.7 → 146.6 |

### Full tier
| Pair | Instructions G before → after | Δ | CPU s before → after | Pre skips | CLIF hit% before → fallback | Store MB before → after |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| identical | 46.123 → 5.106 | -88.9% | 6.381 → 0.835 | 100.0% | 100.0 → 100.0 | 73.9 → 75.9 |
| 57bae81f-0229cd64 | 142.594 → 142.793 | +0.1% | 20.885 → 17.355 | 0.0% | 24.4 → 24.4 | 144.1 → 148.1 |
| 0229cd64-cbcfbf2f | 136.874 → 137.066 | +0.1% | 19.730 → 17.819 | 0.0% | 37.6 → 37.6 | 140.2 → 144.1 |
| cbcfbf2f-11a45ffb | 134.755 → 134.958 | +0.2% | 19.246 → 20.589 | 0.0% | 39.5 → 39.5 | 138.6 → 142.6 |
| 11a45ffb-ef321720 | 131.116 → 131.310 | +0.1% | 18.209 → 20.654 | 0.0% | 47.8 → 47.8 | 137.2 → 141.2 |
| ef321720-4a1e575f | 123.222 → 123.409 | +0.2% | 16.265 → 13.376 | 0.0% | 61.3 → 61.3 | 131.9 → 135.9 |

The closest release pair skips 62.2% of functions and saves 6.1% of quick-tier
compile instructions. The other pairs range from −0.5% to +0.6%. Explicit GC
layout dependencies remain conservative, and the reusable functions are often
small: a function-count hit rate is not a translation-time hit rate. Full-tier
updated releases take the conservative general path and pay about 0.1–0.2%
extra instructions. Earlier reports' larger function counts/hit percentages
preceded the shared adapters and used different compilation fixtures.

### Where the warm-cache CPU goes

The following are worker CPU seconds from instrumented enabled/disabled runs
of the same candidate. They include clock overhead and host-frequency/cache
noise; small changes between independent samples are not speed claims. `Lookup`
includes both stores' `get` calls, excluding decoding. `Link` is object text,
relocation and metadata construction inside `append_code`; final object loading,
module parsing/type processing and other work remain outside that timer.


### Quick-tier phase CPU
| Pair | Translate before → after | CLIF key before → after | Wasm key after | Lookup before → after | Link before → after |
| --- | ---: | ---: | ---: | ---: | ---: |
| identical | 2.055 → 0.030 | 0.435 → 0.010 | 0.123 | 0.055 → 0.054 | 0.126 → 0.122 |
| 57bae81f-0229cd64 | 3.063 → 2.540 | 0.528 → 0.471 | 0.164 | 0.025 → 0.037 | 0.402 → 0.137 |
| 0229cd64-cbcfbf2f | 2.539 → 2.777 | 0.479 → 0.486 | 0.179 | 0.024 → 0.044 | 0.151 → 0.147 |
| cbcfbf2f-11a45ffb | 2.270 → 2.638 | 0.440 → 0.477 | 0.169 | 0.023 → 0.043 | 0.133 → 0.135 |
| 11a45ffb-ef321720 | 2.267 → 2.280 | 0.442 → 0.434 | 0.147 | 0.025 → 0.040 | 0.142 → 0.140 |
| ef321720-4a1e575f | 2.841 → 1.666 | 0.499 → 0.325 | 0.138 | 0.035 → 0.042 | 0.220 → 0.140 |

### Full-tier phase CPU
| Pair | Translate before → after | CLIF key before → after | Wasm key after | Lookup before → after | Link before → after |
| --- | ---: | ---: | ---: | ---: | ---: |
| identical | 2.804 → 0.029 | 0.496 → 0.011 | 0.024 | 0.040 → 0.056 | 0.142 → 0.112 |
| 57bae81f-0229cd64 | 3.058 → 3.067 | 0.542 → 0.552 | 0.048 | 0.020 → 0.038 | 0.152 → 0.157 |
| 0229cd64-cbcfbf2f | 3.940 → 3.517 | 0.629 → 0.588 | 0.057 | 0.027 → 0.046 | 0.169 → 0.225 |
| cbcfbf2f-11a45ffb | 4.525 → 4.223 | 0.677 → 0.657 | 0.069 | 0.034 → 0.055 | 0.227 → 0.256 |
| 11a45ffb-ef321720 | 3.926 → 3.846 | 0.634 → 0.633 | 0.062 | 0.033 → 0.054 | 0.193 → 0.218 |
| ef321720-4a1e575f | 3.852 → 4.147 | 0.630 → 0.648 | 0.069 | 0.040 → 0.062 | 0.163 → 0.183 |

On the identical quick-tier control, translation/validation was 2.055 of 3.107
CPU seconds (66.1%), CLIF-key work 0.435 s (14.0%), lookups 0.055 s (1.8%)
and linking 0.126 s (4.1%). With the new level, defined Wasm functions do not
translate; the remaining 0.030 s is synthesized helpers/trampolines.

On the identical full-tier control, translation was 2.804 of 4.298 s (65.2%),
CLIF keys 0.496 s (11.5%), lookup 0.040 s (0.9%), linking 0.142 s (3.3%),
and inlining 0.254 s (5.9%). The new complete-hit path bypasses inlining too.
Native/index decoding remains 0.154 s quick and 0.133 s full, hit validation
0.081/0.077 s, and metadata materialization 0.034/0.029 s. These costs and module
processing set the remaining floor; a pre-translation hit is not a module hit.

### Cold compilation and memory

An empty store can still gain intra-module duplicate hits. Net first-compile
instructions and process CPU:

| Tier | Instructions G before → after | Δ | CPU s before → after | Wasm key CPU | Index-store CPU | Native-store CPU |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| quick | 109.345 → 109.959 | +0.56% | 13.358 → 10.750 | 0.158 | 0.029 | 0.029 |
| full | 146.252 → 146.476 | +0.15% | 19.889 → 18.697 | 0.036 | 0.039 | 0.030 |

The quick first compile skipped 2,258 of 22,341 duplicate functions. Full-tier
cold compilation performs no first-level skips; its roughly 28,000 lookups
include retranslation of bodies dropped by the existing inliner memory policy.
The build-source fingerprint is computed during the Rust build, not on these
Wasm compiles.

Peak RSS of the entire serial cold-plus-identical-warm process, including the
live in-memory cache and temporary compilation data, was:

| Tier | Before MiB | After MiB |
| --- | ---: | ---: |
| quick | 666.1 | 676.0 |
| full | 804.0 | 775.5 |

Quick-tier RSS rises by about 10 MiB. The full-tier high-water is less stable:
an earlier implementation sample measured 801.2 → 811.1 MiB, whereas this final
sample measured 804.0 → 775.5 MiB. This does not establish a full-tier RSS
reduction. Serialized index bytes explain about 2 MB of additional live data;
map/vector capacity, allocator retention, per-module fingerprints and scratch
also contribute resident/transient cost. RSS is a process high-water including
the cold compile, not an isolated warm-compile peak.

The release CLI grew from 88,683,568 to 88,993,368 bytes (+0.35%); `.text` from
49,675,376 to 49,857,456 (+0.37%). No guest runtime builtins or Wasm emission
change in this lane. These sizes and the native-cache matrix isolate the cache
lane before merging the frontend lane; the combined branch is checked by the
final Zoo gate below. The uncached full-tier `11a45ffb` native artifact was byte-identical
before and after: 55,875,224 bytes, SHA-256
`12f669ad9e4d9ae2e66655399a2b9a18c63a8d61c6b5b61b728ef7aeb722e63b`.

For the two-release memory store, quick payload high-water in this matrix is
159.4 MB; full is 148.1 MB. Bowser's 192-MiB database reserves 1/8 for overhead;
record/LRU/checksum and page overhead must still be budgeted. A larger raw
memory-store fit is not proof of an equal SQLite footprint. The existing
quota/eviction rules remain the authority.

### Reproduction and gates

Build the example with `test262-cache`. The helper records the probe/input
SHA-256s, selected compile's exact instruction count, both module rows and
optional phase counters:

```sh
python3 scripts/wasmtime-cache-probe.py --probe PATH/TO/unit_reuse_probe \
  --tier quick --cpus 16,17 --measure-index 1 --output target/cache-run.json \
  OLD.wasm NEW.wasm
# Add --profile for clocks, --disable-pretranslation for the control.
# Use --tier full for the CLI tier; --measure-index 0 measures cold compile.
```

The base probe has only the page-tier/FIFO measurement additions; its compiler
and runtime remain `7ef9b3a1`. All releases were built with `scripts/cargo.sh
build --release` in separate target directories within this worktree. The
ordinary checks used `scripts/agent-cargo.sh`, and Test262 used only the agent
wrapper. Raw aggregate measurements and input digests are in
[`measurements/wasm-function-cache.json`](measurements/wasm-function-cache.json).
The helper's end-to-end smoke test also passes.

Before the final trunk merge, the requested gate passed: 290 active library
tests (plus separately run subprocess cases), 582 JavaScript variants from 291
scripts, and benchmark/buffers/CLI/modules/pipeline/retained targets; both
Test262 samples 559/559; `agents.py check`. Verification passed identical quick
and full recompiles and all five quick-tier real release pairs, including
intra-module duplicate hits. All four vendored aggregate patches reproduced
their pinned archives, and the source/build-mode fingerprint smoke passed.

The release Zoo gate passed with `--cpus 16,17 --repetitions 1`, tightened to
5% score and 15% compile budgets. All Wasm output bytes were unchanged; run
instructions moved by at most 0.02%, scores −2.7% to +1.6%, compile instructions
by at most 0.03%, and compile CPU by −0.2% to +2.6%. String-append scaling was
4.00. The final combined-trunk rerun is recorded below.

Merged `test262/trunk` at `0dccf5f4` in `c9b372c0`, without conflicts. The final
combined-tree gate passed:

- the exact requested Rust selection with `FERROSCRIPT_JS_VARIANTS=default,unoptimized`:
  294 active library tests (15 ignored), 584 JavaScript variants from 292 scripts,
  benchmark 4, buffers 5, CLI 6, modules 12, pipeline 9 and retained 20;
- Test262 `--sample-per-group 1`, both without optimization and with
  `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`: 559/559 each;
- `python3 scripts/agents.py check --path .`, whole-tree replay of all four
  aggregate patches, and the build-key smoke check;
- the release Zoo reference/candidate comparison on CPUs 16,17 with one
  repetition, 5% score and 15% compile budgets: exit 0. Wasm output sizes were
  identical; runtime instructions changed by at most 0.02%; scores ranged from
  −0.4% to +25.6%; compile instructions fell 1.2–1.5%; compile CPU ranged from
  −5.0% to +4.8%; string-append instruction scaling remained 4.00.

The merged release CLI is 88,887,888 bytes. These combined results include the
frontend lane and should not be attributed solely to this cache. The native
matrix above continues to isolate the cache lane using fixed base-emitted Wasm;
the merge did not change its Wasmtime/cache sources. Only documentation and
unchanged upstream packaging metadata changed after this final executable gate.

### Remaining work

The changed-release full tier still translates: a safe narrower key must include
actual inlining dependencies and decisions, not just called signatures. Quick
tier misses also remain for `ref.func`, unsupported contexts and conservative
GC layout facts even when optimization would erase their differences. A future
read-set representation of GC layouts/cast facts could close that gap, but must
be verified against generated code before replacing this general fallback.
SQLite transaction/checksum costs need a Bowser end-to-end measurement; the
memory-store timing does not establish those savings. Bowser needs only the
vendored update and its existing incremental-cache opt-in, not a store/schema
change. Keep layout records and byte bounds as documented in the host contract.

