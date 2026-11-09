# Function-call runtime lane

## Method and baseline

Base branch: d1a48315; labelled main: ferroscript-main-9ac4339f.
Use `scripts/runtime-loop.sh --label NAME`; it builds through agent-cargo,
precompiles the native CLI runtime, primes units, then measures the 20-workload
matrix concurrently on CPUs 20–29. Instructions are exact perf stat counts;
helper self instructions are instruction-event samples, not call counts.
Shared host: no wall-time claim. Raw results: target/runtime-loop-work/.

`python3 bench/workloads/runtime-calls/driver.py --out target/runtime-calls/drivers`
emits small fixed-work drivers. Each scalar/escaping driver makes 200,000 calls;
method/construction drivers make 100,000. Prime each runtime and script before
`taskset -c 20 perf stat -e instructions:u,page-faults -- CLI run DRIVER`.
Dynamic array-selected callees exercise scalar dispatch rather than named-call
specialization. An escaping callee returns its arguments object. Merely reading
a fifth formal does not force array allocation: wide_calls specializes that too.

Baseline family self instructions across the matrix (millions): scalar_split
5,019; scalar0 1,039; scalar1 625; scalar 589; scalar3 518; scalar2 305;
scalar_function_call 317; scalar_fallback 222; new_instance 204; new_scope 37.
The complete baseline top 50 is in target/runtime-loop-work/calls-before/report.md.

## Changes

### Initialize fallback arguments at allocation

Scalar fallback formerly allocated a null-filled JSArgs, tested the count four
times, and array.set each supplied value. Dispatch on count now uses
array.new_fixed for 1–4 arguments. Zero retains create_arguments_0; counts above
four keep the general fresh array. Every nonempty array remains independent.
No pooling, retention, extra arrays or copies; layout/allocation count unchanged.

Median whole-process instructions, three warm repetitions, before -> after:

| Driver | Before M | After M | Saved/call |
| --- | ---: | ---: | ---: |
| escaping0 | 614.858 | 615.227 | -1.8 |
| escaping1 | 697.565 | 688.539 | 45.1 |
| escaping2 | 726.777 | 714.741 | 60.2 |
| escaping3 | 756.150 | 741.117 | 75.2 |
| escaping4 | 785.552 | 767.522 | 90.2 |

These include argument-object creation, loop and callee lookup. Inputs and JSON:
calls-escape-before / calls-escape-fixed under target/runtime-loop-work.
Zero trades ~2 instructions for the fixed-size dispatch; ordinary scalar bodies
are unchanged. The initial fifth-formal microbenchmark did not allocate and is
excluded from claims about fallback savings.

| Matrix workload | Main G | Before G | After G | Change |
| --- | ---: | ---: | ---: | ---: |
| pdfjs | 3.89356 | 3.95548 | 3.93368 | -0.55% |
| raytrace | 1.57625 | 1.53013 | 1.51400 | -1.05% |
| typescript | 17.69078 | 17.70329 | 17.70072 | -0.015% |
| page (warm tiered units) | 0.27025 | 0.44352 | 0.44346 | -0.014% |
| startup | 0.03716 | 0.02694 | 0.02690 | -0.17% |
| all 20 |  | 277.06819 | 277.01891 | -0.018% |

Main deltas include inherited changes. Warm tiered page has an inherited
regression versus old main; this change is flat there. Native runtime text stays
8,589,312 bytes; portable Wasm grows 44 bytes; serialized native image grows one
4-KiB page. No resident-memory improvement claimed.

Validation: new scalar-fallback-argument-storage regression in default and
unoptimized modes; 14 related argument/call regressions in both modes pass.
Encode-checked linked tier-0 selection: 8 cases, threshold 2, 160 interpreter
entries and 78 promotions, no failures. A corrected focused invocation repeats
successfully (cached units). An initial misplaced libtest filter ran unrelated
ignored developer probes too; those results are excluded. The wrapper needs
`test --lib -- tier0_js_corpus --ignored --nocapture`.
Cold page (five repetitions, runtime ready, script units cold): faults
11,524 -> 11,497 median; least RSS 65.9 -> 67.0 MiB, noise-sized. CPU 20,
iteration binaries; memory/fault measurements only. Release equivalence and
final batch checks follow below.

