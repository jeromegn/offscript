# Literal-zero coercion in tier 0

The eval-only policy remains opt-in. This follow-up to
[the completed policy](eval-tier0-policy.md) reduces interpreter work in
`value | 0`; it changes no execution-policy defaults.

## Cost and semantics

A sampled zlib profile puts 11.34% of background-run instructions in
`fs_tier0_loop`, versus 2.85% with synchronous promotion. These are approximate
self shares, not an attribution of the whole asynchronous penalty. Active
frames cannot switch to native code; their bytecode dispatch remains work.

The emitter replaces a temporary-register store, numeric zero literal and
binary OR with one accumulator opcode. Each eligible expression saves 14
bytecode bytes and three dispatches become one. The Number case uses the
existing `fs_number_int32`; other values use the ordinary bitwise helper.
Only a literal zero, optionally parenthesized, qualifies. Computed RHS effects
still precede coercion. BigInt mixing, Symbols, throwing conversions, signed
zero and source reflection retain their original semantics.

No cache, map, wrapper, payload copy or persistent root is added. A temporary
register and zero materialization disappear. Optimized runtimes can already
share small Number boxes, so this is not a claim of one fewer allocation per
operation or lower resident memory. Unit identity advances to v18 because the
bytecode ABI gains an opcode; old serialized lazy units are invalidated.

## Release evidence

Own release before/after, labelled main `7f7a0309`, exact published Zoo
QuickJS-NG. Exact binaries/configurations prime runtimes untimed. Cold removes
script units while retaining runtime artifacts; warm also primes script units.
One compiler and worker. Counts use CPU 24 without a wall-time lock. Host is
shared. Every instruction cell below is a three-sample median, G instructions.
CodeLoad subtracts setup-only from one Closure+jQuery pair; other fixed cases
include process preparation. The microcase invokes one dynamically constructed
100,000-iteration coercion loop, so its active frame remains interpreted.

| Fixed workload | Before | After | Change | QuickJS |
| --- | ---: | ---: | ---: | ---: |
| Coercion loop, flag, cold | 0.280407 | 0.264294 | -5.75% | 0.059969 |
| Coercion loop, flag, warm | 0.202199 | 0.185989 | -8.02% | 0.059969 |
| CodeLoad, flag, cold | 0.237548 | 0.237154 | -0.17% | 0.107203 |
| CodeLoad, flag, warm | 0.276397 | 0.275677 | -0.26% | 0.107196 |
| Gameboy, eager, warm | 9.083603 | 9.083696 | +0.0010% | 6.027064 |
| Gameboy, flag, warm | 9.299842 | 9.299899 | +0.0006% | 6.027064 |
| zlib, eager, warm | 133.074928 | 133.065596 | -0.007% | 86.731742 |
| zlib, flag, background | 159.894406 | 153.000995 | -4.31% observed | 86.731742 |
| zlib, flag, synchronous | 126.321368 | 125.786820 | -0.42% | — |
| zlib, flag, deterministic worker | 131.105279 | 130.186804 | -0.70% | — |

Background zlib ranges are 151.643–163.982G before and 149.264–153.019G after.
Publication timing depends on scheduling; concurrent own instruction studies
and host activity can change interpreted work. Thus its 4.31% median drop is
not an isolated causal gain. The synchronous/deterministic controls establish
smaller repeatable savings. Gameboy's flag still costs about 2.38% versus eager;
normal-background zlib still costs about 15% more. Keep eval tier 0 opt-in.

The six Zoo gate-style fixed drivers subtract setup from execution, two
interleaved repetitions on CPU 27. All twelve before/after Wasm modules are
byte-identical. Largest instruction increase is 0.00056%; largest decrease
0.00657%. Default eager CodeLoad changes -0.11% cold / -0.12% warm.

Cold page instructions change +0.37% eager / -0.03% flag; warm changes -0.13%
/ -1.40%. These small page differences include asynchronous publication;
they are not claimed as speed wins. Startup remains about 26.44M warm and
101.8M cold; JSON/template eval about 110.5M warm / 244.6M cold with the flag.

Runtime Wasm is 1,572,322 -> 1,572,386 bytes; its code section grows 64 bytes.
Serialized runtime native image remains 12,255,600 bytes. Release CLI grows
1,048 bytes (81,473,640 -> 81,474,688). No layout fields or runtime types change.

Dedicated executable/cache copies, each primed untimed, isolate drained page
private memory (Private_Clean + Private_Dirty), median MiB, three samples:
eager **61.090 -> 62.551 cold / 68.719 -> 69.590 warm**; flag
**61.094 -> 62.371 / 68.422 -> 69.715**. No memory reduction is established.
Peak-RSS deltas below 3 MiB are not treated as wins. Initial snapshots sharing
executable inodes with concurrent measurements are excluded from this table.

## Correctness and scope

Eight whole-module cases pass in default/unoptimized modes. The encode-checked
threshold-2 filter passes eight cases, 88 entries and 37 compilations; the
independently linked infinity filter passes eight, with no promotion or
regressions. The focused native-caller eval policy check passes. The new fixture
covers primitive/observable coercions, RHS effects, source text and suspended
Generator/AsyncFunction/AsyncGeneratorFunction code.

An initially misplaced libtest filter ran the 22 ignored library tests, including
conformance probes; 13 passed and nine required absent external inputs or
configuration. It completed before the stop attempt. It is excluded from
validation. Correct focused commands place the filter after `--`; no Test262
runner command was invoked.

[Machine receipt](benchmarks/zoo-tier0-int32.json); raw profiles, binaries,
measurements and focused logs: `target/zoo-promotion/`. The unmodified Zoo score
repetitions are still being collected and will be recorded separately. Previous
all-17 policy scores and first-call measurements remain in
[zoo-eval-source-cache-validation.md](zoo-eval-source-cache-validation.md).
