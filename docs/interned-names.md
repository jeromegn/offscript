# Shared and interned IR names

Native frontend instruction counts fall 2.4–3.9%, and peak RSS falls
13.5–24.8%, with byte-identical Wasm in the checked workloads.

Lane `agent/interned-names`, based on `bf13b73b`. The implementation is an
`Arc<str>` step rather than a process-wide numeric-symbol arena. It preserves
textual identity and ordering, including when two names were created by
independent compiler threads or a cached spelling has been evicted. No cache
slot or pointer address participates in module numbering, sorting, layout
records, serialization, or emitted identifiers.

## Representation and lifetime

The recurring cost is a name copy for each cloned instruction or declaration:
`InstructionsCursor::next`, producer groups and fixed-point analysis revisit
millions of operands. A String clone allocates and copies its bytes on each
visit. A Name clone copies its handle and updates an Arc count. New spellings
still require hashing and, on a cache miss, allocation/copy; generated formatted
names may first exist as a String. Signature views share name bytes across
workers. Pointer-equal names skip character comparison; general comparisons
and borrowed string lookups retain content semantics.

- `eeb31b94` introduces `tarnik_ast::Name`: immutable text, cheap clones,
  pointer-equality shortcuts, textual comparison fallback, and string-compatible
  hashing and borrowed lookup. The unused type alone changes no compile path.
- `1964a3f7` puts names in instruction operands and worker/encoding transfers.
  A direct-mapped, thread-local interning cache shares independently constructed
  spellings without a global lock. Each cache has 4,096 slots, holds at most
  128 KiB of text, and bypasses names longer than 128 bytes. Collisions replace
  the slot; the IR owns its own references, so eviction never invalidates names.
- `1a63e075` extends sharing to function names, parameters, locals and counters,
  type and struct-field names, reference types, labels, tags and function tables;
  numeric analysis and splitting keep shared names in their working sets.
  Compact encoder tables use vacant slots until populated and release a name on
  its final restore, avoiding empty-name allocations and reference-count traffic.
  The procedural macro's optional `tokens` feature quotes names as string
  literals; runtime builds do not need token-stream dependencies for names.

Global declaration fields and their public map retain `String` compatibility
with the protected conformance adapter; global instruction operands are shared
names. Raw WAT, JavaScript data/property strings, diagnostics, manifests and
layout-record serialization remain text. These boundaries intentionally
materialize strings. The conformance adapter, runners and gate scripts are
unchanged.

`Name` is 16 bytes versus a 24-byte `String`. Instruction slots shrink from
56 to 40 bytes (48 after the instruction-only step), `WasmType` from 40 to 32,
named parameter/type pairs from 64 to 48, and `StructField` from 72 to 56 (64-bit host). The cache also retains its
64 KiB slot array and up to 64 KiB of Arc headers: requested text, slots and
headers total at most 256 KiB, before alignment, allocator rounding and
bookkeeping. The text limit alone is not its total memory. Worker caches are
destroyed with their threads; an idle compiler thread keeps only this bound. There is no global
arena retaining every name from previous compiles. All RSS measurements below
include allocator retention, code, live IR, scratch and touched thread stacks.

## Measurement method

Release builds use `scripts/cargo.sh build --release`, private target directories
inside this worktree, and the unmodified base source archived inside the same
worktree. Source snapshots, binary hashes, commands, input hashes and raw rows
are in [interned-names-measurements.json](interned-names-measurements.json). Compiling uses `compile --link runtime`
with a warmed runtime cache and a fresh process/source compile each time; it
runs no JavaScript and performs no Wasmtime native compilation. Inputs are the
newline-separated DOM shim, YouTube base.js and page-youtube-base driver, and
`bench.py`'s normal one-iteration assemblies of page-youtube-all, Octane Mandreel
and TypeScript transpile.

Instructions are process-wide `perf stat -e instructions:u` counts (all compiler
threads), pinned to CPUs 8–11. CPU is user + system time, wall is elapsed time,
and RSS is the process peak from GNU time. The final comparison alternates base
and candidate, rotates their order and the 1/4-thread order, takes the median of
two samples for instructions/CPU/wall, and the maximum RSS. Host load makes
wall time and CPU noisy; instruction counts are primary. Compilation and
execution memory are separate; no guest/native execution RSS is included here.

