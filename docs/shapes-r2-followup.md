# R2 follow-up: construction, applications, and shape headroom

This supersedes the performance conclusions in [the first R2 report](shapes-r2.md).
Reference: `328ad430`. Runtime candidate: `e94457e4762adf5c11e9cf962de9364012f56ed2`.
`test262/trunk` (`917ec7f4`) is merged; the final merge check was a no-op before
running the new gates. All builds, scratch, caches, native profiles and logs are
inside this worktree. Nothing was pushed.

## What changed and why

* `de3ba4d6`: Restore the recorded append in the main store entry and remove
  the secondary store cache. The three-field constructor profile put 51% of
  sampled instructions in the secondary store helper. A second allocating
  frame made construction expensive. Site assignments only receive JavaScript
  values; internal `AccessorMethod` descriptors are installed through separate
  descriptor APIs, so testing every assigned value for that internal type was
  redundant. Generic runtime stores keep their checks. Construction falls from
  1,282 to 1,099 instructions, below the base's 1,125; writes remain faster too.
* `c1f94320`: Try the validated own-slot hint before secondary dispatch;
  preserve default-only compact reads and enumeration without per-key flags
  calls. Repeated builtin holder reads no longer refill an already-valid cell.
  Add transition census diagnostics and raise the bounded shape count limit to
  32,768 without preallocating a larger table.
* `8e0bc2ce`: Drop the secondary read table. It could not pay for its probes
  and fill calls in real parsers. A stable primary identity plus a validated
  shared-slot path retains the measured four/eight-shape gains and saves the
  table's 32 KiB. There is no longer an explicit four-entry PIC.
* `3a50aa0a`: Restore direct dictionary-prototype entry checks. Acorn's parser
  prototype exceeds 64 methods; the compact-only holder path had sent its
  method reads through the general miss function. Native sample addresses
  identified that dictionary branch. Restore the live key/flags/value check,
  including correct fallback after deletion, entry compaction and descriptor
  changes. Keep ordinary default compact reads as leaf operations.
* `e7bfa933`: Cache own accessor slots with a negative shape identity. Read
  the live accessor and invoke it with the original receiver. A shape change
  invalidates the proof; data caches still return live values directly.
* `e94457e4`: Preserve the existing inlining policy by generating an appropriate
  entry for each compilation context. In a whole module, the own entry is
  small and other cases use a typed tail helper. In the standalone runtime,
  keep hint/prototype paths together: separately compiled JS units cannot
  inline that entry, and extra tails regressed TypeScript. The standalone
  runtime bytes match `e7bfa933` exactly (SHA-256
  `959762f619b39092920c54a20b651e0d13d2f27f80dd48bdef8098db54f6fa4f`).
* `e8f433ac`: Update the existing retention-bound probe to exhaust 32,768
  shapes and verify fallback at the new cap. The final Rust gate caught its
  stale assertion for the old cap; this change affects only the test.

Profiles are directional; exact instruction counts determine acceptance. The
whole-program probe exposed an important distinction: the rejected large read
entry used 74 instructions versus 52 at base, despite improving linked reads.
The final release whole-program probe uses about 42. No Wasmtime inlining thresholds,
performance gates, runners, or adapters were changed.

The common read/store paths allocate nothing. Shape identities are immutable
and never reused. Attribute arrays remain lazy and share immutable prefixes.
Descriptor/reflection APIs retain their observable allocations, and accessors
retain their original receiver. Dictionary and exotic paths remain general
fallbacks. Prototype validity still uses the bounded holder records and coarse
watched epoch from R2.

## Measurements

Release executables were built through `scripts/agent-cargo.sh` in separate
worktree-local target directories. As in the first report, the wrapper's
`test262` profile name inherits `release` via command-line overrides and uses
optimization level 3 for every package. Measurements use immutable executable
copies. The application harness uses identical input hashes, one iteration,
three execution samples and two setup instruction samples. Its setup-subtracted
instruction counts are distinct from cached whole-process peak RSS measured
with `bench/memory/run.py`. RSS excludes compilation and includes allocator
capacity, garbage awaiting collection and file-backed code pages.

Instructions/operation below subtract the empty loop and use two million
iterations and three samples. V8 is the specified Node 26.13.0 `--jitless`.
The complete 19-operation table is in the measurement artifact.

| Operation | Base | Previous R2 | Final | V8 jitless |
| --- | ---: | ---: | ---: | ---: |
| Own read | 83.01 | 80.00 | 77.01 | 53.23 |
| Own write | 187.01 | 172.00 | 178.00 | 81.30 |
| Inherited read | 220.01 | 117.00 | 125.01 | 80.53 |
| Four-shape read | 317.51 | 266.51 | 240.26 | 208.31 |
| Eight-shape read | 271.74 | 289.75 | 243.64 | 230.53 |
| Three-field constructor | 1125.44 | 1281.59 | 1098.59 | 700.42 |
| Map get | 2568.10 | 2675.21 | 2574.21 | 1110.73 |

