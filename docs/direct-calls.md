# Guarded direct calls in tier-up units

> This records the first round at `0960872e`. See [the bounded follow-up](direct-calls-round2.md) for the current implementation and measurements.

`FERROSCRIPT_DIRECT_CALLS=0` disables collection and feedback-driven guards.
The default is enabled. No body inliner, batch-formation change, cross-unit
scalar-call ABI, or deoptimisation protocol is introduced.

The interpreter's ordinary call, method-call, tail-call, spread-call and
construction instructions have a four-byte feedback cell after their existing
operands. It holds zero, one code identity, or a saturated polymorphic/opaque
state. Source-defined functions use their integer source-descriptor address;
source-less functions use a tagged code-table index. Fresh closures of one code
site therefore share feedback without retaining a Function or its scope. The
handler updates the cell in Wasm before any callee dispatch, including the
interpreter's own direct-call shortcut. Temporary reference locals are cleared
immediately. Cells for non-promotable or source-less caller bodies are disabled;
the unindexed configuration does not collect. Infinity-threshold runs collect
for otherwise eligible functions, so their overhead can be measured.

At `background::take_requests`, on the Store thread, `call_feedback::snapshot`
reads cells through the existing call-site trailer, validates source descriptors
against the program namespace, and copies function IDs and relative source byte
offsets into `LazyRequest.call_feedback`. Suspension and native-only targets
stay generic. There are no Store GC roots or raw guest pointers in worker inputs.
The native pass matches the same source offsets from existing stack-position
markers, independently of bytecode PCs and native re-lowering. The trailer
also records the distance from its function end to its source byte anchor (so
standalone deferred parsing needs no relocation); snapshots normalise class-relative
constructor offsets to the native constructor body's anchor. Streamed bodies
now carry those source positions too, including prologue relocation. A computed
method header whose neutralisation changes its UTF-8 byte length stays generic;
its feedback must not be matched to shifted native byte positions.

`compile_lazy_unit` resolves targets among the current batch's actual body
names. `call_protocol::mark_with_feedback` reuses the existing scalar-body,
protocol-observer, strictness, realm and call-budget proofs and direct guards.
It retains a static direct guard when that guard already names the observed
body; diagnostics count only additional feedback guards. It tests the
already-loaded Function's current code index and flags. A successful
call passes that Function's live scope, the original receiver and evaluated
arguments. An arrow (whose frontend supplies its lexical receiver), a bound/proxy call,
a protocol observer, a wide or construction call, a suspended target, or a
target without an eligible same-batch scalar entry retains its existing path.
Targets outside the batch are counted and stay generic: another unit's private
scalar body has no direct import. Existing Cranelift inlining and source-frame
mapping apply to the resulting direct calls. Promotion preserves the existing
AGNOSTIC mark as well as PLAIN for this tier; native-only and switched-off
installers retain their old marks.

The cell costs four linear-memory bytes per call site, no GC allocation or root.
It reuses the source/PC trailer where present; newly positioned streamed callers
also need eight bytes per positioned call and eight bytes per nonempty function
trailer. The source anchor adds four bytes per positioned function (including
functions with an existing trailer). Bytecode packing can add up to three alignment bytes per body. A worker
snapshot stores eight payload bytes per selected site, with bounded map/vector
overhead, and dies with its request. Its bounds follow the existing bounded
queue and batches. Optional `FERROSCRIPT_DIRECT_CALL_STATS=1` adds three i64
runtime counters (sites/hits/misses) and increments only feedback guards. Those
increments are absent from performance runs.

The runtime fingerprint also versions the bytecode record schema, so an older
linked unit cannot be interpreted with the new call layout. The disk cache
includes the executable, program/layout identity, function IDs,
engine configuration and the new A/B/diagnostic settings. It deliberately does
not key on transient feedback. A replayed batch retains its first recorded
specialisations; a different run's target fails its exact live-code guard and
uses the ordinary call frontend. This is correct across relocation and avoids
cold-site snapshots from cache replay repeatedly recompiling batches. It can
lose the optimisation and pay a failed guard until eviction/cache removal; it
does not adapt to a persistently changed profile. A future adaptive cache should
store/compare a mature profile, rather than keying on partially observed tables.
The cache regression changes the profile without changing the program's text
and verifies both cached loading and the changed result.


## Measurements — 2026-11-12

