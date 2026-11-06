# Script preparation wall time

The arena experiment below was **rejected and reverted**. The branch retains
measurement support only; it does not close the cold preparation gap.

| Source / cold policy | Cycles M | Instructions M | Page faults | Cache misses M | dTLB misses | ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| dom-shim.js / QuickJS-NG | 1.166 | 2.461 | 39 | 0.004 | 191 | 0.304 |
| dom-shim.js / before | 64.478 | 101.499 | 1,709 | 0.461 | 15,031 | 16.322 |
| dom-shim.js / arena experiment | 63.194 | 101.546 | 1,722 | 0.457 | 15,012 | 15.883 |
| base.js / QuickJS-NG | 693.923 | 1587.878 | 7,727 | 0.888 | 116,458 | 150.132 |
| base.js / before | 7148.056 | 8578.685 | 73,894 | 30.603 | 4,515,855 | 1588.903 |
| base.js / arena experiment | 7386.338 | 8581.757 | 77,057 | 30.903 | 4,580,412 | 1637.595 |

| Source / warm worker policy | Cycles M | Instructions M | Page faults | Cache misses M | dTLB misses | ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| dom-shim.js / before | 36.702 | 65.036 | 107 | 0.262 | 4,388 | 7.631 |
| dom-shim.js / arena experiment | 36.027 | 65.107 | 110 | 0.268 | 5,652 | 7.627 |
| base.js / before | 7412.127 | 8553.286 | 14,875 | 30.242 | 4,601,270 | 1514.727 |
| base.js / arena experiment | 7300.378 | 8541.330 | 11,972 | 29.584 | 4,539,508 | 1499.479 |

## Method and limits

Three fresh-process samples per row, medians; CPU 2, serial measurements.
Reference/candidate alternate within each repetition, reversing their order
on alternate repetitions. Source sizes: 9,395 and 2,658,706 bytes. Fixed
runtime, Wasmtime engines, source reads and optional warm-up are outside the
acknowledged perf window. Each sample gets a fresh cache containing only the
seed's runtime files. Compiler and Rayon thread counts are one.

Ferroscript rows measure `tier0_prepare SOURCE frontend`: independent snapshot,
cache-key material and unit preparation, excluding Wasmtime native compilation,
linking and script execution. Configuration is `bowser`, quick units enabled.
QuickJS is `/data/ferro-agents/probes/tier0-qjs-compile`, compile-only.
Events are `cycles:u,instructions:u,page-faults,cache-misses:u,dTLB-load-misses:u`;
perf reports the fault event as `page-faults:u`. These are user-space cycle and
instruction counts, not kernel fault-handler work. Events reported 100% running.

Build: `scripts/agent-cargo.sh build --example tier0_prepare`. The mandated
agent profile optimizes host dependencies but leaves JAWSM at opt-level 0.
These absolute totals therefore differ from the optimized preparation figures
in the lane brief. The example uses the system allocator; the CLI installs
jemalloc. No allocator backend was changed. Shared-host memory bandwidth and
frequency still vary despite reserving CPU 2 from agent builds. Earlier
unpaired runs varied substantially and are not the acceptance comparison.

`PROBE_WARM_PREPARE=1` prepares the same independent script once before starting
observers, then measures a new preparation on the persistent compiler worker.
It does not reuse a compiled unit. The default remains source-cold.

## Findings and rejected changes

Cold base preparation is 10.3x QuickJS cycles and 5.4x instructions in this
profile. The paired arena experiment increased cold base cycles **3.3%** and
wall time **3.1%**, with instructions effectively unchanged (+0.036%). It
reduced warm base cycles 1.5% and instructions 0.14%. That is insufficient to
justify a cold regression and increased retained memory.

Baseline isolated base windows, measured separately on CPU 2:

| Window | Cycles M | Instructions M | Faults | Cache misses | dTLB misses |
| --- | ---: | ---: | ---: | ---: | ---: |
| oxc parse | 141.271 | 348.981 | 10,910 | 114,174 | 29,680 |
| oxc scopes | 213.337 | 233.514 | 3,442 | 928,376 | 44,010 |

The catalog AST arena uses 45,022,312 bytes for base.js. Reserving 24 source
bytes per source byte produced a 63,811,520-byte single chunk. Reservation
alone did not remove first-touch faults: an exploratory comparison gave
6.624G -> 6.754G cycles and 8.587G -> 8.586G instructions for cold preparation.
The initial 8x reservation likewise did not reduce parse faults.

Resetting an ordinary growing oxc arena keeps only its largest chunk. Reuse
without initial sizing made the next parse grow/fault again: warm parse faults
were 8,073 versus 3,289 in its exploratory reference. The final paired
experiment combined initial sizing for sources >=64 KiB with thread-local
reuse. Owned catalogs left the arena; an RAII lease reset it on success,
early error or unwind, supported nested leases, capped retention at 64 MiB,
and trimmed disproportionate capacity before small scripts.

This eliminated warm base parse faults (3,117 -> 0), with cycles
134.089M -> 128.883M and instructions 348.953M -> 348.941M. Parse wall time
fell 32.301 -> 26.109 ms. It did not translate into a worthwhile cold-unit win.

Whole-process cold base peak RSS (`time -v`, including fixed setup and linking)
was 464,760 -> 535,784 KiB: **+69.4 MiB / +15.3%**. This is one sample per
binary, not a phase-local live-data measurement. Independently of RSS noise,
the retained chunk was 60.9 MiB per base compiler thread, up to 128 MiB across
the two idle unit workers. Temporary AST data was reset, but its backing pages
remained owned. Fewer allocations/faults did not mean less resident memory.
All arena runtime changes were reverted.

`perf record -e cycles:u -c 1000000 --call-graph dwarf,8192 --user-callchains`
used the same acknowledged frontend window. Kernel callchains were denied;
explicit user-only callchains worked. Baseline base leaf samples: memmove
4.82%, memcmp 3.77%, `_int_malloc` 3.43%. QuickJS is dominated by tokenization,
label/variable resolution and atom operations. Sparse small-script samples
cannot support a detailed ranking. Unwinding was incomplete for many copies,
so assigning all memmove samples to the parser would be unsupported.

The remaining gap includes semantic hash tables, native IR/name allocation,
copies and fixed worker/runtime metadata. Arena reuse does not remove those
costs. Re-profile after the no-Boa/front-end lanes merge, under an optimized
JAWSM profile, before designing broader allocation caches or a preparser.

## Retained deliverable and checks

`prepare-measure.py --events` preserves the `instructions` field and adds a
`counters` map. It requires `instructions:u`, preserving existing summaries.
Example additional arguments: `--cpu 2 --repetitions 3 --phases frontend
--details --events cycles:u,instructions:u,page-faults,cache-misses:u,dTLB-load-misses:u`.
Set `PROBE_WARM_PREPARE=1` for the optional warm-worker comparison. Sampling
also needs `-D -1 --control fifo:CTL,ACK` and the existing `PROBE_PERF_CTL` /
`PROBE_PERF_ACK` protocol to restrict recording to preparation.

Experimental checks passed: two arena lifetime/retention tests; filtered
`tier0-boundaries,tier0-lazy-parse` corpus at threshold 2, both compiler variants
(4 cases, 78 interpreter entries, 62 compilations, no failures). Emitted unit
sizes stayed 12,187 / 3,622,621 bytes, native entry 4,096 bytes. Runtime changes
and their tests were then removed. The retained counter driver was checked
against QuickJS: all five counters and the legacy instructions field agree.
`git diff --check` and `scripts/agents.py check --path .` pass.

Integrator Test262 selections: `language/statements/function` and
`language/expressions/arrow-function`. No checkpoint gates were run here.