An initial sharing-only experiment was measured before adding bounded
interning. It saved 1.9–3.0% instructions but increased one-thread Mandreel peak
RSS, so it is not the shipped implementation. Its raw rows are retained as
experimental evidence, separate from the committed interning step.

## Remaining work

This removes repeated ownership/copy costs; it does not make string hashing or
lexical ordering constant time. Hashing remains textual to preserve the
`Borrow<str>` contract and existing heterogeneous lookups. Unrelated names and
names from independent caches still compare text. Numeric symbols would need a
compilation-owned, thread-safe namespace and explicit text-lookup interfaces;
changing `Hash` to use pointer addresses while retaining borrowed string lookup
would be incorrect. Raw WAT and the encoder's wast identifier storage also still
materialize text. The measured profile should guide further changes, rather
than assuming all allocation or memcmp time belongs to names.

## Final paired results

| Workload | Threads | Instructions G, base → final | Change | CPU s, base → final | Peak MiB, base → final |
| --- | ---: | ---: | ---: | ---: | ---: |
| page-youtube-base | 1 | 62.405 → 60.400 | -3.21% | 10.48 → 10.39 | 850.7 → 666.4 |
| page-youtube-base | 4 | 64.266 → 61.904 | -3.68% | 13.86 → 12.17 | 933.7 → 726.4 |
| page-youtube-all | 1 | 63.869 → 61.799 | -3.24% | 11.96 → 9.67 | 880.3 → 703.0 |
| page-youtube-all | 4 | 65.710 → 63.137 | -3.92% | 13.47 → 11.45 | 962.7 → 736.3 |
| octane-mandreel | 1 | 121.132 → 117.586 | -2.93% | 17.79 → 16.28 | 1291.6 → 1116.8 |
| octane-mandreel | 4 | 122.921 → 119.016 | -3.18% | 14.99 → 13.63 | 1145.1 → 861.4 |
| tooling-typescript-transpile | 1 | 62.647 → 61.127 | -2.43% | 10.55 → 9.10 | 978.8 → 766.4 |
| tooling-typescript-transpile | 4 | 65.055 → 62.805 | -3.46% | 11.80 → 9.75 | 1041.6 → 830.4 |

Peak RSS falls 13.5–24.8%. CPU medians improve in seven rows; one-thread
base.js is effectively unchanged. These loaded-host CPU observations are weaker
evidence than the instruction counts. The 4-thread results show no contention
penalty dominating the saved work on these workloads; this does not prove that
Arc counters are free at higher concurrency.

| Workload | Threads | Wall s, base → final (reported only) |
| --- | ---: | ---: |
| page-youtube-base | 1 | 11.63 → 14.52 |
| page-youtube-base | 4 | 12.16 → 9.67 |
| page-youtube-all | 1 | 15.18 → 12.79 |
| page-youtube-all | 4 | 11.64 → 9.93 |
| octane-mandreel | 1 | 19.96 → 19.23 |
| octane-mandreel | 4 | 13.33 → 11.92 |
| tooling-typescript-transpile | 1 | 11.26 → 10.00 |
| tooling-typescript-transpile | 4 | 10.05 → 7.96 |

The instruction-only interning step saved 1.8–3.2% instructions and reduced
RSS in all eight rows. Its CPU/wall samples were taken in an earlier load epoch,
so the JSON keeps them separate rather than treating them as paired speedups.

The compiler ELF `.text` grows from 49,821,232 to 52,498,800 bytes (+5.37%);
the executable grows from 87,232,808 to 91,751,872 bytes. This fixed compiler/code cost is separate from the lower live IR
and process peaks, and from emitted Wasm (unchanged).

## Profile evidence

Hardware sampling was denied on this host; Callgrind supplied function-level
attribution for base.js at one thread. The following are exclusive simulated
instruction shares, with function lists and absolute counts in the JSON. The
selected name/lookup bucket includes string/name-keyed B-tree routines, explicit
IR-name routines, arity/name resolution and String cloning. It includes some
other compiler strings and excludes inlined work; it is a proxy, not an exact
partition of IR-name cost. Generic copy/allocation/compare rows also cover other
data, so their totals cannot all be credited to names.