Ryzen 9 7950X, release CLI, vendored Wasmtime/Cranelift. Baseline is `453d7219` (engine `ea607956`); implementation and binary SHA-256s, input hashes, all paired samples/minima/medians and compile samples are in [results.json](direct-calls/results.json). [perf.csv](direct-calls/perf.csv) retains raw process counts; [diagnostics](direct-calls/diagnostics.jsonl.gz) retain compile/cache/feedback events. Reproduce with [measure.py](direct-calls/measure.py), [compile_measure.py](direct-calls/compile_measure.py) and [summarise.py](direct-calls/summarise.py).

Build: `scripts/agent-cargo.sh rustc --release --locked --offline --features test262-cache --bin ferroscript`, under the host build lock, a 24 GiB scope and timeout; output stays in this worktree’s `target/release`. No wrapper/target override. Each workload/binary/configuration uses its own 0700 cache. Discard fresh-cache and settling runs. Seven alternating N/0 pairs for tiered and native; three for interpreter feedback. Counts include all process threads, user space only, pinned to CPU 14. Each process runs in an 8 GiB, no-swap scope with a 240 s timeout. Test/build scopes use 24 GiB. Tests stay off CPU 14 and its SMT sibling. Tiered mode uses `FERROSCRIPT_TIER_DETERMINISTIC=1`, threshold 1000, and a 1000 ms exit settle allowance so completed batches persist. Subtract each paired `.0.js` count from `.n.js`; the tables show medians.

`uptime`, tiered: 11:51:58  up 21 days  4:14,  1 user,  load average: 0.99, 2.34, 3.75; end: 11:55:42  up 21 days  4:18,  1 user,  load average: 32.62, 16.98, 9.13.

`uptime`, native: 11:55:43  up 21 days  4:18,  1 user,  load average: 32.62, 16.98, 9.13; end: 11:59:21  up 21 days  4:22,  1 user,  load average: 37.96, 25.05, 13.86.

`uptime`, feedback: 11:59:22  up 21 days  4:22,  1 user,  load average: 37.96, 25.05, 13.86; end: 12:00:22  up 21 days  4:23,  1 user,  load average: 32.73, 26.15, 14.96.

The host had substantial competing load, including a one-minute average of 127 during an earlier correctness/build pass. Cycle results were repeated with seven pairs; the native control below shows the remaining timing variability. Instruction changes are the stronger result. Optional hit counters are absent from these perf runs.

| workload | instructions B before → after | removed % | cycles B before → after | removed % | study direct estimate % |
| --- | ---: | ---: | ---: | ---: | ---: |
| app-objects | 9.4608 → 9.4596 | +0.014 | 2.2607 → 2.2492 | +0.51 | 1.30 |
| app-classes | 9.5377 → 9.4886 | +0.516 | 2.5226 → 2.5038 | +0.74 | 1.76 |
| app-functional | 14.1175 → 14.1260 | -0.060 | 3.8253 → 3.7412 | +2.20 | 0.82 |
| app-json | 14.7582 → 14.7593 | -0.007 | 3.9055 → 3.9118 | -0.16 | 0.54 |
| app-text | 7.8038 → 7.8190 | -0.194 | 2.1045 → 2.1170 | -0.60 | 0.85 |
| app-vdom | 8.1334 → 8.1346 | -0.014 | 2.2626 → 2.2252 | +1.66 | 3.19 |
| app-mapset | 8.3983 → 8.4198 | -0.255 | 2.3914 → 2.3484 | +1.80 | 0.51 |
| tooling-acorn | 11.5386 → 11.4282 | +0.956 | 4.2470 → 4.1977 | +1.16 | 3.67 |
| tooling-prettier | 14.8374 → 14.8680 | -0.206 | 5.1831 → 5.1677 | +0.30 | 2.44 |
| zoo-richards | 7.4092 → 7.2590 | +2.027 | 2.0390 → 1.9560 | +4.07 | 8.65 |
| zoo-raytrace | 7.1685 → 7.1487 | +0.276 | 2.1199 → 2.1462 | -1.24 | 1.97 |
| zoo-deltablue | 9.9175 → 9.6408 | +2.789 | 2.5839 → 2.4731 | +4.29 | 11.63 |
| zoo-navier-stokes | 8.5211 → 8.5271 | -0.071 | 1.7988 → 1.7996 | -0.04 | 0.00 |

Positive “removed” means a saving; negative means a regression. The original estimate covered all monomorphic JS calls and used the kernel’s 63-instruction saving. It was an upper bound. Current batches expose far fewer usable targets, existing static direct guards already cover other sites, protocol observers/wide/constructor/arrow/suspended paths stay generic, and the production code/realm/strictness guard plus live values costs more than the minimal kernel guard. The small application regressions are measured too; collection/startup and changed bytecode/data placement are included, not subtracted away.

