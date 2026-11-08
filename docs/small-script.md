# Small-script lane: in-process comparison and packed script data

Baseline: `3863e959`, after the required `git merge test262/trunk`.
One deliverable: a repeatable QuickJS-NG comparison and an arena-reuse linker path.
**The lane is still outside 1.5x on real small scripts.** Larger preparation is
competitive; tiny-script linking and config-literal preparation remain targets.

## Fair comparison

`examples/tier0_inline.rs` links the vendored QuickJS-NG library through the
existing `http-quickjs` feature. Both engines own one persistent runtime/realm,
compile the same source repeatedly, and release temporary compilation handles
inside each window. Each execution uses a local Wasmtime `RootScope` so discarded
completion objects are unrooted too. QuickJS uses `JS_Eval(COMPILE_ONLY)`, then frees the value;
run mode consumes it with `JS_EvalFunction` and frees the result. Ferroscript
includes its required owned source copy, compilation, module lookup, and link.

File I/O, engine creation, inert DOM/timer setup, and a regex warmup are outside
windows. Compiler warmups compile three copies without executing the input.
Consequently the first run sample measures first top-level execution; subsequent
runs can skip library initialization. Execution is synchronous; jobs/timers are
not drained. `FERROSCRIPT_TIMINGS` is rejected because its `/proc` instrumentation
swamps these windows. Optional `INLINE_PROFILE=1` reports bounded lazy telemetry.

The driver regenerates the exact previous 1,997/4,727-byte synthetic fixtures,
four complete YouTube sources, and two literal-preserving `inline0.js` slices.
It records sizes and SHA-256s in `fixtures.json`. `INNERTUBE_CONTEXT` retains the
original property/value bytes with a repaired `ytcfg.set({...})` wrapper; the
101-byte slice is the original two window-dimension statements.

Build through `scripts/agent-cargo.sh`: profile overrides `opt-level=3`,
`lto="thin"`, `debug-assertions=false`, package `"*"` and `jawsm` opt-level 3;
features `http-quickjs`. The wrapper supplies `test262-cache` and its usual
incremental settings. Baseline and candidate used identical settings.

```sh
flock /data/ferro-agents/tools/.measure-cpu-14.lock \
  python3 bench/tier0/inline-compare.py --cpu 14 \
  --work target/inline-compare/scoped-repeat --repeat 128 \
  --probe target/inline-compare/tier0_inline-packed \
  --reference target/inline-compare/tier0_inline-baseline
```

Nine alternating-order process batches, 128 timed scripts per process, CPU 14.
Medians in microseconds. Triples are baseline / packed / QuickJS-NG; the final
column is packed / QuickJS first execution. No startup work is amortized into
these numbers, except the actual first execution of the measured script.

| Source | Bytes | Prepare B/P/Q | Prepare + run B/P/Q | First run P/Q |
| --- | ---: | ---: | ---: | ---: |
| print(0) | 10 | 19.03/14.74/1.30 | 20.53/15.70/1.93 | 30.00/6.74 |
| synthetic functions | 1,997 | 107.17/102.32/47.66 | 116.44/125.73/51.05 | 172.47/49.09 |
| synthetic functions | 4,727 | 218.03/210.95/111.39 | 239.59/249.69/121.11 | 299.25/127.53 |
| inline1.js | 116,974 | 1512.05/1482.61/3087.90 | 1703.46/1741.37/3257.28 | 1634.30/3287.34 |
| spf.js | 38,482 | 2213.09/2247.07/3285.27 | 2545.91/2624.72/3456.75 | 3751.51/3247.79 |
| scheduler.js | 8,197 | 378.20/406.19/624.10 | 479.48/491.52/615.80 | 1431.95/631.08 |
| network.js | 14,351 | 804.22/800.23/1131.34 | 910.85/932.73/1158.08 | 1816.49/1271.35 |
| inline0 context slice | 2,082 | 60.40/56.33/39.50 | 69.68/69.90/42.92 | 110.71/44.10 |
| inline0 window slice | 101 | 23.22/17.96/2.94 | 25.28/20.08/3.32 | 39.27/3.75 |

Two scoped batches (64 and 128 scripts) saved 3.9–5.3 µs, or 17–23%, on the
real 101-byte preparation. Config timing varied across batches; no stable config
latency improvement is claimed. Config execution and scheduler first execution
still exceed 1.5x QuickJS. Diagnostic first runs of scheduler/network reported
zero native lazy compilations: profile startup helpers/interpreter execution next.
The initial unseeded network result included regex-engine startup and is invalid
for this warm-engine comparison. Earlier unscoped timing batches are superseded.

