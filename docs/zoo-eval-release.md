# Native lazy eval: release measurements

At `06762ea7`, `target/release/ferroscript`, native lazy eval stays opt-in:
`FERROSCRIPT_LAZY_EVAL=1 FERROSCRIPT_LAZY_BATCH_BYTES=1`, without `--lazy`.
The existing implementation is described in [native-lazy-eval.md](native-lazy-eval.md).
No execution-policy or compiler defaults changed; the unit format is unchanged.

## Equivalent work

Three interleaved repetitions, one compiler/Rayon thread, CPU 24. Each
binary/configuration's runtime and top-level script cache were primed untimed.
Dynamic eval source still changes on each iteration and misses its unit cache.
Instructions subtract a zero-eval driver from one Closure+jQuery pair; RSS and
faults cover the whole fixed-pair process. Instructions are medians, RSS is the
least peak from spawnrss, faults are medians. The shared host was busy; these
instruction/fault/RSS measurements require no quiet-core lock. No unquiet wall
or cycle result is used as speed evidence.

| Release CLI | Net instructions, G | Peak MiB | Minor faults |
| --- | ---: | ---: | ---: |
| Frozen main `8b7618cf` | 5.236174 | 96.1 | 17,330 |
| Candidate, flag off | 5.187979 | 98.0 | 17,385 |
| Candidate, flag on | 3.452903 | 76.0 | 11,141 |
| Zoo's exact QuickJS-NG | 0.107204 | 4.7 | 648 |

Matched flag off/on: **33.44% fewer instructions, 22.49% lower peak RSS,
35.92% fewer faults**. Against the frozen main probe: 34.06%, 20.96% and
35.71%, respectively. The candidate's small eager/main difference is not
attributed to this flag. Lazy still uses **32.2 times** QuickJS's instructions.
Compilation is included for the dynamic units; runtime compilation is excluded.
These are release-versus-release results, replacing the earlier cross-profile
comparison in the lane handoff.

## Scores and first use

CPU 14 with both host measurement locks, three interleaved CodeLoad runs:
median **364 eager, 524 lazy, 19,648 QuickJS-NG**. Lazy/eager is **1.44**;
lazy/QuickJS is **0.0267**. The host is shared and score ranges are wide:
eager 275–368, lazy 420–606, QuickJS 9,341–19,719. Fixed-work instructions
provide the stronger evidence. The full 17-score comparison is in
[zoo-perf.md](zoo-perf.md).

Five interleaved first-use runs under the same locks; Date.now millisecond
resolution, diagnostics disabled, equal fixture results:

| Operation, ms | Eager | Lazy |
| --- | ---: | ---: |
| Eval create, unused 350-operation body | 37 | 10 |
| That body's first call | 0 | 29 |
| Function constructor create | 25 | 24 |
| Function constructor first call | 0 | 0 |
| First Closure load | 41 | 28 |
| First jQuery load | 437 | 331 |

Deferral moves work from creation to first call. Function stays eager. The
Closure/jQuery rows include eval compilation and the calls their setup makes.

## Remaining compiler cost

An instruction-sampled profile (`perf record -e instructions:u -c 1000000
--call-graph dwarf,4096 --user-callchains`, CPU 24) runs 16 unique pairs.
Symbol self-instruction shares, with register allocation classified separately:

| Compiler area | Eager main | Lazy candidate |
| --- | ---: | ---: |
| Cranelift code generation | 28.88% | 22.44% |
| regalloc2 | 28.21% | 23.95% |
| Cranelift frontend/safepoints | 5.08% | 2.56% |

Sampling is approximate and includes process preparation. The eager profile
uses frozen main; the lazy profile uses the release candidate. Folding/linker
aliases can name Pulley implementations of shared compiler routines; this does
not show guest Pulley execution. Register allocation remains the largest
individual area. Safepoint work is now a smaller target than native compilation
and repeated per-module frontend work.

A separate verbose trace emitted two eval roots and 45 first-call native
batches. Reported nested CPU totals: 253.1 ms batch translation (including
101.2 ms passes, 44.2 ms tables/protocol, 40.2 ms emission), 221.9 ms native
compilation across 47 units, versus 570.4 ms for the entire run. Those
instrumented totals explain the work; they are not latency benchmarks.

The existing `FERROSCRIPT_QUICK_COMPILER=single_pass` diagnostic was measured
without changing defaults, again with a primed runtime and three repetitions:

| Same release CLI | Net instructions, G | Peak MiB | Minor faults |
| --- | ---: | ---: | ---: |
| Eager + single pass | 3.884611 | 88.1 | 13,927 |
| Lazy + single pass | 2.758290 | 65.9 | 8,339 |

Compared with the ordinary quick compiler, single pass reduces instructions
25.12% eager and 20.12% lazy. It still leaves lazy at 25.7 times QuickJS.
Wasmtime does not support that allocator for untrusted code; this is evidence
of register-allocation cost, not a proposed production default.
A safepoint-only tweak cannot close the remaining gap. The next substantial
experiment needs to avoid native compilation of short-lived bodies or reduce
the native module/ABI work; interpretation/tiering defaults require the user's
decision. Ordinary application execution and defaults remain unchanged.

## Reproduction and ownership

Raw drivers, JSON, stdout/stderr, profiles and logs: `target/zoo-release/`.
`measure.py` records fixed work, scores and latency. `quick-measure.py` records
the allocator experiment. All scratch, including TMPDIR, stays in the worktree.

The build wrapper hard-codes `--profile test262`, so `build --release` fails
with duplicate profiles. The release build used its existing `rustc --release
--locked --offline --bin ferroscript` passthrough, under the host build.0 flock,
a 4 GiB systemd memory limit and a four-job budget. No wrapper or profile was
edited; no RUSTC_WRAPPER or CARGO_TARGET_DIR override was supplied.

There is no new retained runtime state in this measurement-only change.
Existing costs remain: one surviving eval closure can retain its eval's whole
source, canonical names live with the runtime, and many small native batches
add compilation/linking work. Lower one-shot peak RSS is not a claim about
steady resident memory or code retention under long-lived consumers.
