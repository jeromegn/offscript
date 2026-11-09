# Runtime allocation and strings lane

## Delivered

Current baseline: merge defc2723 (trunk integrated; both lanes’ evidence retained).
The previous string batch is recorded below; current-session receipts use alloc-s6-*. All changes stay in allocation/string helpers; earlier wins remain
in git history. No runtime ABI or unit-format change.

| Commit | Change | Isolated evidence |
| --- | --- | --- |
| e999a21e | Bulk substring copies above four units | RegExp -0.4265%; 5/8/16-unit probes -5.78/-11.96/-24.92% |
| 86bcaeb5 | Share small byte slices within the exact-copy allocation bucket | 10k matches remove 10k allocations / 240–320k live B |
| fc34fd2f | Reuse compact interned names within that same physical-size bound | 10k 71-unit names remove 20k allocations / 1.2M live B |
| d5a3c653 | Skip speculative bytes for leading-wide UTF-16 | 10k results remove 10k temporary arrays; live data unchanged |
| e09babff | Reuse the width probe and seed byte unit zero | Another 0.6–8.7% fewer instructions in width probes |

## Current session: bounded UTF-16 slice sharing

Small wide slices now share their immutable backing only when it occupies the
same eight-byte GC allocation bucket as an exact copy. Narrowable slices retain
the Latin-1 conversion. No new cache, allocation, ABI, or retained-capacity bound.
At 50k held slices, matching source lengths 3/4/7/8/16/31 reduce process
instructions 22.9–31.0%; adjacent nonmatching lengths add 0.16–0.17%.
10k held results remove exactly 10k arrays and 240k (length 3/4) or 320k
(length 7/8) live bytes. Nonmatching lengths 5/9 are unchanged.
The full matrix is effectively flat: 249.5153 -> 249.5060G (-0.0037%);
Splay unchanged, RegExp +0.0089%, page -0.175%, startup -0.030%. Native text
and cwasm sizes are unchanged; portable runtime +31 B. Splay removes 91
arrays with unchanged live bytes; binarytrees allocations/live bytes unchanged.
Whole-module regressions pass both variants; threshold-2 corpus passes both
variants (six interpreter entries / two compiled bodies). No Test262.
Artifacts: alloc-s6-base, alloc-s6-wide-slices, alloc-s6-wide-micro-{before,after},
s6-wide-census under target/runtime-loop-work.

Tiny same-width copies now seed unit zero before the remaining loop (the helper
already proves count > 0). Four-unit byte/wide probes improve 0.55/0.45%; Splay
-0.017%, RegExp -0.012%, native text/cwasm unchanged. Allocation paths unchanged.
Rejected: a bounded literal-copy cache improves 32–128-unit probes 11–44% but
regresses short copies and Splay +0.40%; prototype removed.

## Previous batch: fixed-work instructions

Own binaries, runtimes prepared untimed, unit caches primed; two counts on
CPUs 20–29. All 15 Zoo scripts (17 scores), three PLB kernels, page/startup
complete. Host is shared. Full matrix and top 50: [runtime-perf.md](runtime-perf.md).

| Workload | Own baseline G | Final fast G | Isolated change | Release/main change |
| --- | ---: | ---: | ---: | ---: |
| gbemu | 9.411910 | 9.411907 | -0.000% | -3.469% |
| regexp | 4.416642 | 4.394414 | -0.503% | -1.556% |
| splay | 4.983154 | 4.983741 | +0.012% | +3.844% |
| page | 0.447867 | 0.447741 | -0.028% | -0.844% |
| startup | 0.026887 | 0.026845 | -0.157% | +0.325% |
| Aggregate | 252.152750 | 252.131031 | -0.00861% | -6.466% |

The isolated aggregate is effectively flat. Release/main includes inherited
changes (frozen main CLI SHA256 prefix 7093ff1356d68339). Page tiering is
scheduler-sensitive; sub-percent page changes are not established speed wins.
Final runtime Wasm/native text match iteration/release, as do all 20 common
unit Wasm files and 38 native unit text sections. Native text 8,589,312 B and
cwasm 12,272,208 B stay unchanged; portable Wasm +165 B to 1,572,445 B.

## Allocation and memory

Separate whole-module censuses count allocation operators and live objects
after GC; benchmark RSS comes from normal, uninstrumented CLI processes.
10k small matching slices remove one 24/32-byte backing each. 10k padded
six-unit keys remove two allocations / 56 B each; 71-unit names remove two /
120 B each. Width-32 static slices remove a temporary 48-byte array each.
The final load-reuse change keeps focused wide/late-wide allocation/live totals
unchanged. Splay remains about 5.1299M allocations / 340,608 live B (17-allocation
diagnostic variation); binarytrees remains 347,350 / 239,240. Page stays near
114,990 allocations / 2.897 MB live, with 8 B diagnostic variation.

