# Constant-time IR name identity

Stage 2 of `docs/interned-names.md`, based on trunk `157dfd4f`.
Implementation: `c70e955b` (canonical names, lookup migration, ordered analysis
collections and encoder sharing), followed by `44b447af` (reuse the immutable
process hash seed in each thread cache). The measurement/receipt commit adds this note
and `docs/numeric-name-measurements.json`.

## Representation and lifetime

`Name` is an eight-byte `Arc<Entry>` handle. Live equal strings have one
canonical entry across all compiler workers. Equality compares pointers; hashing
writes the entry's precomputed, process-randomized content digest. Neither
operation reads the text. Ordering still compares text. No allocation address,
hash, or interner slot supplies a Wasm index or determines declaration order.

Construction hashes incoming text once. A direct-mapped per-thread cache avoids
locking on its hits, retaining at most 4,096 names and 128 KiB of text; names over
128 bytes bypass this cache but still canonicalize. A 64-shard weak index resolves
misses. Entries remove their index slot when their last strong owner drops, and
shard capacities shrink after large compilations. This is a live-name index,
not a process-lifetime arena. Actual hash collisions compare text, retain
separate weak entries, and preserve canonical identity. Upgraded nonmatching
entries outlive the shard lock so releasing the final owner cannot recursively
lock the same shard.

A cached numeric hash cannot implement `Borrow<str>` correctly: `str` hashes in
a different domain. `NameText` provides explicit allocation-free textual lookup
with matching hashing/ordering. The compiler checks that collections do not
accidentally query a numeric-name map with a raw string. Existing `Name` keys
pass directly through the hot local, numeric-analysis and call-graph lookups.

Numeric analysis and binding graphs use `NameMap`/`NameSet` for hash lookup.
They materialize a lexical key snapshot only when ordered traversal is needed,
invalidate it when keys change, and discard it with the collection. Mutable and
consuming traversals also preserve lexical order. Runtime arities share the same
prefixed names as call instructions, avoiding per-call normalization and text
hashing. The encoder retains canonical names for borrowed Wast identifiers,
replacing its copied string set and repeated FNV hashing. Raw WAT and serialized
manifests/layout records retain their existing text interfaces. Symbolic address
and relocation handling is unchanged.

The cost model is repeated IR reads and analysis membership/arity lookups versus
one construction/hash per incoming spelling and occasional interner misses.
Cloning still performs an Arc reference-count operation. Canonicalization adds a
weak index and an entry/text allocation per distinct live spelling, while thin
handles, cross-worker sharing, and removed String copies reduce the much larger
per-use cost. An entry has 24 bytes of fields plus the 16-byte Arc header, its
boxed text, and a weak-index bucket. The TLS pointer array is 32 KiB rather than
64 KiB; its text limit excludes entry/index metadata. Measurements below include
that metadata and allocator capacity.

| Host layout | Trunk | Candidate |
| --- | ---: | ---: |
| Name | 16 B | 8 B |
| WasmType | 32 B | 24 B |
| StructField | 56 B | 40 B |
| WatInstruction | 40 B | 40 B |
| Compiler ELF `.text` | 52,552,560 B | 49,607,536 B |

The instruction enum remains limited by other variants. The generated Wasm and
its runtime memory/code cost are unchanged, as the byte checks establish.

## Measurements

Release builds of trunk `157dfd4f` and implementation `44b447af`, each built with
`scripts/cargo.sh build --release --bin ferroscript` in a separate target directory
inside this worktree. The reference source was archived inside the worktree;
no other checkout was modified. Builds held a host build slot and a bounded
memory scope. Test builds used `scripts/agent-cargo.sh`.

Native measurements compile linked units with warmed runtime caches on CPUs
8–11. Each row is the median of two alternating reference/candidate runs.
`perf stat -e instructions:u` counts user instructions across worker threads;
GNU time records process CPU, wall time and peak RSS (including temporary copies,
the interner, and retained allocator capacity). The host was busy. Instruction
counts are primary; CPU and wall results are observations, not quiet-host speedup
claims. All raw repetitions and workload hashes are in the JSON receipt.