### Split ordinary numeric returns without testing private tags

fs_call_scalar_split now tests a boxed Number directly. Ordinary scalar bodies'
numeric-return adapters materialize private tags before returning; guarded direct
numeric calls still use the original tagged splitter. No new allocation, copy,
cache or retention. The named identity-return driver makes 200,000 calls:
95.909M -> 92.509M instructions (five medians), saving 17 instructions/call,
3.55% of this driver. The earlier array-selected numeric driver did not reach
scalar_split and is excluded from this result.

Second-step matrix: Mandreel 61.61873 -> 61.40886G (-0.341%), DeltaBlue
1.47848 -> 1.47234G (-0.415%), PDF.js 3.93368 -> 3.92897G (-0.120%). Warm
page 0.44346 -> 0.44427G (+0.182%); startup +0.028%, within small-process noise.
Sampled scalar_split self instructions fall 26.7%; sampling is not an exact
per-call count. Native helper disassembly shrinks 757 -> 706 bytes; it retains
its 144-byte frame and register/root spills. Whole runtime text remains
8,589,312 bytes; portable Wasm grows 35 bytes.

Validation: 8 focused JS regression cases pass in both options. Encode-checked
linked corpus: threshold 2, 8 cases, 144 entries and 68 promotions; threshold inf,
8 cases, 7,914 entries; all pass. The ordinary-numeric-call-results regression
checks boxed/undefined/null/boolean/string/object results, signed zero, exceptions,
reentrant calls, reassigned numeric-entry functions, bound functions and proxies.

### Small-arity split-return entry points

The existing scalar0..3 padding adapters now also have split-return variants;
late cleanup uses them only with a matching signature and constant null padding.
Unknown counts and metadata keep the full entry. Numeric arity 0/1/2/3 drivers
save 16/19/15/11 instructions per call (five warm medians, 200,000 calls).
Mandreel 61.40886 -> 61.11166G (-0.484%), DeltaBlue -0.390%, PDF.js -0.137%,
warm tiered page -1.286%; all 20 workloads 276.79417 -> 276.46107G (-0.120%).
Runtime text grows 4,096 bytes (0.048%) and portable Wasm 294 bytes. The ordinary
numeric-call regression now covers all five arities; 8 focused JS cases pass.

### Unmapped arguments retain a realm intrinsic, not their callee closure

Unmapped arguments formerly retained current_function just to recover its realm
at lazy reflection. They now retain that realm's existing %ThrowTypeError%
Function; mapped arguments keep their observable callee. Field layout, object
identity, descriptors and realm switching are unchanged. No new allocation or
copy. The retained-closures driver keeps 256 strict arguments objects whose
callees captured 64-KiB buffers. Before -> final, runtime ready, warm units:

| Metric | Before | Final |
| --- | ---: | ---: |
| Live guest heap after full GC | 17,205,064 B | 354,024 B |
| Least peak RSS, five runs | 49.98 MiB | 30.36 MiB |
| Median process faults, five runs | 6,590 | 1,639 |
| Median instructions, three runs | 44.934M | 37.085M |

CPU 20, shared host. Census uses the existing exact ignored gc_census_probe under
standard unit slots; separate process metrics use the iteration CLI. This is a
retention workload, not a general page-memory claim. The matrix is flat (+0.002%).
Mapped arguments pay a small branch; their callee remains observable. Twelve JS
regression cases pass, plus all four Rust realm tests, including foreign-realm
arguments reflection. Full library and final release checks follow below.

Rejected receiver short-circuit experiment: +1–4 instructions/call and +1.3% warm
page despite fewer source-level tests. Reverted; no receiver-selection change.

### Share empty observable-arguments snapshots

Empty arguments objects use create_arguments_0 instead of allocating a dynamic
zero-length JSArgs and copying zero elements. The object/map stays per-call;
index additions and descriptor mutations remain independent. No new roots.
Escaping0: 615.833M -> 599.425M instructions (three medians, 200,000 calls),
saving 82 instructions and one GC array allocation per object. Nonempty snapshots
pay ~3 instructions; the matrix is flat (page +0.004%, Raytrace +0.001%). Native
text/image size is unchanged. Twelve JS cases and encode-checked tier-0 pass.
