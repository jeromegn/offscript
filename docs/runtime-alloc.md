# Runtime allocation and strings lane

Baseline: merge defc2723; trunk conflict in runtime-perf.md resolved by preserving
both lanes' evidence. Earlier lane wins remain in git history. No ABI/unit-format
change, Test262, stash, push, or protected-file edit.

## Commits and isolated effects

| Commit | Change | Evidence |
| --- | --- | --- |
| f4d25ea1 | Share wide slices within the exact-copy allocation bucket | Matching held probes -22.9–31.0%; 10k results remove 10k arrays / 240–320k live B |
| 0041d904 | Seed unit zero of tiny same-width copies | Four-unit byte/wide probes -0.55/-0.45%; no allocation change |
| 9d38f25b | Advance literal-copy source; conditional backedge | Splay -0.214%, RegExp -0.046%; 8–129-unit probes -0.29–3.12% |
| 139bff3e | Stop width scans after a leading wide unit | 2/8/16/31-unit probes -1.45/-6.12/-11.69/-20.47%; narrowable/late-wide -0.27–0.51% |
| 5fa76e67 | Skip empty array-growth copies | Empty literal first push -0.77%; numeric new Array first push -1.25%; 128 elements flat |
| 0c57ca29 | Nest literal-key count guards | Binarytrees -1.026%, Splay -0.195%; 1–4-field probes -0.28–1.25%, 5/6 fields flat |

## Full matrix and release evidence

Own baseline/final runtime-loop hosts: de7bcdc2ecd291c4/d76b8b3775a73593.
Verified release CLI: a9f72ab2021e4cf5. Runtime prepared untimed; warm units;
three exact instruction counts, parallel CPUs 20–29, shared host.

| Workload | Own baseline G | Final fast G | Isolated change | Release/frozen-main change |
| --- | ---: | ---: | ---: | ---: |
| Splay | 4.983541 | 4.961187 | -0.449% | -1.529% |
| Binarytrees10 | 0.158346 | 0.156706 | -1.036% | -1.062% |
| RegExp | 4.393891 | 4.391729 | -0.049% | -0.555% |
| PDF.js | 3.907819 | 3.904653 | -0.081% | -0.144% |
| Page | 0.448016 | 0.450492 | +0.553% | -0.847% |
| Startup | 0.026862 | 0.026855 | -0.023% | -0.084% |
| All 20 cases | 249.515283 | 249.488547 | -0.0107% | -0.0246% |

Frozen final main CLI is 3b5e5455b04111f5; historical main 7093ff1356d68339
also remains in receipts. Main probes changed during the session, so release/main
includes inherited differences. Historical-main aggregate improves 7.468%.
Page tier scheduling varies. Nine alternating leased-CPU-14 warm runs repeat
450.645 -> 450.576M instructions (-0.015%); no isolated page speed win is
established. A second nine-run set repeats 445.454 ->
445.444M instructions (-0.002%); cycles 220.244 -> 220.814M
(+0.26%). First-set cycles were +2.78%; shared-host cycles are noisy.
Full 20-row matrix, top 50 with entry lower bounds, and six setup-subtracted
Zoo instruction kernels are in runtime-perf.md. No kernel regression over 0.03%.

Runtime Wasm and native text match fast/release, as do all 20 common unit Wasm
files and 38 native unit text sections. Text/cwasm +4,096 B from session start,
to 8,577,024 / 12,259,920 B; raw runtime +94 B to 1,572,590 B. Tiny copies grow
their helper 205 B; literal guard nesting changes only branch destinations.

Large binarytrees input 18 confirms the object guard effect: two ready-runtime,
warm-unit counts on CPUs 27/28 measure 73.574296 -> 72.754292G instructions
(-1.115%); allocation policy is unchanged. Raw data: alloc-s6-binarytrees18-*.

## Allocation, memory and ownership

Final whole-module diagnostic censuses count allocation operators separately
from ordinary CLI memory measurements. 10k held results:

| Source | Allocations before / final | Live B before / final |
| --- | ---: | ---: |
| Wide length 3 | 46,488 / 36,488 | 842,584 / 602,584 |
| Wide length 7 | 46,488 / 36,488 | 922,592 / 602,592 |
| Binarytrees10 | 347,350 / 347,350 | 239,240 / 239,240 |
| Page | 114,990 / 114,990 | 2,897,264 / 2,897,256 |
| Splay | 5,129,891 / 5,129,927 | 340,608 / 340,608 |

