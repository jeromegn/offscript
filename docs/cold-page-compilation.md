# Cold page compilation

The controlled input is YouTube's 10,775,508-byte public `kevlar_base_module,
kevlar_main_module,kevlar_base_sync_mod_chunk` bundle. Source SHA-256:
`8cf1da9fc43736ee089a614e7bfbbc119cbb7ea4daad42727afe6ea0b2a65a66`.
The input is saved outside the repository; neither the source nor generated
artifacts are committed. The first measurements use a standalone parallel replay
of Bowser's native compiler
(OptLevel::None, Backtracking allocator, fuel/epoch/GC/exceptions enabled,
parallel compilation), with fresh engines and no module/function/artifact cache.
Linux cgroups impose 8 GiB memory and zero swap. The standalone replay used the
machine's Rayon pool; production workers at that point still forced one thread.
The 3.4-second result below was not the production worker's wall time. The
subsequent worker comparison is recorded separately below.

## Cause and change

One generated function was 1,228,806 Wasm bytes with 2,695 finalized locals.
The native profile attributed 194 s to this function, including 192 s in register
allocation. Most other functions took milliseconds or less.

Protected-region outlining treated every read anywhere outside the region as
an exceptional observation. Reusable constructor scratch was read later, but
overwritten before that later read. This unnecessarily kept many statement
runs together. Backwards liveness now follows normal and exception edges
separately, including catch fallthrough, outer handlers, branch destinations
and conservative loop backedges/raw-code handling. Locals actually observable
after an exception still cannot be written in an outlined helper. A barrier
statement is kept alone rather than stranding an otherwise safe run.

Long comma expressions are lowered iteratively and expose stack-neutral operand
boundaries; long `var` lists expose initializer boundaries. Both retain original
evaluation order and exclude suspending/derived/resource-managed contexts.
The other outlining validity checks remain in force.

## Results

| Metric | Before | After |
| --- | ---: | ---: |
| Frontend worker, one replay | 40.09 s | 38.97 s |
| Standalone parallel native replay | 195.13 s | 3.41 / 3.42 / 3.51 s |
| Combined frontend + median native | 235.22 s | 42.39 s |
| Wasm bytes | 46,179,647 | 46,272,449 |
| Native bytes | 238,291,528 | 215,072,320 |
| Defined functions | 79,343 | 79,493 |
| Largest Wasm body | 1,228,806 bytes | 211,328 bytes |

Native compilation is about 57 times faster; the combined bundle compile is
about 5.5 times faster. Frontend timings are single replays and include process
startup/output transfer; they are effectively unchanged at this precision.
This is one bundle, not whole-page latency. Later downloads, other scripts,
linking and execution remain separate costs. The first profile was collected
while a frontend replay ran; the unprofiled native repeats above ran sequentially
before other tests/builds. First after-replay cgroup peak was 3,516,833,792 bytes;
the before/after native-repeat cgroup peaked at 5,982,916,608 bytes. Neither hit
its limit or recorded an OOM.

The before frontend produced the exact Wasm recovered from the previous cache
(`ddd8d8c19d7f27d37ce4ac7e905468edeaddc04e2aaddaf3eb16e278ae7feb7b`).
The after Wasm hash is
`b84c40065a3998cef622724e1d1a65c3233594803a4619e6dd6af26471990bfd`.

## Regression coverage

`large-minified-sequences.js` checks initializer hoisting, evaluation order,
exceptions, surrounding expression operands, this/arguments and closures.
`large-protected-constructions.js` checks repeated construction, new.target,
catch/finally observations and an early return with a surviving closure.
Both run with optimized and unoptimized options. The independent-script unit
test also executes these paths through relocatable modules and checks that
the generated functions stay bounded. Outliner unit tests distinguish dead
scratch, handler reads, post-catch reads/overwrites, rethrows and branch targets.

The changes only apply to marked large bodies. Ordinary bodies have no liveness
pass or new outlined calls. Production register allocation and security checks
are unchanged. Remaining cold time spans lowering, optimization passes and emission.

## Scans, representations and parallel workers

The next pass keeps the emitted Wasm byte-identical for the saved bundle:
`b84c40065a3998cef622724e1d1a65c3233594803a4619e6dd6af26471990bfd`,
46,272,449 bytes.

- Call-protocol analysis records scalar-call holders during its existing graph
  scan. Rewriting reuses that list and borrows operand slices while deciding
  whether a fast path applies. It clones instructions only to build a chosen
  replacement, and no longer scans or clones those operands twice.
- Boxing uncommon block-signature/local-type payloads shrinks an instruction
  slot from 104 to 56 bytes on this 64-bit target. Dense local IDs and bitsets
  replace owned-name sets in exception liveness. General IR operand names
  remain strings; this does not change the runtime ABI or Wasm representation.
- Bowser's eager adapter compiles at most two assets ahead, then links and runs
  them in HTML order. Compiler workers share an aggregate memory budget; hard
  address reservations are weighted for large/small inputs. A job that exhausts
  its allocation retries exclusively. Native codegen uses at most eight threads
  per worker, bounded by available CPUs. Identical concurrent cache requests
  coalesce without retaining source or code in the lock registry.

On Linux, the shared allocations have hard RLIMIT_AS caps. Other platforms
retain serial admission pending an equivalent cap. Native codegen can still use
its bounded thread pool. Compilation telemetry keeps counters per asset, with
serialized snapshot delivery so concurrent work cannot regress completed rows.

An uncached worker replay of the same source measured 35.30 s frontend and
8.85 s native worker (8 threads), 44.15 s combined. The earlier frontend replay
was 38.75 s; a native replay with the former one-thread setting took 36.84 s.
The diagnostic now disables all native caches, including across repeat runs.
The frontend worker peaked at 3,106,566,144 bytes (2.89 GiB), versus about
3.28 GiB before packing the IR. Codegen's parallelism trades some native-worker
memory for time; its measured peak was 2,295,734,272 bytes (2.14 GiB).

The compiler library passed 208 tests (14 ignored), and optimized/unoptimized
JavaScript regression runs covered large functions, protected constructions and
call protocol behavior. Bowser tests cover concurrent admission, actual address
exhaustion followed by an exclusive retry, cancellation, progress isolation,
ordered linking and duplicate-source execution. The fresh-profile YouTube audit
`bowser-youtube-bounded-j09bngws` rendered and opened its guide on a real pointer
click, hit all 40 unchanged script lookups on reload, and peaked at 3.42 GiB
under an 8 GiB/no-swap limit, with no OOM or memory retries.


## Parallel frontend, streaming encoder, and independent linking

The next controlled browser replay uses the same saved source and emitted
Wasm hash. Two interleaved runs per build, with script/native caches disabled
and the shared built-in frontend runtime warmed for each executable, measured:

| Stage | Before median | After median |
| --- | ---: | ---: |
| Frontend worker | 34.23 s | 30.77 s |
| Native worker | 8.33 s | 6.61 s |
| Combined compilation | 42.56 s | 37.38 s |
| Maximum sampled frontend RSS | 2.89 GiB | 2.70 GiB |
| Maximum sampled native RSS | 2.07 GiB | 2.30 GiB |

This is about 12% less combined time for one bundle, not a whole-page claim.
The native before-runs varied from 7.62 to 9.04 seconds; after-runs were
6.60–6.61 seconds. Both builds ran under an 8 GiB/no-swap cgroup. Native thread
count stays at eight; the allocator has up to eight arenas scaled with thread
count, which reduces contention compared with the previous two-arena limit.
Hard allocation limits and aggregate compiler admission budgets are unchanged.

Large unhinted JavaScript units detach numeric-analysis jobs into owned trees
and use immutable arity/type facts with up to four workers. The representation
contains no Rc/RefCell and statically bounds its instruction slot to 56 bytes.
Shared children detach safely. Dead inputs are dropped before transferring an
analysis result, so reused output children need no deep copy merely because a
finished input still held them. Results and helper decisions merge in order.
Small units and typed-entry decisions retain their existing serial path.

The emitter freezes an interface before function work: type/function indices,
imports and exports are resolved once. Individual functions are converted,
resolved and encoded on workers, rather than retaining a second full-module
instruction AST. A vendored Wast 262.0.0 exposes its existing resolution and
instruction encoding through two small APIs; instruction semantics are reused.
The path applies to units with at least 16,384 functions, restores its inputs for
fallback, preserves bulk-memory data-count sections and supports GC/exception
instructions. Tests compare serial/parallel and legacy output, validate the
result, and cover shared trees, missing-symbol failures and unsupported implicit
multi-value types. Function-name collection uses hashing then sorted emission;
call cleanup traversals are combined; lexical rewrites build output forwards.

Independent linking now uses the realm's canonical-name hash index, with an
unindexed host-map fallback. Relocations use a sorted compact vector and borrow
name bytes. Imports reuse the bounded per-realm export cache, while relocation
globals remain local to the instance. Name resolution, imports, registration,
and instantiation/table setup have separate opt-in phase timings.

The saved 46,272,449-byte unit has 75,617 names and 324,973 imports. It linked in
70.36–73.08 ms over three fresh browser realms (median 70.86 ms): roughly 3.1 ms
names, 37.6 ms imports, 11.9 ms data/registration, and 18.8 ms instantiation and
table setup. That is below 0.2% of its combined compilation time. This profile
loads/binds the unit without executing site code. It supports focusing further
cold-start work on translation and code generation, while retaining ordered
store mutation and JavaScript execution.

Compiler validation passed 214 library tests (14 manual tests ignored), plus
optimized/unoptimized JavaScript cases for call protocols, large locals,
protected construction, minified sequences and lexical/TDZ behavior. Bowser
keeps the raw before/after and link profiles under
`docs/benchmarks/ferroscript-cold-parallel-linux-2026-11-02.json`; its reproducible
driver is `scripts/bench-ferro-cold.py`.

## Reuse facts and compact the emission boundary (2026-11-03)

Binding analyses now borrow instruction/operand slices. Lexical bookkeeping uses
function positions rather than repeated owned function-name keys. Call-protocol
analysis retains receiver/return facts and exact closure-creation locations,
which are patched before prologues can move them. Its actual function index
also avoids the legacy module's linear absent-name fallback for non-scalar code
entries. Numeric-helper, empty-argument and declaration transforms share a
function-local forward pipeline; saved declaration sites are rebuilt linearly
after sorted global metadata selection. Differential tests retain the old
ordered transforms as a reference.

The detached IR has two operand policies sharing one exhaustive implementation:
move-only strings for numeric analysis, and function-scoped dense symbols for
emission. Compact slots are 48 bytes (string slots remain 56); the interner and
its hashing allocation do not survive beyond the detached tree. Numeric
analysis deliberately does not intern its round-trip transfers: measurements
showed extra allocation churn and memory retention. Emission copies resolve
local symbols to numeric parameter/local slots once, avoiding per-use string
allocation and repeated local-name resolution. Raw WAT retains the original
local declarations. Anonymous parameters consume slots normally. Editing passes
continue to receive named instructions; resolved operands are introduced only
at the emission boundary.

Streaming keeps an untouched compact input until all functions finish. Failures
restore every body for the text fallback. A successful binary-only unit discards
finished compiler bodies instead of rehydrating data immediately before drop;
text diagnostics retain their bodies. Source parsing, syntax checks and teardown
now have explicit phase timings. The parser uses an append-maintained lookup
index for scopes with at least 32 bindings; small scopes keep their simple
linear search. Lookup slots are separate from escape-reordered binding indices,
and the derived index is ignored by AST equality.

Bowser records the controlled saved-bundle and small-script replays, phase
measurements and browser validation in
`docs/benchmarks/ferroscript-cold-facts-linux-2026-11-03.json`. Measurements use
its normal isolated workers under an 8 GiB/no-swap cgroup; they do not measure
whole-page network or script execution time.