| Application | Base G instructions | Final G instructions | Change | Peak RSS MiB, base → final |
| --- | ---: | ---: | ---: | ---: |
| app-objects | 0.564 | 0.567 | +0.58% | 37.5 → 37.7 |
| app-mapset | 0.934 | 0.929 | -0.45% | 33.0 → 33.8 |
| tooling-acorn | 6.799 | 6.817 | +0.27% | 126.0 → 124.4 |
| tooling-babel-parser | 8.390 | 8.030 | -4.29% | 127.0 → 127.3 |
| tooling-esprima | 8.450 | 8.391 | -0.70% | 137.6 → 137.5 |
| tooling-uglify | 6.646 | 6.692 | +0.69% | 99.6 → 100.3 |
| tooling-terser | 4.656 | 4.454 | -4.32% | 52.4 → 44.6 |
| tooling-source-map | 5.758 | 5.744 | -0.26% | 45.7 → 46.2 |
| octane-typescript | 18.463 | 18.420 | -0.23% | 111.1 → 112.7 |

All nine applications meet the +1% instruction bar. The largest increase is
Uglify at +0.69%; constructor cost is 2.4% below base.

| Zoo workload | Base G instructions | Final G instructions | Instruction change | Score change | Peak RSS MiB, base → final |
| --- | ---: | ---: | ---: | ---: | ---: |
| raytrace | 1.740 | 1.428 | -17.9% | +18.4% | 25.7 → 25.6 |
| richards | 1.092 | 1.048 | -4.0% | +0.0% | 24.1 → 23.8 |
| navier-stokes | 2.269 | 2.269 | +0.0% | -1.3% | 27.1 → 26.2 |
| deltablue | 1.379 | 1.240 | -10.0% | +6.6% | 24.4 → 24.0 |
| splay | 1.114 | 1.061 | -4.8% | +2.7% | 128.7 → 128.4 |
| crypto | 1.307 | 1.311 | +0.3% | -0.9% | 26.8 → 26.1 |

The exact one-repetition Zoo gate passed with strict 5% score and 15% compile
budgets (default 3% instruction and 2% output budgets also passed). The largest
score drop was 1.3%, compile CPU-time increase 3.9%, and output increase 0.4%;
compile instructions grew about 0.2%. String append scaling was 3.99.
Zoo instructions use the gate's fixed drivers; RSS uses separate one-iteration
fixtures, so their instruction totals are intentionally different.

The first application-passing candidate failed Richards instructions at +6.0%.
That was a real whole-program inlining regression, fixed by `e94457e4`, rather
than accepted as noise. An earlier all-small-entry candidate passed instruction
checks but failed a noisy Navier–Stokes timing score and the application bar.
The final context-specific gate passed every check without a retry.


## Shape pressure and memory

The transition census explains all 1,383 additional TypeScript shapes: the
14,778 default-only transitions exactly match the base. The extra transitions
are attributed ones or descendants of attributed prefixes. Their classes are:

| Last flags | Parent has attributes | Transitions |
| ---: | --- | ---: |
| 0 | no / yes | 2 / 7 |
| 1 | no | 1 |
| 4 | no / yes | 1 / 2 |
| 5 | no / yes | 14 / 600 |
| 7 | yes | 665 |
| 12 | yes | 86 |
| 28 | yes | 5 |

Flags 5 describe non-enumerable writable/configurable data, including prototype
links/methods. Flags 12/28 describe accessors. Default data appended after an
attributed prefix accounts for 665 entries. These are not duplicate ordinary
object transition chains.

The count cap rises from 16,384 to 32,768, while the independent 262,144-word
key/attribute budget and 64-key per-object limit remain. Tables grow on demand.
TypeScript still uses 16,161 shapes and the same 32,768-slot hint array, so the
limit increase adds no allocation for this workload. It now has 16,607 shape
entries of headroom, rather than 223. If a larger program crosses the old cap,
the hint array may grow to 65,536 references; at the new maximum, extra shape
records cost at most 768 KiB and extra hint references 128 KiB. Array headers
remain additional bounded GC storage; metadata words, including attribute
words, retain their separate 1 MiB budget. The census and RSS tables count actual
live storage and resident capacity rather than treating fewer allocations as
proof of lower process memory.

Shape records remain 48 bytes. Sites remain 32 bytes, including independent
primary identity/slot words: eight bytes more per compiled site than the base.
The removed PIC saves 32 KiB of reserved linear
memory. Holder records remain 16 KiB with at most 1,024 retained GC references.
Function property maps and builtin protectors that retain mutable descriptor
identities still use dictionaries, including RegExp instance `lastIndex`.
There are no unbounded new queues, pools or caches.

