# Primitive reads, numeric returns, wide calls and weak keys

Lane `agent/runtime-leftovers`, based on `e7d136fa`. Measurements use release
builds in this worktree's separate `target-release-base` and
`target-release-candidate` directories. The final candidate includes `test262/trunk` at `23d458bc`
(the compile-time lane); the base directory was built before
editing the source. No other worktree supplies build artifacts.

## Cost model and implementation

1. **Primitive string methods.** The release Acorn profile attributed 3.50%
   of samples to `fs_read_method_at` and 1.71% to
   `fs_read_primitive_holder_at`; app-templating attributed 2.99% and 3.60%.
   Every method read traversed the same helper chain, although the site's
   existing -3 mark already proved that its name was neither `length` nor an
   index. The method dispatcher now validates the current realm's live
   `String.prototype` dictionary entry directly. Selected string method
   names also get a small local helper in script units, so this guard can
   inline without crossing into the runtime instance. A hit validates the
   receiver kind, prototype kind, index bounds, live key and descriptor bits;
   it reads the current value rather than retaining a Function or descriptor.
   A miss runs the original method lookup. There is no additional cache,
   invalidation mechanism, retained reference or per-read allocation.

2. **Numeric returns.** The numeric pass offers named calls used by arithmetic
   consumers in the existing element-pair representation. The call protocol
   pass uses its existing Function code, realm and strictness guard to
   select a plain scalar callee with a computed numeric return. Its sole body
   moves to a numeric-return entry: immediately boxed Number returns instead
   set the existing typed-result f64 global and return its private tag.
   Arithmetic callers consume this result immediately; the ordinary scalar
   entry is a small adapter which materializes it. Other returns retain their
   JS values. A try region, raw instructions or self tail calls prevent this
   specialization; a saved return must never outlive an intervening JS call.
   The moved body keeps its call-depth bookkeeping, and the ordinary adapter
   does not count a second frame. The result read/write helpers are local to a unit so they can inline.
   No full body is duplicated. Unknown,
   replaced, proxied, differently strict or foreign-realm callees keep the
   ordinary call. The fixed state is one 32-byte private tag and one f64 result slot,
   shared with the existing typed-call ABI.

   This is intentionally a return optimization, with boxed arguments. Most
   parser/templating `mix` results are passed straight to another generic
   call: that consumer still needs a box. The large workload measurements do
   not demonstrate a broad Number-allocation reduction from this change.
   An argument ABI which carries numeric pairs across those calls is a
   separate step; cloning more numeric-return bodies cannot solve that cost.

3. **Five/six arguments.** A parallel six-slot table and frontend serve these
   calls; ordinary calls retain their four-slot signature. A program function
   whose argument storage cannot escape shares its scalar body through one
   shared runtime adapter, rather than an adapter per function. A function
   reading argument 4 or 5 gets one six-slot body, an adapter for smaller calls, and its original JSArgs entry. Observable
   `arguments`, escaping vectors, spread, more than six arguments, loops requiring
   the wider body, and other ineligible callees keep the generic buffer. The runtime need not carry a
   wide adapter for each prelude function. Its `Function_invoke` wide entry
   shifts two slots and calls the target through the existing scalar frontend:
   JSON's reviver invocation needs no intermediate argument vector. Protocol,
   receiver and recursion-budget behavior are preserved. Self-tail-call
   bodies retain the generic ABI; placing a scalar adapter in their cycle
   would consume a frame per iteration. A callee needing slots 4/5 which
   owns a loop keeps its original ABI: removing one entry buffer did not justify a wider signature
   throughout a long loop. In Navier, the wide `lin_solve` body grew from 6,016
   to 6,432 native bytes, and repeated timed scores fell about 20%, despite
   slightly fewer instructions. The loop fallback restores focused scores
   around 5,000 (versus 3,900). The exact microarchitectural cause is not
   established; pre-merge and merged builds even serialized byte-identical
   native code with different timings, so this is not evidence against the
   incoming compiler changes. Unit release clears the new code
   table roots along with the existing tables.