### Coverage and plain-native control

Optional counters count **additional** feedback guards, preserving existing static guards. Site counts are static sites in installed function variants; hits/misses are executed full-run guard outcomes (not percentages or body-entry counts). The mono/outside columns are the cold Store-thread snapshot totals; different cache-replay timing can sample fewer sites, but replay retains its cached guard plan. Outside-batch entries are private scalar bodies without a direct import, so those sites stay generic.

| workload | new sites | hits | misses | snapshot mono / outside batch | native I B before → after | native I removed % | native cycles removed % |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| app-objects | 9 | 16,186 | 0 | 32 / 16 | 9.2045 → 9.2045 | -0.00000 | +0.79 |
| app-classes | 6 | 825,745 | 6 | 43 / 31 | 9.2433 → 9.2414 | +0.02099 | -0.63 |
| app-functional | 0 | 0 | 0 | 60 / 45 | 11.3108 → 11.3108 | +0.00000 | +0.07 |
| app-json | 1 | 13,819 | 0 | 36 / 31 | 15.3316 → 15.3316 | +0.00005 | -0.87 |
| app-text | 14 | 79,941 | 0 | 23 / 6 | 7.2945 → 7.2945 | -0.00004 | +2.21 |
| app-vdom | 4 | 104,596 | 1,517 | 52 / 32 | 7.6569 → 7.6569 | +0.00002 | -0.25 |
| app-mapset | 1 | 2,000 | 0 | 25 / 16 | 7.6239 → 7.6213 | +0.03305 | -0.17 |
| tooling-acorn | 40 | 2,754,865 | 25 | 368 / 314 | 8.8206 → 8.8206 | -0.00005 | -0.20 |
| tooling-prettier | 54 | 893,887 | 33,893 | 716 / 573 | 12.3933 → 12.3932 | +0.00083 | +0.41 |
| zoo-richards | 15 | 4,120,979 | 8 | 21 / 6 | 6.8219 → 6.8219 | +0.00012 | +1.40 |
| zoo-raytrace | 14 | 618,451 | 2 | 79 / 65 | 6.7722 → 6.7707 | +0.02236 | -0.54 |
| zoo-deltablue | 17 | 6,351,668 | 5 | 103 / 86 | 9.1242 → 9.1242 | +0.00018 | +0.16 |
| zoo-navier-stokes | 0 | 0 | 0 | 12 / 11 | 7.5579 → 7.5579 | +0.00000 | +4.01 |

The native instruction control stays within 0.034% (the largest movement is a saving). Its cycle movement is a control for shared-host noise, not an optimisation effect. Complete native cycle minima and medians are in the evidence.

### Feedback cost

Interpreter-only, `FERROSCRIPT_TIER_THRESHOLD=inf ... run --tiered FILE`; three alternating N/0 pairs. First columns compare the original binary with the implementation. The last column isolates collection with the **same new binary and bytecode layout**, switch off/on.

| workload | I B before → after | added % | isolated collection added % |
| --- | ---: | ---: | ---: |
| zoo-richards | 26.5107 → 27.0227 | +1.931 | +1.931 |
| app-objects | 19.0616 → 19.3104 | +1.305 | +1.300 |
| tooling-acorn | 29.2241 → 29.8816 | +2.250 | +2.270 |

No allocation or host crossing is added per call. Four bytes per call cell, four bytes per positioned function’s anchor, and (where previously absent on streamed bodies) eight bytes per source/PC pair plus an eight-byte trailer; no added GC roots. The worker snapshot’s integer payload is eight bytes per selected site plus bounded map/vector/name bookkeeping. Optional diagnostics add 24 bytes of runtime globals.

### Tier-up code and compilation

Three cold tier-cache compiles per binary/workload, alternating order, retaining warm runtime/parse caches. Only task-owned `.tier`/`.tierindex` records are removed between these runs. The following are medians of summed per-batch thread CPU (frontend + native); no diagnostic hit increments. Native text is Wasmtime’s page-rounded `Module::text()` size, excluding the fixed runtime; Wasm sizes and separate frontend/native minima/medians remain in the raw samples.

