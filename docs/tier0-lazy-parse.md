# Boa parsing on demand: leaf-body checkpoint

Work starts from main/integration `520005ee`. Both `agent/tier0-phase1` and
`test262/trunk` were already ancestors at session start. Tiering remains opt-in.
This lane changes preparation, not native helper generation. It does not yet
complete the requested oxc-only preparation path.

The first checkpoint omits interpreted ordinary leaf bodies from Boa's syntax
and scope walks. oxc already validates the complete script and emits their
executable bytecode. For each eligible leaf its semantic pass supplies unique
root/nested binding names, external references, strictness and canonical names.
The temporary Boa shell contains whitespace at those body ranges; it preserves
Unicode scalar columns and every line terminator. Its empty bodies are replaced
with compact binding/reference summaries before Boa's shell scope analysis.
These summaries are compiler metadata and must never execute as native bodies.
Selection must accept every summary, and lowering must emit all their stubs
without a blocked candidate. Otherwise compilation retries the original source.
The original source is retained for descriptors, toString and native promotion.
Tier 1 already parses the original function range in `compile_lazy_unit`, on
the compiler/background worker, against the fixed tier-0 Scope metadata.

Initial units and independent/stateful classic lazy script units share the path.
Off and zero continue using the original parser; ordinary eager/module/eval
compilation is unchanged. Positive-tier identity advances to v40. No wire
format, runtime Function/Scope/frame or native creation ABI changes.

The initial guard keeps methods, arrows, named function expressions, non-simple
parameters, native islands, destructuring pattern helpers, private/lexical
contexts, class field/static initializer code and `with` subtrees in Boa.
Diagnostics from oxc retain the original Boa validation/error path. Explicit
eager profiles and function-probe instrumentation retain the full source path.
The shell is used only when omitted interiors cover at least one eighth of
the source. Per-script profiling found that a handful of small callbacks in
large JSON payloads cannot repay the shell and position-index source scans.
Units without hidden names also keep the original single static-name sort.
Bodies whose emitted code is less than one eighth of their interior source
also retain the original parse: bulk string literals parse more cheaply than
source-sized whitespace. The existing bytecode supplies this decision without
another literal-payload scan. Both guards preserve bytecode selection.
The retry is conservative across the complete unit; shrinking such retries to
the relevant source range is remaining work. Native hooks may run again on a
late preparation retry, so callers should keep compiler hooks repeatable.

Cost model: oxc work is once per script; each eligible body receives one
additional facts walk, with sets bounded by its unique names. Summary strings,
vectors, address sets and the at-most-source-sized shell are preparation-only.
The source is not cloned into a second Program, and no new runtime cache,
per-call object, host crossing or Store root is introduced. `boa_summary_bytes`
counts vector/string capacity (excluding allocator overhead and temporary set
nodes), while `boa_elided_source_bytes` counts original body interiors, excluding
the parameters/braces that Boa still parses. Full peak RSS and phase timing,
not allocation counts alone, are needed to assess memory benefit.

## Frozen checkpoint, 2026-11-05

Production source is `afa1c4b5`, following the density guard `d2a6702a` and the
initial implementation `cd025e10`. Detailed performance is frozen at the density
guard; the measured tiered initial Wasm remains byte-identical after the final
range-identity correction. A fresh three-repeat quick total confirms
**12.729127G instructions / 1.565218 s**, within 0.01% of the frozen guarded
instruction count; its timing belongs to that later batch.
Both integration `agent/tier0-phase1` and `test262/trunk` remain ancestors; their
final merges were already up to date. Nothing is pushed or changed in Bowser or
another worktree. The [machine-readable receipt](benchmarks/tier0-lazy-parse-2026-11-05.json)
contains raw counter/time repeats, source hashes, layouts, native sizes, rejected
precursors, passing-set hashes and binary provenance.

All measurements use CPU 14, one compiler and one Rayon thread, release builds,
and three source-cold processes. Only the shared runtime and fixed engines are
cached. Instructions are `perf stat instructions:u`. This is a script/embedding
probe, with the existing quick-engine configuration, rather than a Bowser
navigation. Independent snapshots use Variant::Script, as the existing replay
probe; the Browser embedding tests separately exercise the real Browser API.