Linked large workloads (trunk → candidate):

| Workload | Workers | Instructions G | Change | CPU s | Peak RSS MiB | Wall s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| page-youtube-base | 1 | 60.60 → 53.57 | -11.6% | 7.93 → 6.50 | 649.30 → 600.13 | 7.89 → 6.44 |
| page-youtube-base | 4 | 61.89 → 55.00 | -11.1% | 8.79 → 8.12 | 727.95 → 659.65 | 6.18 → 5.92 |
| page-youtube-all | 1 | 62.00 → 54.94 | -11.4% | 7.81 → 6.95 | 702.74 → 621.31 | 7.75 → 6.87 |
| page-youtube-all | 4 | 63.35 → 56.32 | -11.1% | 8.64 → 8.15 | 755.45 → 694.08 | 6.06 → 5.72 |
| octane-mandreel | 1 | 118.47 → 89.32 | -24.6% | 11.91 → 9.54 | 1113.62 → 1085.90 | 11.70 → 9.32 |
| octane-mandreel | 4 | 119.23 → 90.22 | -24.3% | 12.00 → 10.46 | 883.39 → 860.83 | 10.17 → 9.03 |
| tooling-typescript-transpile | 1 | 61.44 → 56.75 | -7.6% | 7.45 → 7.19 | 754.07 → 696.73 | 7.36 → 7.10 |
| tooling-typescript-transpile | 4 | 62.98 → 58.54 | -7.0% | 8.49 → 8.52 | 825.82 → 752.35 | 6.38 → 6.50 |

Whole-module Zoo and minimal (trunk → candidate):

| Workload | Workers | Instructions G | Change | CPU s | Peak RSS MiB | Wall s |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| minimal | 1 | 2.44 → 2.28 | -6.6% | 0.26 → 0.24 | 114.69 → 109.84 | 0.26 → 0.24 |
| minimal | 4 | 2.44 → 2.28 | -6.6% | 0.28 → 0.24 | 114.63 → 109.68 | 0.28 → 0.25 |
| raytrace | 1 | 2.81 → 2.62 | -6.6% | 0.29 → 0.30 | 123.00 → 115.93 | 0.29 → 0.30 |
| raytrace | 4 | 2.81 → 2.62 | -6.6% | 0.32 → 0.29 | 121.43 → 117.97 | 0.32 → 0.29 |
| richards | 1 | 2.68 → 2.51 | -6.4% | 0.28 → 0.27 | 119.92 → 114.97 | 0.28 → 0.26 |
| richards | 4 | 2.68 → 2.51 | -6.4% | 0.28 → 0.27 | 119.38 → 113.67 | 0.28 → 0.27 |
| navier-stokes | 1 | 2.73 → 2.55 | -6.5% | 0.31 → 0.29 | 118.59 → 113.22 | 0.30 → 0.29 |
| navier-stokes | 4 | 2.73 → 2.55 | -6.5% | 0.28 → 0.27 | 120.16 → 115.37 | 0.28 → 0.27 |
| deltablue | 1 | 2.76 → 2.58 | -6.5% | 0.32 → 0.28 | 121.83 → 116.08 | 0.32 → 0.29 |
| deltablue | 4 | 2.76 → 2.58 | -6.5% | 0.30 → 0.30 | 121.77 → 117.01 | 0.29 → 0.29 |
| splay | 1 | 2.58 → 2.41 | -6.5% | 0.28 → 0.27 | 118.03 → 113.57 | 0.28 → 0.27 |
| splay | 4 | 2.58 → 2.41 | -6.5% | 0.27 → 0.26 | 117.61 → 113.38 | 0.26 → 0.26 |
| crypto | 1 | 3.15 → 2.92 | -7.2% | 0.35 → 0.33 | 129.50 → 123.51 | 0.34 → 0.34 |
| crypto | 4 | 3.15 → 2.92 | -7.3% | 0.35 → 0.34 | 128.97 → 123.75 | 0.35 → 0.34 |