Splay's timing-dependent census varies: an earlier slice-only count was
5,129,800. No stable standard-workload allocation reduction is claimed; its
live bytes are unchanged. Nonmatching wide lengths 5/9 also retain their counts.

200k held slices, five alternating ready-runtime/warm-unit runs on CPU 28,
median RSS KiB / process faults (normal CLI, small spawnrss parent):

| Wide source | RSS before / final | Faults before / final |
| --- | ---: | ---: |
| 3 | 38,344 / 33,988 | 6,170 / 4,893 |
| 7 | 39,156 / 34,116 | 6,420 / 4,897 |
| 9 (nonmatching) | 39,176 / 40,268 | 6,421 / 6,413 |

The matched memory reductions are about 4.3–4.9 MiB; unmatched RSS is noise.
Cold-page sampled private peaks, least of five: own fast 65,372 -> 65,808 KiB;
release/reference 63,664 -> 63,232 KiB. These do not establish a broad RSS win.

Wide sharing first proves narrowing cannot apply and bounds the backing to the
exact copy's physical eight-byte bucket. Views never own append capacity; owners
write after existing units. General width/retention fallbacks remain. Other
changes preserve allocation paths, copied bytes and capacity policies. No new
roots, caches, host crossings or unbounded retention. The existing four-slot
array growth policy can retain up to 16 bytes beyond the exact GC allocation
bucket (16-byte array header / eight-byte alignment); smaller buckets previously
hurt append/page performance. Memory-copy source addresses
wrap as i32 as before; GC-array and linear-memory bounds stay checked.

## Preparation and QuickJS

Three ready-runtime Bowser preparation counts, frozen probe a11343bd9b4fa00e:
startup 0.061031 -> 0.061048G; base 0.933547 -> 0.933491G; TypeScript
1.351825 -> 1.351573G. Changes are within 0.03%; RSS varies about 3 MiB.

Direct three-run head-to-head, CPU 28, ready runtimes, page units cold:

| Workload | Instructions G F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| Base preparation | 0.9334 / 1.6175 | 56.5 / 34.9 | 9,925 / 8,557 |
| TypeScript preparation | 1.3513 / 2.2924 | 77.8 / 66.2 | 17,151 / 16,593 |
| Page | 1.1529 / 1.6570 | 65.1 / 35.0 | 11,345 / 8,606 |

Seven-run wall medians, leased CPU 14: page 153/177 ms F/Q; base preparation
121/154 ms; TypeScript preparation 192/236 ms. Shared-host timing varies; the
prior QuickJS page 155 ms remains relevant. RSS/fault targets remain open.

## Validation and remaining costs

474 lib tests pass / 22 ignored. Whole-module selections: 82 array variants,
34 literal variants, plus focused string variants all pass. Final encode-checked
tier-0 selection: 20 cases at threshold 2 (558 entries / 238 compiled bodies),
and 20 at inf (65,406 entries / no compiled bodies), all pass. Helper entry
coverage is 19/20; diagnostic spectral-norm lacks SharedArrayBuffer support;
its ordinary CLI run passes. agents.py check and diff check pass. No Test262.

Rejected: a bounded second-use literal-copy cache regresses Splay 0.40% and short
copies 1–3%; an advancing-destination loop regresses wide copies 0.4–3.2%.
Both were removed. An early release benchmark used the previous binary before
a queued build completed; those stale-release numbers are discarded.

Binarytrees still pays for a 24-byte two-reference backing per node. Inline
fields require coordinated layout/property-access work (estimated net 16 B/node
traffic saving, not an RSS result). Fixed runtime/code residency and GC policy
remain larger memory levers. Late-wide memory strings still allocate speculative
bytes. Earlier broad pooling and smaller capacities hurt page/append workloads.
All artifacts are under target/runtime-loop-work/{alloc-s6-*,s6-*}; raw receipts
record immutable binaries and hashes. Final wall scores (16/17; timed Zlib omitted after prior stalls) are in
runtime-perf.md. All six primary Zoo instruction kernels pass; Splay -1.27%.