| Profile bucket | Base | Instruction interning | Final |
| --- | ---: | ---: | ---: |
| selected_name_lookup_routines | 16.70% | 18.50% | 19.22% |
| memcmp | 7.23% | 7.73% | 7.64% |
| memcpy_memmove | 3.89% | 3.42% | 3.04% |
| direct_malloc_sdallocx | 7.27% | 5.24% | 4.31% |
| instruction_clone | 0.98% | 0.86% | 1.22% |
| generic_long_hash | 1.61% | 1.74% | 1.70% |

Callgrind records 65.40 G, 63.62 G and 68.01 G total instructions respectively.
These instrumented totals disagree with the direction of the final native
counter change; they are not the native counts used in the paired table. The
profiles show reduced allocation/copy costs and substantial remaining lookup,
comparison and reference-count work. This is a modest native compile-speed
improvement and a larger memory improvement, not elimination of a quarter of
the compile. A compilation/function-owned symbol/index representation for hot
analysis sets is the next candidate to profile; it must retain text/order
interfaces and stable emitted numbering.

## Validation

- All four large inputs have identical Wasm digests across both binaries,
  one/four threads and two repetitions (32 emitted artifacts).
- Zoo and minimal: all seven modules are byte-identical to base. Three JS
  regressions (`undefined-shadowing`, `large-arrow-split`, and
  `numeric-definite-assignment`) are also byte-identical as whole modules and
  units at one/four threads (24 artifacts).
- The exact requested Rust/JS selection passes: 263 library tests, 14 ignored,
  570 JavaScript variants and every selected integration target.
- Test262: 559/559 variants in each configuration, using a fixed CLI snapshot.
  The shipping measurement was recorded through `test262-progress.py record`;
  the unoptimized report stays separate, as required by the recorder. The
  [shipping record](../tests/test262-progress/3b899c12b3fbe99557f7f2d180349e35467331011005770af77e8aded07dacad.json)
  names the final source commit; rebuilding that source produced exactly the
  frozen Test262 CLI hash. A final release rebuild likewise reproduced the
  measured release binary hash.
- Zoo release gate on CPUs 18,19, one score repetition: every check passes.
  Re-evaluating the same measurements with 5% score and 15% compile budgets
  also passes (worst score −4.30%, compile instructions −1.95% to −2.14%,
  compile CPU −6.63% to −20.60%, scaling 4.00).
- `git merge test262/trunk` was run before the final gate: already up to date
  at `bf13b73b`; no conflicts. `agents.py check` and `git diff --check` pass.

The first full run failed only the new instruction-size assertion (the actual
slot was smaller than expected); the corrected assertion is included in the
declaration commit and the full selection was rerun. An earlier Test262 report
was invalidated by a concurrent CLI rebuild and is not used as gate evidence.
No pushes, stash operations, protected-file changes or other-worktree edits
were made. Hashing remains textual; a full numeric-symbol conversion is deferred.

## Rename and independent-unit integration follow-up

Merge `d1933594` incorporates trunk `f4d574d4`, including rename inference and
independent-script relocation. The conflict resolution keeps trunk's borrowed
symbolic-address lookup and converts the returned operand to `Name`. Symbolic
hoisting, the data-range guard, original relocation operands in environment
rewrites, and layout/rename behavior are preserved.

The full gate passes: 271 library tests (15 intentionally ignored), 576 JS
variants, and every requested integration target. The three independent-unit
library tests also pass explicitly, covering both compiler configurations,
stateful/independent compilation and immediate/prelink execution; the manual
external-corpus probe remains ignored. Rename-inference and cyclic-layout
regressions pass in the full library run. Both Test262 samples pass 559/559.

Fresh release builds of this merge and new trunk emit identical bytes for
base.js, page-youtube-all, Mandreel and TypeScript transpile at one and four
threads (16 modules). `agents.py check` and `git diff --check` pass. Zoo and
performance-table reruns were skipped at the integrator's request. The compact
[verification receipt](interned-names-integration.json) records the source,
binary hashes, artifact digests and report locations.