4. **Weak keys.** The existing cold field is now null, a WeakTable alone, or
   an Interner. A weak-only key stores its table directly, avoiding a 48-byte
   Interner. The Object/PropertyMap structs remain identical, nine 4-byte
   fields and 48 GC bytes each. A later symbol, private brand or map-local
   name write materializes the Interner and transfers the existing weak
   table. Ordinary cold readers retain a nullable-Interner helper, with a
   fast null exit, and reuse the result across guard/use pairs. Clones copy
   public property state without weak associations or private brands.
   Table purging, collection/registration lifetime and capacity bounds are
   unchanged. No global key index or additional root is introduced.

5. **Absent string indices.** Numeric in-range reads still use the original
   `fs_string_element_code` path. The general string-key path now returns an
   own character only while the canonical index is in range; an absent index
   continues through the ordinary prototype lookup. Getters and Proxy traps
   receive the original primitive string value. Key conversion runs once.

## Release measurements

User-space instruction counts are primary; elapsed times on this shared host
are reported only. Per-operation loops run inside a function, with 2,000,000
iterations and the corresponding empty loop subtracted. Workloads use
`scripts/bench.py run --engines offscript`, three repetitions, two pinned CPUs,
N-iteration execution minus zero-iteration execution. Digests must match.

| Operation | Base instructions | Candidate | Change |
| --- | ---: | ---: | ---: |
| `s.charCodeAt(i & 7)` | 297.44 | 219.43 | -26.23% |
| `twice(i) + 1` | 289.80 | 223.91 | -22.74% |
| `f(i, 1, 2, 3, 4, 5)` | 537.82 | 257.01 | -52.21% |
| `s[i & 7] (in range)` | 208.44 | 208.42 | -0.01% |

| Workload | Base, M instructions/iteration | Candidate | Change | Peak RSS, base / candidate |
| --- | ---: | ---: | ---: | ---: |
| app-json | 2,866.391 | 2,823.430 | -1.50% | 92.8 / 90.4 MiB |
| app-text | 966.908 | 949.106 | -1.84% | 37.5 / 35.6 MiB |
| app-templating | 535.865 | 532.426 | -0.64% | 36.2 / 33.5 MiB |
| micro-strings | 74.549 | 70.046 | -6.04% | 29.4 / 26.5 MiB |
| tooling-acorn | 3,991.864 | 3,945.530 | -1.16% | 92.9 / 90.1 MiB |
| tooling-babel-parser | 5,150.655 | 5,080.463 | -1.36% | 129.5 / 126.8 MiB |
| tooling-esprima | 5,929.128 | 5,827.181 | -1.72% | 139.8 / 137.7 MiB |
| app-mapset | 855.758 | 852.456 | -0.39% | 36.3 / 34.7 MiB |

The ordinary four-slot call ABI and in-range string-index path are unchanged.
The final compile measurements include the incoming compile-time lane; its
compiler changes account for the net instruction reduction. Before that merge,
this runtime lane grew whole-module compile instructions 4.1–5.0% and unit
compile instructions 4.9–12.7%.

Generated unit sizes (serialized native artifacts include code and metadata):

| Workload | Unit Wasm change | Native artifact change | Native bytes removed by sharing the wide adapter |
| --- | ---: | ---: | ---: |
| app-json | +1.68% | +2.34% | 7,056 |
| app-text | +0.47% | +3.58% | 11,872 |
| app-templating | +2.12% | +2.41% | 20,600 |
| micro-strings | +0.76% | +5.50% | 9,048 |
| tooling-acorn | +0.16% | +0.59% | 118,304 |
| tooling-babel-parser | +0.38% | +0.54% | 383,928 |
| tooling-esprima | +0.18% | +0.79% | 168,768 |
| app-mapset | +1.02% | +1.74% | 21,088 |

The remaining native growth includes inlined string-entry guards and the
additional argument/result entries. The wide table adds one function-reference
slot per code index (8 bytes on this x86-64 host, plus vector capacity). Release
clears its roots; like the existing code tables, its backing storage retains
the code-index high-water capacity until the store is dropped. Its four-slot
entries all reference one runtime adapter. Eligible functions which actually
read argument 4/5 still need the small adapter from their four-slot entry to their sole wide body.