The representation-only prototype was measured before changing hot collections.
Its instruction changes were -0.05%/-0.34% (YouTube base, 1/4 workers),
-0.07%/-0.63% (all), -0.59%/-1.78% (Mandreel), and -0.15%/-0.25%
(TypeScript). Peak-RSS medians fell 3.1–10.1%. Cached hashing alone leaves the
ordered text lookups in place. Migrating those collections and retaining names
through arity/call/encoder interfaces supplies the main instruction savings.
A second intermediate hot-map build and all final repetitions are retained in
the receipt. The first landed commit also removes a redundant lookup on map
insertion. Profiling then exposed repeated process-seed initialization checks on
construction. The second commit copies that immutable eight-byte seed into each
thread cache once. In a four-pair incremental comparison on one-worker YouTube
base, instructions fall 53.919 → 53.561 G (-0.66%); CPU is 5.975 → 5.980 s
and peak-RSS medians are 599.52 → 599.86 MiB (0.06%, within the 17–33 MiB
run spread). The cache adds eight fixed bytes per thread. Final comparisons
against trunk have lower median and maximum observed peaks in every row above.
The seed change preserves hashing and output semantics.

| Exclusive Callgrind attribution | Trunk | Candidate |
| --- | ---: | ---: |
| Total instructions | 63.31 G | 55.30 G |
| Name lookup/collection proxy | 17.26% | 13.87% |
| Out-of-line Name hash/equality only | 0.19% | 0.11% |
| Interner construction/cleanup routines | 1.23% | 3.63% |
| All memcmp/bcmp | 7.64% | 3.92% |
| All generic long hashing | 1.75% | 0.97% |

The profile uses warmed caches, one worker, Callgrind, and the same base.js
linked-unit input. The name-lookup/collection row sums exclusive instructions
in identifiable name routines, name-keyed trees/locals, numeric arity lookup,
module function lookup, and encoder name routines. It includes lookup/sorting/
construction bookkeeping and excludes work inlined into unrelated callers.
It is a reproducible attribution proxy, **not** an exact partition of time spent
hashing/comparing names. Out-of-line hash/equality symbols alone miss inlined
operations. All `memcmp`/`bcmp` and long-hash rows include strings unrelated to
names. Callgrind totals differ from native counters; the latter determine the
compile-instruction result.

Remaining costs include construction from generated strings, Arc ownership,
lexical sorting needed for stable output, raw-WAT parsing and Wast's textual
resolution, and remaining String-keyed interfaces outside the migrated hot
collections. This change does not add u32 arena indices, a front-end cache, or
changes to layout/rename inference or call lowering.

## Verification

- The full selected merge-gate command passes: 274 library tests (15 ignored),
  576 JavaScript variants, benchmark 4, buffers 5, CLI 12, modules 20,
  pipeline 9 and retained 6. Both JS compiler configurations are selected.
- Test262 stratified samples pass 559/559 variants in both shipping and
  unoptimized configurations. Shipping receipts for both implementation commits
  were created with `scripts/test262-progress.py record`.
- `python3 scripts/agents.py check --path .` passes; no protected files changed.
- All 140 final measured/check modules match trunk byte-for-byte: 32 linked
  large-workload artifacts, 56 measured Zoo/minimal artifacts and 52 additional
  Zoo/minimal/regression artifacts. Every workload matches across 1/4 workers.
  The Zoo gate independently reports matching module hashes too.
- The final release Zoo gate on CPUs 18,19 passes the 3% instruction, 5% score,
  15% compile and 2% size limits, using five score samples to reduce host noise.
  The exact requested one-score command also passes. An earlier one-score
  run under the stricter limits missed two wall-score thresholds; the full
  five-score strict run passes.
  All module sizes/hashes remain unchanged. The receipt retains every gate run.

The internal tests cover canonical identity across eight workers, long names,
cache eviction, forced digest collisions, entry cleanup and lexical iteration
following mutation. The root library target also compiles the vendored name
implementation's internal tests, without exposing test hooks in the public API.
The existing symbolic-hoist, relocation and layout/rename library tests remain
part of the full gate. The final `git merge test262/trunk` was already up to date.