| Workload | Base shapes | Final shapes | Headroom below 32,768 | Base → final metadata words |
| --- | ---: | ---: | ---: | ---: |
| app-objects | 671 | 1,401 | 31,367 | 1,770 → 5,892 |
| app-mapset | 252 | 979 | 31,789 | 552 → 4,674 |
| tooling-acorn | 819 | 1,614 | 31,154 | 2,162 → 6,656 |
| tooling-babel-parser | 934 | 1,988 | 30,780 | 2,712 → 8,462 |
| tooling-esprima | 1,017 | 1,943 | 30,825 | 2,324 → 7,598 |
| tooling-uglify | 8,977 | 9,758 | 23,010 | 24,339 → 28,773 |
| tooling-terser | 1,590 | 2,421 | 30,347 | 4,590 → 9,248 |
| tooling-source-map | 337 | 1,106 | 31,662 | 728 → 5,064 |
| octane-typescript | 14,778 | 16,161 | 16,607 | 67,029 → 74,899 |
| zoo-raytrace | 401 | 1,128 | 31,640 | 938 → 5,060 |
| zoo-richards | 260 | 1,011 | 31,757 | 572 → 4,814 |
| zoo-navier-stokes | 256 | 983 | 31,785 | 580 → 4,702 |
| zoo-deltablue | 293 | 1,043 | 31,725 | 654 → 4,880 |
| zoo-splay | 252 | 991 | 31,777 | 556 → 4,738 |
| zoo-crypto | 263 | 1,071 | 31,697 | 590 → 5,176 |

TypeScript's post-collection live heap is 1,856,360 → 1,926,288 bytes. Its
additional attribute metadata remains a cost; raising the cap does not claim to
remove those shapes or reduce their live bytes. Its process GC capacity/residency
is 69.1 → 70.1 MiB, and resident linear memories 1.04 → 1.07 MiB. In Terser, GC
capacity/residency is 17.2 → 11.3 MiB. Code/file residency varies between runs.

The census runs each workload, collects the heap, then reads shape globals and
GC layouts. To measure Uglify's reference dynamic compilation, the diagnostic
host was built temporarily with the `328ad430` runtime and lookup lowering,
plus the matching 24-byte site constant required by the later unit host. Both
files were restored byte-for-byte before final builds and gates. Its default
transition count agrees with the candidate's default-only count (8,977).

## Correctness and evidence

The full required Rust/JS gate exited 0: 299 library tests passed (15 ignored),
56 integration tests passed, and all 600 JS cases passed across `default` and
`unoptimized`. The updated shape-cap retention test passed. The exact command
was:

```sh
FERROSCRIPT_JS_VARIANTS=default,unoptimized scripts/agent-cargo.sh test --lib --test js_regressions --test pipeline --test retained --test buffers --test modules --test cli --test benchmark
```

`python3 scripts/agents.py check --path .` and `git diff --check` passed.


New exact-stdout regressions are `shape-dictionary-prototype-sites` and
`shape-accessor-sites`, checked with the specified Node 26.13.0 executable.
They cover large dictionary holders, deletion/compaction, data/getter changes,
missing getters, mutation during a getter, freeze, mixed shapes and receiver
identity. Existing shape/prototype/builtin regressions remain.

The shipping Test262 run covers all the requested Object/Reflect/Proxy/Function/
Array/JSON and object/class/assignment/delete/in/instanceof/super/for-in paths:
35,383 of 35,453 variants pass. The remaining 62 runtime failures, four crashes
and four unsupported cases were already nonpassing in `trunk-status.json`.
String/RegExp/Promise add 7,479 passing variants. The sample passes all 559
variants both with `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1` and without it. Every
run was complete, and a path/mode comparison against the trunk status finds
zero new failures of previously passing variants.

All final evidence is under `target/r2-followup/`: `profile-*`, `op-context`,
`workloads-context`, `memory-context`, `census-final`, `census-zoo`, `gate-context-cap`,
`test262-context-*`, and `perf-context*`. The committed measurement artifact
([JSON](benchmarks/shapes-r2-followup-2026-11-04.json)) contains source identities,
input hashes, the complete operation table, shape
classes, before/after memory, and gate summaries. Shipping Test262 records are
written with `scripts/test262-progress.py record`; the unoptimized sample is
kept in the artifact because the canonical recorder rejects non-shipping runs.

Remaining costs include generic/exotic operations, descriptor API allocations,
bounded suffix rebuilding on deletion/reconfiguration, and conservative global
prototype invalidation. This work does not achieve V8 parity. Future property
changes should measure linked and whole-program execution separately: the
measured inlining cliff shows that either mode alone can hide a regression.