## Memory

With 50,000 retained plain WeakMap keys and a million short-lived objects to
force collection, the base's peak post-collection occupancy is 10,085,720
bytes; the final candidate is 7,685,704:
2,400,016 fewer live bytes, matching 48 bytes per key. Heap capacity is
27,787,264 versus 23,330,816 bytes, and both runs make three full and 21 minor
collections. This separates the layout saving from the timing-sensitive
heap-capacity effect. Uncached Wasmtime compilation can dominate process RSS;
these occupancy/capacity values count the guest heap, not compiler memory.

The allocation-site census retains 52 Interners (2,496 bytes) beside 9,000
WeakTables in app-mapset, versus the previous layout measurement's 9,052:
9,000 fewer records, 432,000 fewer live bytes. The focused numeric-return loop
allocates 3,999,622 Number boxes; its two remaining hot sites are the boxed
argument and arithmetic-result materializer, about two million each. Returning
`twice`'s result avoids its otherwise allocating box (24 bytes for values
outside the small-integer pool). A six-argument JSArgs is 40 bytes and is absent
on the eligible wide path.

Bytes reclaimed in N iterations minus zero iterations, from the collector
counters of the same workload drivers (a traffic proxy, not an exact total of
allocated bytes or a measurement of resident memory):

| Workload | Base reclaimed MB | Candidate | Change |
| --- | ---: | ---: | ---: |
| app-json | 2,497.41 | 2,399.78 | -3.91% |
| app-text | 307.19 | 307.19 | +0.00% |
| app-templating | 640.85 | 641.75 | +0.14% |
| micro-strings | 460.60 | 460.60 | +0.00% |
| tooling-acorn | 300.31 | 301.42 | +0.37% |
| tooling-babel-parser | 310.86 | 313.71 | +0.92% |
| tooling-esprima | 328.77 | 328.77 | +0.00% |
| app-mapset | 320.79 | 317.56 | -1.01% |

Acorn's final heap capacity is 60.36 MB versus the base's 60.03 MB,
with seven full collections in each run. Peak post-collection occupancy is
53.72 versus 53.34 MB. An earlier unrestricted wide-body run used 76.74 MB
and made only six full collections, despite reporting fewer reclaimed bytes;
its peak process RSS was 108.3 MiB. The final loop fallback removes that
configuration. Reclaimed bytes are not a direct allocation census, and a
collection schedule can change this counter without reducing allocation.
Neither run forces a final full collection. Process RSS includes native code,
heap capacity and host allocations; compilation is measured separately.

## Correctness and gates

New JS regressions have exact Node output. `wide-scalar-calls` is checked with
Node's `--stack-size=4096` because Node does not implement proper tail calls;
its 10,000 self-tail calls exercise Offscript's generic ABI exclusion. The cases
cover primitives, ropes, descriptors, inherited getters, Proxy traps,
left-to-right evaluation, replaced callees, missing/extra arguments, strict
receivers, constructors, throws, -0/NaN, weak-key promotion, private brands,
cloning and symbols. Existing retention tests cover weak collection and unit
code-table release.

The final code tree is `5672ce69`, after merging `test262/trunk` at
`23d458bc` in `de749850`. The cursor conflict retains the incoming borrowed
instruction walk and the local string-site guard. The complete requested
Rust gate passes: 570 JS cases (both variants), 253 grouped library tests
(14 ignored), and all selected benchmark, buffers, CLI, modules, pipeline and
retention suites. Log: `target/runtime-leftovers-gate-final.log`.

| Test262 selection | Shipping / optimized | Optional passes disabled | New regressions |
| --- | ---: | ---: | ---: |
| Sample | 559 / 559 | 559 / 559 | 0 |
| Touched directories | 37,612 / 37,684 | 37,597 / 37,684 | 0 |