### Combined cold load and disjoint phases

The following paired totals include the load-end check and one promotion.
The final unpaired CLI wall samples varied from 2.138 to 4.103 seconds while
instructions stayed within 0.07%; they are retained as noisy observations.
Fresh alternating controls and candidates give these medians; they do not
establish a universal navigation-latency improvement.

| Paired load | Before instructions / seconds | After instructions / seconds |
| --- | ---: | ---: |
| Actual Full CLI | 14.7954G / 2.1132s | 14.0063G / 1.8680s |
| Quick host probe | 13.5105G / 1.8384s | 12.7281G / 1.6722s |

QuickJS-NG compile-only eval of the identical combined source is **1.5635G / 0.1492s**. No script is run. The reference window excludes context creation, file I/O and disposal, and includes `JS_Eval` with `JS_EVAL_FLAG_COMPILE_ONLY`. It links the repository's rquickjs-sys 0.14.0 fork used by the differential tooling.

Full embedding: independent phase medians, with seconds measured in each phase's own process batch. Phase seconds are not additive.

| Phase | Before instructions / seconds | After instructions / seconds |
| --- | ---: | ---: |
| parse syntax | 3.0306G / 0.5221s | 2.2919G / 0.3489s |
| parse scopes | 0.4455G / 0.1061s | 0.3975G / 0.0651s |
| tier0 whole-script parse/scopes/emission | 0.9516G / 0.1803s | 1.0023G / 0.1944s |
| native | 6.0918G / 0.6097s | 6.0746G / 0.5735s |
| execute | 0.2230G / 0.0322s | 0.2233G / 0.0312s |
| runtime | 0.0560G / 0.0104s | 0.0560G / 0.0106s |
| instantiate | 0.0046G / 0.0010s | 0.0045G / 0.0007s |
| frontend | 8.3904G / 1.4905s | 7.6191G / 1.2328s |
| lazy parse | 0.0001G / 0.0001s | 0.0001G / 0.0001s |

Boa syntax plus scopes: **3.476071G → 2.689384G (-22.63%)**. The oxc aggregate includes the additional compact-facts walk. Its parse/scopes/emission breakdown is retained in the receipt. `lazy parse` is the one promoted function's source-range parse, not a whole-page parse.

Quick embedding: independent phase medians, with seconds measured in each phase's own process batch. Phase seconds are not additive.

| Phase | Before instructions / seconds | After instructions / seconds |
| --- | ---: | ---: |
| parse syntax | 3.0305G / 0.4656s | 2.2920G / 0.3490s |
| parse scopes | 0.4455G / 0.0807s | 0.3971G / 0.0690s |
| tier0 whole-script parse/scopes/emission | 0.9516G / 0.1791s | 1.0023G / 0.2047s |
| native | 4.7800G / 0.4459s | 4.7692G / 0.4670s |
| execute | 0.2812G / 0.0332s | 0.2816G / 0.0350s |
| runtime | 0.0560G / 0.0103s | 0.0560G / 0.0113s |
| instantiate | 0.0045G / 0.0007s | 0.0045G / 0.0007s |
| frontend | 8.3960G / 1.4210s | 7.6200G / 1.3073s |
| lazy parse | 0.0001G / 0.0001s | 0.0001G / 0.0001s |

Boa syntax plus scopes: **3.476089G → 2.689062G (-22.64%)**. The oxc aggregate includes the additional compact-facts walk. Its parse/scopes/emission breakdown is retained in the receipt. `lazy parse` is the one promoted function's source-range parse, not a whole-page parse.

### Independent scripts next to QuickJS

These are compile-only snapshot/cache-key -> compile_lazy_script_snapshot ->
native compilation -> link_lazy_script_unit measurements in a fresh Store.
Fixed runtime/engine creation and empty-realm setup are outside the counters;
metadata serialization/restoration and script execution are also outside.
Before and QuickJS are frozen controls from the initial serial batch on CPU 14;
after is the final guarded batch. The three largest/changed scripts additionally
have paired before/after validation in the receipt. Shared-host wall times vary;
these per-script batches support instruction comparisons, not a stable latency
claim for every row. Each cell is G instructions / seconds, before → after.