| workload | tier-up text KiB before → after | growth % | compile CPU ms before → after | change % |
| --- | ---: | ---: | ---: | ---: |
| app-objects | 152 → 160 | +5.26 | 87.03 → 88.77 | +2.00 |
| app-classes | 280 → 288 | +2.86 | 152.46 → 155.78 | +2.18 |
| app-functional | 364 → 364 | +0.00 | 188.04 → 188.40 | +0.19 |
| app-json | 128 → 128 | +0.00 | 76.44 → 77.66 | +1.59 |
| app-text | 128 → 128 | +0.00 | 74.37 → 74.25 | -0.16 |
| app-vdom | 260 → 260 | +0.00 | 138.77 → 139.47 | +0.51 |
| app-mapset | 216 → 216 | +0.00 | 120.41 → 121.27 | +0.72 |
| tooling-acorn | 732 → 744 | +1.64 | 360.34 → 366.84 | +1.80 |
| tooling-prettier | 2048 → 2060 | +0.59 | 1006.11 → 1010.18 | +0.40 |
| zoo-richards | 84 → 88 | +4.76 | 50.32 → 52.09 | +3.51 |
| zoo-raytrace | 196 → 196 | +0.00 | 121.97 → 122.74 | +0.63 |
| zoo-deltablue | 212 → 216 | +1.89 | 117.18 → 120.43 | +2.77 |
| zoo-navier-stokes | 84 → 84 | +0.00 | 49.90 → 49.68 | -0.43 |

Fixed cached runtime ELF `.text` is 8,105,984 bytes in both binaries; the tier-0 shell is 12,288 bytes in both (page-rounded sizes, read with `readelf -SW`). Thus the table measures the variable tier-up portion on top of that fixed code.

## Validation and remaining scope

`tests/js/direct-call-feedback.{js,stdout}` covers captured callees before argument reassignment, late target changes after forced GC, distinct closures of one code, bound/arrow functions, sloppy/strict receivers, construction/new.target, defaults/rest/arguments, function-returning getters, call/apply, exceptions, stack positions, recursion budget, generators and async callees. Golden stdout was generated by `/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node --expose-gc`. Release native, infinity-threshold, threshold-2 deterministic, optimisation-off, and repeated on/off/diagnostic runs in one cache all match. A coercion callback checks the small callee frame and exact caller position against a guard miss. Constructor frame naming is normalised because the baseline tier-up already reports `constructor` where Node reports the class name; raw baseline/on/off names and positions were otherwise identical. The recursion diagnostic counter is identical before/after: 1,005 entries including five recovery calls. The same-batch source-map unit test covers Unicode, deferred parsing, constructor anchors and GC before compile; the cache-profile unit test changes the live profile without changing the program text and confirms cached loading.

- `FERROSCRIPT_JS_VARIANTS=default,unoptimized scripts/agent-cargo.sh test --test js_regressions`: **1,508 passed** ([log](direct-calls/js-regressions-delivery.log.gz)).
- `scripts/agent-cargo.sh test --lib`: **508 passed, 24 ignored** ([log](direct-calls/lib-complete.log.gz)).
- `scripts/agent-cargo.sh test --test cli`: **21 passed** ([log](direct-calls/cli-delivery.log.gz)).
- `FERROSCRIPT_TIER_THRESHOLD=2 FERROSCRIPT_CHECK_ENCODE=1 scripts/agent-cargo.sh test --lib -- tier0_js_corpus --ignored --nocapture`: **1,508 cases, 0 failures**, 7,988 compiles ([log](direct-calls/corpus-2-delivery.log.gz)).
- Same corpus command with `FERROSCRIPT_TIER_THRESHOLD=inf`: **1,508 cases, 0 failures**, 0 compiles ([log](direct-calls/corpus-inf-delivery.log.gz)).
- `python3 scripts/agents.py check --path .`: **passed** ([log](direct-calls/agents-check.log.gz)).

All listed checks ran in foreground scopes with timeouts and logs. No Test262, push, or new test binary. `git fetch origin && git merge origin/main` completed (already up to date). No batch formation or scalar call ABI change. No inliner was built.

Across the sum of this particular workload mix, paired instructions fall 0.398%; that aggregate is not a general speedup claim.

This is a modest direct-call win and a usable feedback transport, not the original all-monomorphic-call ceiling. Richards, DeltaBlue and Acorn justify the bounded step; coverage limits explain much of the gap to the study. Body inlining remains part 2. Cross-batch scalar entries/callgraph batching, arrow receiver specialisation, wide/construction entry specialisation, and adaptive cached profiles remain separate work. Do not expect the much larger study estimate without expanding eligible coverage and re-measuring guards, code size and compilation.


---

Raw evidence files over 150 KiB that this note links to (full result sets, per-workload counts, compressed logs) are not on `main`, to keep the repository small. They are on branch `agent/direct-calls` at commit `6169c379`.