The full selection includes String, WeakMap/WeakSet/WeakRef,
FinalizationRegistry, JSON, Function, Object, Reflect, Proxy, Symbol, Map, Set
and Array, plus call/function/arrow/property/super/class and reference-language
paths. Shipping failures comprise 64 runtime failures, four runtime crashes
and four unsupported cases. No passing variant in
`/data/ferro-agents/trunk-status.json` becomes a shipping failure. The
unoptimized configuration has 15 additional differences from that shipping
ledger: 13 Array iteration variants and both JSON stringify ASCII-escape
variants. All 15 also fail on `e7d136fa` with optional passes disabled;
`target/runtime-leftovers/t262-base-all-unoptimized` records the reproduction.

Final reports are under `target/runtime-leftovers/t262-{sample,paths}-loopguard-{optimized,unoptimized}`;
`target/runtime-leftovers/t262-final-summary.json` contains the ledger comparison.
Shipping measurements are recorded through `test262-progress.py record` as
`7a09918d` (sample) and `0fa398bd` (full selection). That recorder intentionally
accepts shipping reports only. The unoptimized reports are retained separately.

`python3 scripts/agents.py check --path .` and `git diff --check` pass.

The release Zoo gate passes after the loop fallback, including a five-run
repeat with stricter `--score-budget 0.05 --compile-budget 0.15` on CPUs 14/15.
The repeated run waits for a quiet window on those cores and their SMT
siblings. Earlier busy-host runs failed different timed scores; the persistent
Navier loss was investigated and fixed rather than dismissed as noise.
The repeated results are:

| Zoo workload | Base M instructions | Candidate | Timed score change |
| --- | ---: | ---: | ---: |
| raytrace | 1,760.570 | 1,762.627 | -1.2% |
| richards | 1,094.328 | 1,094.290 | -0.2% |
| navier-stokes | 2,276.890 | 2,276.514 | +4.5% |
| deltablue | 1,381.452 | 1,382.086 | +0.3% |
| splay | 1,129.275 | 1,124.985 | +4.2% |
| crypto | 1,313.878 | 1,320.558 | -1.4% |

Whole-module compile instructions fall 8.7–9.1% (including the incoming
compiler lane), compile CPU seconds fall 7.6–11.4%, Wasm output grows
0.4–0.6%, and string-append scaling remains 4.00. Primary runtime instruction
growth is at most 0.51%. Logs and full measurements:
`target/runtime-leftovers/perf-gate-validated-repeated.{log,json}`.

The requested one-repetition invocation also passes, exit 0, in
`target/runtime-leftovers/perf-gate-validated.{log,json}`. Both gates use
`target-release-candidate/release/offscript` against the initial base's
`target-release-base/release/offscript`, built with `scripts/cargo.sh build
--release` in separate directories inside this worktree. No budget is weakened.


Reproduction artifacts in this worktree:

- `target/runtime-leftovers-before.json` and
  `target/runtime-leftovers-validated.json`: release workload measurements;
  three runtime repetitions, one compile, jobs=2, CPUs 14/15, references=none.
- `target/runtime-leftovers/operations-final/summary.json`: per-operation
  unit measurements after warming native code, with corresponding empty-loop
  instruction subtraction.
- `target/runtime-leftovers/allocation-runs/summary-final.json`: collector
  counters; `base-weakkeys-timings.log`, `weakkeys-validated-timings.log` and the
  allocation-site census logs supply the focused layout/box measurements.


## Remaining costs

Numeric arguments remain boxed. Unnamed/method numeric calls and numeric
functions whose results escape into generic consumers keep their ordinary
ABI. Numeric-return specialization currently uses four-slot call sites;
wide calls retain boxed results. Calls with more than six arguments,
loop-owning callees needing slots 4/5, or observable vectors still allocate.
Primitive methods on deeper chains or compact prototype maps take the general
lookup; the small guard deliberately handles the normal dictionary holder.
Weak keys which also need symbols, private brands or map-local names still
allocate the full cold record. Existing read cells, name/shape tables and
weak table bounds keep their original limits and invalidation rules.