## Arena change and memory accounting

Previously every independent link grew memory by at least 64 KiB and abandoned
unused arena capacity. The linker now checks the entire data + key-table size
against the runtime's current free arena tail, using existing 256-byte-aligned
placement. Runtime-created names advance that same bump pointer. It packs only
when everything fits inside already allocated memory; otherwise fresh-page
allocation is unchanged. Canonicalization, relocation, namespace binding, and
registration still use the selected physical base through the existing path.

No new cache, heap representation, persistent field, retained root, or copy is
introduced. Two cached global reads and checked arithmetic replace avoidable
memory growth. Module/unit formats and cache identities are unchanged. CLI size
increased 520 bytes (97,538,792 -> 97,539,312); preparation probe grew 760 bytes.

Five interleaved perf pairs, compile-only, warmed persistent realms:

| Source / repeats | Linear-memory growth B/P | Window faults B/P | Instructions/script B/P |
| --- | ---: | ---: | ---: |
| print / 4,096 | 256 MiB / 1 MiB | 4,833 / 993 | 106,527 / 106,667 |
| window slice / 4,096 | 256 MiB / 2 MiB | 4,836 / 1,250 | 142,500 / 142,540 |
| context slice / 256 | 16 MiB / 1.1875 MiB | 546 / 354 | 429,531 / 429,818 |
| synthetic 2 KiB / 256 | 16 MiB / 0.875 MiB | 496 / 469 | 744,999 / 745,171 |

These are accessible linear-memory capacities, distinct from Wasmtime's reserved
address space and the GC heap. Instruction counts are nearly flat; the benefit
is fewer faults, less retained capacity, and less kernel work.
`rss-measure.py`, nine process pairs with 4,096 window-slice preparations:
least peak RSS 48,920 -> 34,596 KiB; median process faults 7,148 -> 3,540;
user/sys CPU 81.05/32.30 -> 75.39/15.89 ms. Print stress RSS is
48,860 -> 33,700 KiB. Each process includes fixed startup and eventual Store drop.
This is a many-script stress result; no standalone small-process RSS win is claimed.
Per-script Wasmtime instances/globals, lazy descriptors, source/bytecode storage,
key vectors, and the data copy remain; capacity is released with the Store.

## Large-workload checks and handoff

Matching-build `prepare-measure.py`, three pairs: Bowser base instructions
944.637M -> 944.891M (+0.027%); TypeScript 1424.300M -> 1424.570M (+0.019%).
Supplied main symlinks resolved to older `92eb6800`: base 919.449M -> 945.006M,
TypeScript 1386.247M -> 1424.492M. Those cross-revision/build differences are not
this patch's effect. Against supplied main, seven RSS pairs gave base
63,152 -> 64,144 KiB / 10,711 -> 10,655 faults; TypeScript
87,408 -> 88,492 KiB / 18,855 -> 18,828 faults. RSS deltas are below host noise.

Matched page runs (runtime warm, units cold) were noisy and repeated: nine-pair
wall medians 236.6 -> 208.0 ms, then 248.0 -> 257.3 ms. Instructions stayed
within 0.01%; RSS was approximately 68,100 KiB in both builds, faults within 18.
No page wall-time or RSS improvement is claimed. The separate seven-run
`vs-quickjs.py` candidate check gave base 146/171 ms, TypeScript 245/248 ms,
page 189/185 ms (F/Q); page RSS remained 66.5/35.1 MiB.

Correctness: packing test passes eight optimized/unoptimized, threshold 2/inf,
prelinked/interleaved combinations, including an 80 KiB fallback between small
links. Three existing lazy relocation/metadata tests, cross-realm native reuse
with GC, and two shared-entry completion/reentry tests pass. Test262 selections
`language/global-code` and `language/eval-code`: 529/529 with optional passes off,
then 529/529 with passes on, threshold 2. The ordinary unoptimized JS regression passes (1/1),
recorded in `target/inline-compare/test-js-packed.log`.

Raw evidence is under `target/inline-compare/`: `scoped-repeat/results.json`,
`interleaved-scoped/results.json`, `counters.json`, `rss-retained-scoped.json`, `preparation-{current,main}/results.json`,
`rss-main.json`, `page-{current,repeat}/result.json`, and `vsq-packed/vs-quickjs.json`.
Next: reduce the remaining per-script instance/import cost and profile the
config frontend and scheduler's first-run namespace helpers. Preserve the
current larger-script fast paths; this session does not meet 1.5x everywhere.