Full independent units:

| Script | QuickJS compile-only | Frontend | Native | Link | Total |
| --- | ---: | ---: | ---: | ---: | ---: |
| dom-shim.js | 0.0025G / 0.0003s | 0.1202G / 0.0145s → 0.1208G / 0.0180s | 0.2242G / 0.0188s → 0.2242G / 0.0216s | 0.0011G / 0.0002s → 0.0011G / 0.0002s | 0.3454G / 0.0359s → 0.3459G / 0.0404s |
| base.js | 1.5879G / 0.1403s | 9.3866G / 1.8099s → 8.6735G / 2.1349s | 6.4119G / 0.6129s → 6.4120G / 0.6641s | 0.1099G / 0.0154s → 0.1099G / 0.0170s | 15.9105G / 2.4141s → 15.2013G / 2.9277s |
| inline0.js | 0.1370G / 0.0064s | 0.1629G / 0.0168s → 0.1630G / 0.0178s | 0.0361G / 0.0042s → 0.0361G / 0.0042s | 0.0027G / 0.0004s → 0.0026G / 0.0004s | 0.2018G / 0.0211s → 0.2018G / 0.0225s |
| inline1.js | 0.0369G / 0.0017s | 0.0635G / 0.0085s → 0.0634G / 0.0089s | 0.0098G / 0.0014s → 0.0098G / 0.0014s | 0.0002G / 0.0001s → 0.0002G / 0.0001s | 0.0735G / 0.0099s → 0.0734G / 0.0107s |
| inline2.js | 0.0048G / 0.0003s | 0.0534G / 0.0074s → 0.0533G / 0.0080s | 0.0081G / 0.0012s → 0.0081G / 0.0012s | 0.0006G / 0.0001s → 0.0006G / 0.0001s | 0.0620G / 0.0086s → 0.0620G / 0.0095s |
| intersection-observer.min.js | 0.0032G / 0.0003s | 0.0700G / 0.0106s → 0.0663G / 0.0101s | 0.0258G / 0.0031s → 0.0258G / 0.0031s | 0.0003G / 0.0001s → 0.0003G / 0.0001s | 0.0960G / 0.0134s → 0.0924G / 0.0126s |
| network.js | 0.0091G / 0.0009s | 0.1203G / 0.0155s → 0.1117G / 0.0145s | 0.1581G / 0.0157s → 0.1582G / 0.0152s | 0.0008G / 0.0002s → 0.0008G / 0.0002s | 0.2792G / 0.0306s → 0.2706G / 0.0297s |
| scheduler.js | 0.0051G / 0.0006s | 0.0856G / 0.0120s → 0.0789G / 0.0111s | 0.0581G / 0.0064s → 0.0580G / 0.0062s | 0.0005G / 0.0001s → 0.0005G / 0.0001s | 0.1441G / 0.0183s → 0.1374G / 0.0173s |
| spf.js | 0.0254G / 0.0024s | 0.2477G / 0.0294s → 0.2253G / 0.0262s | 0.3986G / 0.0372s → 0.3984G / 0.0371s | 0.0020G / 0.0004s → 0.0020G / 0.0003s | 0.6484G / 0.0673s → 0.6260G / 0.0637s |
| web-animations-next-lite.min.js | 0.0353G / 0.0030s | 0.2600G / 0.0311s → 0.2380G / 0.0276s | 0.3889G / 0.0331s → 0.3889G / 0.0333s | 0.0021G / 0.0004s → 0.0020G / 0.0004s | 0.6512G / 0.0653s → 0.6292G / 0.0618s |
| webcomponents-sd.js | 0.0458G / 0.0042s | 0.3463G / 0.0421s → 0.2981G / 0.0337s | 0.2616G / 0.0254s → 0.2616G / 0.0241s | 0.0030G / 0.0005s → 0.0030G / 0.0005s | 0.6109G / 0.0671s → 0.5630G / 0.0573s |

Quick independent units:

| Script | QuickJS compile-only | Frontend | Native | Link | Total |
| --- | ---: | ---: | ---: | ---: | ---: |
| dom-shim.js | 0.0025G / 0.0003s | 0.1201G / 0.0144s → 0.1207G / 0.0153s | 0.2018G / 0.0164s → 0.2017G / 0.0202s | 0.0011G / 0.0002s → 0.0010G / 0.0003s | 0.3231G / 0.0316s → 0.3235G / 0.0328s |
| base.js | 1.5879G / 0.1403s | 9.3897G / 1.5405s → 8.6762G / 1.7454s | 5.0462G / 0.4412s → 5.0464G / 0.4701s | 0.1099G / 0.0152s → 0.1099G / 0.0180s | 14.5462G / 1.9942s → 13.8297G / 2.3033s |
| inline0.js | 0.1370G / 0.0064s | 0.1629G / 0.0169s → 0.1630G / 0.0175s | 0.0249G / 0.0027s → 0.0248G / 0.0028s | 0.0026G / 0.0004s → 0.0026G / 0.0004s | 0.1905G / 0.0201s → 0.1905G / 0.0208s |
| inline1.js | 0.0369G / 0.0017s | 0.0635G / 0.0083s → 0.0633G / 0.0092s | 0.0076G / 0.0010s → 0.0076G / 0.0011s | 0.0002G / 0.0001s → 0.0002G / 0.0001s | 0.0713G / 0.0095s → 0.0712G / 0.0103s |
| inline2.js | 0.0048G / 0.0003s | 0.0533G / 0.0076s → 0.0533G / 0.0081s | 0.0065G / 0.0010s → 0.0065G / 0.0009s | 0.0006G / 0.0001s → 0.0006G / 0.0001s | 0.0605G / 0.0085s → 0.0604G / 0.0091s |
| intersection-observer.min.js | 0.0032G / 0.0003s | 0.0700G / 0.0101s → 0.0662G / 0.0097s | 0.0201G / 0.0024s → 0.0201G / 0.0024s | 0.0003G / 0.0001s → 0.0003G / 0.0001s | 0.0903G / 0.0126s → 0.0867G / 0.0119s |
| network.js | 0.0091G / 0.0009s | 0.1204G / 0.0151s → 0.1118G / 0.0144s | 0.1033G / 0.0104s → 0.1033G / 0.0104s | 0.0008G / 0.0002s → 0.0008G / 0.0002s | 0.2244G / 0.0263s → 0.2158G / 0.0251s |
| scheduler.js | 0.0051G / 0.0006s | 0.0855G / 0.0115s → 0.0789G / 0.0106s | 0.0399G / 0.0044s → 0.0399G / 0.0044s | 0.0005G / 0.0001s → 0.0005G / 0.0001s | 0.1259G / 0.0161s → 0.1193G / 0.0153s |
| spf.js | 0.0254G / 0.0024s | 0.2477G / 0.0291s → 0.2256G / 0.0268s | 0.2610G / 0.0252s → 0.2610G / 0.0253s | 0.0020G / 0.0004s → 0.0020G / 0.0004s | 0.5109G / 0.0550s → 0.4887G / 0.0517s |
| web-animations-next-lite.min.js | 0.0353G / 0.0030s | 0.2602G / 0.0317s → 0.2379G / 0.0291s | 0.2606G / 0.0233s → 0.2606G / 0.0236s | 0.0020G / 0.0004s → 0.0020G / 0.0003s | 0.5229G / 0.0547s → 0.5007G / 0.0528s |
| webcomponents-sd.js | 0.0458G / 0.0042s | 0.3462G / 0.0442s → 0.2983G / 0.0327s | 0.1771G / 0.0171s → 0.1771G / 0.0167s | 0.0030G / 0.0005s → 0.0030G / 0.0005s | 0.5264G / 0.0622s → 0.4784G / 0.0504s |