Five alternating runs, ready runtime and warm units, CPU 28; corrected small
spawnrss parent, median RSS/faults. Each row isolates its corresponding helper.

| Held workload | RSS KiB before / after | Faults before / after |
| --- | ---: | ---: |
| small-3 | 41884 / 32616 | 6195 / 4969 |
| small-13 | 43020 / 32728 | 6450 / 4971 |
| name-wide-72 | 62644 / 48164 | 12325 / 7188 |
| name-wide-128 | 74332 / 49036 | 15271 / 7193 |
| wide-held-512 | 50400 / 44612 | 7682 / 6788 |

Those focus results precede only the final load reuse, whose allocation paths
are unchanged. Standard-workload fixed memory remains effectively flat. The
matching-profile page samples were 63,836 -> 63,892 KiB private; final release
versus main, default ready cache and cold units, sampled page private peaks
are 62,908 -> 64,928 KiB (least of five); this ~2 MiB difference is noisy.

## Tradeoffs, preparation and QuickJS

At 100k held matching small slices, instructions fall 4.1–6.4%; nonmatching
small slices add 0.1–0.2%. Interned-name probes (five counts, 50k objects):
ASCII 71 units -0.25%, wide 71 units +2.35%, wide 127 units -16.64%. GC host
work explains the wide-71 tradeoff despite fewer allocations; adjacent
nonmatching names add 0.3–0.5%. Standard matrix behavior stays flat.
Combined UTF-16 changes save about 9–56% for leading-wide static slices and
up to 6.3% for late-wide; ASCII length two is flat, length 512 improves 3.7%.
Native inspection: copy loops lose stack reloads, byte loop 24 -> 23 assembly
lines and wide loop 20 -> 18; helper text grows 18 B within unchanged pages.

Three ready-runtime preparation counts versus frozen main:
* startup: 0.060984 -> 0.061042G (+0.095%).
* base: 0.933392 -> 0.933630G (+0.025%).
* typescript: 1.351620 -> 1.351399G (-0.016%).

Final instruction head-to-head, three runs on CPU 28; least RSS, median faults.
Runtime ready, page units cold. The first cold-page attempt included a runtime
compile and was discarded; these rows explicitly prime the runtime untimed.

| Workload | Instructions G F / Q | RSS MiB F / Q | Faults F / Q |
| --- | ---: | ---: | ---: |
| base | 0.9335 / 1.6175 | 59.2 / 35.0 | 9936 / 8558 |
| typescript | 1.3518 / 2.2924 | 80.8 / 66.2 | 17018 / 16594 |
| page | 1.1486 / 1.6570 | 65.5 / 35.0 | 11335 / 8607 |

Seven-run wall medians on leased CPU 15: page 0.166s F / 0.196s Q.
Shared-host timing is unstable; the prior QuickJS 0.155s remains relevant.
Zoo scores and version labels are in runtime-perf.md. Timed Zlib was stopped
after multi-minute sampling; its full fixed-work instruction count passes.
Gameboy initially looked -12.6%; final repeat versus main is +3.54%, Box2D
+0.40%. Identical own-baseline Gameboy runs ranged 3,091–8,230; no causal
wall-speed regression is established. Own Richards repeat -0.05%, Mandreel +2.35%.

## Correctness, audit and remaining work

Final code: 474 lib tests pass / 22 ignored; eight focused whole-module variants,
eight encode-checked threshold-2 cases and eight independently linked inf cases
pass. Counter coverage is 19/20: spectral-norm lacks diagnostic SharedArrayBuffer
support; its ordinary CLI run passes. Generated dynamic-unit-local entries are
lower bounds. No Test262 run. agents.py check and diff check pass.

Sharing retains no larger physical backing than an exact copy. Owners append
beyond existing string lengths; views never gain ownership. Interned primitive
identity is unobservable; exact names keep their old early return. General
width/retention/copy fallbacks remain. No new cache, root, host crossing, or
unbounded retention. Late-wide input still allocates speculative byte storage.

The QuickJS RSS/fault target remains open. Binarytrees still allocates a
24-byte two-reference backing per node; inline fields need a coordinated
layout/property-access design (estimated net 16 B/node traffic saving, not a
resident-memory result). Fixed runtime/code residency and GC policy remain
larger levers than the uncommon string paths improved here. Earlier broad
empty pooling and smaller array capacities regressed page/append workloads.

Artifacts are under target/runtime-loop-work/alloc-* and the immutable binaries
recorded in results.json. No stash, push, protected-file edit or extra merge.