The rejected first implementation increases inline0 preparation by about 10%
and inline2 by about 8%. Isolated inline0 windows attribute 16.275M instructions
to the added summary/index walk and another 3.33M to the repeated name-prefix
sort. Inline2 combines a large bulk string with a small instruction stream.
Source-coverage and bytecode-density guards, plus skipping the empty hidden-name
sort, restore both totals to within 0.1% of their paired controls. The precursor
and the interrupted intermediate gate are retained, and are not claimed as final
gate passes. These guards keep the original parser, not native execution: the
source functions still receive the existing bytecode selection.

### Native promotion, code and memory

Before background base load has one request per repeat: median worker **16.712 ms**, page-thread enqueue/snapshot/install **1.422 ms**. After background base load has one request per repeat: median worker **17.291 ms**, page-thread enqueue/snapshot/install **1.631 ms**. The native worker already reparsed the original function range before this
change; skipping the leaf's preparation parse removes duplicate work without
adding a new worker parse. The source-range parser costs about 0.091M instructions
and 0.09 ms for this small load-time promotion. This is not a large-function
promotion measurement, and active frames still have no OSR.

The actual-source census still has **15,451 base.js functions, all 15,451 interpreted initially**, zero initially native source functions, and one source promotion through load. The combined source elides **3,045 ordinary leaf bodies / 643,623 interior bytes** from Boa. Summary vector/string capacity is **2,088,436 bytes**, excluding allocator overhead, temporary sets and the separate shell/index/proof tables.

| Initial unit footprint | Before Full | After Full | Before quick | After quick |
| --- | ---: | ---: | ---: | ---: |
| Native function bodies | 2,234 | 2,232 | 2,234 | 2,232 |
| Native body bytes | 1,285,653 | 1,281,119 | 1,467,146 | 1,464,644 |
| Wasm code bytes | 307,407 | 306,557 | 307,407 | 306,557 |
| Native text bytes | 1,552,384 | 1,548,288 | 1,736,704 | 1,736,704 |
| Serialized bytes | 12,742,424 | 12,738,248 | 13,037,768 | 13,037,680 |
| Unit Wasm bytes | 10,616,747 | 10,615,735 | 10,616,747 | 10,615,735 |

No native generation pass changes here. Every native name-family count stays
the same except the existing class recipe outliner, which coalesces 10 shared
recipe bodies into 8; the class/creation site families remain present. The
remaining native code is still the separate no-native lane's work. Serialized
images, Wasm/data and guest linear copies overlap and are not additive RSS.

Actual 64-bit layouts are Summary 128, Catalog 344, Body 400 and Program 184
bytes. Body/Program, runtime Function/Scope/frame layouts and shared runtime code
receive no new fields. DynamicState remains 712 bytes in the test build and
EmbeddingState 160. The proof/name tables die with preparation; incomplete
packets are released before the one permitted retry. Source and existing native
unit/data pins retain their Store/host-cache lifetimes. The new shell is bounded
by source length, and the summary/proof tables by source functions/names.

The quick background probe's mixed compile/load peak RSS changes from
**399.33–399.78 MiB** to
**361.78–362.11 MiB**.
Separate phase diagnostics end Boa syntax at 306 → 261 MiB RSS (308 → 263
MiB phase peak); the oxc aggregate ends at 136 → 139 MiB. Those isolated phase
observations are instrumented and are not substituted for the ordinary counter
windows. This establishes lower mixed compiler/load memory in these runs,
not lower steady guest heap. Source/request copies, bytecode/property cells,
compiler/name caches and native/data retention remain existing costs.

### Correctness and remaining work

The guarded shipping off/2 and unoptimized-2 selection each passes **3,656/3,656
variants across 2,044 files**, with identical passing sets and zero losses.
Passing-set SHA-256: `86589abfe5724981db690498f5e1bdc3314b2900442fd2905bc3092d9796254b`. Shipping reports were recorded only with `test262-progress.py record`.

Linked corpus at inf: **694/694** across shipping and unoptimized options, 4,808,408 entries, 0 compilations, zero failures and empty register windows.

Linked corpus at 2: **694/694** across shipping and unoptimized options, 6,829 entries, 3,215 compilations, zero failures and empty register windows.

All ten non-ignored script-unit embedding tests, both threaded background tests,
three preparation proofs, six ordinary whole-module fixture cases and six
selected independent-unit cases at 2 pass. The new boundary fixture also passes
0 and infinity in both options, including captures across parent/child tier-up,
arguments aliases, strict receivers, new.target, Unicode spans/toString, class
context fallbacks and nested concise arrows sharing an end with a returned
ordinary function. The prior compiler reproduces an assertion panic on that
last fixture; matching the complete `(start, end)` range fixes it. The expanded
selection includes `language/expressions/arrow-function`. All seven default-off minimal/Zoo Wasm files remain
byte-identical; the release perf gate is skipped under the user's waiver.

| Guarded warmed Zoo, setup-subtracted, three warmups and three repeats | Instructions vs eager |
| --- | ---: |
| raytrace | -0.2703% |
| richards | +4.4085% |
| navier-stokes | +0.0370% |
| deltablue | +2.2625% |
| splay | +1.0867% |
| crypto | +0.0237% |

The range-fixed build reran all six Zoo workloads. All timed windows have zero
interpreter entries and zero compilations;
the 5% instruction gate passes. The final off/0/infinity/2 full Test262 matrix
remains the separate integration gate before main, per the user's checkpoint
rule.

This is a partial checkpoint. Preparation still spends about 2.69G instructions
in the Boa shell and about 4.77G in quick native compilation. Next, extend
oxc-owned facts to method/arrow identities, lexical class/private contexts and
native island boundaries, then replace pointer-keyed Boa selection and the
remaining shell with a direct oxc catalog/Scope plan. Parse only the smallest
required native enclosing range against that fixed layout. The measured
~1.00G oxc pipeline versus ~1.56G QuickJS combined compile-only work supports
that direction; it is not a prediction of a fully working frontend's total
latency. Native removal stays with the other lane. Keep source diagnostics,
reflection, aliases, mapped arguments, eval/with and class initialization on the
correct general fallback while extending coverage. Stop here for this checkpoint.


## Reproduction and next-session handoff

Build through `scripts/agent-cargo.sh`; release passthroughs must hold a host
build slot, as in `docs/agent-workflow.md`. The QuickJS reference is the small
standalone crate `bench/tier0/qjs-compile`; build it through the same wrapper
with `--manifest-path`, `--release --offline` and an in-worktree `--target-dir`.
The main tools are:

```sh
# Source-cold combined phase windows; choose cli or bowser.
python3 bench/tier0/load-cost.py --probe AFTER/tier0_load_cost \
  --source target/tier0-lazy-parse/page.js --work target/repeat-phases \
  --cpu 14 --repetitions 3 --config bowser --shared-engines
# Complete fresh before/after independent-unit and QuickJS comparison.
python3 bench/tier0/prepare-measure.py --reference BEFORE/tier0_prepare \
  --candidate AFTER/tier0_prepare --quickjs QJS/tier0-qjs-compile \
  --work target/repeat-independent --cpu 14 --repetitions 3 \
  /data/ferro-agents/bench/youtube/*.js
# Current targeted conformance selection, compared with an off run.
FERROSCRIPT_AGENT_TEST_OPTIMIZED=1 FERROSCRIPT_TIER_THRESHOLD=2 \
  scripts/agent-test262.sh --paths-from bench/tier0/lazy-parse-test262-paths.txt
```

Runtime/compiler entry points are `Catalog::prepare`, `parse_tiered_scripts`,
`prepare::Summary`, `compile_unit_inner`, and the Script-only prepared branch of
`compile_dynamic_tracked_inner`. The normal catalog parser remains available
without summary construction, and both late-fallback paths release incomplete
compiler packets before reparse. Preserve the complete-range match through
concise arrows when extending kinds. The ordinary leaf proofs intentionally
assert actual elision and absence of a whole-source retry; the payload proofs
assert parser fallback while bytecode selection remains enabled.

The next architectural work is direct oxc-owned selection/context metadata,
including constructor and private-name environments, native-island capture
layouts and method/arrow identity. Keep this separate from removing initial
native code. The current leaf mask is an incremental bridge whose whole-source
scan explains the density guards; it is not the final oxc-only frontend.
